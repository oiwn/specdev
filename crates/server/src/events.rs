//! Telemetry events: a schemaless `event` table that mirrors the JSONL
//! files in `$SPECDEV_HOME/logs/`. [`EventRepo`] is the closed set of store
//! operations and [`surreal`] the only code that writes SurrealQL for them.
//!
//! The files are the source. Dropping the table loses nothing, and loading
//! is idempotent: each event is stored under its own `id`, so a line read
//! again replaces its record instead of adding one. A line is an event when
//! it carries the envelope's `v` and an `id`; the rest (lines from before
//! the envelope, a blank, a torn write) is passed over and counted.
//!
//! [`Reader`] loads new lines in the background and remembers an offset per
//! file, and rebuilds the table for `specdev events reindex`. Loading never
//! fails or holds up a real operation: the reader owns no lock a request
//! takes, every store call gives up after [`STORE_TIMEOUT`], and a refused
//! write is retried line by line, so one bad line never stops the rest.

mod surreal;

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use specdev_api::routes::Reindex;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Mutex;

pub use surreal::SurrealEvents;

/// How often the files are checked for new lines.
const POLL: Duration = Duration::from_secs(2);

/// Longest wait between passes while they keep failing.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// Upper bound of one store call.
const STORE_TIMEOUT: Duration = Duration::from_secs(30);

/// Bytes read from a file at a time, and the most one store write holds.
const CHUNK: u64 = 256 * 1024;

/// Longest line read whole; a longer one is passed over, so it can never
/// hold up the reader.
const LINE_LIMIT: u64 = 4 * 1024 * 1024;

/// Lines at most in one store write.
const BATCH: usize = 200;

/// Store writes at most in one background pass, so a rebuild never waits
/// behind more than this.
const PASS_WRITES: usize = 25;

/// A boxed future: the repository is used as `dyn EventRepo`, so its
/// operations return boxed futures instead of `async fn`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why an events operation failed.
#[derive(Debug, thiserror::Error)]
pub enum EventError {
    #[error(
        "the task store is unconfigured: set SURREALDB_HOST, SURREALDB_NAMESPACE, SURREALDB_NAME, SURREALDB_USER, and SURREALDB_PASSWORD in .env (docs/server.md)"
    )]
    Unconfigured,
    #[error("the task store failed: {0}")]
    Store(String),
    /// A JSONL file could not be read. The background reader passes over
    /// the file and tries again; a rebuild reports it, since its table
    /// would be incomplete.
    #[error("could not read the event log {}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// The closed set of telemetry operations on the store. Nothing else
/// writes SurrealQL for events.
pub trait EventRepo: Send + Sync {
    /// How far each file has been read, in bytes from its start.
    fn offsets(&self) -> BoxFuture<'_, Result<BTreeMap<String, i64>, EventError>>;

    /// Store `events` and move `file`'s offset to `offset`, in one
    /// transaction: either both happen or neither does. An event read
    /// again replaces its record.
    fn load<'a>(
        &'a self,
        file: &'a str,
        offset: i64,
        events: &'a [Value],
    ) -> BoxFuture<'a, Result<(), EventError>>;

    /// Forget where `file` was, so it is read from its start when it
    /// comes back.
    fn forget<'a>(&'a self, file: &'a str)
    -> BoxFuture<'a, Result<(), EventError>>;

    /// Empty the event table and forget every offset.
    fn clear(&self) -> BoxFuture<'_, Result<(), EventError>>;
}

/// Reads the JSONL files in `logs` into the store, a few lines at a time.
pub struct Reader {
    repo: Arc<dyn EventRepo>,
    logs: PathBuf,
    poll: Duration,
    chunk: u64,
    batch: usize,
    pass_writes: usize,
    /// What the store was told, as last committed. One load runs at a
    /// time: the background passes and a rebuild take turns.
    state: Mutex<State>,
    /// The failure still standing, so it is logged when it appears or
    /// changes, not once per pass.
    failure: std::sync::Mutex<Option<String>>,
}

/// What the reader keeps between passes.
#[derive(Default)]
struct State {
    /// `None` until the store said where each file was left off.
    offsets: Option<BTreeMap<String, i64>>,
}

impl State {
    /// The store has taken `file` up to `offset`.
    fn committed(&mut self, file: &str, offset: i64) {
        self.offsets
            .as_mut()
            .expect("the offsets were read")
            .insert(file.to_string(), offset);
    }

    /// `file` is gone: where it was no longer counts.
    fn forget(&mut self, file: &str) {
        self.offsets
            .as_mut()
            .expect("the offsets were read")
            .remove(file);
    }
}

/// How many store writes a load may still make.
#[derive(Debug, Clone, Copy)]
struct Budget(Option<usize>);

impl Budget {
    fn spent(&self) -> bool {
        self.0 == Some(0)
    }

    fn charge(&mut self) {
        if let Some(left) = self.0.as_mut() {
            *left = left.saturating_sub(1);
        }
    }
}

/// What one load read.
#[derive(Debug, Default, PartialEq, Eq)]
struct Progress {
    /// Files that had lines to read.
    files: u64,
    events: u64,
    /// Lines that are no events.
    skipped: u64,
    /// Events the store refused one by one, and were passed over.
    failed: u64,
    /// Why the first refused line was refused.
    refusal: Option<String>,
    /// The load stopped at its budget with more to read.
    limited: bool,
}

impl Progress {
    /// `(files, events, skipped, failed)`.
    #[cfg(test)]
    fn counts(&self) -> (u64, u64, u64, u64) {
        (self.files, self.events, self.skipped, self.failed)
    }
}

/// A complete line of a file: the event it holds, if it is one, how long
/// it is, and where it ends (after its newline).
#[derive(Debug)]
struct Line {
    event: Option<Value>,
    length: usize,
    end: u64,
}

/// The event a line holds: a JSON object with the envelope's `v` and an
/// `id` that can key a record (a non-empty string, or a number). Anything
/// else is not an event.
fn event(line: &[u8]) -> Option<Value> {
    let value: Value = serde_json::from_slice(line).ok()?;
    let keyed = match value.get("id")? {
        Value::String(id) => !id.is_empty(),
        Value::Number(_) => true,
        _ => false,
    };
    (keyed && value.get("v").is_some()).then_some(value)
}

/// The complete lines of `bytes`, which starts at `offset` of its file and
/// ends with a newline.
fn lines(bytes: &[u8], offset: u64) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = offset;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        let end = start + line.len() as u64;
        lines.push(Line {
            event: event(line),
            length: line.len(),
            end,
        });
        start = end;
    }
    lines
}

impl Reader {
    pub fn new(repo: Arc<dyn EventRepo>, logs: impl Into<PathBuf>) -> Self {
        Self {
            repo,
            logs: logs.into(),
            poll: POLL,
            chunk: CHUNK,
            batch: BATCH,
            pass_writes: PASS_WRITES,
            state: Mutex::new(State::default()),
            failure: std::sync::Mutex::new(None),
        }
    }

    /// A reader that waits `poll` between passes, reads `chunk` bytes at a
    /// time, writes `batch` lines at a time and at most `pass_writes` times
    /// in a background pass: small enough to test.
    #[cfg(test)]
    fn tuned(
        mut self,
        poll: Duration,
        chunk: u64,
        batch: usize,
        pass_writes: usize,
    ) -> Self {
        (self.poll, self.chunk, self.batch, self.pass_writes) =
            (poll, chunk, batch, pass_writes);
        self
    }

    /// Check the files for new lines until the task is stopped. A pass
    /// that stopped at its budget goes on at once; any other waits, longer
    /// after each failure in a row.
    pub async fn run(self: Arc<Self>) {
        let mut wait = self.poll;
        loop {
            tokio::time::sleep(wait).await;
            wait = match self.pass().await {
                Ok(progress) if progress.limited => Duration::ZERO,
                Ok(_) => self.poll,
                Err(error) => {
                    self.note_failure(error.to_string());
                    wait.max(self.poll).saturating_mul(2).min(MAX_BACKOFF)
                }
            };
        }
    }

    /// Read what is new in every file: at most `pass_writes` store writes,
    /// so a rebuild never waits for long.
    async fn pass(&self) -> Result<Progress, EventError> {
        let mut state = self.state.lock().await;
        if state.offsets.is_none() {
            let offsets = self.bounded(self.repo.offsets()).await?;
            state.offsets = Some(offsets);
        }
        let (progress, unreadable) = self
            .sync(&mut state, Budget(Some(self.pass_writes)))
            .await?;
        self.logged(&progress);
        match unreadable {
            Some(error) => Err(error),
            None => {
                self.note_recovery();
                Ok(progress)
            }
        }
    }

    /// Rebuild the table from the files: empty it, then read every file
    /// from its start. Runs alone: a background pass waits for it. A store
    /// failure leaves the table as far as it was rebuilt; the background
    /// reader goes on from there.
    pub async fn reindex(&self) -> Result<Reindex, EventError> {
        let started = Instant::now();
        let mut state = self.state.lock().await;
        self.bounded(self.repo.clear()).await?;
        state.offsets = Some(BTreeMap::new());
        let (progress, unreadable) = self.sync(&mut state, Budget(None)).await?;
        self.logged(&progress);
        if let Some(error) = unreadable {
            return Err(error);
        }
        self.note_recovery();
        let ms = started.elapsed().as_millis() as u64;
        tracing::info!(
            events = progress.events,
            skipped = progress.skipped,
            failed = progress.failed,
            files = progress.files,
            ms,
            "events reindexed"
        );
        Ok(Reindex {
            files: progress.files,
            events: progress.events,
            skipped: progress.skipped,
            failed: progress.failed,
            ms,
        })
    }

    /// Load what is new in every file, while `budget` lasts. The first file
    /// that could not be read comes back as the error, after the other
    /// files were read.
    async fn sync(
        &self,
        state: &mut State,
        mut budget: Budget,
    ) -> Result<(Progress, Option<EventError>), EventError> {
        let files = self.list().await;
        let mut progress = Progress::default();
        let mut unreadable = None;

        // A file that is gone is forgotten, so it is read from its start
        // when it comes back.
        let gone: Vec<String> = state
            .offsets
            .iter()
            .flat_map(BTreeMap::keys)
            .filter(|name| !files.iter().any(|(file, _)| file == *name))
            .cloned()
            .collect();
        for file in gone {
            if budget.spent() {
                progress.limited = true;
                return Ok((progress, None));
            }
            budget.charge();
            self.bounded(self.repo.forget(&file)).await?;
            state.forget(&file);
        }

        'files: for (file, size) in files {
            // Truncated or replaced since it was read: start over.
            let stored = state
                .offsets
                .as_ref()
                .and_then(|offsets| offsets.get(&file));
            let mut offset =
                u64::try_from(stored.copied().unwrap_or(0)).unwrap_or(0);
            if offset > size {
                offset = 0;
            }
            let mut counted = false;
            while offset < size {
                let found = match self.read(&file, offset, size).await {
                    Ok(found) => found,
                    // Gone since it was listed: forgotten or read next time.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        continue 'files;
                    }
                    Err(source) => {
                        if unreadable.is_none() {
                            unreadable = Some(EventError::Read {
                                path: self.logs.join(&file),
                                source,
                            });
                        }
                        continue 'files;
                    }
                };
                // A last line without its newline is still being written:
                // it waits for the next pass.
                let Some(last) = found.last() else {
                    break;
                };
                let end = last.end;
                if !counted {
                    progress.files += 1;
                    counted = true;
                }
                for batch in self.batches(found) {
                    if budget.spent() {
                        progress.limited = true;
                        return Ok((progress, unreadable));
                    }
                    self.write(state, &mut progress, &mut budget, &file, batch)
                        .await?;
                }
                offset = end;
            }
        }
        Ok((progress, unreadable))
    }

    /// Store one batch of lines. A write the store refuses is made again
    /// line by line, and a line the store refuses on its own is passed
    /// over: one bad line never holds up the ones after it.
    async fn write(
        &self,
        state: &mut State,
        progress: &mut Progress,
        budget: &mut Budget,
        file: &str,
        batch: Vec<Line>,
    ) -> Result<(), EventError> {
        let end = batch.last().map_or(0, |line| line.end) as i64;
        let carried =
            batch.iter().filter(|line| line.event.is_some()).count() as u64;
        let events: Vec<Value> =
            batch.iter().filter_map(|line| line.event.clone()).collect();
        budget.charge();
        if self
            .bounded(self.repo.load(file, end, &events))
            .await
            .is_ok()
        {
            state.committed(file, end);
            progress.events += carried;
            progress.skipped += batch.len() as u64 - carried;
            return Ok(());
        }
        for mut line in batch {
            let event = line.event.take();
            budget.charge();
            let stored = self
                .bounded(self.repo.load(file, line.end as i64, event.as_slice()))
                .await;
            if let Err(error) = stored {
                // The store takes the offset without the line, so the line
                // is at fault and not the store.
                budget.charge();
                self.bounded(self.repo.load(file, line.end as i64, &[]))
                    .await?;
                if event.is_some() {
                    progress.failed += 1;
                    if progress.refusal.is_none() {
                        progress.refusal = Some(error.to_string());
                    }
                } else {
                    progress.skipped += 1;
                }
            } else if event.is_some() {
                progress.events += 1;
            } else {
                progress.skipped += 1;
            }
            state.committed(file, line.end as i64);
        }
        Ok(())
    }

    /// The complete lines from `offset` towards `size` of a file. A line
    /// is read window by window until it ends; one longer than
    /// `LINE_LIMIT` is passed over as a single line that ends where the
    /// reading stopped.
    async fn read(
        &self,
        file: &str,
        offset: u64,
        size: u64,
    ) -> std::io::Result<Vec<Line>> {
        let mut handle = tokio::fs::File::open(self.logs.join(file)).await?;
        handle.seek(std::io::SeekFrom::Start(offset)).await?;
        let limit = size.min(offset.saturating_add(LINE_LIMIT));
        let mut bytes = Vec::new();
        while !bytes.contains(&b'\n') && offset + (bytes.len() as u64) < limit {
            let before = bytes.len();
            let window = self.chunk.min(limit - offset - before as u64);
            bytes.reserve(window as usize);
            (&mut handle).take(window).read_to_end(&mut bytes).await?;
            if bytes.len() == before {
                break;
            }
        }
        match bytes.iter().rposition(|byte| *byte == b'\n') {
            Some(newline) => Ok(lines(&bytes[..=newline], offset)),
            // The file ends inside the line: it is still being written.
            None if offset + (bytes.len() as u64) >= size => Ok(Vec::new()),
            None => Ok(vec![Line {
                event: None,
                length: bytes.len(),
                end: offset + bytes.len() as u64,
            }]),
        }
    }

    /// The lines of one store write: at most `batch` lines and `chunk`
    /// bytes; a long line is a write of its own.
    fn batches(&self, lines: Vec<Line>) -> Vec<Vec<Line>> {
        let mut batches = Vec::new();
        let (mut batch, mut bytes) = (Vec::new(), 0usize);
        for line in lines {
            if !batch.is_empty()
                && (batch.len() == self.batch
                    || bytes + line.length > self.chunk as usize)
            {
                batches.push(std::mem::take(&mut batch));
                bytes = 0;
            }
            bytes += line.length;
            batch.push(line);
        }
        if !batch.is_empty() {
            batches.push(batch);
        }
        batches
    }

    /// The JSONL files in the logs directory, by name, with their sizes. A
    /// missing directory holds none, and none is created.
    async fn list(&self) -> Vec<(String, u64)> {
        let Ok(mut entries) = tokio::fs::read_dir(&self.logs).await else {
            return Vec::new();
        };
        let mut files = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry.path().extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let (Ok(name), Ok(meta)) =
                (entry.file_name().into_string(), entry.metadata().await)
            else {
                continue;
            };
            if meta.is_file() {
                files.push((name, meta.len()));
            }
        }
        files.sort();
        files
    }

    /// A store call that gives up after [`STORE_TIMEOUT`].
    async fn bounded<T>(
        &self,
        call: impl Future<Output = Result<T, EventError>>,
    ) -> Result<T, EventError> {
        tokio::time::timeout(STORE_TIMEOUT, call)
            .await
            .unwrap_or_else(|_| {
                Err(EventError::Store(format!(
                    "no answer within {} s",
                    STORE_TIMEOUT.as_secs()
                )))
            })
    }

    /// One line for what a load read.
    fn logged(&self, progress: &Progress) {
        if let Some(error) = &progress.refusal {
            tracing::warn!(
                lines = progress.failed,
                %error,
                "event lines the store refused; passed over"
            );
        }
        if progress.events + progress.skipped > 0 {
            tracing::debug!(
                events = progress.events,
                skipped = progress.skipped,
                files = progress.files,
                "events loaded"
            );
        }
    }

    /// A failure still standing: logged when it appears and when it changes.
    fn note_failure(&self, error: String) {
        let mut last = self
            .failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_deref() != Some(error.as_str()) {
            tracing::warn!(%error, "events not loaded; trying again");
            *last = Some(error);
        }
    }

    /// A load with nothing left to report ends the last failure.
    fn note_recovery(&self) {
        let mut last = self
            .failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(error) = last.take() {
            tracing::info!(%error, "was the last events failure; loading goes on");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use serde_json::json;
    use surrealdb::Surreal;
    use surrealdb::engine::any::Any;

    use super::*;
    use crate::database::Database;
    use crate::testkit::{EVENT_SCHEMA, scenario};

    const NOVEMBER: &str = "calls-2026-11.jsonl";
    const DECEMBER: &str = "calls-2026-12.jsonl";

    /// A line from before the envelope, as the CLI wrote it until unit 4.
    const LEGACY: &str = r#"{"source":"cli","ts_ms":1795603276406,"ms":2,"version":"0.3.0","session":"orch","cwd":"/p","argv":["task","list"],"exit":0}"#;

    /// An event line in the envelope's shape.
    fn envelope(id: &str) -> String {
        json!({
            "id": id,
            "at": "2026-11-25T16:41:01.123Z",
            "v": 1,
            "source": "cli",
            "kind": "cli.call",
            "actor": "orch",
            "session": "orch",
            "project": {"id": "0123456789abcdef", "name": "project"},
            "request": "rabcdef2345",
            "outcome": "ok",
            "ms": 12,
            "summary": "task list",
            "data": {"argv": ["task", "list"], "exit": 0},
        })
        .to_string()
    }

    /// A store on a fresh SurrealDB in memory with the real schema, and a
    /// logs directory that does not exist until a test writes to it.
    struct Rig {
        db: Surreal<Any>,
        logs: PathBuf,
        _dir: tempfile::TempDir,
    }

    async fn rig() -> Rig {
        let dir = tempfile::TempDir::new().unwrap();
        Rig {
            db: crate::testkit::memory_db(EVENT_SCHEMA).await,
            logs: dir.path().join("logs"),
            _dir: dir,
        }
    }

    /// A reader with the server's sizes on the rig's store and files.
    impl Reader {
        fn on(rig: &Rig) -> Self {
            Self::new(Arc::new(SurrealEvents::on(rig.db.clone())), &rig.logs)
        }
    }

    /// `text` is the whole of `file`.
    fn write(logs: &Path, file: &str, text: &str) {
        std::fs::create_dir_all(logs).unwrap();
        std::fs::write(logs.join(file), text).unwrap();
    }

    /// `text` follows what `file` holds.
    fn append(logs: &Path, file: &str, text: &str) {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(logs.join(file))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    async fn stored(db: &Surreal<Any>, sql: &str) -> Vec<Value> {
        let mut response = db.query(sql).await.unwrap().check().unwrap();
        response.take(0).unwrap()
    }

    /// Ids of the stored events, in order.
    async fn ids(db: &Surreal<Any>) -> Vec<String> {
        stored(db, "SELECT record::id(id) AS id FROM event ORDER BY id")
            .await
            .into_iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// Where the store was told each file ends.
    async fn offsets(db: &Surreal<Any>) -> BTreeMap<String, i64> {
        SurrealEvents::on(db.clone()).offsets().await.unwrap()
    }

    fn size(logs: &Path, file: &str) -> i64 {
        std::fs::metadata(logs.join(file)).unwrap().len() as i64
    }

    /// Wait until the store holds `count` events, for at most ten seconds.
    async fn settled(db: &Surreal<Any>, count: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let held =
                stored(db, "SELECT count() FROM event GROUP ALL").await[0]["count"]
                    .as_u64()
                    .unwrap();
            if held == count {
                return;
            }
            assert!(Instant::now() < deadline, "still {held} of {count} events");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Whether a store write is refused, judged by the events it carries.
    type Refusal = Box<dyn Fn(&[Value]) -> bool + Send + Sync>;

    /// The real repository, refusing the writes a test picks.
    struct Picky {
        inner: SurrealEvents,
        refuse: Refusal,
        /// Writes refused so far.
        refusals: AtomicUsize,
    }

    impl Picky {
        fn on(
            db: Surreal<Any>,
            refuse: impl Fn(&[Value]) -> bool + Send + Sync + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                inner: SurrealEvents::on(db),
                refuse: Box::new(refuse),
                refusals: AtomicUsize::new(0),
            })
        }

        fn refused(&self) -> usize {
            self.refusals.load(Ordering::SeqCst)
        }
    }

    impl EventRepo for Picky {
        fn offsets(
            &self,
        ) -> BoxFuture<'_, Result<BTreeMap<String, i64>, EventError>> {
            self.inner.offsets()
        }

        fn load<'a>(
            &'a self,
            file: &'a str,
            offset: i64,
            events: &'a [Value],
        ) -> BoxFuture<'a, Result<(), EventError>> {
            Box::pin(async move {
                if (self.refuse)(events) {
                    self.refusals.fetch_add(1, Ordering::SeqCst);
                    return Err(EventError::Store(
                        "Transaction conflict: conflict (409). This transaction can be retried"
                            .into(),
                    ));
                }
                self.inner.load(file, offset, events).await
            })
        }

        fn forget<'a>(
            &'a self,
            file: &'a str,
        ) -> BoxFuture<'a, Result<(), EventError>> {
            self.inner.forget(file)
        }

        fn clear(&self) -> BoxFuture<'_, Result<(), EventError>> {
            self.inner.clear()
        }
    }

    /// `(files, events, skipped, failed)` of one pass over the files.
    async fn counts(reader: &Reader) -> (u64, u64, u64, u64) {
        reader.pass().await.unwrap().counts()
    }

    #[test]
    fn a_line_is_an_event_only_with_v_and_an_id() {
        let line = envelope("0173255264123-k7f3a2q9m4");
        assert_eq!(event(line.as_bytes()).unwrap()["kind"], "cli.call");
        // Blanks around a line and its newline do not count.
        assert_eq!(
            event(format!("  {line}\r\n").as_bytes()).unwrap()["id"],
            "0173255264123-k7f3a2q9m4"
        );
        // A kind the server does not know is still an event, `data` and all.
        let unknown = json!({"id": "x", "v": 1, "kind": "mail.post", "data": {"thread": "tabcde"}});
        assert_eq!(event(unknown.to_string().as_bytes()).unwrap(), unknown);
        // A number keys a record too.
        assert!(event(br#"{"v":1,"id":7}"#).is_some());

        for passed in [
            "".to_string(),
            " \n".into(),
            "not json".into(),
            "[1,2]".into(),
            LEGACY.to_string(),
            r#"{"v":1}"#.to_string(),
            r#"{"id":"0173255264123-k7f3a2q9m4"}"#.to_string(),
            r#"{"v":1,"id":""}"#.to_string(),
            r#"{"v":1,"id":null}"#.to_string(),
            r#"{"v":1,"id":true}"#.to_string(),
            r#"{"v":1,"id":{"ms":1}}"#.to_string(),
        ] {
            assert!(event(passed.as_bytes()).is_none(), "{passed}");
        }
    }

    #[test]
    fn lines_count_their_bytes_and_end_after_the_newline() {
        let first = envelope("0000000000001-aaaaaaaaaa");
        let found = lines(format!("\n{first}\n").as_bytes(), 10);
        assert_eq!(
            found
                .iter()
                .map(|line| (line.length, line.end))
                .collect::<Vec<_>>(),
            [(1, 11), (first.len() + 1, 11 + first.len() as u64 + 1)]
        );
        assert!(found[0].event.is_none() && found[1].event.is_some());
    }

    #[test]
    fn new_lines_are_loaded_once_and_the_offset_remembers_them() {
        scenario(async {
            let rig = rig().await;
            let reader = Reader::on(&rig);
            let (a, b, c) = (
                envelope("0000000000001-aaaaaaaaaa"),
                envelope("0000000000002-bbbbbbbbbb"),
                envelope("0000000000003-cccccccccc"),
            );
            // A line from before the envelope, a blank one, and one that is
            // still being written.
            write(
                &rig.logs,
                NOVEMBER,
                &format!(
                    "{a}\n{LEGACY}\n\n{b}\n{{\"id\":\"0000000000004-dddddddddd\","
                ),
            );
            write(&rig.logs, DECEMBER, &format!("{c}\n"));
            // Only `.jsonl` files are read.
            write(&rig.logs, "server.log", &a);

            let progress = reader.pass().await.unwrap();
            assert_eq!(
                progress.counts(),
                (2, 3, 2, 0),
                "two files, three events, the legacy and the blank line skipped"
            );
            assert!(!progress.limited);
            assert_eq!(
                ids(&rig.db).await,
                [
                    "0000000000001-aaaaaaaaaa",
                    "0000000000002-bbbbbbbbbb",
                    "0000000000003-cccccccccc"
                ]
            );
            // What the store holds is what the line said, `data` and all.
            assert_eq!(
                stored(
                    &rig.db,
                    "SELECT `at`, kind, ms, project, data FROM event ORDER BY id"
                )
                .await[1],
                json!({
                    "at": "2026-11-25T16:41:01.123Z",
                    "kind": "cli.call",
                    "ms": 12,
                    "project": {"id": "0123456789abcdef", "name": "project"},
                    "data": {"argv": ["task", "list"], "exit": 0},
                })
            );
            // The offset stops before the line that is still being written.
            let torn_at = (a.len() + LEGACY.len() + b.len() + 4) as i64;
            assert_eq!(
                offsets(&rig.db).await,
                BTreeMap::from([
                    (NOVEMBER.to_string(), torn_at),
                    (DECEMBER.to_string(), size(&rig.logs, DECEMBER))
                ])
            );

            // Nothing new: nothing written.
            assert_eq!(counts(&reader).await, (0, 0, 0, 0));

            // The torn line ends, and another follows it.
            let e = envelope("0000000000005-eeeeeeeeee");
            append(
                &rig.logs,
                NOVEMBER,
                &format!("\"v\":1,\"kind\":\"cli.call\"}}\n{e}\n"),
            );
            assert_eq!(counts(&reader).await, (1, 2, 0, 0));
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));

            // A reader that starts later, as after a restart, carries on
            // from the store's offsets and stores nothing twice.
            assert_eq!(counts(&Reader::on(&rig)).await, (0, 0, 0, 0));
            assert_eq!(ids(&rig.db).await.len(), 5);
        });
    }

    #[test]
    fn reindex_rebuilds_the_table_from_the_files() {
        scenario(async {
            let rig = rig().await;
            let reader = Reader::on(&rig);
            let (a, b, c, d) = (
                envelope("0000000000001-aaaaaaaaaa"),
                envelope("0000000000002-bbbbbbbbbb"),
                envelope("0000000000003-cccccccccc"),
                envelope("0000000000004-dddddddddd"),
            );
            write(&rig.logs, NOVEMBER, &format!("{a}\n{LEGACY}\n"));
            write(&rig.logs, DECEMBER, &format!("{b}\n{c}\n"));
            reader.pass().await.unwrap();
            assert_eq!(ids(&rig.db).await.len(), 3);

            // The table drifts from the files: an event is lost, a stale
            // record is there, and a file holds other lines than it did.
            rig.db
                .query("DELETE event:`0000000000001-aaaaaaaaaa`")
                .await
                .unwrap()
                .check()
                .unwrap();
            rig.db
                .query("CREATE event:stale SET v = 1, kind = 'cli.call'")
                .await
                .unwrap()
                .check()
                .unwrap();
            write(&rig.logs, DECEMBER, &format!("{d}\n"));

            let report = reader.reindex().await.unwrap();
            assert_eq!(
                (report.files, report.events, report.skipped, report.failed),
                (2, 2, 1, 0)
            );
            assert_eq!(
                ids(&rig.db).await,
                ["0000000000001-aaaaaaaaaa", "0000000000004-dddddddddd"],
                "the stale records are gone and the lost one is back"
            );
            assert_eq!(
                offsets(&rig.db).await,
                BTreeMap::from([
                    (NOVEMBER.to_string(), size(&rig.logs, NOVEMBER)),
                    (DECEMBER.to_string(), size(&rig.logs, DECEMBER))
                ])
            );

            // Again: the same table.
            let again = reader.reindex().await.unwrap();
            assert_eq!(
                (again.files, again.events, again.skipped, again.failed),
                (2, 2, 1, 0)
            );
            assert_eq!(
                stored(&rig.db, "SELECT count() FROM event GROUP ALL").await[0]["count"],
                2
            );
        });
    }

    #[test]
    fn a_truncated_file_is_read_again_and_a_vanished_one_is_forgotten() {
        scenario(async {
            let rig = rig().await;
            let reader = Reader::on(&rig);
            let (a, b) = (
                envelope("0000000000001-aaaaaaaaaa"),
                envelope("0000000000002-bbbbbbbbbb"),
            );
            let short = "{\"v\":1,\"id\":\"3\"}\n";
            write(&rig.logs, NOVEMBER, &format!("{a}\n"));
            write(&rig.logs, DECEMBER, &format!("{b}\n"));
            reader.pass().await.unwrap();

            // Truncated, or replaced by a shorter file: read from its start.
            write(&rig.logs, DECEMBER, short);
            assert_eq!(counts(&reader).await, (1, 1, 0, 0));
            assert_eq!(offsets(&rig.db).await[DECEMBER], short.len() as i64);
            assert_eq!(
                ids(&rig.db).await,
                ["0000000000001-aaaaaaaaaa", "0000000000002-bbbbbbbbbb", "3"]
            );

            // Gone: forgotten. Back: read from its start, not from where
            // the old file ended.
            std::fs::remove_file(rig.logs.join(NOVEMBER)).unwrap();
            assert_eq!(counts(&reader).await, (0, 0, 0, 0));
            assert_eq!(
                offsets(&rig.db).await.len(),
                1,
                "only {DECEMBER} is remembered"
            );
            write(&rig.logs, NOVEMBER, "{\"v\":1,\"id\":\"9\"}\n");
            assert_eq!(counts(&reader).await, (1, 1, 0, 0));
            assert_eq!(offsets(&rig.db).await[NOVEMBER], short.len() as i64);
            assert_eq!(
                ids(&rig.db).await,
                [
                    "0000000000001-aaaaaaaaaa",
                    "0000000000002-bbbbbbbbbb",
                    "3",
                    "9"
                ]
            );
        });
    }

    #[test]
    fn a_pass_stops_at_its_budget_and_the_next_one_goes_on() {
        scenario(async {
            let rig = rig().await;
            let reader = Reader::on(&rig).tuned(POLL, CHUNK, 2, 2);
            let text: String = (1..=5)
                .map(|n| format!("{{\"v\":1,\"id\":\"{n}\"}}\n"))
                .collect();
            write(&rig.logs, NOVEMBER, &text);

            let first = reader.pass().await.unwrap();
            assert_eq!(
                (first.counts(), first.limited),
                ((1, 4, 0, 0), true),
                "two writes of two lines, then the budget is spent"
            );
            let second = reader.pass().await.unwrap();
            assert_eq!((second.counts(), second.limited), ((1, 1, 0, 0), false));
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));
        });
    }

    #[test]
    fn a_long_line_is_read_whole_and_one_past_the_limit_is_passed_over() {
        scenario(async {
            let rig = rig().await;
            // A window holds a third of an event line.
            let reader = Reader::on(&rig).tuned(POLL, 128, BATCH, PASS_WRITES);
            let (a, b) = (
                envelope("0000000000001-aaaaaaaaaa"),
                envelope("0000000000002-bbbbbbbbbb"),
            );
            write(&rig.logs, NOVEMBER, &format!("{a}\n{b}\n"));
            assert_eq!(
                counts(&reader).await,
                (1, 2, 0, 0),
                "read window by window"
            );

            // A line past the limit is passed over, and the reader goes on
            // to the line after it.
            append(
                &rig.logs,
                NOVEMBER,
                &format!("{}\n{a}\n", "x".repeat(LINE_LIMIT as usize + 10)),
            );
            // The passed-over line comes back as two: the limit's worth, then its end.
            assert_eq!(counts(&reader).await, (1, 1, 2, 0));
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));
            assert_eq!(
                ids(&rig.db).await.len(),
                2,
                "reading `a` again adds nothing"
            );
        });
    }

    #[test]
    fn a_refused_write_is_made_again_line_by_line() {
        scenario(async {
            let rig = rig().await;
            // The first write that carries events is refused, as a store
            // conflict refuses one; everything else is the real store.
            let first = Arc::new(AtomicBool::new(true));
            let picky = {
                let first = first.clone();
                Picky::on(rig.db.clone(), move |events| {
                    !events.is_empty() && first.swap(false, Ordering::SeqCst)
                })
            };
            let reader = Reader::new(picky.clone(), &rig.logs);
            let text: String = (1..=3)
                .map(|n| format!("{{\"v\":1,\"id\":\"{n}\"}}\n"))
                .collect();
            write(&rig.logs, NOVEMBER, &text);

            assert_eq!(counts(&reader).await, (1, 3, 0, 0), "every line got in");
            assert_eq!(picky.refused(), 1);
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));
        });
    }

    #[test]
    fn a_line_the_store_refuses_is_passed_over_and_the_rest_goes_in() {
        scenario(async {
            let rig = rig().await;
            let picky = Picky::on(rig.db.clone(), |events| {
                events.iter().any(|event| event["id"] == "poison")
            });
            let reader = Reader::new(picky.clone(), &rig.logs);
            write(
                &rig.logs,
                NOVEMBER,
                &format!(
                    "{}\n{}\n{}\n",
                    envelope("1"),
                    envelope("poison"),
                    envelope("2")
                ),
            );

            let progress = reader.pass().await.unwrap();
            assert_eq!(progress.counts(), (1, 2, 0, 1));
            assert_eq!(
                progress.refusal.as_deref(),
                Some(
                    "the task store failed: Transaction conflict: conflict (409). This transaction can be retried"
                )
            );
            assert_eq!(ids(&rig.db).await, ["1", "2"]);
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));
            assert_eq!(picky.refused(), 2, "the write, then the line on its own");

            // It is not tried again.
            assert_eq!(counts(&reader).await, (0, 0, 0, 0));
            assert_eq!(picky.refused(), 2);
        });
    }

    #[test]
    fn the_background_loop_loads_appended_lines_until_it_is_stopped() {
        scenario(async {
            let rig = rig().await;
            let (a, b, c) = (
                envelope("0000000000001-aaaaaaaaaa"),
                envelope("0000000000002-bbbbbbbbbb"),
                envelope("0000000000003-cccccccccc"),
            );
            write(&rig.logs, NOVEMBER, &format!("{a}\n"));
            let reader = Arc::new(Reader::on(&rig).tuned(
                Duration::from_millis(5),
                CHUNK,
                BATCH,
                PASS_WRITES,
            ));
            let task = tokio::spawn(reader.clone().run());
            settled(&rig.db, 1).await;

            append(&rig.logs, NOVEMBER, &format!("{b}\n"));
            append(&rig.logs, NOVEMBER, &format!("{c}\n"));
            settled(&rig.db, 3).await;

            // Stopped in its stride, the loop keeps what was committed, and
            // nothing is left to read.
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            assert_eq!(offsets(&rig.db).await[NOVEMBER], size(&rig.logs, NOVEMBER));
            assert_eq!(counts(&reader).await, (0, 0, 0, 0));
        });
    }

    #[test]
    fn without_a_store_nothing_is_loaded_and_nothing_breaks() {
        scenario(async {
            let dir = tempfile::TempDir::new().unwrap();
            let reader = Reader::new(
                Arc::new(SurrealEvents::new(Database::unconfigured())),
                dir.path(),
            );
            assert!(matches!(reader.pass().await, Err(EventError::Unconfigured)));
            assert!(matches!(
                reader.reindex().await,
                Err(EventError::Unconfigured)
            ));

            // No logs directory: nothing to load, and none is created.
            let rig = rig().await;
            let reader =
                Reader::new(Arc::new(SurrealEvents::on(rig.db.clone())), &rig.logs);
            assert_eq!(counts(&reader).await, (0, 0, 0, 0));
            let report = reader.reindex().await.unwrap();
            assert_eq!(
                (report.files, report.events, report.skipped, report.failed),
                (0, 0, 0, 0)
            );
            assert!(!rig.logs.exists());
        });
    }
}

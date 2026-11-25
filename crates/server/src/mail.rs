//! The mailbox: threads of messages between agents. [`MailRepo`] is the
//! closed set of mail operations; the routes reach the store only through
//! it, and every write adds its `audit` rows in the same transaction.
//!
//! Rights are checked here, in the server: `orch` reads and writes every
//! thread of the project and closes them; any other name reads and writes
//! only threads it participates in, and for anything else gets "not found".
//! A reader's own messages are never unseen.
//!
//! [`surreal`] is the only implementation: the remote store in the server,
//! and the same code on a full SurrealDB in memory in the tests.

mod surreal;

use std::future::Future;
use std::hash::{BuildHasher, RandomState};
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use specdev_api::v1::{
    self, InboxThread, MAX_BODY, MAX_SUBJECT, Message, MessageKind, ORCHESTRATOR,
    Thread, ThreadStatus,
};

pub use surreal::SurrealMail;

/// A boxed future: the repository is used as `dyn MailRepo`, so its
/// operations return boxed futures instead of `async fn`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The operations in the audit log's `op` field.
pub mod op {
    pub const CREATE_THREAD: &str = "create_thread";
    pub const POST: &str = "post";
    pub const ADD_PARTICIPANT: &str = "add_participant";
    pub const MARK_SEEN: &str = "mark_seen";
    pub const CLOSE: &str = "close";
}

/// Why a mail operation failed. `NotFound` covers what the caller may not
/// see, so a non-participant learns nothing about a thread.
#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("{0}")]
    NotFound(String),
    /// The request breaks a rule: the body cap, a bad name, a closed thread.
    #[error("{0}")]
    Invalid(String),
    /// The caller sees the thread but may not do this.
    #[error("{0}")]
    Forbidden(String),
    #[error(
        "the task store is unconfigured: set SURREALDB_HOST, SURREALDB_NAMESPACE, SURREALDB_NAME, SURREALDB_USER, and SURREALDB_PASSWORD in .env (docs/server.md)"
    )]
    Unconfigured,
    #[error("the task store failed: {0}")]
    Store(String),
}

/// Who is calling and for which project: every operation is scoped to both.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    pub project: &'a str,
    pub name: &'a str,
}

/// A new thread and its first message.
#[derive(Debug, Clone)]
pub struct NewThread {
    /// The first recipient; becomes a participant.
    pub to: String,
    pub subject: String,
    pub task: Option<String>,
    pub kind: MessageKind,
    pub body: String,
}

/// A message into an existing thread.
#[derive(Debug, Clone)]
pub struct Post {
    pub thread: String,
    /// A recipient added to the participants when new; empty for everyone.
    pub to: String,
    pub kind: MessageKind,
    pub body: String,
    /// A message of the same thread.
    pub reply_to: Option<String>,
}

/// The closed set of mail operations. Names and bodies are checked here;
/// ids that aren't mail ids are "not found"; every record stays inside the
/// caller's project.
pub trait MailRepo: Send + Sync {
    /// A new open thread with the caller and `to` as participants, holding
    /// the first message.
    fn create_thread<'a>(
        &'a self,
        caller: Caller<'a>,
        new: NewThread,
    ) -> BoxFuture<'a, Result<Message, MailError>>;

    /// A message in a thread the caller participates in. `to` joins the
    /// thread; a closed thread refuses messages.
    fn post<'a>(
        &'a self,
        caller: Caller<'a>,
        post: Post,
    ) -> BoxFuture<'a, Result<Message, MailError>>;

    /// The message, its thread, and the thread's message count.
    fn message<'a>(
        &'a self,
        caller: Caller<'a>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<v1::MessageView, MailError>>;

    /// The thread, its messages oldest first, and the ids the caller had
    /// not seen.
    fn thread<'a>(
        &'a self,
        caller: Caller<'a>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<v1::ThreadView, MailError>>;

    /// Open threads with messages the caller hasn't seen, newest activity
    /// first.
    fn inbox<'a>(
        &'a self,
        caller: Caller<'a>,
    ) -> BoxFuture<'a, Result<Vec<InboxThread>, MailError>>;

    /// Move the caller's cursor in the thread forward to `through` (a
    /// `created` value); it never moves back.
    fn mark_seen<'a>(
        &'a self,
        caller: Caller<'a>,
        thread: &'a str,
        through: i64,
    ) -> BoxFuture<'a, Result<(), MailError>>;

    /// Close the thread. `orch` only; a closed thread stays as it is.
    fn close<'a>(
        &'a self,
        caller: Caller<'a>,
        thread: &'a str,
    ) -> BoxFuture<'a, Result<Thread, MailError>>;
}

/// The fields of each record, in the audit row's `changed`.
pub(crate) const THREAD_FIELDS: &[&str] = &[
    "project",
    "subject",
    "task",
    "participants",
    "status",
    "created_by",
    "created",
    "updated",
];
pub(crate) const MESSAGE_FIELDS: &[&str] = &[
    "project", "thread", "from", "to", "kind", "body", "reply_to", "created",
];

/// Short ids for records: [`RandomIds`] in the server, scripted ones in
/// tests.
pub trait Ids: Send + Sync {
    /// A fresh id with the kind's prefix: `t` for a thread, `m` for a
    /// message.
    fn next(&self, kind: char) -> String;
}

const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Six-character ids: a kind prefix plus five base32 characters, mixed
/// from `RandomState`, the time, and a counter. The repository retries on
/// collision.
#[derive(Debug)]
pub struct RandomIds {
    state: RandomState,
    seed: u64,
    counter: AtomicU64,
}

impl RandomIds {
    pub fn new() -> Self {
        Self {
            state: RandomState::new(),
            seed: nanos(),
            counter: AtomicU64::new(0),
        }
    }
}

impl Default for RandomIds {
    fn default() -> Self {
        Self::new()
    }
}

impl Ids for RandomIds {
    fn next(&self, kind: char) -> String {
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        let mixed = self.state.hash_one((self.seed ^ nanos(), count));
        let mut id = String::with_capacity(6);
        id.push(kind);
        for slot in 0..5 {
            id.push(BASE32[((mixed >> (slot * 5)) & 31) as usize] as char);
        }
        id
    }
}

fn nanos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos() as u64)
}

/// Milliseconds since the Unix epoch, strictly increasing within the
/// process: `created` orders records, and a cursor at `created` value X
/// has seen every message up to X.
pub fn now_ms() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let wall = (nanos() / 1_000_000) as i64;
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = wall.max(last + 1);
        match LAST.compare_exchange_weak(
            last,
            next,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return next,
            Err(current) => last = current,
        }
    }
}

/// May `reader` see the thread?
pub(crate) fn can_read(thread: &Thread, reader: &str) -> bool {
    reader == ORCHESTRATOR || thread.participants.iter().any(|name| name == reader)
}

/// "not found" for what the caller may not know exists.
pub(crate) fn hidden(what: &str, id: &str) -> MailError {
    MailError::NotFound(format!("no such {what}: {id}"))
}

/// `table:id`, as the audit log names a record.
pub(crate) fn record(table: &str, id: &str) -> String {
    format!("{table}:{id}")
}

pub(crate) fn check_name(name: &str, what: &str) -> Result<(), MailError> {
    if v1::valid_agent(name) {
        Ok(())
    } else {
        Err(MailError::Invalid(format!(
            "{what} is not a valid agent name ({name:?}): names match [a-z0-9-]{{1,32}}"
        )))
    }
}

fn check_body(body: &str) -> Result<(), MailError> {
    if body.trim().is_empty() {
        return Err(MailError::Invalid("the message body is empty".into()));
    }
    let chars = body.chars().count();
    if chars > MAX_BODY {
        return Err(MailError::Invalid(format!(
            "the message body is {chars} characters; the maximum is {MAX_BODY}: shorten it, or put the long text in a file and send the path"
        )));
    }
    Ok(())
}

fn check_length(text: &str, what: &str) -> Result<(), MailError> {
    let chars = text.chars().count();
    if chars == 0 {
        Err(MailError::Invalid(format!("{what} is empty")))
    } else if chars > MAX_SUBJECT {
        Err(MailError::Invalid(format!(
            "{what} is {chars} characters; the maximum is {MAX_SUBJECT}"
        )))
    } else {
        Ok(())
    }
}

pub(crate) fn check_thread_id(id: &str) -> Result<(), MailError> {
    if v1::valid_mail_id('t', id) {
        Ok(())
    } else {
        Err(hidden("thread", id))
    }
}

pub(crate) fn check_message_id(id: &str) -> Result<(), MailError> {
    if v1::valid_mail_id('m', id) {
        Ok(())
    } else {
        Err(hidden("message", id))
    }
}

/// Everything a new thread needs checked before a record is written.
pub(crate) fn check_new_thread(
    caller: &Caller<'_>,
    new: &NewThread,
) -> Result<(), MailError> {
    check_name(caller.name, "the caller")?;
    check_name(&new.to, "the recipient")?;
    check_length(&new.subject, "the subject")?;
    match new.task.as_deref() {
        None => Ok(()),
        Some(task) => check_length(task, "the task reference"),
    }?;
    check_body(&new.body)
}

/// A post's shape before its thread is loaded: names, body, and ids.
pub(crate) fn check_post_input(
    caller: &Caller<'_>,
    post: &Post,
) -> Result<(), MailError> {
    check_name(caller.name, "the caller")?;
    if !post.to.is_empty() {
        check_name(&post.to, "the recipient")?;
    }
    check_body(&post.body)?;
    check_thread_id(&post.thread)?;
    match post.reply_to.as_deref() {
        None => Ok(()),
        Some(reply) => check_message_id(reply),
    }
}

/// What `post` may change once its thread is loaded: the caller
/// participates (or is `orch`), the thread is open, and `reply_to` names a
/// message of that thread (`reply_found`). Returns the participant to add,
/// when `to` is new to the thread.
pub(crate) fn check_post(
    caller: &Caller<'_>,
    thread: &Thread,
    reply_found: bool,
    post: &Post,
) -> Result<Option<String>, MailError> {
    if thread.project != caller.project || !can_read(thread, caller.name) {
        return Err(hidden("thread", &post.thread));
    }
    if thread.status == ThreadStatus::Closed {
        return Err(MailError::Invalid(format!(
            "thread {} is closed",
            thread.id
        )));
    }
    if !reply_found {
        return Err(hidden(
            "message",
            post.reply_to.as_deref().unwrap_or_default(),
        ));
    }
    let adds = (!post.to.is_empty() && !thread.participants.contains(&post.to))
        .then(|| post.to.clone());
    Ok(adds)
}

/// The thread record of a new thread: its creator and the first recipient
/// are the participants.
pub(crate) fn thread_record(
    caller: &Caller<'_>,
    id: &str,
    new: &NewThread,
    now: i64,
) -> Thread {
    let mut participants = vec![caller.name.to_string()];
    if new.to != caller.name {
        participants.push(new.to.clone());
    }
    Thread {
        id: id.into(),
        project: caller.project.into(),
        subject: new.subject.clone(),
        task: new.task.clone(),
        participants,
        status: ThreadStatus::Open,
        created_by: caller.name.into(),
        created: now,
        updated: now,
    }
}

/// A message as the repository stores it.
#[derive(Debug, Clone)]
pub(crate) struct Outgoing<'a> {
    pub thread: &'a str,
    pub to: &'a str,
    pub kind: MessageKind,
    pub body: &'a str,
    pub reply_to: Option<&'a str>,
}

impl Outgoing<'_> {
    pub(crate) fn record(
        &self,
        caller: &Caller<'_>,
        id: &str,
        now: i64,
    ) -> Message {
        Message {
            id: id.into(),
            project: caller.project.into(),
            thread: self.thread.into(),
            from: caller.name.into(),
            to: self.to.into(),
            kind: self.kind,
            body: self.body.into(),
            reply_to: self.reply_to.map(str::to_string),
            created: now,
        }
    }
}

/// Whether the reader hasn't seen the message: it is newer than the
/// cursor and from someone else.
pub(crate) fn is_unseen(
    from: &str,
    created: i64,
    reader: &str,
    seen_at: Option<i64>,
) -> bool {
    from != reader && seen_at.is_none_or(|seen| created > seen)
}

/// What the inbox needs to know about a message.
pub(crate) struct Markers {
    pub id: String,
    pub from: String,
    pub created: i64,
}

/// The inbox entry for an open thread, when the reader has unseen messages
/// in it. `markers` are the thread's messages, oldest first.
pub(crate) fn inbox_entry(
    reader: &str,
    thread: &Thread,
    seen_at: Option<i64>,
    markers: &[Markers],
) -> Option<InboxThread> {
    let mut unseen = 0;
    let mut latest = None;
    for marker in markers {
        if is_unseen(&marker.from, marker.created, reader, seen_at) {
            unseen += 1;
            latest = Some(marker.id.clone());
        }
    }
    latest.map(|latest| InboxThread {
        thread: thread.clone(),
        unseen,
        latest,
    })
}

/// Newest activity first; ids break ties so the order is stable.
pub(crate) fn sort_inbox(threads: &mut [InboxThread]) {
    threads.sort_by(|a, b| {
        b.thread
            .updated
            .cmp(&a.thread.updated)
            .then_with(|| a.thread.id.cmp(&b.thread.id))
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::{Value, json};
    use surrealdb::Surreal;
    use surrealdb::engine::any::Any;

    use super::*;
    use crate::testkit::scenario;

    /// A mailbox on a fresh SurrealDB in memory with the real schema. The
    /// client comes back for queries of the test's own.
    async fn mailbox() -> (SurrealMail, Surreal<Any>) {
        let db = crate::testkit::memory_db(crate::testkit::MAIL_SCHEMA).await;
        (SurrealMail::on(db.clone()), db)
    }

    /// Thread ids and message ids handed out in a fixed order, so a test
    /// can make an id collide with a record that exists.
    #[derive(Default)]
    struct Scripted {
        threads: Mutex<std::collections::VecDeque<String>>,
        messages: Mutex<std::collections::VecDeque<String>>,
    }

    impl Ids for Scripted {
        fn next(&self, kind: char) -> String {
            let queue = if kind == 't' {
                &self.threads
            } else {
                &self.messages
            };
            queue.lock().unwrap().pop_front().expect("a scripted id")
        }
    }

    fn scripted(
        mail: SurrealMail,
        threads: &[&str],
        messages: &[&str],
    ) -> SurrealMail {
        let list = |ids: &[&str]| {
            Mutex::new(ids.iter().map(|id| id.to_string()).collect())
        };
        mail.with_ids(Box::new(Scripted {
            threads: list(threads),
            messages: list(messages),
        }))
    }

    /// Rows of one statement, run straight on the test database.
    async fn rows(db: &Surreal<Any>, sql: &str) -> Vec<Value> {
        let mut response = db.query(sql).await.unwrap().check().unwrap();
        response.take(0).unwrap()
    }

    /// `(op, record)` of every audit row, sorted so the order of rows
    /// written together doesn't matter.
    async fn audit(db: &Surreal<Any>) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = rows(
            db,
            "SELECT op, `record` FROM audit WHERE project = 'project'",
        )
        .await
        .into_iter()
        .map(|row| {
            (
                row["op"].as_str().unwrap().to_string(),
                row["record"].as_str().unwrap().to_string(),
            )
        })
        .collect();
        rows.sort();
        rows
    }

    fn caller(name: &str) -> Caller<'_> {
        Caller {
            project: "project",
            name,
        }
    }

    fn start(to: &str, subject: &str, body: &str) -> NewThread {
        NewThread {
            to: to.into(),
            subject: subject.into(),
            task: Some("task-store/2".into()),
            kind: MessageKind::Prompt,
            body: body.into(),
        }
    }

    fn post(thread: &str, to: &str, body: &str) -> Post {
        Post {
            thread: thread.into(),
            to: to.into(),
            kind: MessageKind::Report,
            body: body.into(),
            reply_to: None,
        }
    }

    fn inbox_lines(threads: &[InboxThread]) -> Vec<String> {
        threads
            .iter()
            .map(|entry| {
                format!("{} {} {}", entry.thread.id, entry.unseen, entry.latest)
            })
            .collect()
    }

    #[test]
    fn ids_are_six_base32_characters_with_their_kind_prefix() {
        let ids = RandomIds::new();
        let mut seen = std::collections::HashSet::new();
        for kind in ['t', 'm'] {
            for _ in 0..500 {
                let id = ids.next(kind);
                assert!(v1::valid_mail_id(kind, &id), "{id}");
                assert!(seen.insert(id.clone()), "{id} twice");
            }
        }
    }

    #[test]
    fn a_new_thread_holds_its_first_message_and_two_audit_rows() {
        scenario(async {
            let (mail, db) = mailbox().await;
            let message = mail
                .create_thread(
                    caller("orch"),
                    start("coder", "Unit 2", "implement unit 2"),
                )
                .await
                .unwrap();
            assert!(v1::valid_mail_id('m', &message.id), "{}", message.id);
            assert!(
                v1::valid_mail_id('t', &message.thread),
                "{}",
                message.thread
            );
            assert_eq!(message.from, "orch");
            assert_eq!(message.to, "coder");
            assert_eq!(message.kind, MessageKind::Prompt);
            assert_eq!(message.body, "implement unit 2");
            assert_eq!(message.project, "project");
            assert!(message.reply_to.is_none());
            assert!(message.created >= 1_700_000_000_000);

            let view = mail.thread(caller("coder"), &message.thread).await.unwrap();
            let thread = &view.thread;
            assert_eq!(thread.subject, "Unit 2");
            assert_eq!(thread.task.as_deref(), Some("task-store/2"));
            assert_eq!(thread.participants, ["orch", "coder"]);
            assert_eq!(thread.status, ThreadStatus::Open);
            assert_eq!(thread.created_by, "orch");
            assert_eq!(
                (thread.created, thread.updated),
                (message.created, message.created)
            );
            assert_eq!(view.messages, std::slice::from_ref(&message));
            assert_eq!(
                view.unseen,
                [message.id.as_str()],
                "the recipient hasn't seen it"
            );

            // What the store holds is what the repository returned.
            let stored = rows(
                &db,
                &format!(
                    "SELECT `from`, `to`, kind, body FROM message:{}",
                    message.id
                ),
            )
            .await;
            assert_eq!(
                stored,
                [
                    json!({"from": "orch", "to": "coder", "kind": "prompt", "body": "implement unit 2"})
                ]
            );
            let changed = rows(
            &db,
            "SELECT op, changed FROM audit WHERE project = 'project' ORDER BY `record`",
        )
        .await;
            assert_eq!(changed[0]["op"], "post");
            assert_eq!(changed[0]["changed"], json!(MESSAGE_FIELDS));
            assert_eq!(changed[1]["op"], "create_thread");
            assert_eq!(changed[1]["changed"], json!(THREAD_FIELDS));
            assert_eq!(
                audit(&db).await,
                sorted([
                    ("create_thread", format!("thread:{}", message.thread)),
                    ("post", format!("message:{}", message.id)),
                ])
            );

            // A thread to yourself lists you once, and one without a task works.
            let own = mail
                .create_thread(
                    caller("orch"),
                    NewThread {
                        task: None,
                        ..start("orch", "Notes", "x")
                    },
                )
                .await
                .unwrap();
            let view = mail.thread(caller("orch"), &own.thread).await.unwrap();
            assert_eq!(view.thread.participants, ["orch"]);
            assert_eq!(view.thread.task, None);
        });
    }

    fn sorted(
        rows: impl IntoIterator<Item = (&'static str, String)>,
    ) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = rows
            .into_iter()
            .map(|(op, record)| (op.to_string(), record))
            .collect();
        rows.sort();
        rows
    }

    #[test]
    fn a_taken_id_is_retried() {
        scenario(async {
            let (mail, db) = mailbox().await;
            let mail = scripted(
                mail,
                &["tabcde", "tabcde", "tabcde", "tdef23"],
                &["mxyz01", "mxyz01", "mxyz01", "mabc45"],
            );
            mail.create_thread(caller("orch"), start("coder", "One", "x"))
                .await
                .unwrap();
            let second = mail
                .create_thread(caller("orch"), start("coder", "Two", "y"))
                .await
                .unwrap();
            assert_eq!(
                (second.thread.as_str(), second.id.as_str()),
                ("tdef23", "mabc45")
            );
            // The failed attempts wrote nothing: no partial thread, no audit row.
            assert_eq!(
                rows(&db, "SELECT count() FROM thread GROUP ALL").await[0]["count"],
                2
            );
            assert_eq!(audit(&db).await.len(), 4);
        });
    }

    #[test]
    fn cursors_hide_what_was_read_and_own_messages_are_never_new() {
        scenario(async {
            let (mail, _) = mailbox().await;
            let first = mail
                .create_thread(
                    caller("orch"),
                    start("coder", "Unit 2", "implement unit 2"),
                )
                .await
                .unwrap();
            assert_eq!(
                inbox_lines(&mail.inbox(caller("coder")).await.unwrap()),
                [format!("{} 1 {}", first.thread, first.id)]
            );
            assert!(
                mail.inbox(caller("orch")).await.unwrap().is_empty(),
                "own message"
            );

            // `show` marks that message seen, as the route does.
            let shown = mail.message(caller("coder"), &first.id).await.unwrap();
            assert_eq!(
                (shown.message.id.as_str(), shown.count),
                (first.id.as_str(), 1)
            );
            mail.mark_seen(caller("coder"), &first.thread, shown.message.created)
                .await
                .unwrap();
            assert!(mail.inbox(caller("coder")).await.unwrap().is_empty());
            let read = mail.thread(caller("coder"), &first.thread).await.unwrap();
            assert!(read.unseen.is_empty());
            assert_eq!(read.messages.len(), 1);

            // A reply is new for orch only.
            let reply = mail
                .post(caller("coder"), post(&first.thread, "", "done"))
                .await
                .unwrap();
            assert_eq!(
                inbox_lines(&mail.inbox(caller("orch")).await.unwrap()),
                [format!("{} 1 {}", first.thread, reply.id)]
            );
            assert!(mail.inbox(caller("coder")).await.unwrap().is_empty());
            let read = mail.thread(caller("orch"), &first.thread).await.unwrap();
            assert_eq!(read.unseen, [reply.id.as_str()]);
            assert_eq!(read.messages.len(), 2);
            mail.mark_seen(caller("orch"), &first.thread, reply.created)
                .await
                .unwrap();
            assert!(mail.inbox(caller("orch")).await.unwrap().is_empty());

            // A newer prompt is new again; moving the cursor back does nothing.
            let next = mail
                .post(caller("orch"), post(&first.thread, "coder", "next"))
                .await
                .unwrap();
            let read = mail.thread(caller("coder"), &first.thread).await.unwrap();
            assert_eq!(read.unseen, [next.id.as_str()]);
            assert_eq!(read.thread.updated, next.created);
            mail.mark_seen(caller("coder"), &first.thread, next.created)
                .await
                .unwrap();
            mail.mark_seen(caller("coder"), &first.thread, next.created)
                .await
                .unwrap();
            mail.mark_seen(caller("coder"), &first.thread, first.created)
                .await
                .unwrap();
            assert!(mail.inbox(caller("coder")).await.unwrap().is_empty());
        });
    }

    #[test]
    fn inboxes_list_open_threads_with_unseen_messages_newest_first() {
        scenario(async {
            let (mail, _) = mailbox().await;
            let unit = mail
                .create_thread(caller("orch"), start("coder", "Unit 2", "go"))
                .await
                .unwrap();
            let check = mail
                .create_thread(
                    caller("coder"),
                    start("tester", "Check", "run the tests"),
                )
                .await
                .unwrap();
            let old = mail
                .create_thread(caller("orch"), start("coder", "Old", "x"))
                .await
                .unwrap();
            mail.close(caller("orch"), &old.thread).await.unwrap();

            // Closed threads and own messages never count.
            let line = |entry: &InboxThread| {
                format!("{} {} {}", entry.thread.id, entry.unseen, entry.latest)
            };
            let coder = mail.inbox(caller("coder")).await.unwrap();
            assert_eq!(
                coder.iter().map(line).collect::<Vec<_>>(),
                [format!("{} 1 {}", unit.thread, unit.id)]
            );
            let orch = mail.inbox(caller("orch")).await.unwrap();
            assert_eq!(
                orch.iter().map(line).collect::<Vec<_>>(),
                [format!("{} 1 {}", check.thread, check.id)]
            );
            let tester = mail.inbox(caller("tester")).await.unwrap();
            assert_eq!(
                tester.iter().map(line).collect::<Vec<_>>(),
                [format!("{} 1 {}", check.thread, check.id)]
            );
            assert!(mail.inbox(caller("stranger")).await.unwrap().is_empty());

            // Two replies make the older thread the one with the newest activity.
            let first = mail
                .post(caller("coder"), post(&unit.thread, "orch", "first"))
                .await
                .unwrap();
            let second = mail
                .post(caller("coder"), post(&unit.thread, "orch", "second"))
                .await
                .unwrap();
            assert!(second.created > first.created);
            let orch = mail.inbox(caller("orch")).await.unwrap();
            assert_eq!(
                orch.iter().map(line).collect::<Vec<_>>(),
                [
                    format!("{} 2 {}", unit.thread, second.id),
                    format!("{} 1 {}", check.thread, check.id),
                ]
            );
        });
    }

    #[test]
    fn the_body_cap_counts_characters_and_hints_at_a_file() {
        scenario(async {
            let (mail, db) = mailbox().await;
            let refused = |new| {
                let mail = &mail;
                async move {
                    mail.create_thread(caller("orch"), new)
                        .await
                        .unwrap_err()
                        .to_string()
                }
            };
            assert_eq!(
                refused(start("coder", "Unit 2", &"é".repeat(2_001))).await,
                "the message body is 2001 characters; the maximum is 2000: shorten it, or put the long text in a file and send the path"
            );
            assert_eq!(
                refused(start("coder", "Unit 2", " \n\t")).await,
                "the message body is empty"
            );
            assert_eq!(
                refused(start("coder", "", "x")).await,
                "the subject is empty"
            );
            assert_eq!(
                refused(start("coder", &"s".repeat(201), "x")).await,
                "the subject is 201 characters; the maximum is 200"
            );
            let mut task = start("coder", "Unit 2", "x");
            task.task = Some(String::new());
            assert_eq!(refused(task).await, "the task reference is empty");
            assert_eq!(
                refused(NewThread {
                    to: "Coder".into(),
                    ..start("coder", "Unit 2", "x")
                })
                .await,
                "the recipient is not a valid agent name (\"Coder\"): names match [a-z0-9-]{1,32}"
            );
            assert!(
                mail.create_thread(
                    caller("Bad Name"),
                    start("coder", "Unit 2", "x")
                )
                .await
                .unwrap_err()
                .to_string()
                .starts_with("the caller is not a valid agent name")
            );
            assert!(audit(&db).await.is_empty(), "nothing was written");

            // The limits themselves pass, as characters rather than bytes.
            let edge = mail
                .create_thread(
                    caller("orch"),
                    start("coder", &"s".repeat(200), &"é".repeat(2_000)),
                )
                .await
                .unwrap();
            assert_eq!(edge.body.chars().count(), 2_000);
        });
    }

    #[test]
    fn rights_hide_threads_from_non_participants_and_add_recipients() {
        scenario(async {
            let (mail, db) = mailbox().await;
            let first = mail
                .create_thread(caller("orch"), start("coder", "Unit 2", "go"))
                .await
                .unwrap();
            let stranger = caller("stranger");
            assert!(mail.inbox(stranger).await.unwrap().is_empty());
            for error in [
                mail.thread(stranger, &first.thread).await.unwrap_err(),
                mail.message(stranger, &first.id).await.unwrap_err(),
                mail.mark_seen(stranger, &first.thread, first.created)
                    .await
                    .unwrap_err(),
                mail.post(stranger, post(&first.thread, "orch", "let me in"))
                    .await
                    .unwrap_err(),
                mail.close(stranger, &first.thread).await.unwrap_err(),
            ] {
                assert!(
                    matches!(&error, MailError::NotFound(text) if !text.contains("Unit 2")),
                    "{error:?}"
                );
            }

            // Sending to someone adds them; they read from then on.
            let mut question = post(&first.thread, "tester", "which tests?");
            question.kind = MessageKind::Question;
            let added = mail.post(caller("coder"), question).await.unwrap();
            let view = mail.thread(caller("tester"), &first.thread).await.unwrap();
            assert_eq!(view.thread.participants, ["orch", "coder", "tester"]);
            assert_eq!(view.unseen, [first.id.as_str(), added.id.as_str()]);
            // Posting again to the same participant changes nothing.
            mail.post(caller("coder"), post(&first.thread, "tester", "and?"))
                .await
                .unwrap();
            let adds: Vec<Value> = rows(
            &db,
            "SELECT `record`, actor, changed FROM audit WHERE op = 'add_participant'",
        )
        .await;
            assert_eq!(
                adds,
                [json!({
                    "record": format!("thread:{}", first.thread),
                    "actor": "coder",
                    "changed": ["participants", "updated"],
                })]
            );

            // A participant may not close; orch may, and then the thread is read-only.
            assert_eq!(
                mail.close(caller("coder"), &first.thread)
                    .await
                    .unwrap_err()
                    .to_string(),
                "only orch closes threads"
            );
            let closed = mail.close(caller("orch"), &first.thread).await.unwrap();
            assert_eq!(closed.status, ThreadStatus::Closed);
            assert!(closed.updated >= added.created);
            assert_eq!(
                mail.close(caller("orch"), &first.thread).await.unwrap(),
                closed,
                "closing again changes nothing"
            );
            let error = mail
                .post(caller("orch"), post(&first.thread, "", "too late"))
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("thread {} is closed", first.thread)
            );
            assert!(mail.inbox(caller("orch")).await.unwrap().is_empty());
            assert_eq!(
                rows(&db, "SELECT `record`, actor FROM audit WHERE op = 'close'")
                    .await,
                [
                    json!({"record": format!("thread:{}", first.thread), "actor": "orch"})
                ]
            );
            // The thread is still there to read.
            assert_eq!(
                mail.thread(caller("tester"), &first.thread)
                    .await
                    .unwrap()
                    .thread
                    .status,
                ThreadStatus::Closed
            );

            // Bad ids and replies from another thread are not found.
            assert_eq!(
                mail.thread(caller("orch"), "nope")
                    .await
                    .unwrap_err()
                    .to_string(),
                "no such thread: nope"
            );
            let other = mail
                .create_thread(caller("orch"), start("coder", "Other", "x"))
                .await
                .unwrap();
            let mut stray = post(&other.thread, "", "x");
            stray.reply_to = Some(first.id.clone());
            assert_eq!(
                mail.post(caller("orch"), stray)
                    .await
                    .unwrap_err()
                    .to_string(),
                format!("no such message: {}", first.id)
            );
            let mut answered = post(&other.thread, "", "fine");
            answered.reply_to = Some(other.id.clone());
            let reply = mail.post(caller("coder"), answered).await.unwrap();
            assert_eq!(reply.reply_to.as_deref(), Some(other.id.as_str()));
            assert_eq!(reply.from, "coder");
        });
    }

    #[test]
    fn records_stay_inside_their_project() {
        scenario(async {
            let (mail, _) = mailbox().await;
            let here = mail
                .create_thread(caller("orch"), start("coder", "Unit 2", "go"))
                .await
                .unwrap();
            let there = Caller {
                project: "other",
                name: "orch",
            };
            assert_eq!(
                mail.thread(there, &here.thread)
                    .await
                    .unwrap_err()
                    .to_string(),
                format!("no such thread: {}", here.thread)
            );
            assert!(matches!(
                mail.message(there, &here.id).await,
                Err(MailError::NotFound(_))
            ));
            assert!(mail.inbox(there).await.unwrap().is_empty());
            // The same ids would be free there: project is part of every lookup.
            assert!(
                mail.post(there, post(&here.thread, "", "from another project"))
                    .await
                    .is_err()
            );
        });
    }

    #[test]
    fn concurrent_first_reads_leave_one_cursor() {
        scenario(async {
            let (mail, db) = mailbox().await;
            let first = mail
                .create_thread(caller("orch"), start("coder", "Unit 2", "go"))
                .await
                .unwrap();
            let (a, b, c) = tokio::join!(
                mail.mark_seen(caller("coder"), &first.thread, first.created),
                mail.mark_seen(caller("coder"), &first.thread, first.created),
                mail.mark_seen(caller("coder"), &first.thread, first.created),
            );
            a.unwrap();
            b.unwrap();
            c.unwrap();
            assert_eq!(
                rows(&db, "SELECT reader, seen_at FROM cursor").await,
                [json!({"reader": "coder", "seen_at": first.created})]
            );
            assert_eq!(
                rows(
                    &db,
                    "SELECT count() FROM audit WHERE op = 'mark_seen' GROUP ALL"
                )
                .await[0]["count"],
                1
            );
        });
    }

    #[test]
    fn the_schema_refuses_what_a_bypassing_writer_would_store() {
        scenario(async {
            let (_, db) = mailbox().await;
            let message = |rest: &str| {
                format!(
                    "CREATE message SET project = 'p', thread = 'tabcde', `from` = 'orch', `to` = '', created = 1, {rest}"
                )
            };
            for sql in [
            message("kind = 'shout', body = 'hi'"),
            message(&format!("kind = 'note', body = '{}'", "x".repeat(2_001))),
            message("kind = 'note', body = ''"),
            "CREATE thread SET project = 'p', subject = 's', participants = [], status = 'open', created_by = 'orch', created = 1, updated = 1".to_string(),
            "CREATE thread SET project = 'p', subject = 's', participants = ['orch'], status = 'archived', created_by = 'orch', created = 1, updated = 1".to_string(),
            "CREATE audit SET project = 'p', `at` = 1, actor = 'orch', op = 'x', `record` = 'thread:t', changed = 'status'".to_string(),
        ] {
            assert!(
                db.query(&sql).await.unwrap().check().is_err(),
                "accepted: {sql}"
            );
        }
            // One cursor per reader and thread, and one record per id.
            let cursor = "CREATE cursor SET project = 'p', reader = 'orch', thread = 'tabcde', seen_at = 1";
            db.query(cursor).await.unwrap().check().unwrap();
            assert!(db.query(cursor).await.unwrap().check().is_err());
            let thread = "CREATE thread:tabcde SET project = 'p', subject = 's', participants = ['orch'], status = 'open', created_by = 'orch', created = 1, updated = 1";
            db.query(thread).await.unwrap().check().unwrap();
            assert!(db.query(thread).await.unwrap().check().is_err());
            assert_eq!(
                rows(&db, "SELECT count() FROM message GROUP ALL").await[0]["count"],
                0
            );
        });
    }
}

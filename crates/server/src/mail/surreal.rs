//! The mailbox in the remote SurrealDB store. This is the only code that
//! writes SurrealQL for mail. A record id reaches a statement only after
//! `valid_mail_id`, so interpolating it is safe; every other value is a
//! bound parameter. Rows come back as plain JSON with the short id in `key`
//! and are turned into the API types. Each write runs in one transaction
//! together with its audit rows.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use specdev_api::v1::{
    InboxThread, Message, MessageView, ORCHESTRATOR, Thread, ThreadStatus,
    ThreadView,
};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::Transaction;

use super::{
    BoxFuture, Caller, Ids, MESSAGE_FIELDS, MailError, MailRepo, Markers,
    NewThread, Outgoing, Post, RandomIds, THREAD_FIELDS, check_message_id,
    check_name, check_new_thread, check_post, check_post_input, check_thread_id,
    hidden, inbox_entry, is_unseen, now_ms, op, record, sort_inbox, thread_record,
};
use crate::database::{ClientError, Database};

/// Attempts before a taken id (or a cursor a concurrent read created
/// first) is reported instead of retried.
const ID_TRIES: usize = 8;

/// The columns of each record, with the short id in `key`.
const THREAD_COLUMNS: &str = "record::id(id) AS `key`, project, subject, task, participants, status, created_by, created, updated";
const MESSAGE_COLUMNS: &str = "record::id(id) AS `key`, project, thread, `from`, `to`, kind, body, reply_to, created";
/// What the inbox needs to know per message.
const MARKER_COLUMNS: &str = "record::id(id) AS `key`, thread, `from`, created";

const AUDIT: &str = "CREATE audit SET project = $project, `at` = $at, actor = $actor, op = $op, `record` = $record, version_before = NONE, version_after = NONE, changed = $changed";

/// A failure inside an operation: the store's, or a refused request.
enum Refusal {
    Store(surrealdb::Error),
    Mail(MailError),
}

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        Self::Store(error)
    }
}

impl From<MailError> for Refusal {
    fn from(error: MailError) -> Self {
        Self::Mail(error)
    }
}

/// Where the repository's client comes from.
enum Source {
    /// The server's lazy connection to the remote store.
    Lazy(Database),
    /// A client that is already connected: the tests run the repository on
    /// a SurrealDB in memory.
    #[cfg(test)]
    Connected(Surreal<Any>),
}

/// The mailbox in SurrealDB: the remote store in the server, through its
/// lazy client.
pub struct SurrealMail {
    source: Source,
    ids: Box<dyn Ids>,
}

impl SurrealMail {
    pub fn new(database: Database) -> Self {
        Self {
            source: Source::Lazy(database),
            ids: Box::new(RandomIds::new()),
        }
    }

    /// The repository on a connected client.
    #[cfg(test)]
    pub(crate) fn on(client: Surreal<Any>) -> Self {
        Self {
            source: Source::Connected(client),
            ids: Box::new(RandomIds::new()),
        }
    }

    /// The repository with scripted ids.
    #[cfg(test)]
    pub(crate) fn with_ids(mut self, ids: Box<dyn Ids>) -> Self {
        self.ids = ids;
        self
    }

    async fn db(&self) -> Result<Surreal<Any>, MailError> {
        match &self.source {
            Source::Lazy(database) => {
                database.client().await.map_err(|error| match error {
                    ClientError::Unconfigured => MailError::Unconfigured,
                    ClientError::Message(message) => MailError::Store(message),
                })
            }
            #[cfg(test)]
            Source::Connected(client) => Ok(client.clone()),
        }
    }

    /// A store failure ends the operation. The cached client is dropped so
    /// a stale session is never reused.
    async fn refused(&self, refusal: Refusal) -> MailError {
        match refusal {
            Refusal::Mail(error) => error,
            Refusal::Store(error) => {
                match &self.source {
                    Source::Lazy(database) => database.disconnect().await,
                    #[cfg(test)]
                    Source::Connected(_) => {}
                }
                MailError::Store(error.to_string())
            }
        }
    }

    async fn audit(
        &self,
        tx: &Transaction<Any>,
        caller: &Caller<'_>,
        at: i64,
        op: &str,
        record: String,
        changed: &[&str],
    ) -> Result<(), surrealdb::Error> {
        run(
            tx,
            AUDIT,
            json!({
                "project": caller.project,
                "at": at,
                "actor": caller.name,
                "op": op,
                "record": record,
                "changed": changed,
            }),
        )
        .await
    }

    /// The thread as the caller may see it, and how many messages it holds.
    async fn load_thread(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<Option<(Thread, usize)>, Refusal> {
        let sql = format!(
            "SELECT {THREAD_COLUMNS} FROM thread:{id} WHERE {}; \
             SELECT count() FROM message WHERE project = $project AND thread = $thread GROUP ALL",
            visible()
        );
        let vars = json!({ "project": caller.project, "reader": caller.name, "thread": id });
        let mut response = db.query(&sql).bind(vars).await?.check()?;
        let thread = match response.take::<Vec<Value>>(0)?.into_iter().next() {
            Some(row) => Some(from_row::<Thread>(row)?),
            None => None,
        };
        let count = response
            .take::<Vec<Value>>(1)?
            .first()
            .and_then(|row| row.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Ok(thread.map(|thread| (thread, count as usize)))
    }

    async fn insert_thread(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        new: &NewThread,
        thread_id: &str,
        message_id: &str,
    ) -> Result<Message, Refusal> {
        let now = now_ms();
        let thread = thread_record(caller, thread_id, new, now);
        let message = Outgoing {
            thread: thread_id,
            to: &new.to,
            kind: new.kind,
            body: &new.body,
            reply_to: None,
        }
        .record(caller, message_id, now);
        let tx = db.clone().begin().await?;
        let written = async {
            let sql = thread_statement(thread_id, new.task.as_deref());
            run(
                &tx,
                &sql,
                json!({
                    "project": thread.project,
                    "subject": thread.subject,
                    "task": new.task,
                    "participants": thread.participants,
                    "actor": caller.name,
                    "at": now,
                }),
            )
            .await?;
            self.audit(
                &tx,
                caller,
                now,
                op::CREATE_THREAD,
                record("thread", thread_id),
                THREAD_FIELDS,
            )
            .await?;
            run(
                &tx,
                &message_statement(message_id, None),
                json!({
                    "project": message.project,
                    "thread": thread_id,
                    "actor": caller.name,
                    "to": message.to,
                    "kind": message.kind.as_str(),
                    "body": message.body,
                    "at": now,
                }),
            )
            .await?;
            self.audit(
                &tx,
                caller,
                now,
                op::POST,
                record("message", message_id),
                MESSAGE_FIELDS,
            )
            .await?;
            Ok(message)
        }
        .await;
        finish(tx, written).await
    }

    async fn insert_post(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        post: &Post,
        message_id: &str,
    ) -> Result<Message, Refusal> {
        let tx = db.clone().begin().await?;
        let written = async {
            let sql = format!(
                "SELECT {THREAD_COLUMNS} FROM thread:{} WHERE {}",
                post.thread,
                visible()
            );
            let vars = json!({ "project": caller.project, "reader": caller.name });
            let thread = match select(&tx, &sql, vars).await?.into_iter().next() {
                Some(row) => from_row::<Thread>(row)?,
                None => return Err(hidden("thread", &post.thread).into()),
            };
            let reply_found = match post.reply_to.as_deref() {
                None => true,
                Some(reply) => {
                    let sql = format!(
                        "SELECT VALUE id FROM message:{reply} WHERE project = $project AND thread = $thread"
                    );
                    let vars = json!({ "project": caller.project, "thread": thread.id });
                    select(&tx, &sql, vars).await?.len() == 1
                }
            };
            let adds = check_post(caller, &thread, reply_found, post)?;
            let now = now_ms();
            let message = Outgoing {
                thread: &thread.id,
                to: &post.to,
                kind: post.kind,
                body: &post.body,
                reply_to: post.reply_to.as_deref(),
            }
            .record(caller, message_id, now);
            run(
                &tx,
                &message_statement(message_id, post.reply_to.as_deref()),
                json!({
                    "project": message.project,
                    "thread": thread.id,
                    "actor": caller.name,
                    "to": message.to,
                    "kind": message.kind.as_str(),
                    "body": message.body,
                    "reply_to": message.reply_to,
                    "at": now,
                }),
            )
            .await?;
            self.audit(
                &tx,
                caller,
                now,
                op::POST,
                record("message", message_id),
                MESSAGE_FIELDS,
            )
            .await?;
            if let Some(to) = &adds {
                let sql = format!(
                    "UPDATE thread:{} SET participants = array::distinct(array::append(participants, $to)), updated = $at",
                    thread.id
                );
                run(&tx, &sql, json!({ "to": to, "at": now })).await?;
                self.audit(
                    &tx,
                    caller,
                    now,
                    op::ADD_PARTICIPANT,
                    record("thread", &thread.id),
                    &["participants", "updated"],
                )
                .await?;
            } else {
                let sql = format!("UPDATE thread:{} SET updated = $at", thread.id);
                run(&tx, &sql, json!({ "at": now })).await?;
            }
            Ok(message)
        }
        .await;
        finish(tx, written).await
    }

    async fn load_message(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<MessageView, Refusal> {
        let sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM message:{id} WHERE project = $project"
        );
        let vars = json!({ "project": caller.project });
        let message = match select_client(db, &sql, vars).await?.into_iter().next()
        {
            Some(row) => from_row::<Message>(row)?,
            None => return Err(hidden("message", id).into()),
        };
        // A thread the caller may not see makes its message not found.
        let (thread, count) = self
            .load_thread(db, caller, &message.thread)
            .await?
            .ok_or_else(|| hidden("message", id))?;
        Ok(MessageView {
            message,
            thread,
            count,
        })
    }

    async fn load_thread_view(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<ThreadView, Refusal> {
        let sql = format!(
            "SELECT {THREAD_COLUMNS} FROM thread:{id} WHERE {}; \
             SELECT VALUE seen_at FROM cursor WHERE project = $project AND reader = $reader AND thread = $thread LIMIT 1; \
             SELECT {MESSAGE_COLUMNS} FROM message WHERE project = $project AND thread = $thread ORDER BY created ASC",
            visible()
        );
        let vars = json!({ "project": caller.project, "reader": caller.name, "thread": id });
        let mut response = db.query(&sql).bind(vars).await?.check()?;
        let thread = match response.take::<Vec<Value>>(0)?.into_iter().next() {
            Some(row) => from_row::<Thread>(row)?,
            None => return Err(hidden("thread", id).into()),
        };
        let seen_at = response.take::<Vec<i64>>(1)?.first().copied();
        let messages = response
            .take::<Vec<Value>>(2)?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Message>, MailError>>()?;
        let unseen = messages
            .iter()
            .filter(|message| {
                is_unseen(&message.from, message.created, caller.name, seen_at)
            })
            .map(|message| message.id.clone())
            .collect();
        Ok(ThreadView {
            thread,
            messages,
            unseen,
        })
    }

    async fn load_inbox(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
    ) -> Result<Vec<InboxThread>, Refusal> {
        let sql = format!(
            "SELECT {THREAD_COLUMNS} FROM thread WHERE status = 'open' AND {}; \
             SELECT thread, seen_at FROM cursor WHERE project = $project AND reader = $reader",
            visible()
        );
        let vars = json!({ "project": caller.project, "reader": caller.name });
        let mut response = db.query(&sql).bind(vars).await?.check()?;
        let threads = response
            .take::<Vec<Value>>(0)?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Thread>, MailError>>()?;
        let mut seen: std::collections::BTreeMap<String, i64> = Default::default();
        for row in response.take::<Vec<Value>>(1)? {
            seen.insert(text(&row, "thread")?, number(&row, "seen_at")?);
        }
        let ids: Vec<&str> =
            threads.iter().map(|thread| thread.id.as_str()).collect();
        let sql = format!(
            "SELECT {MARKER_COLUMNS} FROM message WHERE project = $project AND thread IN $threads ORDER BY created ASC"
        );
        let vars = json!({ "project": caller.project, "threads": ids });
        let mut by_thread: std::collections::BTreeMap<String, Vec<Markers>> =
            Default::default();
        for row in select_client(db, &sql, vars).await? {
            let thread = text(&row, "thread")?;
            by_thread.entry(thread).or_default().push(Markers {
                id: text(&row, "key")?,
                from: text(&row, "from")?,
                created: number(&row, "created")?,
            });
        }
        let empty = Vec::new();
        let mut inbox: Vec<InboxThread> = threads
            .iter()
            .filter_map(|thread| {
                inbox_entry(
                    caller.name,
                    thread,
                    seen.get(&thread.id).copied(),
                    by_thread.get(&thread.id).unwrap_or(&empty),
                )
            })
            .collect();
        sort_inbox(&mut inbox);
        Ok(inbox)
    }

    /// One attempt at moving the cursor. A concurrent first read can win
    /// the cursor's unique index, so the caller retries.
    async fn move_cursor(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        thread: &str,
        through: i64,
    ) -> Result<(), Refusal> {
        let tx = db.clone().begin().await?;
        let written = async {
            let sql = format!(
                "SELECT {THREAD_COLUMNS} FROM thread:{thread} WHERE {}",
                visible()
            );
            let vars = json!({ "project": caller.project, "reader": caller.name });
            if select(&tx, &sql, vars).await?.is_empty() {
                return Err(hidden("thread", thread).into());
            }
            let sql = "SELECT VALUE seen_at FROM cursor WHERE project = $project AND reader = $reader AND thread = $thread LIMIT 1";
            let vars = json!({ "project": caller.project, "reader": caller.name, "thread": thread });
            let seen = select(&tx, sql, vars).await?;
            if seen.first().and_then(Value::as_i64).is_some_and(|seen| seen >= through) {
                return Ok(());
            }
            let existed = !seen.is_empty();
            let (sql, changed): (&str, &[&str]) = if existed {
                (
                    "UPDATE cursor SET seen_at = $seen WHERE project = $project AND reader = $reader AND thread = $thread",
                    &["seen_at"],
                )
            } else {
                (
                    "CREATE cursor SET project = $project, reader = $reader, thread = $thread, seen_at = $seen",
                    &["project", "reader", "thread", "seen_at"],
                )
            };
            run(
                &tx,
                sql,
                json!({
                    "project": caller.project,
                    "reader": caller.name,
                    "thread": thread,
                    "seen": through,
                }),
            )
            .await?;
            self.audit(
                &tx,
                caller,
                now_ms(),
                op::MARK_SEEN,
                format!("cursor:{}/{}", caller.name, thread),
                changed,
            )
            .await?;
            Ok(())
        }
        .await;
        finish(tx, written).await
    }

    async fn close_thread(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        thread: &str,
    ) -> Result<Thread, Refusal> {
        let tx = db.clone().begin().await?;
        let written = async {
            let sql = format!(
                "SELECT {THREAD_COLUMNS} FROM thread:{thread} WHERE {}",
                visible()
            );
            let vars = json!({ "project": caller.project, "reader": caller.name });
            let current = match select(&tx, &sql, vars).await?.into_iter().next() {
                Some(row) => from_row::<Thread>(row)?,
                None => return Err(hidden("thread", thread).into()),
            };
            if caller.name != ORCHESTRATOR {
                return Err(MailError::Forbidden(
                    "only orch closes threads".into(),
                )
                .into());
            }
            if current.status == ThreadStatus::Closed {
                return Ok(current);
            }
            let now = now_ms();
            let sql = format!(
                "UPDATE thread:{} SET status = 'closed', updated = $at",
                current.id
            );
            run(&tx, &sql, json!({ "at": now })).await?;
            self.audit(
                &tx,
                caller,
                now,
                op::CLOSE,
                record("thread", &current.id),
                &["status", "updated"],
            )
            .await?;
            Ok(Thread {
                status: ThreadStatus::Closed,
                updated: now,
                ..current
            })
        }
        .await;
        finish(tx, written).await
    }
}

impl MailRepo for SurrealMail {
    fn create_thread<'a>(
        &'a self,
        caller: Caller<'a>,
        new: NewThread,
    ) -> BoxFuture<'a, Result<Message, MailError>> {
        Box::pin(async move {
            check_new_thread(&caller, &new)?;
            let db = self.db().await?;
            let mut taken = None;
            for _ in 0..ID_TRIES {
                let thread_id = self.ids.next('t');
                let message_id = self.ids.next('m');
                match self
                    .insert_thread(&db, &caller, &new, &thread_id, &message_id)
                    .await
                {
                    Ok(message) => return Ok(message),
                    Err(error) if is_taken(&error) => taken = Some(error),
                    Err(error) => return Err(self.refused(error).await),
                }
            }
            Err(self.refused(taken.expect("a taken id")).await)
        })
    }

    fn post<'a>(
        &'a self,
        caller: Caller<'a>,
        post: Post,
    ) -> BoxFuture<'a, Result<Message, MailError>> {
        Box::pin(async move {
            check_post_input(&caller, &post)?;
            let db = self.db().await?;
            let mut taken = None;
            for _ in 0..ID_TRIES {
                let message_id = self.ids.next('m');
                match self.insert_post(&db, &caller, &post, &message_id).await {
                    Ok(message) => return Ok(message),
                    Err(error) if is_taken(&error) => taken = Some(error),
                    Err(error) => return Err(self.refused(error).await),
                }
            }
            Err(self.refused(taken.expect("a taken id")).await)
        })
    }

    fn message<'a>(
        &'a self,
        caller: Caller<'a>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<MessageView, MailError>> {
        Box::pin(async move {
            check_message_id(id)?;
            let db = self.db().await?;
            match self.load_message(&db, &caller, id).await {
                Ok(view) => Ok(view),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn thread<'a>(
        &'a self,
        caller: Caller<'a>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<ThreadView, MailError>> {
        Box::pin(async move {
            check_thread_id(id)?;
            let db = self.db().await?;
            match self.load_thread_view(&db, &caller, id).await {
                Ok(view) => Ok(view),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn inbox<'a>(
        &'a self,
        caller: Caller<'a>,
    ) -> BoxFuture<'a, Result<Vec<InboxThread>, MailError>> {
        Box::pin(async move {
            check_name(caller.name, "the caller")?;
            let db = self.db().await?;
            match self.load_inbox(&db, &caller).await {
                Ok(inbox) => Ok(inbox),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn mark_seen<'a>(
        &'a self,
        caller: Caller<'a>,
        thread: &'a str,
        through: i64,
    ) -> BoxFuture<'a, Result<(), MailError>> {
        Box::pin(async move {
            check_thread_id(thread)?;
            check_name(caller.name, "the caller")?;
            let db = self.db().await?;
            let mut taken = None;
            for _ in 0..ID_TRIES {
                match self.move_cursor(&db, &caller, thread, through).await {
                    Ok(()) => return Ok(()),
                    Err(error) if is_taken(&error) => taken = Some(error),
                    Err(error) => return Err(self.refused(error).await),
                }
            }
            Err(self.refused(taken.expect("a taken id")).await)
        })
    }

    fn close<'a>(
        &'a self,
        caller: Caller<'a>,
        thread: &'a str,
    ) -> BoxFuture<'a, Result<Thread, MailError>> {
        Box::pin(async move {
            check_thread_id(thread)?;
            check_name(caller.name, "the caller")?;
            let db = self.db().await?;
            match self.close_thread(&db, &caller, thread).await {
                Ok(thread) => Ok(thread),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }
}

/// The `CREATE` of a thread; `task` is set only when there is one, so an
/// absent value stays `NONE` instead of becoming `NULL`.
fn thread_statement(id: &str, task: Option<&str>) -> String {
    format!(
        "CREATE thread:{id} SET project = $project, subject = $subject{}, \
         participants = $participants, status = 'open', created_by = $actor, \
         created = $at, updated = $at",
        set("task", task)
    )
}

/// The `CREATE` of a message; `reply_to` is set only when there is one, so
/// an absent value stays `NONE` instead of becoming `NULL`.
fn message_statement(id: &str, reply_to: Option<&str>) -> String {
    format!(
        "CREATE message:{id} SET project = $project, thread = $thread, `from` = $actor, \
         `to` = $to, kind = $kind, body = $body{}, created = $at",
        set("reply_to", reply_to)
    )
}

/// `, name = $name` when the value is set; nothing otherwise.
fn set(name: &str, value: Option<&str>) -> String {
    value.map_or_default(|_| format!(", {name} = ${name}"))
}

/// `project = $project` plus who may see a thread.
fn visible() -> String {
    format!(
        "project = $project AND ($reader = '{ORCHESTRATOR}' OR participants CONTAINS $reader)"
    )
}

/// A row whose `key` is the record's short id, as an API type.
fn from_row<T: DeserializeOwned>(mut row: Value) -> Result<T, MailError> {
    let key = row.as_object_mut().and_then(|object| object.remove("key"));
    match (key, row.as_object_mut()) {
        (Some(key), Some(object)) => {
            object.insert("id".into(), key);
            serde_json::from_value(row).map_err(unreadable)
        }
        _ => Err(unreadable("not an object")),
    }
}

fn text(row: &Value, field: &str) -> Result<String, MailError> {
    row.get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| unreadable(format!("no string `{field}`")))
}

fn number(row: &Value, field: &str) -> Result<i64, MailError> {
    row.get(field)
        .and_then(Value::as_i64)
        .ok_or_else(|| unreadable(format!("no number `{field}`")))
}

fn unreadable(error: impl std::fmt::Display) -> MailError {
    MailError::Store(format!("an unreadable row came from the store: {error}"))
}

/// Whether the store refused a record because the id is taken: a second
/// record under an existing key, or a second cursor on the unique index.
fn is_taken(refusal: &Refusal) -> bool {
    let Refusal::Store(error) = refusal else {
        return false;
    };
    let text = error.to_string();
    (text.contains("Database record `") && text.contains("already exists"))
        || (text.contains("Database index `") && text.contains("already contains"))
}

/// Run statements whose rows nobody reads; a failed statement is an error.
async fn run(
    tx: &Transaction<Any>,
    sql: &str,
    vars: Value,
) -> Result<(), surrealdb::Error> {
    tx.query(sql).bind(vars).await?.check()?;
    Ok(())
}

/// Run one statement in a transaction and return its rows.
async fn select(
    tx: &Transaction<Any>,
    sql: &str,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let mut response = tx.query(sql).bind(vars).await?.check()?;
    response.take(0)
}

/// Run one statement on the client and return its rows.
async fn select_client(
    db: &Surreal<Any>,
    sql: &str,
    vars: Value,
) -> Result<Vec<Value>, surrealdb::Error> {
    let mut response = db.query(sql).bind(vars).await?.check()?;
    response.take(0)
}

/// Commit when every statement succeeded; otherwise roll back and return
/// the refusal.
async fn finish<T>(
    tx: Transaction<Any>,
    written: Result<T, Refusal>,
) -> Result<T, Refusal> {
    match written {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(refusal) => {
            let _ = tx.cancel().await;
            Err(refusal)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use specdev_api::v1::{MessageKind, valid_mail_id};

    #[test]
    fn rows_become_records_with_their_short_id() {
        let thread: Thread = from_row(json!({
            "key": "tabcde",
            "project": "p",
            "subject": "Unit 2",
            "task": "task-store/2",
            "participants": ["orch", "coder"],
            "status": "open",
            "created_by": "orch",
            "created": 7,
            "updated": 8,
        }))
        .unwrap();
        assert_eq!(thread.id, "tabcde");
        assert_eq!(thread.task.as_deref(), Some("task-store/2"));
        let bare: Thread = from_row(json!({
            "key": "tabcde", "project": "p", "subject": "s", "participants": [],
            "status": "closed", "created_by": "orch", "created": 7, "updated": 8
        }))
        .unwrap();
        assert_eq!(bare.task, None);
        assert!(
            from_row::<Thread>(json!({"project": "p"})).is_err(),
            "no key"
        );
    }

    #[test]
    fn statements_carry_only_validated_ids_and_set_optionals_only_when_given() {
        assert_eq!(
            thread_statement("tabcde", Some("task-store/2")),
            "CREATE thread:tabcde SET project = $project, subject = $subject, task = $task, participants = $participants, status = 'open', created_by = $actor, created = $at, updated = $at"
        );
        assert_eq!(
            thread_statement("tabcde", None),
            "CREATE thread:tabcde SET project = $project, subject = $subject, participants = $participants, status = 'open', created_by = $actor, created = $at, updated = $at"
        );
        assert_eq!(
            message_statement("mabc12", Some("mxyz01")),
            "CREATE message:mabc12 SET project = $project, thread = $thread, `from` = $actor, `to` = $to, kind = $kind, body = $body, reply_to = $reply_to, created = $at"
        );
        assert!(!message_statement("mabc12", None).contains("reply_to"));
        assert_eq!(set("task", Some("unit 2")), ", task = $task");
        assert_eq!(set("task", None), "");
        assert_eq!(
            visible(),
            "project = $project AND ($reader = 'orch' OR participants CONTAINS $reader)"
        );
    }

    #[test]
    fn a_taken_record_or_index_value_is_told_from_other_store_errors() {
        let taken = Refusal::Store(surrealdb::Error::validation(
            "Database record `thread:tabcde` already exists".into(),
            None,
        ));
        let cursor = Refusal::Store(surrealdb::Error::validation(
            "Database index `cursor_by_reader_thread` already contains a conflicting value in another record".into(),
            None,
        ));
        for other in [
            Refusal::Store(surrealdb::Error::validation(
                "parse error".into(),
                None,
            )),
            Refusal::Store(surrealdb::Error::validation(
                "Database index `thread_by_project` rebuild failed; already exists"
                    .into(),
                None,
            )),
            Refusal::Mail(MailError::Unconfigured),
        ] {
            assert!(!is_taken(&other));
        }
        assert!(is_taken(&taken));
        assert!(is_taken(&cursor));
    }

    /// A round trip through the cloud: thread, message, cursor, and audit
    /// rows. Runs only with `SURREALDB_HOST` set, in a throwaway namespace
    /// (`Database::throwaway`).
    #[tokio::test]
    async fn cloud_round_trip_writes_thread_message_cursor_and_audit() {
        let Some((database, namespace)) = Database::throwaway("mail") else {
            eprintln!("skipping the cloud round trip: SURREALDB_HOST is unset");
            return;
        };
        let db = database
            .client()
            .await
            .expect("connect to the cloud")
            .clone();
        db.query(crate::testkit::MAIL_SCHEMA)
            .await
            .expect("apply the schema")
            .check()
            .expect("the schema statements");
        let mail = SurrealMail::new(database);
        let orch = Caller {
            project: "round-trip",
            name: "orch",
        };
        let coder = Caller {
            project: "round-trip",
            name: "coder",
        };
        let stranger = Caller {
            project: "round-trip",
            name: "stranger",
        };

        let first = mail
            .create_thread(
                orch,
                NewThread {
                    to: "coder".into(),
                    subject: "Round trip".into(),
                    task: Some("task-store/2".into()),
                    kind: MessageKind::Prompt,
                    body: "are you there?".into(),
                },
            )
            .await
            .unwrap();
        assert!(valid_mail_id('m', &first.id), "{}", first.id);
        assert!(valid_mail_id('t', &first.thread), "{}", first.thread);
        let reply = mail
            .post(
                coder,
                Post {
                    thread: first.thread.clone(),
                    to: String::new(),
                    kind: MessageKind::Report,
                    body: "yes".into(),
                    reply_to: Some(first.id.clone()),
                },
            )
            .await
            .unwrap();
        assert!(mail.inbox(coder).await.unwrap().is_empty());
        let inbox = mail.inbox(orch).await.unwrap();
        assert_eq!(
            (inbox.len(), inbox[0].latest.as_str()),
            (1, reply.id.as_str())
        );
        let view = mail.thread(orch, &first.thread).await.unwrap();
        assert_eq!(view.messages.len(), 2);
        assert_eq!(view.unseen, [reply.id.as_str()]);
        assert_eq!(view.thread.participants, ["orch", "coder"]);
        assert_eq!(view.thread.task.as_deref(), Some("task-store/2"));
        mail.mark_seen(orch, &first.thread, reply.created)
            .await
            .unwrap();
        assert!(mail.inbox(orch).await.unwrap().is_empty());
        assert!(matches!(
            mail.thread(stranger, &first.thread).await,
            Err(MailError::NotFound(_))
        ));
        assert_eq!(
            mail.close(orch, &first.thread).await.unwrap().status,
            ThreadStatus::Closed
        );

        let mut response = db
            .query("SELECT op, `record` FROM audit WHERE project = $project")
            .bind(json!({ "project": "round-trip" }))
            .await
            .unwrap()
            .check()
            .unwrap();
        let audit: Vec<Value> = response.take(0).unwrap();
        let mut rows: Vec<(String, String)> = audit
            .iter()
            .map(|row| {
                (
                    row["op"].as_str().unwrap().to_string(),
                    row["record"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        rows.sort();
        let mut expected: Vec<(String, String)> = [
            ("create_thread", format!("thread:{}", first.thread)),
            ("post", format!("message:{}", first.id)),
            ("post", format!("message:{}", reply.id)),
            ("mark_seen", format!("cursor:orch/{}", first.thread)),
            ("close", format!("thread:{}", first.thread)),
        ]
        .into_iter()
        .map(|(op, record)| (op.to_string(), record))
        .collect();
        expected.sort();
        assert_eq!(rows, expected);

        if let Some(namespace) = namespace {
            let _ = db
                .query(format!("REMOVE DATABASE mail; REMOVE NS `{namespace}`;"))
                .await;
        }
    }
}

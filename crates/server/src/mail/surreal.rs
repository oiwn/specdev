//! The mailbox in the remote SurrealDB store. This is the only code that
//! writes SurrealQL for mail. A record id reaches a statement only after
//! `valid_mail_id`, so interpolating it is safe; every other value is a
//! bound parameter. Rows come back as plain JSON with the short id in `key`
//! and are turned into the API types. Each write runs in one transaction.

use std::future::Future;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use specdev_api::routes::{
    InboxThread, Message, MessageView, ORCHESTRATOR, Thread, ThreadDetail,
    ThreadStatus, ThreadSummary, ThreadView,
};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::method::Transaction;
#[cfg(test)]
use tokio::sync::Semaphore;

use super::{
    BoxFuture, Caller, Ids, MailError, MailRepo, Markers, NewThread, Outgoing,
    Post, Posted, RandomIds, address_project, caller_address, check_message_id,
    check_name, check_new_thread, check_post, check_post_input, check_thread_id,
    hidden, inbox_entry, is_unseen, now_ms, qualify_address, sort_inbox,
    sort_thread_summaries, thread_record,
};
use crate::database::{ClientError, Database, WriteError};
use crate::project::{ProjectError, ProjectRepo, SurrealProjects};

/// Attempts before a taken id (or a cursor a concurrent read created
/// first) is reported instead of retried.
const ID_TRIES: usize = 8;

type Refusal = WriteError<MailError>;

impl From<surrealdb::Error> for Refusal {
    fn from(error: surrealdb::Error) -> Self {
        WriteError::Store(error)
    }
}

/// The columns of each record, with the short id in `key`.
const THREAD_COLUMNS: &str = "record::id(id) AS `key`, project, subject, task.short AS task, participants, status, created_by, created, updated";
const MESSAGE_COLUMNS: &str = "record::id(id) AS `key`, project, thread, `from`, `to`, kind, body, reply_to, created";
/// What the inbox needs to know per message.
const MARKER_COLUMNS: &str = "record::id(id) AS `key`, thread, `from`, created";

/// Where the repository's client comes from.
enum Source {
    /// The server's lazy connection to the remote store.
    Lazy(Database),
    /// A client that is already connected: the tests run the repository on
    /// a SurrealDB in memory.
    #[cfg(test)]
    Connected {
        client: Surreal<Any>,
        writes: Arc<Semaphore>,
    },
}

/// The mailbox in SurrealDB: the remote store in the server, through its
/// lazy client.
pub struct SurrealMail {
    source: Source,
    projects: Arc<dyn ProjectRepo>,
    ids: Box<dyn Ids>,
}

impl SurrealMail {
    pub fn new(database: Database) -> Self {
        let projects = Arc::new(SurrealProjects::new(database.clone()));
        Self {
            source: Source::Lazy(database),
            projects,
            ids: Box::new(RandomIds::new()),
        }
    }

    /// The repository on a connected client.
    #[cfg(test)]
    pub(crate) fn on(client: Surreal<Any>) -> Self {
        let projects = Arc::new(SurrealProjects::on(client.clone()));
        Self {
            source: Source::Connected {
                client,
                writes: Arc::new(Semaphore::new(1)),
            },
            projects,
            ids: Box::new(RandomIds::new()),
        }
    }

    /// The repository with scripted ids.
    #[cfg(test)]
    pub(crate) fn with_ids(mut self, ids: Box<dyn Ids>) -> Self {
        self.ids = ids;
        self
    }

    /// A recipient's project must already exist. A missing destination is an
    /// invalid request, not a hidden record, and the error names its slug.
    async fn check_project(&self, address: &str) -> Result<(), MailError> {
        let slug = address_project(address);
        match self.projects.get(slug).await {
            Ok(_) => Ok(()),
            Err(ProjectError::NotFound(message))
            | Err(ProjectError::Invalid(message))
            | Err(ProjectError::Conflict(message)) => {
                Err(MailError::Invalid(message))
            }
            Err(ProjectError::Unconfigured) => Err(MailError::Unconfigured),
            Err(ProjectError::Store(message)) => Err(MailError::Store(message)),
        }
    }

    async fn write<T, F, Fut>(&self, operation: F) -> Result<T, Refusal>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, Refusal>> + Send,
        T: Send,
        MailError: Send,
    {
        match &self.source {
            Source::Lazy(database) => database.write(operation).await,
            #[cfg(test)]
            Source::Connected { client, writes } => {
                Database::write_on(writes, client, operation).await
            }
        }
    }

    async fn read<T, F, Fut>(&self, operation: F) -> Result<T, Refusal>
    where
        F: FnMut(Surreal<Any>) -> Fut + Send,
        Fut: Future<Output = Result<T, Refusal>> + Send,
        T: Send,
        MailError: Send,
    {
        match &self.source {
            Source::Lazy(database) => database.read(operation).await,
            #[cfg(test)]
            Source::Connected { client, .. } => {
                Database::read_on(client, operation).await
            }
        }
    }

    /// A store failure ends the operation. The cached client is dropped so
    /// a stale session is never reused.
    async fn refused(&self, refusal: Refusal) -> MailError {
        match refusal {
            WriteError::Client(ClientError::Unconfigured) => {
                MailError::Unconfigured
            }
            WriteError::Client(ClientError::Message(message)) => {
                MailError::Store(message)
            }
            WriteError::Refused(error) => error,
            WriteError::Store(error) => {
                match &self.source {
                    Source::Lazy(database) => database.disconnect().await,
                    #[cfg(test)]
                    Source::Connected { .. } => {}
                }
                MailError::Store(error.to_string())
            }
        }
    }

    /// The thread as the caller may see it, and how many messages it holds.
    async fn load_thread(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<Option<(Thread, usize)>, Refusal> {
        let sql = format!(
            "SELECT {THREAD_COLUMNS} FROM thread:{id} WHERE {}",
            visible()
        );
        let thread = match select_client(db, &sql, caller_vars(caller))
            .await?
            .into_iter()
            .next()
        {
            Some(row) => from_row::<Thread>(row)?,
            None => return Ok(None),
        };
        let sql = "SELECT count() FROM message WHERE project = $project AND thread = $thread GROUP ALL";
        let vars = json!({ "project": thread.project, "thread": thread.id });
        let count = select_client(db, sql, vars)
            .await?
            .first()
            .and_then(|row| row.get("count"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Ok(Some((thread, count as usize)))
    }

    async fn insert_thread(
        &self,
        caller: &Caller<'_>,
        new: &NewThread,
    ) -> Result<Message, Refusal> {
        self.write(|db| async move {
            let thread_id = self.ids.next('t');
            let message_id = self.ids.next('m');
            let now = now_ms();
            let thread = thread_record(caller, &thread_id, new, now);
            let message = Outgoing {
                thread: &thread_id,
                to: &new.to,
                kind: new.kind,
                body: &new.body,
                reply_to: None,
            }
            .record(caller, &thread.project, &message_id, now);
            let tx = db.begin().await?;
            let written = async {
                let task = match new.task.as_deref() {
                    None => None,
                    Some(short) => {
                        let sql = "SELECT record::id(id) AS `key` FROM task WHERE project = $project AND short = $short LIMIT 1";
                        let vars = json!({ "project": thread.project, "short": short });
                        let key = select(&tx, sql, vars)
                            .await?
                            .first()
                            .and_then(|row| row.get("key"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .ok_or_else(|| {
                                MailError::Invalid(format!("no such task: {short}"))
                            })?;
                        Some(key)
                    }
                };
                let sql = thread_statement(&thread_id, task.as_deref());
                run(
                    &tx,
                    &sql,
                    json!({
                        "project": thread.project,
                        "subject": thread.subject,
                        "task": task,
                        "participants": thread.participants,
                        "actor": caller_address(caller),
                        "at": now,
                    }),
                )
                .await?;
                run(
                    &tx,
                    &message_statement(&message_id, None),
                    json!({
                        "project": message.project,
                        "thread": thread_id,
                        "actor": caller_address(caller),
                        "to": message.to,
                        "kind": message.kind.as_str(),
                        "body": message.body,
                        "at": now,
                    }),
                )
                .await?;
                Ok(message)
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn insert_post(
        &self,
        caller: &Caller<'_>,
        post: &Post,
    ) -> Result<Posted, Refusal> {
        self.write(|db| async move {
            let message_id = self.ids.next('m');
            let tx = db.begin().await?;
            let written = async {
                let sql = format!(
                    "SELECT {THREAD_COLUMNS} FROM thread:{} WHERE {}",
                    post.thread,
                    visible()
                );
                let vars = caller_vars(caller);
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
                        let vars = json!({ "project": thread.project, "thread": thread.id });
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
                .record(caller, &thread.project, &message_id, now);
                run(
                    &tx,
                    &message_statement(&message_id, post.reply_to.as_deref()),
                    json!({
                        "project": message.project,
                        "thread": thread.id,
                        "actor": caller_address(caller),
                        "to": message.to,
                        "kind": message.kind.as_str(),
                        "body": message.body,
                        "reply_to": message.reply_to,
                        "at": now,
                    }),
                )
                .await?;
                if let Some(to) = &adds {
                    let sql = format!(
                        "UPDATE thread:{} SET participants = array::distinct(array::append(participants, $to)), updated = $at",
                        thread.id
                    );
                    run(&tx, &sql, json!({ "to": to, "at": now })).await?;
                } else {
                    let sql = format!("UPDATE thread:{} SET updated = $at", thread.id);
                    run(&tx, &sql, json!({ "at": now })).await?;
                }
                Ok(Posted { message, added: adds })
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn load_message(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<MessageView, Refusal> {
        let sql = format!("SELECT {MESSAGE_COLUMNS} FROM message:{id}");
        let message =
            match select_client(db, &sql, json!({})).await?.into_iter().next() {
                Some(row) => from_row::<Message>(row)?,
                None => return Err(hidden("message", id).into()),
            };
        // A thread the caller may not see makes its message not found.
        let (thread, count) = self
            .load_thread(db, caller, &message.thread)
            .await?
            .ok_or_else(|| hidden("message", id))?;
        if message.project != thread.project {
            return Err(hidden("message", id).into());
        }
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
            "SELECT {THREAD_COLUMNS} FROM thread:{id} WHERE {}",
            visible()
        );
        let thread = match select_client(db, &sql, caller_vars(caller))
            .await?
            .into_iter()
            .next()
        {
            Some(row) => from_row::<Thread>(row)?,
            None => return Err(hidden("thread", id).into()),
        };
        let reader = caller_address(caller);
        let sql = format!(
            "SELECT VALUE seen_at FROM cursor WHERE project = $project AND reader = $reader AND thread = $thread LIMIT 1; \
             SELECT {MESSAGE_COLUMNS} FROM message WHERE project = $project AND thread = $thread ORDER BY created ASC"
        );
        let vars = json!({ "project": thread.project, "reader": reader, "thread": thread.id });
        let mut response = db.query(&sql).bind(vars).await?.check()?;
        let seen_at = response.take::<Vec<i64>>(0)?.first().copied();
        let messages = response
            .take::<Vec<Value>>(1)?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Message>, MailError>>()?;
        let unseen = messages
            .iter()
            .filter(|message| {
                is_unseen(&message.from, message.created, &reader, seen_at)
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
            "SELECT {THREAD_COLUMNS} FROM thread WHERE status = 'open' AND {}",
            visible()
        );
        let threads = select_client(db, &sql, caller_vars(caller))
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Thread>, MailError>>()?;
        if threads.is_empty() {
            return Ok(Vec::new());
        }
        let reader = caller_address(caller);
        let ids: Vec<&str> =
            threads.iter().map(|thread| thread.id.as_str()).collect();
        let projects: Vec<&str> = threads
            .iter()
            .map(|thread| thread.project.as_str())
            .collect();
        let sql = "SELECT thread, seen_at FROM cursor WHERE project IN $projects AND reader = $reader AND thread IN $threads";
        let vars =
            json!({ "projects": projects, "reader": reader, "threads": ids });
        let mut seen: std::collections::BTreeMap<String, i64> = Default::default();
        for row in select_client(db, sql, vars).await? {
            seen.insert(text(&row, "thread")?, number(&row, "seen_at")?);
        }
        let sql = format!(
            "SELECT {MARKER_COLUMNS} FROM message WHERE project IN $projects AND thread IN $threads ORDER BY created ASC"
        );
        let vars = json!({ "projects": projects, "threads": ids });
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
                    &reader,
                    thread,
                    seen.get(&thread.id).copied(),
                    by_thread.get(&thread.id).unwrap_or(&empty),
                )
            })
            .collect();
        sort_inbox(&mut inbox);
        Ok(inbox)
    }

    /// Every thread of a project, open and closed, with its message count.
    /// Read-only: no cursor is consulted or moved.
    async fn load_threads(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
    ) -> Result<Vec<ThreadSummary>, Refusal> {
        let sql =
            format!("SELECT {THREAD_COLUMNS} FROM thread WHERE project = $project");
        let vars = json!({ "project": caller.project });
        let threads = select_client(db, &sql, vars)
            .await?
            .into_iter()
            .map(from_row::<Thread>)
            .collect::<Result<Vec<Thread>, MailError>>()?;
        if threads.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> =
            threads.iter().map(|thread| thread.id.as_str()).collect();
        let sql = "SELECT thread, count() AS count FROM message WHERE project = $project AND thread IN $threads GROUP BY thread";
        let vars = json!({ "project": caller.project, "threads": ids });
        let mut counts: std::collections::BTreeMap<String, usize> =
            Default::default();
        for row in select_client(db, sql, vars).await? {
            let thread = text(&row, "thread")?;
            let count = row
                .get("count")
                .and_then(Value::as_u64)
                .ok_or_else(|| unreadable("no count per thread"))?;
            counts.insert(thread, count as usize);
        }
        let mut summaries: Vec<ThreadSummary> = threads
            .into_iter()
            .map(|thread| ThreadSummary {
                count: counts.get(&thread.id).copied().unwrap_or(0),
                id: thread.id,
                subject: thread.subject,
                participants: thread.participants,
                updated: thread.updated,
                status: thread.status,
            })
            .collect();
        sort_thread_summaries(&mut summaries);
        Ok(summaries)
    }

    /// One thread of a project and its messages, oldest first. Read-only:
    /// no cursor is consulted or moved.
    async fn load_thread_detail(
        &self,
        db: &Surreal<Any>,
        caller: &Caller<'_>,
        id: &str,
    ) -> Result<ThreadDetail, Refusal> {
        let sql = format!(
            "SELECT {THREAD_COLUMNS} FROM thread:{id} WHERE project = $project"
        );
        let vars = json!({ "project": caller.project });
        let thread = match select_client(db, &sql, vars).await?.into_iter().next() {
            Some(row) => from_row::<Thread>(row)?,
            None => return Err(hidden("thread", id).into()),
        };
        let sql = format!(
            "SELECT {MESSAGE_COLUMNS} FROM message WHERE project = $project AND thread = $thread ORDER BY created ASC"
        );
        let vars = json!({ "project": thread.project, "thread": thread.id });
        let messages = select_client(db, &sql, vars)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<Message>, MailError>>()?;
        Ok(ThreadDetail { thread, messages })
    }

    /// One attempt at moving the cursor. A concurrent first read can win
    /// the cursor's unique index, so the caller retries.
    async fn move_cursor(
        &self,
        caller: &Caller<'_>,
        thread: &str,
        through: i64,
    ) -> Result<(), Refusal> {
        self.write(|db| async move {
            let tx = db.begin().await?;
            let written = async {
                let sql = format!(
                    "SELECT {THREAD_COLUMNS} FROM thread:{thread} WHERE {}",
                    visible()
                );
                let current =
                    match select(&tx, &sql, caller_vars(caller)).await?.into_iter().next() {
                        Some(row) => from_row::<Thread>(row)?,
                        None => return Err(hidden("thread", thread).into()),
                    };
                let reader = caller_address(caller);
                let sql = "SELECT VALUE seen_at FROM cursor WHERE project = $project AND reader = $reader AND thread = $thread LIMIT 1";
                let vars = json!({ "project": current.project, "reader": reader, "thread": current.id });
                let seen = select(&tx, sql, vars).await?;
                if seen.first().and_then(Value::as_i64).is_some_and(|seen| seen >= through) {
                    return Ok(());
                }
                let existed = !seen.is_empty();
                let sql = if existed {
                    "UPDATE cursor SET seen_at = $seen WHERE project = $project AND reader = $reader AND thread = $thread"
                } else {
                    "CREATE cursor SET project = $project, reader = $reader, thread = $thread, seen_at = $seen"
                };
                run(
                    &tx,
                    sql,
                    json!({
                        "project": current.project,
                        "reader": reader,
                        "thread": current.id,
                        "seen": through,
                    }),
                )
                .await?;
                Ok(())
            }
            .await;
            finish(tx, written).await
        })
        .await
    }

    async fn close_thread(
        &self,
        caller: &Caller<'_>,
        thread: &str,
    ) -> Result<Thread, Refusal> {
        self.write(|db| async move {
            let tx = db.begin().await?;
            let written = async {
                let sql = format!(
                    "SELECT {THREAD_COLUMNS} FROM thread:{thread} WHERE {}",
                    visible()
                );
                let vars = caller_vars(caller);
                let current =
                    match select(&tx, &sql, vars).await?.into_iter().next() {
                        Some(row) => from_row::<Thread>(row)?,
                        None => return Err(hidden("thread", thread).into()),
                    };
                if caller.name != ORCHESTRATOR || current.project != caller.project
                {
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
                Ok(Thread {
                    status: ThreadStatus::Closed,
                    updated: now,
                    ..current
                })
            }
            .await;
            finish(tx, written).await
        })
        .await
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
            let to = qualify_address(&caller, &new.to, "the recipient")?;
            self.check_project(&to).await?;
            let new = NewThread { to, ..new };
            let mut taken = None;
            for _ in 0..ID_TRIES {
                match self.insert_thread(&caller, &new).await {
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
    ) -> BoxFuture<'a, Result<Posted, MailError>> {
        Box::pin(async move {
            check_post_input(&caller, &post)?;
            let to = if post.to.is_empty() {
                String::new()
            } else {
                let to = qualify_address(&caller, &post.to, "the recipient")?;
                self.check_project(&to).await?;
                to
            };
            let post = Post { to, ..post };
            let mut taken = None;
            for _ in 0..ID_TRIES {
                match self.insert_post(&caller, &post).await {
                    Ok(posted) => return Ok(posted),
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
            let result = self
                .read(|db| async move { self.load_message(&db, &caller, id).await })
                .await;
            match result {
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
            let result =
                self.read(|db| async move {
                    self.load_thread_view(&db, &caller, id).await
                })
                .await;
            match result {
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
            let result = self
                .read(|db| async move { self.load_inbox(&db, &caller).await })
                .await;
            match result {
                Ok(inbox) => Ok(inbox),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn list_threads<'a>(
        &'a self,
        caller: Caller<'a>,
    ) -> BoxFuture<'a, Result<Vec<ThreadSummary>, MailError>> {
        Box::pin(async move {
            check_name(caller.name, "the caller")?;
            let result = self
                .read(|db| async move { self.load_threads(&db, &caller).await })
                .await;
            match result {
                Ok(threads) => Ok(threads),
                Err(error) => Err(self.refused(error).await),
            }
        })
    }

    fn thread_detail<'a>(
        &'a self,
        caller: Caller<'a>,
        id: &'a str,
    ) -> BoxFuture<'a, Result<ThreadDetail, MailError>> {
        Box::pin(async move {
            check_thread_id(id)?;
            check_name(caller.name, "the caller")?;
            let result = self
                .read(|db| async move {
                    self.load_thread_detail(&db, &caller, id).await
                })
                .await;
            match result {
                Ok(detail) => Ok(detail),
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
            let mut taken = None;
            for _ in 0..ID_TRIES {
                match self.move_cursor(&caller, thread, through).await {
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
            match self.close_thread(&caller, thread).await {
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
        task.map_or_default(|_| ", task = type::record('task', $task)".to_string())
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

/// The caller's project owns its `orch` view; qualified participants may
/// see the thread from any project.
fn visible() -> String {
    "((project = $project AND $name = 'orch') OR participants CONTAINS $reader)"
        .into()
}

fn caller_vars(caller: &Caller<'_>) -> Value {
    json!({
        "project": caller.project,
        "name": caller.name,
        "reader": caller_address(caller),
    })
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
    let WriteError::Store(error) = refusal else {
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
    use crate::testkit::scenario;
    use specdev_api::routes::{MessageKind, valid_mail_id};

    #[test]
    fn rows_become_records_with_their_short_id() {
        let thread: Thread = from_row(json!({
            "key": "tabcde",
            "project": "p",
            "subject": "Unit 2",
            "task": "abcd",
            "participants": ["orch@p", "coder@p"],
            "status": "open",
            "created_by": "orch@p",
            "created": 7,
            "updated": 8,
        }))
        .unwrap();
        assert_eq!(thread.id, "tabcde");
        assert_eq!(thread.task.as_deref(), Some("abcd"));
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
            thread_statement("tabcde", Some("abcd")),
            "CREATE thread:tabcde SET project = $project, subject = $subject, task = type::record('task', $task), participants = $participants, status = 'open', created_by = $actor, created = $at, updated = $at"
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
        assert_eq!(set("reply_to", Some("mabc12")), ", reply_to = $reply_to");
        assert_eq!(set("reply_to", None), "");
        assert_eq!(
            visible(),
            "((project = $project AND $name = 'orch') OR participants CONTAINS $reader)"
        );
    }

    #[test]
    fn a_taken_record_or_index_value_is_told_from_other_store_errors() {
        let taken = WriteError::Store(surrealdb::Error::validation(
            "Database record `thread:tabcde` already exists".into(),
            None,
        ));
        let cursor = WriteError::Store(surrealdb::Error::validation(
            "Database index `cursor_by_reader_thread` already contains a conflicting value in another record".into(),
            None,
        ));
        for other in [
            WriteError::Store(surrealdb::Error::validation(
                "parse error".into(),
                None,
            )),
            WriteError::Store(surrealdb::Error::validation(
                "Database index `thread_by_project` rebuild failed; already exists"
                    .into(),
                None,
            )),
            WriteError::Refused(MailError::Unconfigured),
        ] {
            assert!(!is_taken(&other));
        }
        assert!(is_taken(&taken));
        assert!(is_taken(&cursor));
    }

    #[test]
    fn the_mail_write_path_retries_a_missing_transaction_on_memory() {
        scenario(async {
            let db = crate::testkit::memory_db(crate::testkit::MAIL_SCHEMA).await;
            let mail = SurrealMail::on(db.clone());
            let mut attempts = 0;
            let result: Result<usize, Refusal> = mail.write(|db| {
                attempts += 1;
                let attempt = attempts;
                async move {
                    if attempt == 1 {
                        return Err(surrealdb::Error::validation(
                            "Transaction not found (store)".into(),
                            None,
                        )
                        .into());
                    }
                    let tx = db.begin().await?;
                    run(
                        &tx,
                        "CREATE thread:tabcde SET project = 'project', subject = 'Retry', \
                         participants = ['orch'], status = 'open', created_by = 'orch', \
                         created = 1, updated = 1",
                        json!({}),
                    )
                    .await?;
                    tx.commit().await?;
                    Ok(attempt)
                }
            })
            .await;
            assert_eq!(result.unwrap(), 2);
            assert_eq!(attempts, 2);
            let mut response = db
                .query("SELECT subject FROM thread:tabcde")
                .await
                .unwrap()
                .check()
                .unwrap();
            assert_eq!(
                response.take::<Vec<Value>>(0).unwrap(),
                [json!({"subject": "Retry"})]
            );
        });
    }

    /// A round trip through the cloud: thread, message, and cursor. Runs
    /// only with `SURREALDB_HOST` set, in a throwaway namespace
    /// (`Database::throwaway`).
    #[tokio::test]
    async fn cloud_round_trip_writes_thread_message_and_cursor() {
        let Some((database, namespace)) = Database::throwaway("mail") else {
            eprintln!("skipping the cloud round trip: SURREALDB_HOST is unset");
            return;
        };
        let db = database
            .client()
            .await
            .expect("connect to the cloud")
            .clone();
        let schema = format!(
            "{}\n{}\n{}",
            crate::testkit::PROJECT_SCHEMA,
            crate::testkit::TASK_SCHEMA,
            crate::testkit::MAIL_SCHEMA
        );
        db.query(schema)
            .await
            .expect("apply the schema")
            .check()
            .expect("the schema statements");
        db.query(
            "CREATE project:round-trip SET slug = 'round-trip', name = 'round-trip', \
             description = '', status = 'active', created = 1, updated = 1; \
             CREATE task SET short = 'abcd', project = 'round-trip', title = 'Task', \
             kind = 'feature', status = 'draft', priority = 'p2', risk = 'safe', \
             labels = [], scope = [], body = '', created = 1, updated = 1, version = 1",
        )
        .await
        .expect("seed the project and task")
        .check()
        .expect("the seed statements");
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
                    task: Some("abcd".into()),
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
        assert_eq!(reply.added, None, "a reply to all participants adds none");
        let reply = reply.message;
        assert!(valid_mail_id('m', &reply.id), "{}", reply.id);
        assert!(mail.inbox(coder).await.unwrap().is_empty());
        let inbox = mail.inbox(orch).await.unwrap();
        assert_eq!(
            (inbox.len(), inbox[0].latest.as_str()),
            (1, reply.id.as_str())
        );
        let view = mail.thread(orch, &first.thread).await.unwrap();
        assert_eq!(view.messages.len(), 2);
        assert_eq!(view.unseen, [reply.id.as_str()]);
        assert_eq!(
            view.thread.participants,
            ["orch@round-trip", "coder@round-trip"]
        );
        assert_eq!(view.thread.task.as_deref(), Some("abcd"));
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

        // What the store holds: the thread, its two messages, one cursor.
        let mut response = db
            .query(
                "SELECT count() FROM thread GROUP ALL; \
                 SELECT count() FROM message GROUP ALL; \
                 SELECT count() FROM cursor GROUP ALL",
            )
            .await
            .unwrap()
            .check()
            .unwrap();
        let mut counts = [0u64; 3];
        for (index, count) in counts.iter_mut().enumerate() {
            let rows: Vec<Value> = response.take(index).unwrap();
            *count = rows[0]["count"].as_u64().unwrap();
        }
        assert_eq!(counts, [1, 2, 1]);

        if let Some(namespace) = namespace {
            let _ = db
                .query(format!("REMOVE DATABASE mail; REMOVE NS `{namespace}`;"))
                .await;
        }
    }
}

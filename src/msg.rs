//! `specdev msg`: the agents' mailbox, through `specdev-server` and the
//! task store. Threads are the mailboxes: an agent lists its inbox, reads
//! a thread, and replies. Output is one line per item and one line on
//! success; `--format json|toon` prints the server's records.

use std::io::{IsTerminal, Read};
use std::time::Duration;

use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;
use specdev_api::routes::{
    self, CloseRequest, Inbox, InboxThread, Message, MessageKind, MessageView,
    SendRequest, Sent, Thread, ThreadStatus, ThreadView,
};

use crate::Error;
use crate::output::{self, Format, Report};
use crate::service::Client;

/// Read room for a long poll beyond its own wait: the server answers after
/// its last check of the store, which can take a round trip.
const INBOX_MARGIN: Duration = Duration::from_secs(30);

/// `--as <name>`: the agent's name; `SPECDEV_AGENT` when omitted.
#[derive(Args, Debug, Clone, PartialEq)]
pub struct As {
    /// The agent's name ([a-z0-9-]{1,32}); default: SPECDEV_AGENT
    #[arg(long = "as", global = true, value_name = "NAME")]
    pub name: Option<String>,
}

#[derive(Subcommand, Debug, PartialEq)]
pub enum MsgCommands {
    /// Start a thread or post into one
    ///
    /// `--subject` starts a new thread with the recipient; `--thread` posts
    /// into an existing one. The body comes from `--body` or stdin. Prints
    /// `<mid> in <tid>`.
    Send {
        /// Recipient's name or name@slug; joins the thread when new
        #[arg(long, value_parser = parse_address)]
        to: String,
        /// Post into this thread instead of starting one
        #[arg(
            long,
            conflicts_with = "subject",
            required_unless_present = "subject"
        )]
        thread: Option<String>,
        /// Subject of the new thread
        #[arg(long, conflicts_with = "thread", required_unless_present = "thread")]
        subject: Option<String>,
        /// What the thread is about: a task id or a track unit
        #[arg(long, requires = "subject")]
        task: Option<String>,
        /// Message kind
        #[arg(long, value_enum, default_value_t = Kind::Prompt)]
        kind: Kind,
        /// Message body; stdin when omitted (trailing whitespace dropped)
        #[arg(long)]
        body: Option<String>,
    },
    /// Reply to a message
    ///
    /// Posts in the message's thread, addressed to its sender. Prints
    /// `<mid> in <tid>`.
    Reply {
        /// The message id, as `send` and `inbox` print it
        id: String,
        /// Message kind
        #[arg(long, value_enum, default_value_t = Kind::Report)]
        kind: Kind,
        /// Message body; stdin when omitted (trailing whitespace dropped)
        #[arg(long)]
        body: Option<String>,
    },
    /// Print a message with its thread header, and mark it seen
    Show {
        /// The message id
        id: String,
    },
    /// Print a thread and mark it read
    ///
    /// One line per message, then the bodies of the unseen ones; moves your
    /// read cursor to the end.
    Thread {
        /// The thread id
        id: String,
        /// Only the last N messages
        #[arg(long, value_name = "N")]
        last: Option<usize>,
    },
    /// Threads with unseen messages
    ///
    /// Lists open threads with unseen messages, or prints `nothing new`.
    /// --wait keeps asking for that many seconds.
    Inbox {
        /// Seconds to keep asking when nothing is new; 0 asks once
        #[arg(long, default_value_t = 0, value_name = "SECS")]
        wait: u64,
    },
    /// Close a thread (orch only)
    Close {
        /// The thread id
        id: String,
    },
}

/// The kinds a message can have, as `--kind` spells them.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Kind {
    Prompt,
    Report,
    Question,
    Answer,
    Note,
}

impl From<Kind> for MessageKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Prompt => Self::Prompt,
            Kind::Report => Self::Report,
            Kind::Question => Self::Question,
            Kind::Answer => Self::Answer,
            Kind::Note => Self::Note,
        }
    }
}

pub fn run(
    command: MsgCommands,
    explicit_name: Option<&str>,
    format: Format,
) -> Result<(), Error> {
    let client = Client::from_env()?.with_agent(agent_name(explicit_name)?);
    match command {
        MsgCommands::Send {
            to,
            thread,
            subject,
            task,
            kind,
            body,
        } => {
            if thread.is_some() && task.is_some() {
                return Err(Error::Usage(
                    "--task describes a new thread: pass --subject instead of --thread".into(),
                ));
            }
            let request = SendRequest {
                to,
                body: read_body(body)?,
                kind: kind.into(),
                subject: subject.unwrap_or_default(),
                thread,
                task,
                reply_to: None,
            };
            let sent: Sent = client.post(routes::MAIL_SEND, &request)?;
            output::emit(&SentReport(sent), format)
        }
        MsgCommands::Reply { id, kind, body } => {
            let body = read_body(body)?;
            let view: MessageView = client.get(&routes::mail_message(&id))?;
            let request = SendRequest {
                to: view.message.from.clone(),
                body,
                kind: kind.into(),
                subject: String::new(),
                thread: Some(view.message.thread.clone()),
                task: None,
                reply_to: Some(view.message.id),
            };
            let sent: Sent = client.post(routes::MAIL_SEND, &request)?;
            output::emit(&SentReport(sent), format)
        }
        MsgCommands::Show { id } => {
            let view: MessageView = client.get(&routes::mail_message(&id))?;
            output::emit(&ShowReport::new(view), format)
        }
        MsgCommands::Thread { id, last } => {
            let mut view: ThreadView = client.get(&routes::mail_thread(&id))?;
            let total = view.messages.len();
            if let Some(last) = last
                && view.messages.len() > last
            {
                view.messages.drain(..view.messages.len() - last);
            }
            view.unseen
                .retain(|id| view.messages.iter().any(|message| &message.id == id));
            output::emit(&ThreadReport::new(view, total), format)
        }
        MsgCommands::Inbox { wait } => {
            if wait > routes::MAX_WAIT {
                return Err(Error::Usage(format!(
                    "--wait must be 0..={} seconds",
                    routes::MAX_WAIT
                )));
            }
            let reader = client.agent().to_string();
            let inbox: Inbox = client
                .with_timeout(Duration::from_secs(wait) + INBOX_MARGIN)
                .get(&format!("{}?wait={wait}", routes::MAIL_INBOX))?;
            output::emit(&InboxReport::new(inbox, &reader), format)
        }
        MsgCommands::Close { id } => {
            let thread: Thread =
                client.post(routes::MAIL_CLOSE, &CloseRequest { thread: id })?;
            output::emit(&ClosedReport { thread }, format)
        }
    }
}

/// A recipient is local to the caller's project unless a project slug follows
/// `@`. Check the shape here so a typo never reaches the server.
fn parse_address(value: &str) -> Result<String, String> {
    if routes::valid_address(value) {
        Ok(value.to_string())
    } else {
        Err(format!(
            "invalid recipient {value:?}; expected name or name@slug, with lowercase letters, digits, and hyphens"
        ))
    }
}

/// The caller's name: `--as`, else `SPECDEV_AGENT`.
fn agent_name(explicit: Option<&str>) -> Result<String, Error> {
    let name = explicit
        .map(str::to_string)
        .or_else(|| {
            std::env::var("SPECDEV_AGENT")
                .ok()
                .filter(|name| !name.is_empty())
        })
        .ok_or_else(|| {
            Error::Usage(
                "pass --as <name> or set SPECDEV_AGENT: a name matches [a-z0-9-]{1,32}".into(),
            )
        })?;
    if !routes::valid_agent(&name) {
        return Err(Error::Usage(format!(
            "agent names match [a-z0-9-]{{1,32}}; {name:?} does not"
        )));
    }
    Ok(name)
}

/// The message body: `--body`, else stdin up to EOF with its trailing
/// whitespace dropped. A terminal refuses: nothing would end the message.
fn read_body(explicit: Option<String>) -> Result<String, Error> {
    if let Some(body) = explicit {
        return Ok(body);
    }
    if std::io::stdin().is_terminal() {
        return Err(Error::Usage(
            "pass the message body with --body, or pipe it on stdin".into(),
        ));
    }
    let mut body = String::new();
    std::io::stdin().read_to_string(&mut body)?;
    crate::calllog::record_stdin(&body);
    Ok(body.trim_end().to_string())
}

/// `send` and `reply`: `<mid> in <tid>`.
#[derive(Serialize)]
struct SentReport(Sent);

impl Report for SentReport {
    fn text(&self) -> String {
        format!("{} in {}", self.0.id, self.0.thread)
    }
}

/// `show`: the thread header, the message line, the body. The message
/// keeps its own `thread` field, so it is nested rather than flattened.
#[derive(Serialize)]
struct ShowReport {
    thread: Thread,
    count: usize,
    message: Line,
}

impl ShowReport {
    fn new(view: MessageView) -> Self {
        Self {
            thread: view.thread,
            count: view.count,
            message: Line::new(view.message),
        }
    }
}

impl Report for ShowReport {
    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}",
            thread_header(&self.thread, &messages(self.count)),
            self.message.header(),
            self.message.message.body
        )
    }
}

/// `thread`: the thread, its lines, and which of them were unseen.
#[derive(Serialize)]
struct ThreadReport {
    thread: Thread,
    /// All messages, or the last ones asked for.
    messages: Vec<Line>,
    /// The ids in `messages` that were unseen.
    unseen: Vec<String>,
    /// Messages in the thread, shown or not.
    total: usize,
}

impl ThreadReport {
    fn new(view: ThreadView, total: usize) -> Self {
        let ThreadView {
            thread,
            messages,
            unseen,
        } = view;
        Self {
            thread,
            messages: messages.into_iter().map(Line::new).collect(),
            unseen,
            total,
        }
    }
}

impl Report for ThreadReport {
    fn text(&self) -> String {
        let shown = self.messages.len();
        let messages = if shown < self.total {
            format!("last {shown} of {}", messages(self.total))
        } else {
            messages(self.total)
        };
        let mut lines = vec![thread_header(&self.thread, &messages)];
        lines.extend(self.messages.iter().map(Line::header));
        let bodies: Vec<&Line> = self
            .unseen
            .iter()
            .filter_map(|id| {
                self.messages.iter().find(|line| &line.message.id == id)
            })
            .collect();
        if !bodies.is_empty() {
            lines.push(String::new());
            for (index, line) in bodies.iter().enumerate() {
                lines.push(line.header());
                lines.push(line.message.body.clone());
                if index + 1 < bodies.len() {
                    lines.push(String::new());
                }
            }
        }
        lines.join("\n")
    }
}

/// `inbox`: one line per thread, or `nothing new`.
#[derive(Serialize)]
struct InboxReport {
    threads: Vec<InboxThread>,
    /// Who is reading, to leave them out of the participants.
    #[serde(skip)]
    reader: String,
}

impl InboxReport {
    fn new(inbox: Inbox, reader: &str) -> Self {
        Self {
            threads: inbox.threads,
            reader: reader.into(),
        }
    }
}

impl Report for InboxReport {
    fn text(&self) -> String {
        if self.threads.is_empty() {
            return "nothing new".into();
        }
        self.threads
            .iter()
            .map(|entry| {
                let thread = &entry.thread;
                let task = thread
                    .task
                    .as_deref()
                    .map(|task| format!("; task {task}"))
                    .unwrap_or_default();
                let local_reader = format!("{}@{}", self.reader, thread.project);
                let others: Vec<&str> = thread
                    .participants
                    .iter()
                    .filter(|name| {
                        name.as_str() != self.reader
                            && name.as_str() != local_reader
                    })
                    .map(String::as_str)
                    .collect();
                let who = if others.is_empty() {
                    "only you"
                } else {
                    &others.join(", ")
                };
                format!(
                    "{}: {} new, latest {} ({}{task}; {who})",
                    thread.id, entry.unseen, entry.latest, thread.subject
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// `close`: `<tid> closed`.
#[derive(Serialize)]
struct ClosedReport {
    #[serde(flatten)]
    thread: Thread,
}

impl Report for ClosedReport {
    fn text(&self) -> String {
        format!("{} closed", self.thread.id)
    }
}

/// A message with its time spelled out for people.
#[derive(Serialize)]
struct Line {
    #[serde(flatten)]
    message: Message,
    time: String,
}

impl Line {
    fn new(message: Message) -> Self {
        Self {
            time: clock(message.created),
            message,
        }
    }

    /// `<mid>  <from> → <to or all>  <kind>  <time>[  (reply to <mid>)]`
    fn header(&self) -> String {
        let message = &self.message;
        let to = if message.to.is_empty() {
            "all"
        } else {
            message.to.as_str()
        };
        let reply = message
            .reply_to
            .as_deref()
            .map(|reply| format!("  (reply to {reply})"))
            .unwrap_or_default();
        format!(
            "{}  {} → {}  {}  {}{reply}",
            message.id,
            message.from,
            to,
            message.kind.as_str(),
            self.time
        )
    }
}

/// The first line of `show` and `thread`:
/// `<tid>  <subject>[  (task <ref>)][  (closed)]  [<participants>]  <count>`.
fn thread_header(thread: &Thread, count: &str) -> String {
    let mut line = format!("{}  {}", thread.id, thread.subject);
    if let Some(task) = &thread.task {
        line.push_str(&format!("  (task {task})"));
    }
    if thread.status == ThreadStatus::Closed {
        line.push_str("  (closed)");
    }
    line.push_str(&format!("  [{}]", thread.participants.join(", ")));
    line.push_str("  ");
    line.push_str(count);
    line
}

/// Local date and time of a `created` value.
fn clock(created: i64) -> String {
    chrono::DateTime::from_timestamp_millis(created)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "?".into())
}

/// `<n> messages`.
fn messages(n: usize) -> String {
    count(n, "message")
}

/// `<n> <noun>`, plural when `n` isn't 1.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(
        id: &str,
        from: &str,
        to: &str,
        kind: MessageKind,
        body: &str,
        created: i64,
    ) -> Message {
        Message {
            id: id.into(),
            project: "p".into(),
            thread: "tabcde".into(),
            from: from.into(),
            to: to.into(),
            kind,
            body: body.into(),
            reply_to: None,
            created,
        }
    }

    fn thread() -> Thread {
        Thread {
            id: "tabcde".into(),
            project: "p".into(),
            subject: "Implement unit 2".into(),
            task: Some("task-store/2".into()),
            participants: vec!["orch".into(), "coder".into()],
            status: ThreadStatus::Open,
            created_by: "orch".into(),
            created: 1,
            updated: 3,
        }
    }

    fn time(created: i64) -> String {
        Line::new(message("mabcde", "x", "", MessageKind::Note, "", created)).time
    }

    #[test]
    fn send_prints_the_ids_in_each_format() {
        let report = SentReport(Sent {
            id: "mxyz01".into(),
            thread: "tabcde".into(),
        });
        assert_eq!(report.text(), "mxyz01 in tabcde");
        let json = output::render(&report, Format::Json).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            serde_json::json!({"id": "mxyz01", "thread": "tabcde"})
        );
        assert!(
            output::render(&report, Format::Toon)
                .unwrap()
                .contains("mxyz01")
        );
    }

    #[test]
    fn show_prints_the_thread_header_the_line_and_the_body() {
        let mut reply =
            message("mxyz01", "coder", "", MessageKind::Report, "done", 2);
        reply.reply_to = Some("mabc12".into());
        let report = ShowReport::new(MessageView {
            message: reply.clone(),
            thread: thread(),
            count: 2,
        });
        assert_eq!(
            report.text(),
            format!(
                "tabcde  Implement unit 2  (task task-store/2)  [orch, coder]  2 messages\n\
                 mxyz01  coder → all  report  {}  (reply to mabc12)\n\
                 done",
                time(2)
            )
        );
        let json: serde_json::Value =
            serde_json::from_str(&output::render(&report, Format::Json).unwrap())
                .unwrap();
        assert_eq!(json["message"]["id"], "mxyz01");
        assert_eq!(json["message"]["time"], time(2));
        assert_eq!(json["message"]["reply_to"], "mabc12");
        assert_eq!(json["count"], 2);
        assert_eq!(json["thread"]["subject"], "Implement unit 2");
        assert_eq!(json["thread"]["id"], "tabcde");
    }

    #[test]
    fn thread_prints_every_line_then_the_unseen_bodies() {
        let first =
            message("mabc12", "orch", "coder", MessageKind::Prompt, "first", 1);
        let second =
            message("mdef34", "coder", "orch", MessageKind::Report, "second", 2);
        let third =
            message("mghi56", "orch", "coder", MessageKind::Prompt, "third", 3);
        let view = |unseen: Vec<&str>| ThreadView {
            thread: thread(),
            messages: vec![first.clone(), second.clone(), third.clone()],
            unseen: unseen.into_iter().map(str::to_string).collect(),
        };
        let report = ThreadReport::new(view(vec!["mdef34", "mghi56"]), 3);
        assert_eq!(
            report.text(),
            format!(
                "tabcde  Implement unit 2  (task task-store/2)  [orch, coder]  3 messages\n\
                 mabc12  orch → coder  prompt  {}\n\
                 mdef34  coder → orch  report  {}\n\
                 mghi56  orch → coder  prompt  {}\n\
                 \n\
                 mdef34  coder → orch  report  {}\n\
                 second\n\
                 \n\
                 mghi56  orch → coder  prompt  {}\n\
                 third",
                time(1),
                time(2),
                time(3),
                time(2),
                time(3)
            )
        );
        let report = ThreadReport::new(view(vec![]), 3);
        assert_eq!(report.text().lines().count(), 4, "no bodies, no blank line");

        // `--last 2` keeps the last two messages of the thread.
        let last = ThreadView {
            thread: thread(),
            messages: vec![second.clone(), third.clone()],
            unseen: vec!["mdef34".into()],
        };
        let report = ThreadReport::new(last, 3);
        assert_eq!(
            report.text(),
            format!(
                "tabcde  Implement unit 2  (task task-store/2)  [orch, coder]  last 2 of 3 messages\n\
                 mdef34  coder → orch  report  {}\n\
                 mghi56  orch → coder  prompt  {}\n\
                 \n\
                 mdef34  coder → orch  report  {}\n\
                 second",
                time(2),
                time(3),
                time(2)
            )
        );
    }

    #[test]
    fn inbox_prints_one_line_per_thread_or_nothing_new() {
        let entry = |unseen: usize, latest: &str| InboxThread {
            thread: thread(),
            unseen,
            latest: latest.into(),
        };
        let report = InboxReport::new(
            Inbox {
                threads: vec![entry(2, "mghi56"), entry(1, "mabc12")],
            },
            "orch",
        );
        assert_eq!(
            report.text(),
            "tabcde: 2 new, latest mghi56 (Implement unit 2; task task-store/2; coder)\n\
             tabcde: 1 new, latest mabc12 (Implement unit 2; task task-store/2; coder)"
        );
        let report = InboxReport::new(
            Inbox {
                threads: Vec::new(),
            },
            "orch",
        );
        assert_eq!(report.text(), "nothing new");
        let json: serde_json::Value =
            serde_json::from_str(&output::render(&report, Format::Json).unwrap())
                .unwrap();
        assert_eq!(json, serde_json::json!({"threads": []}));

        let mut own = thread();
        own.participants = vec!["coder".into()];
        own.task = None;
        let report = InboxReport::new(
            Inbox {
                threads: vec![InboxThread {
                    thread: own,
                    unseen: 1,
                    latest: "mabc12".into(),
                }],
            },
            "coder",
        );
        assert_eq!(
            report.text(),
            "tabcde: 1 new, latest mabc12 (Implement unit 2; only you)"
        );
    }

    #[test]
    fn close_prints_the_thread_and_its_state() {
        let mut closed = thread();
        closed.status = ThreadStatus::Closed;
        let report = ClosedReport { thread: closed };
        assert_eq!(report.text(), "tabcde closed");
        let json: serde_json::Value =
            serde_json::from_str(&output::render(&report, Format::Json).unwrap())
                .unwrap();
        assert_eq!(
            (json["id"].as_str(), json["status"].as_str()),
            (Some("tabcde"), Some("closed"))
        );
    }

    #[test]
    fn a_bad_name_is_refused_before_the_server_is_asked() {
        assert_eq!(agent_name(Some("coder-2")).unwrap(), "coder-2");
        let error = agent_name(Some("Coder")).unwrap_err().to_string();
        assert!(
            error.starts_with("agent names match [a-z0-9-]{1,32}"),
            "{error}"
        );
    }

    #[test]
    fn recipients_are_bare_names_or_qualified_addresses() {
        for address in ["orch", "worker-2", "orch@other", "a@0"] {
            assert_eq!(parse_address(address).unwrap(), address);
        }
        for address in ["Coder", "coder@", "@other", "coder@Bad", "coder@a@b"] {
            let error = parse_address(address).unwrap_err();
            assert!(error.contains("expected name or name@slug"), "{error}");
        }
    }

    #[test]
    fn inbox_excludes_the_local_qualified_reader_but_not_another_project() {
        let mut qualified = thread();
        qualified.participants =
            vec!["orch@p".into(), "coder@p".into(), "orch@other".into()];
        let report = InboxReport::new(
            Inbox {
                threads: vec![InboxThread {
                    thread: qualified,
                    unseen: 1,
                    latest: "mabc12".into(),
                }],
            },
            "orch",
        );
        assert_eq!(
            report.text(),
            "tabcde: 1 new, latest mabc12 (Implement unit 2; task task-store/2; coder@p, orch@other)"
        );

        let mut only = thread();
        only.participants = vec!["orch@p".into()];
        let report = InboxReport::new(
            Inbox {
                threads: vec![InboxThread {
                    thread: only,
                    unseen: 1,
                    latest: "mabc12".into(),
                }],
            },
            "orch",
        );
        assert!(report.text().ends_with("; only you)"), "{}", report.text());
    }

    #[test]
    fn the_body_flag_is_kept_exactly_as_given() {
        assert_eq!(
            read_body(Some("  keep me \n".into())).unwrap(),
            "  keep me \n"
        );
    }
}

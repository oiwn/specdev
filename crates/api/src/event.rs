//! The telemetry envelope: the one JSON shape every event is written in,
//! by the CLI and by the server alike, as a line of the files
//! [`calllog`](crate::calllog) appends to. Telemetry is statistics for
//! finding bottlenecks: the slowest and most-failing commands, retry
//! loops, package turnaround, idle time, message sizes, and how the
//! store's speed changes. Nothing reads it to decide behaviour, so it can
//! be dropped at any time.
//!
//! [`Data`] is shaped per [`Kind`] and holds sizes, ids, and counts, never
//! bodies or secrets. A reader that must accept kinds it doesn't know
//! parses the line as JSON first. One that reads a line back as an
//! [`Envelope`] gets the first [`Data`] variant whose fields the line all
//! has, so each variant's fields must not all be in a variant after it.
//!
//! A line with [`v`](Envelope::v) is an event. A line without it was
//! written before the envelope, in the shape of [`calllog::CliCall`] (the
//! server's had `method` and `path` where the CLI's has `argv`): it has no
//! `id`, `at`, or `request`, and its `kind` is an error class, not a dotted
//! name.
//!
//! ```
//! let line = r#"{"id":"0173255264123-k7f3a2q9m4","at":"2026-11-25T16:41:01.123Z","v":1,
//! "source":"cli","kind":"cli.call","actor":"orch","session":"orch",
//! "project":{"id":"0123456789abcdef","name":"project"},
//! "request":"rabcdef2345","outcome":"ok","ms":12,"summary":"task list",
//! "data":{"argv":["task","list"],"exit":0,"version":"0.5.2","cwd":"/p"}}"#;
//! let event: specdev_api::event::Envelope = serde_json::from_str(line).unwrap();
//! assert_eq!(event.kind.as_str(), "cli.call");
//! assert_eq!(event.data, specdev_api::event::Data::CliCall(specdev_api::event::CliCall {
//!     argv: vec!["task".into(), "list".into()],
//!     exit: 0,
//!     version: "0.5.2".into(),
//!     cwd: "/p".into(),
//!     stdin_chars: None,
//! }));
//! ```

use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::routes::MessageKind;
use crate::task::{EventKind, LinkKind};

/// The envelope's version ([`Envelope::v`]).
pub const VERSION: u32 = 1;

/// The actor of a call that names no agent.
pub const OPERATOR: &str = "operator";

const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Random characters in an [`id`](Envelope::id) and a
/// [`request`](Envelope::request) id.
const TOKEN_CHARS: u32 = 10;

const DAY_MS: u64 = 86_400_000;

/// The [`id`](Envelope::id) of an event at `ms`, milliseconds since the
/// epoch: 13 digits, a dash, and ten random base32 characters. Ids order
/// by time and still differ within a millisecond.
pub fn id(ms: u64) -> String {
    format!("{ms:013}-{}", token())
}

/// A new [`request`](Envelope::request) id: `r` and ten random base32
/// characters.
pub fn request_id() -> String {
    format!("r{}", token())
}

/// Whether `id` has the exact shape [`request_id`] generates: `r` followed
/// by ten lowercase base32 characters (`a-z`, `2-7`). The server keeps a
/// caller's request id only when it has this shape.
pub fn valid_request_id(id: &str) -> bool {
    id.len() == 1 + TOKEN_CHARS as usize
        && id.starts_with('r')
        && id[1..].bytes().all(|byte| BASE32.contains(&byte))
}

/// `ms`, milliseconds since the epoch, as an RFC 3339 UTC datetime to the
/// millisecond: `2026-11-25T16:41:01.123Z`.
pub fn at(ms: u64) -> String {
    let (year, month, day) = civil(ms / DAY_MS);
    let time = ms % DAY_MS;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        time / 3_600_000,
        time / 60_000 % 60,
        time / 1_000 % 60,
        ms % 1_000
    )
}

/// Which binary wrote the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Cli,
    Server,
}

/// What an event records, spelled as a dotted name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// One `specdev` invocation ([`CliCall`]).
    #[serde(rename = "cli.call")]
    CliCall,
    /// One request the server answered ([`ServerRequest`]).
    #[serde(rename = "server.request")]
    ServerRequest,
    /// A thread started with its first message ([`MailCreateThread`]).
    #[serde(rename = "mail.create_thread")]
    MailCreateThread,
    /// A message into a thread ([`MailPost`]).
    #[serde(rename = "mail.post")]
    MailPost,
    /// A reader's cursor moved forward ([`MailMarkSeen`]).
    #[serde(rename = "mail.mark_seen")]
    MailMarkSeen,
    /// A caller listed a project's threads ([`MailListThreads`]).
    #[serde(rename = "mail.list_threads")]
    MailListThreads,
    /// A caller read one thread without marking it seen ([`MailReadThread`]).
    #[serde(rename = "mail.read_thread")]
    MailReadThread,
    /// A thread closed ([`MailClose`]).
    #[serde(rename = "mail.close")]
    MailClose,
    /// A task created ([`TaskCreate`]).
    #[serde(rename = "task.create")]
    TaskCreate,
    /// Fields of a task changed ([`TaskSet`]).
    #[serde(rename = "task.set")]
    TaskSet,
    /// A draft approved ([`TaskApprove`]).
    #[serde(rename = "task.approve")]
    TaskApprove,
    /// An implementation scope changed with a reason ([`TaskScope`]).
    #[serde(rename = "task.scope")]
    TaskScope,
    /// A task's status moved ([`TaskTransition`]).
    #[serde(rename = "task.transition")]
    TaskTransition,
    /// A task accepted ([`TaskDone`]).
    #[serde(rename = "task.done")]
    TaskDone,
    /// A comment, report, review, or remark appended ([`TaskComment`]).
    #[serde(rename = "task.comment")]
    TaskComment,
    /// A link added or removed ([`TaskLink`]).
    #[serde(rename = "task.link")]
    TaskLink,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CliCall => "cli.call",
            Self::ServerRequest => "server.request",
            Self::MailCreateThread => "mail.create_thread",
            Self::MailPost => "mail.post",
            Self::MailMarkSeen => "mail.mark_seen",
            Self::MailListThreads => "mail.list_threads",
            Self::MailReadThread => "mail.read_thread",
            Self::MailClose => "mail.close",
            Self::TaskCreate => "task.create",
            Self::TaskSet => "task.set",
            Self::TaskApprove => "task.approve",
            Self::TaskScope => "task.scope",
            Self::TaskTransition => "task.transition",
            Self::TaskDone => "task.done",
            Self::TaskComment => "task.comment",
            Self::TaskLink => "task.link",
        }
    }
}

/// How the thing an event records ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    /// A rule said no: a usage error, an invalid name, a gate.
    Refused,
    /// Something broke: a file, the server, the store.
    Error,
}

/// The project an event belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The trusted project's id: FNV-1a 64 of its root path, 16 hex
    /// digits.
    pub id: String,
    pub name: String,
}

/// One event: one line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// Time-ordered: from [`id`] of the event's time.
    pub id: String,
    /// When it started: from [`at`].
    pub at: String,
    /// The envelope's version; a line without it predates the envelope.
    pub v: u32,
    pub source: Source,
    /// The [`data`](Self::data)'s kind.
    pub kind: Kind,
    /// An agent name or [`OPERATOR`].
    pub actor: String,
    /// The caller's session (`SPECDEV_SESSION`, else the project root).
    pub session: String,
    /// Absent when the event belongs to no project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Project>,
    /// Shared by a CLI call, its server requests, and the store
    /// operations behind them.
    pub request: String,
    pub outcome: Outcome,
    /// Why `outcome` isn't `ok`: `usage`, `store`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// How long it took.
    pub ms: u64,
    /// One readable line.
    pub summary: String,
    pub data: Data,
}

impl Envelope {
    /// An event that started at `ms`, milliseconds since the epoch, with
    /// `kind` set from `data`. The caller fills in the rest.
    pub fn new(ms: u64, source: Source, data: Data) -> Self {
        Self {
            id: id(ms),
            at: at(ms),
            v: VERSION,
            source,
            kind: data.kind(),
            actor: OPERATOR.into(),
            session: String::new(),
            project: None,
            request: String::new(),
            outcome: Outcome::Ok,
            error_code: None,
            ms: 0,
            summary: String::new(),
            data,
        }
    }
}

/// What an event's `data` holds: one variant per [`Kind`], each an object
/// of sizes, ids, and counts.
///
/// A line read back takes the first variant whose fields its `data` all
/// has, so the order is part of the contract: each variant's fields must
/// not all be in the `data` of a variant after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Data {
    CliCall(CliCall),
    ServerRequest(ServerRequest),
    MailCreateThread(MailCreateThread),
    MailPost(MailPost),
    MailMarkSeen(MailMarkSeen),
    MailListThreads(MailListThreads),
    MailReadThread(MailReadThread),
    MailClose(MailClose),
    TaskCreate(TaskCreate),
    TaskSet(TaskSet),
    TaskScope(TaskScope),
    TaskTransition(TaskTransition),
    TaskDone(TaskDone),
    TaskComment(TaskComment),
    TaskLink(TaskLink),
    // Last: `task` and `version` are in every versioned task kind's data.
    TaskApprove(TaskApprove),
}

impl Data {
    pub fn kind(&self) -> Kind {
        match self {
            Self::CliCall(_) => Kind::CliCall,
            Self::ServerRequest(_) => Kind::ServerRequest,
            Self::MailCreateThread(_) => Kind::MailCreateThread,
            Self::MailPost(_) => Kind::MailPost,
            Self::MailMarkSeen(_) => Kind::MailMarkSeen,
            Self::MailListThreads(_) => Kind::MailListThreads,
            Self::MailReadThread(_) => Kind::MailReadThread,
            Self::MailClose(_) => Kind::MailClose,
            Self::TaskCreate(_) => Kind::TaskCreate,
            Self::TaskSet(_) => Kind::TaskSet,
            Self::TaskApprove(_) => Kind::TaskApprove,
            Self::TaskScope(_) => Kind::TaskScope,
            Self::TaskTransition(_) => Kind::TaskTransition,
            Self::TaskDone(_) => Kind::TaskDone,
            Self::TaskComment(_) => Kind::TaskComment,
            Self::TaskLink(_) => Kind::TaskLink,
        }
    }
}

/// `data` of a `cli.call` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CliCall {
    /// The arguments after the binary name, prose included. A `--body`
    /// value is its length: `<12 chars>`.
    pub argv: Vec<String>,
    /// The exit code the process ends with.
    pub exit: i32,
    /// The CLI's version.
    pub version: String,
    /// The directory `specdev` ran in.
    pub cwd: String,
    /// Characters read from stdin: a `decide` request, a message body.
    /// The text is not logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_chars: Option<usize>,
}

/// `data` of a `server.request` event. The request body is not logged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerRequest {
    /// `GET`, `POST`, ...
    pub method: String,
    /// The route's path, a mail id in it included; never its query.
    pub path: String,
    /// The status the server answered with.
    pub status: u16,
    /// Bytes of the request body, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_bytes: Option<usize>,
}

/// `data` of a `mail.create_thread` event. A subject is prose, so it is
/// its length only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailCreateThread {
    /// The new thread; empty when none was made.
    pub thread: String,
    /// Its first message; empty when none was made.
    pub message: String,
    /// The first message's kind.
    pub kind: MessageKind,
    /// Characters in the first message's body.
    pub body_chars: usize,
    /// The first recipient.
    pub to: String,
    /// Characters in the subject.
    pub subject_chars: usize,
}

/// `data` of a `mail.post` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailPost {
    /// The thread posted into; empty when the request named no mail id.
    pub thread: String,
    /// The message; empty when none was posted.
    pub message: String,
    pub kind: MessageKind,
    /// Characters in the body.
    pub body_chars: usize,
    /// The recipient; empty for all participants, or when it is no agent
    /// name.
    pub to: String,
    /// The message answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// The participants the post added to the thread: `to`, when it was
    /// new there.
    pub added: Vec<String>,
}

/// `data` of a `mail.mark_seen` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailMarkSeen {
    /// The thread read; empty when the request named no mail id.
    pub thread: String,
    /// The cursor afterwards: the `created` of the newest message seen.
    pub through: i64,
}

/// `data` of a `mail.list_threads` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailListThreads {
    /// Threads in the list; zero when the list failed.
    pub threads: usize,
}

/// `data` of a `mail.read_thread` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailReadThread {
    /// The thread read; empty when the request named no mail id.
    pub thread: String,
    /// Messages in the thread; zero when the read failed.
    pub messages: usize,
}

/// `data` of a `mail.close` event. Last of the mail kinds on purpose: a
/// thread id alone is in every mail event's `data` before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailClose {
    /// The thread; empty when the request named no mail id.
    pub thread: String,
}

// The task kinds carry no `thread`, so none of them reads back as a mail
// kind. Each but `task.approve` has a field the kinds after it lack
// (`title_chars`, `fields`, `add`, `to`, `from`, `comment`, `link`), and
// `task.approve` comes last, so none reads back as another.

/// `data` of a `task.create` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCreate {
    /// The task's short id.
    pub task: String,
    /// Characters in the title.
    pub title_chars: usize,
}

/// `data` of a `task.set` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskSet {
    pub task: String,
    /// The version after the write.
    pub version: u64,
    /// Names of the fields the write changed.
    pub fields: Vec<String>,
}

/// `data` of a `task.approve` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskApprove {
    pub task: String,
    /// The version after the write.
    pub version: u64,
}

/// `data` of a `task.scope` event. Paths and the reason are not logged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskScope {
    pub task: String,
    /// The version after the write.
    pub version: u64,
    /// Paths the request asked to add and remove.
    pub add: usize,
    pub remove: usize,
    /// Characters in the reason.
    pub reason_chars: usize,
}

/// `data` of a `task.transition` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskTransition {
    pub task: String,
    pub version: u64,
    /// The position before and after, as `status` or `status/stage`.
    pub from: String,
    pub to: String,
}

/// `data` of a `task.done` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskDone {
    pub task: String,
    /// The version after the write.
    pub version: u64,
    /// The position before acceptance, normally `approval`.
    pub from: String,
}

/// `data` of a `task.comment` event. The body is not logged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskComment {
    pub task: String,
    /// Which kind of timeline entry: comment, report, review, remark,
    /// approval.
    pub comment: EventKind,
    /// Characters in the body.
    pub body_chars: usize,
}

/// `data` of a `task.link` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskLink {
    pub task: String,
    pub version: u64,
    pub link: LinkKind,
    /// The other task's short id.
    pub other: String,
    /// True when the link was removed.
    pub removed: bool,
}

/// Ten random base32 characters (a–z, 2–7): a hash of a per-process
/// secret key and a counter, so tokens differ within a process and
/// between processes.
fn token() -> String {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mixed = KEY.hash_one(COUNTER.fetch_add(1, Ordering::Relaxed));
    (0..TOKEN_CHARS)
        .map(|slot| BASE32[(mixed >> (slot * 5) & 31) as usize] as char)
        .collect()
}

/// The UTC date of a count of days since 1970-01-01 (civil-from-days,
/// Howard Hinnant's algorithm).
fn civil(days: u64) -> (i64, i64, i64) {
    let days = days as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DAY: u64 = 86_400_000;

    #[test]
    fn datetimes_at_boundaries() {
        assert_eq!(at(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(at(31 * DAY - 1), "1970-01-31T23:59:59.999Z");
        assert_eq!(at(31 * DAY), "1970-02-01T00:00:00.000Z");
        // 2024-02-29 (leap day) and 2024-03-01.
        assert_eq!(at(19_782 * DAY), "2024-02-29T00:00:00.000Z");
        assert_eq!(at(19_783 * DAY), "2024-03-01T00:00:00.000Z");
        // 2025-12-31 23:59:59.999 and 2026-01-01.
        assert_eq!(at(20_454 * DAY - 1), "2025-12-31T23:59:59.999Z");
        assert_eq!(at(20_454 * DAY), "2026-01-01T00:00:00.000Z");
        assert_eq!(at(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
        // The last millisecond of 13 digits: 2286-11-20.
        assert_eq!(at(9_999_999_999_999), "2286-11-20T17:46:39.999Z");
    }

    #[test]
    fn ids_order_by_time_and_differ_within_a_millisecond() {
        let shape = |value: &str| {
            let (ms, random) = value.split_once('-').unwrap();
            ms.len() == 13
                && ms.bytes().all(|byte| byte.is_ascii_digit())
                && random.len() == TOKEN_CHARS as usize
                && random.bytes().all(|byte| BASE32.contains(&byte))
        };
        let first = id(1_700_000_000_000);
        let later = id(1_700_000_000_001);
        assert!(shape(&first) && shape(&later), "{first} {later}");
        assert_ne!(first, id(1_700_000_000_000));
        assert!(first < later, "ids sort by time");
        assert!(id(5) < later && id(0).starts_with("0000000000000-"));

        let request = request_id();
        assert_eq!(request.len(), 1 + TOKEN_CHARS as usize);
        assert!(request.starts_with('r'));
        assert!(request[1..].bytes().all(|byte| BASE32.contains(&byte)));
        assert_ne!(request, request_id());
        assert!(valid_request_id(&request));
        // The doc example, every alphabet character, and no other digit.
        assert!(valid_request_id("rabcdef2345"));
        for byte in b"abcdefghijklmnopqrstuvwxyz234567" {
            let id = format!(
                "r{}{}",
                char::from(*byte),
                "a".repeat(TOKEN_CHARS as usize - 1)
            );
            assert!(valid_request_id(&id), "{id}");
        }
        for byte in b"0189" {
            let id = format!(
                "r{}{}",
                char::from(*byte),
                "a".repeat(TOKEN_CHARS as usize - 1)
            );
            assert!(!valid_request_id(&id), "{id}");
        }
        for other in [
            "",
            "r",
            "m4k7f3a2q9",
            "rM4k7f3a2q9",
            "r with space",
            "ré",
            "rabcdef234",
            "rabcdef23456",
        ] {
            assert!(!valid_request_id(other), "{other:?}");
        }
    }

    /// Every kind; a new one belongs here too.
    const KINDS: &[Kind] = &[
        Kind::CliCall,
        Kind::ServerRequest,
        Kind::MailCreateThread,
        Kind::MailPost,
        Kind::MailMarkSeen,
        Kind::MailListThreads,
        Kind::MailReadThread,
        Kind::MailClose,
        Kind::TaskCreate,
        Kind::TaskSet,
        Kind::TaskApprove,
        Kind::TaskScope,
        Kind::TaskTransition,
        Kind::TaskDone,
        Kind::TaskComment,
        Kind::TaskLink,
    ];

    /// `data` in the shape of its kind. The match is exhaustive, so a new
    /// kind must add its sample.
    fn sample(kind: Kind) -> Data {
        match kind {
            Kind::CliCall => Data::CliCall(CliCall {
                argv: vec!["msg".into(), "inbox".into()],
                exit: 0,
                version: "0.5.2".into(),
                cwd: "/p".into(),
                stdin_chars: None,
            }),
            Kind::ServerRequest => Data::ServerRequest(ServerRequest {
                method: "GET".into(),
                path: "/mail/inbox".into(),
                status: 200,
                body_bytes: None,
            }),
            Kind::MailCreateThread => Data::MailCreateThread(MailCreateThread {
                thread: "tabcde".into(),
                message: "mabc12".into(),
                kind: MessageKind::Prompt,
                body_chars: 12,
                to: "coder".into(),
                subject_chars: 6,
            }),
            Kind::MailPost => Data::MailPost(MailPost {
                thread: "tabcde".into(),
                message: "mxyz01".into(),
                kind: MessageKind::Report,
                body_chars: 4,
                to: "orch".into(),
                reply_to: None,
                added: Vec::new(),
            }),
            Kind::MailMarkSeen => Data::MailMarkSeen(MailMarkSeen {
                thread: "tabcde".into(),
                through: 1_700_000_000_000,
            }),
            Kind::MailListThreads => {
                Data::MailListThreads(MailListThreads { threads: 3 })
            }
            Kind::MailReadThread => Data::MailReadThread(MailReadThread {
                thread: "tabcde".into(),
                messages: 2,
            }),
            Kind::MailClose => Data::MailClose(MailClose {
                thread: "tabcde".into(),
            }),
            Kind::TaskCreate => Data::TaskCreate(TaskCreate {
                task: "k7f3".into(),
                title_chars: 12,
            }),
            Kind::TaskSet => Data::TaskSet(TaskSet {
                task: "k7f3".into(),
                version: 2,
                fields: vec!["plan".into()],
            }),
            Kind::TaskApprove => Data::TaskApprove(TaskApprove {
                task: "k7f3".into(),
                version: 2,
            }),
            Kind::TaskScope => Data::TaskScope(TaskScope {
                task: "k7f3".into(),
                version: 3,
                add: 2,
                remove: 1,
                reason_chars: 18,
            }),
            Kind::TaskTransition => Data::TaskTransition(TaskTransition {
                task: "k7f3".into(),
                version: 3,
                from: "ready".into(),
                to: "in-progress/implement".into(),
            }),
            Kind::TaskDone => Data::TaskDone(TaskDone {
                task: "k7f3".into(),
                version: 4,
                from: "approval".into(),
            }),
            Kind::TaskComment => Data::TaskComment(TaskComment {
                task: "k7f3".into(),
                comment: EventKind::Report,
                body_chars: 40,
            }),
            Kind::TaskLink => Data::TaskLink(TaskLink {
                task: "k7f3".into(),
                version: 4,
                link: LinkKind::Blocks,
                other: "m2q9".into(),
                removed: false,
            }),
        }
    }

    #[test]
    fn every_kind_reads_back_as_itself() {
        for kind in KINDS {
            let data = sample(*kind);
            let event =
                Envelope::new(1_700_000_000_000, Source::Server, data.clone());
            let line = serde_json::to_string(&event).unwrap();
            let back: Envelope = serde_json::from_str(&line).unwrap();
            assert_eq!((back.kind, back.data), (*kind, data), "{line}");
            // The dotted name is spelled once in JSON and once in `as_str`.
            assert_eq!(serde_json::to_value(event.kind).unwrap(), kind.as_str());
        }
    }

    #[test]
    fn server_data_holds_sizes_and_ids_only() {
        let request = ServerRequest {
            method: "POST".into(),
            path: "/mail/send".into(),
            status: 422,
            body_bytes: Some(41),
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({"method": "POST", "path": "/mail/send", "status": 422, "body_bytes": 41})
        );
        // No body: no field.
        let bare: ServerRequest = serde_json::from_value(json!({
            "method": "GET", "path": "/status", "status": 200
        }))
        .unwrap();
        assert!(bare.body_bytes.is_none());

        let mut post = sample(Kind::MailPost);
        let Data::MailPost(post) = &mut post else {
            unreachable!("a post")
        };
        post.reply_to = Some("mabc12".into());
        post.added.push("tester".into());
        assert_eq!(
            serde_json::to_value(&post).unwrap(),
            json!({
                "thread": "tabcde", "message": "mxyz01", "kind": "report",
                "body_chars": 4, "to": "orch", "reply_to": "mabc12", "added": ["tester"],
            })
        );
    }

    #[test]
    fn envelopes_round_trip_and_skip_what_is_absent() {
        let data = Data::CliCall(CliCall {
            argv: vec!["task".into(), "list".into()],
            exit: 0,
            version: "0.5.2".into(),
            cwd: "/p".into(),
            stdin_chars: None,
        });
        let event = Envelope {
            actor: "orch".into(),
            session: "orch".into(),
            project: Some(Project {
                id: "0123456789abcdef".into(),
                name: "project".into(),
            }),
            request: "rabcdef2345".into(),
            ms: 12,
            summary: "task list".into(),
            ..Envelope::new(1_700_000_000_123, Source::Cli, data)
        };
        let line = serde_json::to_string(&event).unwrap();
        let tail = concat!(
            r#"","at":"2023-11-14T22:13:20.123Z","v":1,"source":"cli","#,
            r#""kind":"cli.call","actor":"orch","session":"orch","#,
            r#""project":{"id":"0123456789abcdef","name":"project"},"#,
            r#""request":"rabcdef2345","outcome":"ok","ms":12,"summary":"task list","#,
            r#""data":{"argv":["task","list"],"exit":0,"version":"0.5.2","cwd":"/p"}}"#,
        );
        assert!(line.starts_with(r#"{"id":"1700000000123-"#), "{line}");
        assert!(
            line.ends_with(tail) && line.len() == tail.len() + 31,
            "{line}"
        );
        assert_eq!(serde_json::from_str::<Envelope>(&line).unwrap(), event);

        // A refusal carries its code; the kind follows the data.
        let data = Data::CliCall(CliCall {
            argv: Vec::new(),
            exit: 1,
            version: "0".into(),
            cwd: "/p".into(),
            stdin_chars: Some(3),
        });
        let mut refused = Envelope::new(1, Source::Server, data);
        refused.outcome = Outcome::Refused;
        refused.error_code = Some("usage".into());
        let json = serde_json::to_value(&refused).unwrap();
        assert!(json["id"].as_str().unwrap().starts_with("0000000000001-"));
        assert_eq!(json["at"], "1970-01-01T00:00:00.001Z");
        assert_eq!(json["source"], "server");
        assert_eq!(json["outcome"], "refused");
        assert_eq!(json["error_code"], "usage");
        assert_eq!(json["data"]["stdin_chars"], 3);
        assert!(json.get("project").is_none(), "{json}");
    }

    #[test]
    fn a_line_from_before_the_envelope_is_not_an_event() {
        let legacy = json!({
            "source": "cli", "ts_ms": 1, "ms": 2, "version": "0", "session": "s",
            "cwd": "/p", "argv": ["task"], "exit": 0,
        });
        let error = serde_json::from_value::<Envelope>(legacy).unwrap_err();
        assert!(error.to_string().contains("missing field"), "{error}");
    }
}

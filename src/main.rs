use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

mod calllog;
mod check;
mod config;
mod diag;
mod events;
mod fmt;
mod init;
mod issue;
mod list;
mod lock;
mod md;
mod msg;
mod output;
mod quality;
mod scan;
mod service;
mod skill;
mod stats;
mod status;
mod task;
mod track;
mod trust;
mod tui;
mod vcs;
#[cfg(feature = "herdr")]
mod ws;

use output::Format;

#[derive(thiserror::Error, Debug)]
enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Config(String),
    #[error("{0}")]
    Output(String),
    #[error("{0}")]
    Usage(String),
    #[error("{0}")]
    Diagnostic(#[from] diag::Diagnostic),
    #[error("check failed: {0} error(s)")]
    CheckFailed(usize),
    /// specdev-server is unreachable or answered with an error.
    #[error("{0}")]
    Service(String),
    /// A health report was printed and at least one component is down.
    #[error("health check failed")]
    Unhealthy,
    /// herdr is unreachable or answered with an error (`specdev ws`).
    #[cfg(feature = "herdr")]
    #[error("{0}")]
    Herdr(String),
}

#[derive(Parser)]
#[command(
    name = "specdev",
    version,
    about = "Specification-driven development toolkit"
)]
struct Cli {
    /// Output format
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug, PartialEq)]
enum Commands {
    /// Scaffold specs/ directory with core spec files, then offer to trust
    /// this git root for specdev-server (~/.specdev/trusted.toml)
    Init {
        /// Trust this directory for specdev-server without asking
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Scan specs/ for unresolved ^^^ markers
    Scan,
    /// Show spec directory health and status
    Status,
    /// Normalize spec Markdown: unwrap paragraphs, `-` bullets, blank lines around headings
    Fmt {
        /// Files to format; must be inside the default set (specs/*.md and open task files)
        files: Vec<PathBuf>,
        /// Report files that would change without writing; exit 1 if any
        #[arg(long)]
        check: bool,
    },
    /// Validate task files, their logs, the task index, scope, and spec rules
    Check {
        /// Check only staged files against the scope, as warnings (pre-commit)
        #[arg(long)]
        staged: bool,
        /// List every size warning instead of summarizing those for unchanged files
        #[arg(long)]
        verbose: bool,
    },
    /// List spec files; use --stats for a structural breakdown
    List {
        /// Show per-file heading/checkbox/word stats instead of the simple list
        #[arg(long)]
        stats: bool,
    },
    /// Interactive spec viewer: browse specs, tasks, and tracks, and add
    /// one-line ^^^ remarks on a block
    Tui,
    /// Per-function code stats for Rust sources (complexity, nesting, length),
    /// parsed and cached by specdev-server
    Stats {
        /// Files or directories inside the project, relative to the current
        /// directory (default: the current directory); directories are
        /// walked for .rs files
        paths: Vec<PathBuf>,
    },
    /// Manage the specdev agent skill
    Skill {
        #[command(subcommand)]
        command: SkillCommands,
    },
    /// Manage task files in specs/tasks/
    Task {
        #[command(subcommand)]
        command: TaskCommands,
    },
    /// Manage tasks stored by specdev-server
    Issue {
        #[command(flatten)]
        agent: issue::As,
        #[command(subcommand)]
        command: issue::IssueCommands,
    },
    /// Manage tracks (continuous tasks) in specs/tracks/
    Track {
        #[command(subcommand)]
        command: TrackCommands,
    },
    /// Talk to the local specdev-server
    Service {
        #[command(subcommand)]
        command: ServiceCommands,
    },
    /// Advisory decision from hosted Jev via specdev-server: a JSON request on stdin
    /// ({"state": "...", "questions": {...}}), probabilities on stdout
    Decide,
    /// Exchange messages with other agents through the task store; threads are the mailboxes
    Msg {
        #[command(flatten)]
        agent: msg::As,
        #[command(subcommand)]
        command: msg::MsgCommands,
    },
    /// Telemetry events in the task store; the JSONL logs in ~/.specdev/ are the source
    Events {
        #[command(subcommand)]
        command: events::EventsCommands,
    },
    /// The herdr workspace described by .ws.ron
    #[cfg(feature = "herdr")]
    Ws {
        #[command(subcommand)]
        command: ws::WsCommands,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum ServiceCommands {
    /// Start specdev-server in the background; logs go to ~/.specdev/logs/server.log
    Start,
    /// Stop the running specdev-server
    Stop,
    /// Server version, decider state, queue, and this directory's project
    Status,
    /// Check the server and its remote store; exits non-zero if either is down
    Health,
}

#[derive(Subcommand, Debug, PartialEq)]
enum TrackCommands {
    /// Create specs/tracks/<slug>.md from the track template
    New {
        /// Lowercase words joined by dashes, e.g. socket-service
        slug: String,
    },
    /// List open tracks with their current unit and last checkpoint
    List,
    /// Show a track: goal, current unit, acceptance, and recent checkpoints
    Show {
        /// Track slug (the file name without .md)
        slug: String,
    },
    /// Record a checkpoint: a dated line in the track and a CHANGELOG entry
    Checkpoint {
        /// Track slug (the file name without .md)
        slug: String,
        /// What landed, in one line
        summary: String,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum TaskCommands {
    /// Create a draft task file from the specdev.toml task definition
    New {
        /// Lowercase words joined by dashes, e.g. status-freshness
        slug: String,
    },
    /// List open tasks in queue order (done tasks excluded)
    List,
    /// Show a task: state, plan progress, log, and the next step
    Show {
        /// Task id, sequence number, or slug
        id: String,
    },
    /// Regenerate specs/tasks/_index.md
    Index,
    /// Move a task to its next status/stage, or to one named with --to
    Advance {
        /// Task id, sequence number, or slug
        id: String,
        /// Target: draft, ready, approval, or a stage (implement, verify, review, fix).
        /// A later stage is walked to step by step, checking every gate (never out of draft)
        #[arg(long)]
        to: Option<String>,
    },
    /// Block a task; the human decides where it goes next
    Block {
        /// Task id, sequence number, or slug
        id: String,
        /// Why the task can't proceed
        #[arg(long)]
        reason: String,
    },
    /// Record the human's approval of a draft (required before advance to ready)
    Approve {
        /// Task id, sequence number, or slug
        id: String,
        /// The human's words, quoted
        #[arg(long)]
        note: Option<String>,
    },
    /// Set a plain frontmatter field: source, depends, or a configured extra field
    Set {
        /// Task id, sequence number, or slug
        id: String,
        field: String,
        /// New value; "" clears. depends takes comma-separated task ids
        value: String,
    },
    /// Finish accepted tasks: log them, move them to done/, add CHANGELOG entries.
    /// With --approval, a ready or in-progress task first walks to approval, every gate checked
    Done {
        /// Task ids, sequence numbers, or slugs; all are checked before any is closed
        #[arg(required = true)]
        ids: Vec<String>,
        /// The user's acceptance in their words, recorded in each task's log
        #[arg(long)]
        approval: Option<String>,
        /// Show what would be closed, or why not, without writing anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Close tasks that won't be done: log the reason, move them to done/; no CHANGELOG entry
    Drop {
        /// Task ids, sequence numbers, or slugs; all are checked before any is dropped
        #[arg(required = true)]
        ids: Vec<String>,
        /// Why the task won't be done (e.g. "superseded by 0073"), recorded in each task's log
        #[arg(long)]
        reason: String,
        /// Show what would be dropped, or why not, without writing anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Add or remove a scope entry; every change is logged
    Scope {
        /// Task id, sequence number, or slug
        id: String,
        #[command(subcommand)]
        action: ScopeAction,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum ScopeAction {
    /// Add files or globs to the task's scope
    Add {
        #[arg(required = true)]
        paths: Vec<String>,
        /// Why the task needs it
        #[arg(long)]
        reason: String,
    },
    /// Remove a scope entry
    Rm {
        path: String,
        /// Why the entry is dropped (optional)
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum SkillCommands {
    /// Install the specdev skill to an agents skills directory
    Install {
        /// Install locally to .agents/skills/ instead of globally
        #[arg(long)]
        local: bool,
    },
    /// Check whether the installed skill is up to date, stale, or modified
    Check,
    /// Update the bundled skills in every scope where any is installed; skip
    /// the other scopes
    Update,
}

fn main() {
    let call = calllog::Call::start();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            call.finish_clap(&err);
            err.exit();
        }
    };
    let format = cli.format;
    // The name a `msg` or `issue` command runs as: the call log's actor.
    let actor = match &cli.command {
        Commands::Msg { agent, .. } => agent.name.clone(),
        Commands::Issue { agent, .. } => agent.name.clone(),
        _ => None,
    };
    let result = match cli.command {
        Commands::Init { yes } => {
            output::require_text("init", format).and_then(|()| init::run(yes))
        }
        Commands::Scan => scan::run(Path::new(""), format),
        Commands::Status => status::run(Path::new(""), format),
        Commands::Check { staged, verbose } => {
            check::run(Path::new(""), staged, verbose, format)
        }
        Commands::Fmt { files, check } => {
            let root = Path::new("");
            let lock = if check {
                Ok(None)
            } else {
                lock::ProjectLock::acquire(root)
            };
            lock.and_then(|_lock| fmt::run(root, &files, check, format))
        }
        Commands::List { stats } => list::run(stats, format),
        Commands::Tui => output::require_text("tui", format)
            .and_then(|()| tui::run(Path::new(""))),
        Commands::Stats { paths } => stats::run(Path::new(""), &paths, format),
        Commands::Skill { command } => output::require_text("skill", format)
            .and_then(|()| match command {
                SkillCommands::Install { local } => skill::install(local),
                SkillCommands::Check => skill::check(),
                SkillCommands::Update => skill::update(),
            }),
        Commands::Task { command } => run_task(command, format),
        Commands::Issue { agent, command } => {
            issue::run(command, agent.name.as_deref(), format)
        }
        Commands::Track { command } => run_track(command, format),
        Commands::Service { command } => match command {
            ServiceCommands::Start => service::start(format),
            ServiceCommands::Stop => service::stop(format),
            ServiceCommands::Status => service::status(format),
            ServiceCommands::Health => service::health(format),
        },
        Commands::Decide => service::decide(format),
        Commands::Msg { agent, command } => {
            msg::run(command, agent.name.as_deref(), format)
        }
        Commands::Events { command } => events::run(command, format),
        #[cfg(feature = "herdr")]
        Commands::Ws { command } => ws::run(command, format),
    };
    call.finish(actor.as_deref(), result.as_ref().err());
    if let Err(e) = result {
        if !matches!(e, Error::Unhealthy) {
            if let Some(line) = issue::conflict_line(&e) {
                eprintln!("{line}");
            } else {
                eprintln!("error: {e}");
            }
        }
        std::process::exit(1);
    }
}

fn run_task(command: TaskCommands, format: Format) -> Result<(), Error> {
    let root = Path::new("");
    // Commands that write hold the project lock for their whole
    // read-modify-write; see `lock.rs`.
    let writes = !matches!(
        command,
        TaskCommands::List
            | TaskCommands::Show { .. }
            | TaskCommands::Done { dry_run: true, .. }
            | TaskCommands::Drop { dry_run: true, .. }
    );
    let _lock = if writes {
        lock::ProjectLock::acquire(root)?
    } else {
        None
    };
    match command {
        TaskCommands::New { slug } => task::cmd::new(root, &slug, format),
        TaskCommands::List => task::cmd::list(root, format),
        TaskCommands::Show { id } => task::cmd::show(root, &id, format),
        TaskCommands::Index => task::cmd::index(root, format),
        TaskCommands::Done {
            ids,
            approval,
            dry_run,
        } => task::done::done(root, &ids, approval.as_deref(), dry_run, format),
        TaskCommands::Drop {
            ids,
            reason,
            dry_run,
        } => task::drop::drop(root, &ids, &reason, dry_run, format),
        TaskCommands::Advance { id, to } => {
            task::state::advance(root, &id, to.as_deref(), format)
        }
        TaskCommands::Block { id, reason } => {
            task::state::block(root, &id, &reason, format)
        }
        TaskCommands::Approve { id, note } => {
            task::state::approve(root, &id, note.as_deref(), format)
        }
        TaskCommands::Set { id, field, value } => {
            task::state::set(root, &id, &field, &value, format)
        }
        TaskCommands::Scope { id, action } => match action {
            ScopeAction::Add { paths, reason } => {
                task::state::scope_add(root, &id, &paths, &reason, format)
            }
            ScopeAction::Rm { path, reason } => {
                task::state::scope_rm(root, &id, &path, reason.as_deref(), format)
            }
        },
    }
}

fn run_track(command: TrackCommands, format: Format) -> Result<(), Error> {
    let root = Path::new("");
    let writes = matches!(
        command,
        TrackCommands::New { .. } | TrackCommands::Checkpoint { .. }
    );
    let _lock = if writes {
        lock::ProjectLock::acquire(root)?
    } else {
        None
    };
    match command {
        TrackCommands::New { slug } => track::cmd::new(root, &slug, format),
        TrackCommands::List => track::cmd::list(root, format),
        TrackCommands::Show { slug } => track::cmd::show(root, &slug, format),
        TrackCommands::Checkpoint { slug, summary } => {
            track::cmd::checkpoint(root, &slug, &summary, format)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn cli(args: &[&str]) -> Result<Commands, clap::error::Error> {
        let mut full = vec!["specdev"];
        full.extend_from_slice(args);
        Ok(Cli::try_parse_from(full)?.command)
    }

    #[test]
    fn parses_init() {
        assert!(matches!(
            cli(&["init"]).unwrap(),
            Commands::Init { yes: false }
        ));
        assert!(matches!(
            cli(&["init", "-y"]).unwrap(),
            Commands::Init { yes: true }
        ));
    }

    #[test]
    fn parses_scan() {
        assert!(matches!(cli(&["scan"]).unwrap(), Commands::Scan));
    }

    #[test]
    fn parses_status() {
        assert!(matches!(cli(&["status"]).unwrap(), Commands::Status));
    }

    #[test]
    fn parses_check() {
        assert_eq!(
            cli(&["check"]).unwrap(),
            Commands::Check {
                staged: false,
                verbose: false
            }
        );
        assert_eq!(
            cli(&["check", "--staged", "--verbose"]).unwrap(),
            Commands::Check {
                staged: true,
                verbose: true
            }
        );
    }

    #[test]
    fn parses_fmt() {
        assert_eq!(
            cli(&["fmt"]).unwrap(),
            Commands::Fmt {
                files: vec![],
                check: false
            }
        );
        assert_eq!(
            cli(&["fmt", "--check", "specs/a.md", "specs/b.md"]).unwrap(),
            Commands::Fmt {
                files: vec!["specs/a.md".into(), "specs/b.md".into()],
                check: true
            }
        );
    }

    #[test]
    fn parses_task_state_commands() {
        let task = |args: &[&str]| match cli(args).unwrap() {
            Commands::Task { command } => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            task(&["task", "advance", "3", "--to", "fix"]),
            TaskCommands::Advance {
                id: "3".into(),
                to: Some("fix".into())
            }
        );
        assert_eq!(
            task(&[
                "task", "scope", "3", "add", "src/a.rs", "src/b.rs", "--reason",
                "r"
            ]),
            TaskCommands::Scope {
                id: "3".into(),
                action: ScopeAction::Add {
                    paths: vec!["src/a.rs".into(), "src/b.rs".into()],
                    reason: "r".into()
                }
            }
        );
        assert!(cli(&["task", "scope", "3", "add", "--reason", "r"]).is_err());
        assert_eq!(
            task(&["task", "scope", "3", "rm", "src/a.rs"]),
            TaskCommands::Scope {
                id: "3".into(),
                action: ScopeAction::Rm {
                    path: "src/a.rs".into(),
                    reason: None
                }
            }
        );
        assert_eq!(
            task(&[
                "task",
                "scope",
                "3",
                "rm",
                "src/a.rs",
                "--reason",
                "not needed"
            ]),
            TaskCommands::Scope {
                id: "3".into(),
                action: ScopeAction::Rm {
                    path: "src/a.rs".into(),
                    reason: Some("not needed".into())
                }
            }
        );
        assert_eq!(
            task(&["task", "set", "3", "source", ""]),
            TaskCommands::Set {
                id: "3".into(),
                field: "source".into(),
                value: String::new()
            }
        );
        assert!(
            cli(&["task", "block", "3"]).is_err(),
            "--reason is required"
        );
        assert_eq!(
            task(&["task", "done", "3", "5", "--approval", "looks good"]),
            TaskCommands::Done {
                ids: vec!["3".into(), "5".into()],
                approval: Some("looks good".into()),
                dry_run: false
            }
        );
        assert!(cli(&["task", "done"]).is_err(), "an id is required");
        assert_eq!(
            task(&["task", "drop", "3", "5", "--reason", "superseded by 0007"]),
            TaskCommands::Drop {
                ids: vec!["3".into(), "5".into()],
                reason: "superseded by 0007".into(),
                dry_run: false
            }
        );
        assert!(cli(&["task", "drop", "3"]).is_err(), "--reason is required");
    }

    #[test]
    fn parses_track_commands() {
        let track = |args: &[&str]| match cli(args).unwrap() {
            Commands::Track { command } => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(track(&["track", "list"]), TrackCommands::List);
        assert_eq!(
            track(&["track", "checkpoint", "svc", "unit one landed"]),
            TrackCommands::Checkpoint {
                slug: "svc".into(),
                summary: "unit one landed".into()
            }
        );
        assert!(
            cli(&["track", "checkpoint", "svc"]).is_err(),
            "summary needed"
        );
    }

    #[test]
    fn parses_service_health() {
        assert_eq!(
            cli(&["service", "health"]).unwrap(),
            Commands::Service {
                command: ServiceCommands::Health
            }
        );
    }

    #[test]
    fn parses_msg_commands() {
        use crate::msg::Kind;

        let send = Commands::Msg {
            agent: msg::As {
                name: Some("orch".into()),
            },
            command: msg::MsgCommands::Send {
                to: "coder".into(),
                thread: None,
                subject: Some("Unit 2".into()),
                task: Some("task-store/2".into()),
                kind: Kind::Prompt,
                body: Some("go".into()),
            },
        };
        assert_eq!(
            cli(&[
                "msg",
                "send",
                "--as",
                "orch",
                "--to",
                "coder",
                "--subject",
                "Unit 2",
                "--task",
                "task-store/2",
                "--body",
                "go"
            ])
            .unwrap(),
            send
        );
        // `--as` goes before or after the subcommand.
        assert_eq!(
            cli(&[
                "msg",
                "send",
                "--to",
                "coder",
                "--as",
                "orch",
                "--subject",
                "s"
            ])
            .unwrap(),
            Commands::Msg {
                agent: msg::As {
                    name: Some("orch".into()),
                },
                command: msg::MsgCommands::Send {
                    to: "coder".into(),
                    thread: None,
                    subject: Some("s".into()),
                    task: None,
                    kind: Kind::Prompt,
                    body: None,
                },
            }
        );
        for bad in [
            vec!["msg", "send", "--to", "coder"],
            vec!["msg", "send", "--subject", "s"],
            vec![
                "msg",
                "send",
                "--to",
                "coder",
                "--thread",
                "tabcde",
                "--subject",
                "s",
            ],
            vec!["msg", "send", "--to", "coder", "--task", "task-store/2"],
            vec!["msg", "send", "--subject", "s", "--kind", "shout"],
            vec!["msg", "reply"],
            vec!["msg", "show", "--wait", "3"],
        ] {
            assert!(cli(&bad).is_err(), "{bad:?}");
        }
        let inbox = Commands::Msg {
            agent: msg::As { name: None },
            command: msg::MsgCommands::Inbox { wait: 600 },
        };
        assert_eq!(cli(&["msg", "inbox", "--wait", "600"]).unwrap(), inbox);
        // `--wait` is the inbox's own flag; `--as` is the only shared one.
        assert!(cli(&["msg", "--wait", "600", "inbox"]).is_err());
        let thread = |args: &[&str]| match cli(args).unwrap() {
            Commands::Msg { command, .. } => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            thread(&["msg", "reply", "mxyz01", "--kind", "answer"]),
            msg::MsgCommands::Reply {
                id: "mxyz01".into(),
                kind: Kind::Answer,
                body: None,
            }
        );
        assert_eq!(
            thread(&["msg", "thread", "tabcde", "--last", "5"]),
            msg::MsgCommands::Thread {
                id: "tabcde".into(),
                last: Some(5),
            }
        );
        assert!(matches!(
            thread(&["msg", "show", "mxyz01"]),
            msg::MsgCommands::Show { .. }
        ));
        assert!(matches!(
            thread(&["msg", "close", "tabcde"]),
            msg::MsgCommands::Close { .. }
        ));
        assert!(cli(&["msg", "inbox", "--wait", "-1"]).is_err());
    }

    #[test]
    fn parses_events_commands() {
        assert_eq!(
            cli(&["events", "reindex"]).unwrap(),
            Commands::Events {
                command: events::EventsCommands::Reindex
            }
        );
        assert!(cli(&["events"]).is_err(), "a subcommand is needed");
        assert!(cli(&["events", "stats"]).is_err(), "only reindex exists");
    }

    #[test]
    fn parses_list_default() {
        assert_eq!(cli(&["list"]).unwrap(), Commands::List { stats: false });
    }

    #[test]
    fn parses_list_stats_flag() {
        assert_eq!(
            cli(&["list", "--stats"]).unwrap(),
            Commands::List { stats: true }
        );
    }

    #[test]
    fn parses_skill_install_global() {
        assert_eq!(
            cli(&["skill", "install"]).unwrap(),
            Commands::Skill {
                command: SkillCommands::Install { local: false }
            }
        );
    }

    #[test]
    fn parses_skill_install_local() {
        assert_eq!(
            cli(&["skill", "install", "--local"]).unwrap(),
            Commands::Skill {
                command: SkillCommands::Install { local: true }
            }
        );
    }

    #[test]
    fn parses_skill_check() {
        assert_eq!(
            cli(&["skill", "check"]).unwrap(),
            Commands::Skill {
                command: SkillCommands::Check
            }
        );
    }

    #[test]
    fn parses_skill_update() {
        assert_eq!(
            cli(&["skill", "update"]).unwrap(),
            Commands::Skill {
                command: SkillCommands::Update
            }
        );
        assert!(
            cli(&["skill", "update", "--local"]).is_err(),
            "update takes no scope flag: it finds the installed scopes"
        );
    }

    #[test]
    fn rejects_unknown_command() {
        assert!(cli(&["frobnicate"]).is_err());
    }

    #[test]
    fn rejects_unknown_flag() {
        assert!(cli(&["list", "--bogus"]).is_err());
    }

    #[test]
    fn rejects_no_subcommand() {
        assert!(cli(&[]).is_err());
    }
}

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

mod calllog;
mod changelog;
mod check;
mod config;
mod diag;
mod events;
mod fmt;
mod gate;
mod init;
mod list;
mod lock;
mod md;
mod msg;
mod output;
mod project;
mod quality;
mod scan;
mod scope;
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
    /// Set up specs/ and trust the project
    ///
    /// Scaffolds the specs/ directory with the core spec files, then offers to
    /// trust this git root for specdev-server (recorded in
    /// ~/.specdev/trusted.toml) so the store accepts its tasks. The folder
    /// names the project.
    Init {
        /// Trust this directory for specdev-server without asking
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// List unresolved ^^^ remarks in specs/
    Scan,
    /// Spec directory health at a glance
    Status,
    /// Normalize spec Markdown
    ///
    /// Unwraps hard-wrapped paragraphs, uses `-` for bullets, and puts blank
    /// lines around headings. Without files it formats every Markdown file
    /// under specs/ and the open tracks.
    Fmt {
        /// Files to format; must be inside the default set (Markdown under specs/ and open tracks)
        files: Vec<PathBuf>,
        /// Report files that would change without writing; exit 1 if any
        #[arg(long)]
        check: bool,
    },
    /// Validate specs, tracks, and formatting
    ///
    /// Checks spec and track structure, quality rules, Markdown formatting,
    /// and whether the installed skill is current. Errors exit non-zero;
    /// warnings don't.
    Check {
        /// List every size warning instead of summarizing those for unchanged files
        #[arg(long)]
        verbose: bool,
        /// Check only staged changes, as in a pre-commit hook
        #[arg(long)]
        staged: bool,
        /// Guard changes with this task's scope and baseline alone (id or slug), instead of every active task's
        #[arg(long, value_name = "ID")]
        task: Option<String>,
    },
    /// List spec files
    List {
        /// Show per-file heading/checkbox/word stats instead of the simple list
        #[arg(long)]
        stats: bool,
    },
    /// Interactive viewer for the operator
    ///
    /// Browse specs, tracks, and stored tasks; add one-line ^^^ remarks on a
    /// block, tick checkboxes, and approve drafts. Meant for the human, not
    /// for agents.
    Tui,
    /// Per-function code stats for Rust sources
    ///
    /// Complexity, nesting, and length for each function, parsed and cached
    /// by specdev-server.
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
    /// Manage stored tasks
    ///
    /// Tasks live in specdev-server's store: create, read, edit, tick, and move
    /// them through the pipeline (draft, ready, in progress, approval, done).
    #[command(name = "task", alias = "issue")]
    Task {
        #[command(flatten)]
        agent: task::As,
        #[command(subcommand)]
        command: task::TaskCommands,
    },
    /// Inspect and update stored projects
    Project {
        #[command(subcommand)]
        command: project::ProjectCommands,
    },
    /// Manage tracks in specs/tracks/
    ///
    /// A track is a continuous task: a goal worked unit by unit, with dated
    /// checkpoints.
    Track {
        #[command(subcommand)]
        command: TrackCommands,
    },
    /// Run and check the local specdev-server
    Service {
        #[command(subcommand)]
        command: ServiceCommands,
    },
    /// Ask the decision model for probabilities
    ///
    /// Reads a JSON request on stdin, {"state": "...", "questions": {...}},
    /// sends it through specdev-server to hosted Jev, and prints the
    /// probabilities per option. Advisory only.
    Decide,
    /// Messages between agents
    ///
    /// Messages go through the task store; each thread is a mailbox.
    Msg {
        #[command(flatten)]
        agent: msg::As,
        #[command(subcommand)]
        command: msg::MsgCommands,
    },
    /// Telemetry events
    ///
    /// Events are kept in the task store; the JSONL logs in ~/.specdev/ are
    /// their source.
    Events {
        #[command(subcommand)]
        command: events::EventsCommands,
    },
    /// The herdr workspace from .ws.ron
    #[cfg(feature = "herdr")]
    Ws {
        #[command(subcommand)]
        command: ws::WsCommands,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum ServiceCommands {
    /// Start specdev-server in the background
    ///
    /// Logs go to ~/.specdev/logs/server.log.
    Start,
    /// Stop the running specdev-server
    Stop,
    /// Stop the running specdev-server, then start it
    ///
    /// Run it after installing a new specdev-server: a running server keeps
    /// the old code until it restarts, and `service status` says so.
    Restart,
    /// Server version, decider state, queue, and this directory's project
    Status,
    /// Check the server and its remote store
    ///
    /// Exits non-zero if either is down.
    Health,
    /// Back up projects as portable JSON
    ///
    /// Exports the caller's project, every project with --all, or one
    /// stored project with --project.
    Export {
        /// Include every stored project instead of only the caller's
        #[arg(long)]
        all: bool,
        /// Export this stored project instead of the caller's
        #[arg(long, value_name = "SLUG", conflicts_with = "all")]
        project: Option<String>,
        /// Write the backup atomically to this file instead of stdout
        #[arg(short = 'o', long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Import a portable JSON backup from a file, or stdin with `-`
    ///
    /// A project the store already has is kept as it is and only its rows
    /// are imported, unless --replace is given.
    Import {
        /// Export file, or `-` for stdin
        file: PathBuf,
        /// Validate and report counts without writing any rows
        #[arg(long)]
        dry_run: bool,
        /// Overwrite records with the same keys instead of refusing a clash
        #[arg(long)]
        replace: bool,
    },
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
    /// Show a track
    ///
    /// Prints the goal, the current unit, its acceptance, and the recent
    /// checkpoints.
    Show {
        /// Track slug (the file name without .md)
        slug: String,
    },
    /// Record a track checkpoint
    ///
    /// Adds a dated line to the track and an entry to CHANGELOG.md.
    Checkpoint {
        /// Track slug (the file name without .md)
        slug: String,
        /// What landed, in one line
        summary: String,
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
    /// Update the installed skills
    ///
    /// Updates the bundled skills in every scope where any is installed and
    /// skips the other scopes.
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
    // The name a `msg` or `task` command runs as: the call log's actor.
    let actor = match &cli.command {
        Commands::Msg { agent, .. } => agent.name.clone(),
        Commands::Task { agent, .. } => agent.name.clone(),
        _ => None,
    };
    let result = match cli.command {
        Commands::Init { yes } => {
            output::require_text("init", format).and_then(|()| init::run(yes))
        }
        Commands::Scan => scan::run(Path::new(""), format),
        Commands::Status => status::run(Path::new(""), format),
        Commands::Check {
            verbose,
            staged,
            task,
        } => check::run(Path::new(""), staged, verbose, task.as_deref(), format),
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
        Commands::Task { agent, command } => {
            task::run(command, agent.name.as_deref(), format)
        }
        Commands::Project { command } => project::run(command, format),
        Commands::Track { command } => run_track(command, format),
        Commands::Service { command } => match command {
            ServiceCommands::Start => service::start(format),
            ServiceCommands::Stop => service::stop(format),
            ServiceCommands::Restart => service::restart(format),
            ServiceCommands::Status => service::status(format),
            ServiceCommands::Health => service::health(format),
            ServiceCommands::Export {
                all,
                project,
                output,
            } => {
                service::export(all, project.as_deref(), output.as_deref(), format)
            }
            ServiceCommands::Import {
                file,
                dry_run,
                replace,
            } => service::import(&file, dry_run, replace, format),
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
            if let Some(line) = task::conflict_line(&e) {
                eprintln!("{line}");
            } else {
                eprintln!("error: {e}");
            }
        }
        std::process::exit(1);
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
        assert_eq!(cli(&["init"]).unwrap(), Commands::Init { yes: false });
        assert_eq!(cli(&["init", "-y"]).unwrap(), Commands::Init { yes: true });
        assert_eq!(
            cli(&["init", "--yes"]).unwrap(),
            Commands::Init { yes: true }
        );
        // The folder names the project: there is no slug to set.
        for rejected in [
            vec!["init", "--slug", "stable-project"],
            vec!["init", "--slug=stable-project"],
        ] {
            assert!(cli(&rejected).is_err(), "{rejected:?}");
        }
    }

    #[test]
    fn parses_project_rename() {
        let project = |args: &[&str]| match cli(args).unwrap() {
            Commands::Project { command } => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            project(&["project", "rename", "alpha"]),
            project::ProjectCommands::Rename {
                old: "alpha".into(),
                new: None
            }
        );
        assert_eq!(
            project(&["project", "rename", "alpha", "beta"]),
            project::ProjectCommands::Rename {
                old: "alpha".into(),
                new: Some("beta".into())
            }
        );
        assert!(
            cli(&["project", "rename"]).is_err(),
            "the stored slug is needed"
        );
        assert!(
            cli(&["project", "rename", "alpha", "--yes"]).is_err(),
            "no flag answers the confirmation"
        );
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
                verbose: false,
                staged: false,
                task: None,
            }
        );
        assert_eq!(
            cli(&["check", "--verbose"]).unwrap(),
            Commands::Check {
                verbose: true,
                staged: false,
                task: None,
            }
        );
        assert_eq!(
            cli(&["check", "--staged"]).unwrap(),
            Commands::Check {
                verbose: false,
                staged: true,
                task: None,
            }
        );
        assert_eq!(
            cli(&["check", "--task", "ship-task-cli"]).unwrap(),
            Commands::Check {
                verbose: false,
                staged: false,
                task: Some("ship-task-cli".into()),
            }
        );
        assert!(cli(&["check", "--task"]).is_err(), "--task needs an id");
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
    fn parses_task_and_its_hidden_issue_alias() {
        assert!(matches!(
            cli(&["task", "list"]).unwrap(),
            Commands::Task {
                command: task::TaskCommands::List { .. },
                ..
            }
        ));
        assert!(matches!(
            cli(&["issue", "list"]).unwrap(),
            Commands::Task {
                command: task::TaskCommands::List { .. },
                ..
            }
        ));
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
    fn parses_service_export() {
        let export = |args: &[&str]| match cli(args).unwrap() {
            Commands::Service {
                command: command @ ServiceCommands::Export { .. },
            } => command,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            export(&["service", "export"]),
            ServiceCommands::Export {
                all: false,
                project: None,
                output: None,
            }
        );
        assert_eq!(
            export(&["service", "export", "--all", "-o", "backup.json"]),
            ServiceCommands::Export {
                all: true,
                project: None,
                output: Some("backup.json".into()),
            }
        );
        assert_eq!(
            export(&["service", "export", "--project", "beta"]),
            ServiceCommands::Export {
                all: false,
                project: Some("beta".into()),
                output: None,
            }
        );
        // Every project and one named project are different scopes.
        assert!(cli(&["service", "export", "--all", "--project", "beta"]).is_err());
    }

    #[test]
    fn parses_service_import() {
        assert_eq!(
            cli(&["service", "import", "backup.json"]).unwrap(),
            Commands::Service {
                command: ServiceCommands::Import {
                    file: "backup.json".into(),
                    dry_run: false,
                    replace: false,
                }
            }
        );
        assert_eq!(
            cli(&["service", "import", "-", "--dry-run", "--replace"]).unwrap(),
            Commands::Service {
                command: ServiceCommands::Import {
                    file: "-".into(),
                    dry_run: true,
                    replace: true,
                }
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

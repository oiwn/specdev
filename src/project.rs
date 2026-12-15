//! `specdev project`: inspect and update the project records kept by
//! `specdev-server`. Text stays one line per record; structured formats keep
//! the server's JSON shape. `rename` is the exception: it is a confirmed,
//! terminal-only step that prints what moved.

use std::io::{BufRead, Write};
use std::path::Path;
use std::str::FromStr;

use clap::Subcommand;
use serde::Serialize;
use specdev_api::project::{
    Project, ProjectList, ProjectPatch, ProjectRenamed, ProjectStatus,
    RenameProject, valid_slug,
};
use specdev_api::routes;

use crate::Error;
use crate::output::{self, Format, Report};
use crate::service::Client;

#[derive(Subcommand, Debug, PartialEq)]
pub enum ProjectCommands {
    /// List stored projects, one line each
    List,
    /// Show one stored project (default: the current project)
    Show {
        /// Project slug
        slug: Option<String>,
    },
    /// Update editable project metadata
    Set {
        /// Project slug (default: the current project)
        slug: Option<String>,
        /// New display name
        #[arg(long)]
        name: Option<String>,
        /// New description
        #[arg(long)]
        description: Option<String>,
        /// New lifecycle status
        #[arg(long, value_parser = parse_status)]
        status: Option<ProjectStatus>,
        /// New upstream remote; an empty value clears it
        #[arg(long, value_name = "REMOTE")]
        remote: Option<String>,
    },
    /// Rename a stored project after its folder was renamed
    ///
    /// Run it in the renamed folder. The stored project and every task,
    /// thread, and message of it move to the folder's new name in one
    /// transaction, after a y/N confirmation in the terminal; the command
    /// refuses without one and has no flag to skip the question.
    Rename {
        /// The project's stored slug (its folder's old name)
        old: String,
        /// The new slug (default: this folder's name)
        new: Option<String>,
    },
}

pub fn run(command: ProjectCommands, format: Format) -> Result<(), Error> {
    match command {
        ProjectCommands::List => list(format),
        ProjectCommands::Show { slug } => show(slug.as_deref(), format),
        ProjectCommands::Set {
            slug,
            name,
            description,
            status,
            remote,
        } => {
            let remote = remote.map(|remote| {
                if remote.is_empty() {
                    None
                } else {
                    Some(remote)
                }
            });
            let patch = ProjectPatch {
                name,
                description,
                status,
                remote,
            };
            if patch.name.is_none()
                && patch.description.is_none()
                && patch.status.is_none()
                && patch.remote.is_none()
            {
                return Err(Error::Usage(
                    "project set needs at least one field: --name, --description, --status, or --remote".into(),
                ));
            }
            set(slug.as_deref(), patch, format)
        }
        ProjectCommands::Rename { old, new } => {
            output::require_text("project rename", format)?;
            let (old, new) = rename_slugs(&old, new.as_deref())?;
            use std::io::IsTerminal;
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            let input: Option<&mut dyn BufRead> = if stdin.is_terminal() {
                Some(&mut lock)
            } else {
                None
            };
            rename(
                &Client::from_env()?,
                &crate::trust::project_root()?,
                &crate::trust::home(),
                &old,
                &new,
                input,
            )
        }
    }
}

pub fn parse_status(value: &str) -> Result<ProjectStatus, String> {
    value
        .parse()
        .map_err(|err: <ProjectStatus as FromStr>::Err| err.to_string())
}

fn list(format: Format) -> Result<(), Error> {
    let reply: ProjectList = Client::from_env()?.get(routes::PROJECTS)?;
    output::emit(&ListReport(reply), format)
}

fn show(slug: Option<&str>, format: Format) -> Result<(), Error> {
    let slug = resolve_slug(slug)?;
    let project: Project = Client::from_env()?.get(&project_path(&slug))?;
    output::emit(&ProjectReport(project), format)
}

fn set(
    slug: Option<&str>,
    patch: ProjectPatch,
    format: Format,
) -> Result<(), Error> {
    let slug = resolve_slug(slug)?;
    let project: Project = Client::from_env()?
        .post(&format!("{}/set", project_path(&slug)), &patch)?;
    output::emit(&ProjectReport(project), format)
}

/// Both slugs of a rename, checked before any request: `old` as given, `new`
/// as given or derived from this folder's name. A project cannot be renamed
/// onto its own name.
fn rename_slugs(old: &str, new: Option<&str>) -> Result<(String, String), Error> {
    let old = check_slug(old)?;
    let new = match new {
        Some(new) => check_slug(new)?,
        None => crate::trust::derived_slug(&crate::trust::project_root()?)?,
    };
    if old == new {
        return Err(Error::Usage(format!(
            "project {old} already has that name; nothing to rename"
        )));
    }
    Ok((old, new))
}

/// The one request `project rename` makes, twice: a dry run to show what
/// would move, then the rename itself. [`Client`] talks to the server.
trait Renames {
    fn rename(
        &self,
        old: &str,
        request: &RenameProject,
    ) -> Result<ProjectRenamed, Error>;
}

impl Renames for Client {
    fn rename(
        &self,
        old: &str,
        request: &RenameProject,
    ) -> Result<ProjectRenamed, Error> {
        self.post(&routes::PROJECT_RENAME.replace("{slug}", old), request)
    }
}

/// Ask what the server would move, confirm, move it, then make the trust
/// file in `home` follow the folder `root`. The question is read from
/// `input`; without one (no terminal) the command refuses after the dry run
/// and writes nothing, since it is for the user and has no `--yes`.
fn rename(
    api: &dyn Renames,
    root: &Path,
    home: &Path,
    old: &str,
    new: &str,
    input: Option<&mut dyn BufRead>,
) -> Result<(), Error> {
    let preview = api.rename(
        old,
        &RenameProject {
            to: new.into(),
            dry_run: true,
        },
    )?;
    print!("{} ", rename_question(&preview));
    std::io::stdout().flush()?;
    let Some(input) = input else {
        return Err(Error::Usage(
            "`project rename` needs a terminal to confirm the rename; nothing was renamed".into(),
        ));
    };
    if !crate::trust::answer_yes(input)? {
        println!("Not renamed.");
        return Ok(());
    }
    let renamed = api.rename(
        old,
        &RenameProject {
            to: new.into(),
            dry_run: false,
        },
    )?;
    println!("{}", rename_result(&renamed));
    crate::trust::renamed(root, home, old).map_err(|err| {
        Error::Config(format!(
            "the store was renamed, but {} was not updated to match: {err}; run `specdev init` in this folder",
            home.join(specdev_api::trust::TRUST_FILE).display()
        ))
    })
}

/// The question the user answers: what the dry run would move.
fn rename_question(preview: &ProjectRenamed) -> String {
    format!(
        "Rename project {} → {} ({}, {}, {})? [y/N]",
        preview.from,
        preview.to,
        count(preview.tasks, "task"),
        count(preview.threads, "thread"),
        count(preview.messages, "message")
    )
}

/// What the rename moved.
fn rename_result(renamed: &ProjectRenamed) -> String {
    format!(
        "Renamed {} → {}: {}, {}, {}, {}.",
        renamed.from,
        renamed.to,
        count(renamed.tasks, "task"),
        count(renamed.threads, "thread"),
        count(renamed.messages, "message"),
        count(renamed.cursors, "cursor")
    )
}

/// `1 task`, `2 tasks`, `0 tasks`.
fn count(n: u64, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// `init` shows the record only when a server socket is present. The read
/// creates the record on first use; an absent server leaves init local-only.
pub fn show_if_running(slug: &str) -> Result<(), Error> {
    if Client::from_env()?.socket().exists() {
        show(Some(slug), Format::Text)?;
    }
    Ok(())
}

fn resolve_slug(slug: Option<&str>) -> Result<String, Error> {
    match slug {
        Some(slug) => check_slug(slug),
        None => crate::trust::project_slug(&crate::trust::project_root()?),
    }
}

fn project_path(slug: &str) -> String {
    routes::PROJECT_RECORD.replace("{slug}", slug)
}

fn check_slug(slug: &str) -> Result<String, Error> {
    if valid_slug(slug) {
        Ok(slug.to_string())
    } else {
        Err(Error::Usage(format!(
            "invalid project slug {slug:?}; expected [a-z0-9-]{{1,32}} without edge hyphens"
        )))
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct ProjectReport(Project);

impl Report for ProjectReport {
    fn text(&self) -> String {
        project_line(&self.0)
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct ListReport(ProjectList);

impl Report for ListReport {
    fn text(&self) -> String {
        if self.0.projects.is_empty() {
            "no projects".into()
        } else {
            self.0
                .projects
                .iter()
                .map(project_line)
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}

fn project_line(project: &Project) -> String {
    format!("{} · {} · {}", project.slug, project.status, project.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tempfile::TempDir;

    fn project() -> Project {
        Project {
            slug: "specdev".into(),
            name: "Specdev".into(),
            description: "Stored metadata.".into(),
            status: ProjectStatus::Active,
            remote: None,
            created: 1,
            updated: 2,
        }
    }

    #[test]
    fn text_is_one_line_per_project_and_json_keeps_the_records() {
        let report = ProjectReport(project());
        assert_eq!(report.text(), "specdev · active · Specdev");
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::to_value(project()).unwrap()
        );

        let list = ListReport(ProjectList {
            projects: vec![project()],
        });
        assert_eq!(list.text(), "specdev · active · Specdev");
        assert_eq!(
            serde_json::to_value(list).unwrap(),
            serde_json::json!({"projects": [project()]})
        );
        assert_eq!(
            ListReport(ProjectList { projects: vec![] }).text(),
            "no projects"
        );
    }

    #[test]
    fn status_uses_the_api_vocabulary() {
        assert_eq!(parse_status("paused").unwrap(), ProjectStatus::Paused);
        assert!(parse_status("unknown").is_err());
    }

    #[test]
    fn slugs_are_checked_before_a_request() {
        assert_eq!(check_slug("a--b").unwrap(), "a--b");
        assert!(check_slug("Not_Valid").is_err());
    }

    /// A server that answers every rename with the same counts and keeps
    /// what it was asked.
    #[derive(Default)]
    struct FakeServer {
        asked: RefCell<Vec<(String, RenameProject)>>,
    }

    impl Renames for FakeServer {
        fn rename(
            &self,
            old: &str,
            request: &RenameProject,
        ) -> Result<ProjectRenamed, Error> {
            self.asked
                .borrow_mut()
                .push((old.to_string(), request.clone()));
            Ok(ProjectRenamed {
                from: old.to_string(),
                to: request.to.clone(),
                dry_run: request.dry_run,
                tasks: 3,
                threads: 1,
                messages: 2,
                cursors: 1,
            })
        }
    }

    /// A git root and a specdev home whose trust file still names the folder
    /// `alpha` as it was before it was renamed.
    fn renamed_folder() -> (TempDir, TempDir) {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join(".git")).unwrap();
        let home = TempDir::new().unwrap();
        std::fs::write(
            home.path().join("trusted.toml"),
            "[[root]]\npath = \"/gone/alpha\"\nslug = \"alpha\"\nadded = \"2026-11-02\"\n",
        )
        .unwrap();
        (root, home)
    }

    fn trust_file(home: &TempDir) -> String {
        std::fs::read_to_string(home.path().join("trusted.toml")).unwrap()
    }

    /// `(old slug, dry run)` per request, in order.
    fn asked(server: &FakeServer) -> Vec<(String, bool)> {
        server
            .asked
            .borrow()
            .iter()
            .map(|(old, request)| (old.clone(), request.dry_run))
            .collect()
    }

    #[test]
    fn a_yes_renames_then_makes_the_trust_file_follow() {
        let (root, home) = renamed_folder();
        let server = FakeServer::default();
        let mut yes: &[u8] = b"y\n";
        rename(
            &server,
            root.path(),
            home.path(),
            "alpha",
            "beta",
            Some(&mut yes),
        )
        .unwrap();
        assert_eq!(
            asked(&server),
            [("alpha".to_string(), true), ("alpha".to_string(), false)]
        );
        let requests = server.asked.borrow();
        assert_eq!(
            serde_json::to_value(&requests[0].1).unwrap(),
            serde_json::json!({"to": "beta", "dry_run": true})
        );
        assert_eq!(
            serde_json::to_value(&requests[1].1).unwrap(),
            serde_json::json!({"to": "beta", "dry_run": false})
        );
        let trusted =
            specdev_api::trust::load_trusted(&home.path().join("trusted.toml"))
                .unwrap();
        assert_eq!(trusted[0].path, root.path());
        assert_eq!(trusted[0].slug, None);
    }

    #[test]
    fn anything_but_yes_only_dry_runs() {
        for answer in ["n\n", "\n", ""] {
            let (root, home) = renamed_folder();
            let before = trust_file(&home);
            let server = FakeServer::default();
            let mut input: &[u8] = answer.as_bytes();
            rename(
                &server,
                root.path(),
                home.path(),
                "alpha",
                "beta",
                Some(&mut input),
            )
            .unwrap();
            assert_eq!(asked(&server), [("alpha".to_string(), true)], "{answer:?}");
            assert_eq!(trust_file(&home), before, "{answer:?}");
        }
    }

    #[test]
    fn no_terminal_refuses_without_a_write_request() {
        let (root, home) = renamed_folder();
        let before = trust_file(&home);
        let server = FakeServer::default();
        let error =
            rename(&server, root.path(), home.path(), "alpha", "beta", None)
                .unwrap_err()
                .to_string();
        assert!(error.contains("needs a terminal"), "{error}");
        assert_eq!(asked(&server), [("alpha".to_string(), true)]);
        assert_eq!(trust_file(&home), before);
    }

    #[test]
    fn rename_slugs_are_checked_before_a_request() {
        assert_eq!(
            rename_slugs("alpha", Some("beta")).unwrap(),
            ("alpha".to_string(), "beta".to_string())
        );
        for (old, new) in [("Not_Valid", Some("beta")), ("alpha", Some("Bad Slug"))]
        {
            let error = rename_slugs(old, new).unwrap_err().to_string();
            assert!(error.contains("invalid project slug"), "{error}");
        }
        let error = rename_slugs("alpha", Some("alpha"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("nothing to rename"), "{error}");
    }

    #[test]
    fn counts_are_pluralized() {
        let mut moved = ProjectRenamed {
            from: "alpha".into(),
            to: "beta".into(),
            dry_run: true,
            tasks: 1,
            threads: 1,
            messages: 1,
            cursors: 1,
        };
        assert_eq!(
            rename_question(&moved),
            "Rename project alpha → beta (1 task, 1 thread, 1 message)? [y/N]"
        );
        assert_eq!(
            rename_result(&moved),
            "Renamed alpha → beta: 1 task, 1 thread, 1 message, 1 cursor."
        );
        moved.tasks = 3;
        moved.threads = 2;
        moved.messages = 5;
        moved.cursors = 0;
        assert_eq!(
            rename_question(&moved),
            "Rename project alpha → beta (3 tasks, 2 threads, 5 messages)? [y/N]"
        );
        assert_eq!(
            rename_result(&moved),
            "Renamed alpha → beta: 3 tasks, 2 threads, 5 messages, 0 cursors."
        );
    }
}

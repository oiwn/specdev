//! `specdev project`: inspect and update the project records kept by
//! `specdev-server`. Text stays one line per record; structured formats keep
//! the server's JSON shape.

use std::str::FromStr;

use clap::Subcommand;
use serde::Serialize;
use specdev_api::project::{
    Project, ProjectList, ProjectPatch, ProjectStatus, valid_slug,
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
}

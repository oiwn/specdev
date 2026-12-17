//! Portable store backups: `specdev service export|import`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use specdev_api::export::{
    Export, ImportCounts, ImportRequest, ImportResponse, ProjectImport,
};
use specdev_api::project::valid_slug;
use specdev_api::routes;

use crate::Error;
use crate::lock::write_atomic;
use crate::output::{self, Format, Report};

use super::Client;

/// Cloud transfers can take minutes for a large store.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// `specdev service export`: the caller's project, one stored project named
/// with `--project`, or the whole store with `--all`. The CLI refuses the
/// two flags together.
pub fn export(
    all: bool,
    project: Option<&str>,
    file: Option<&Path>,
    format: Format,
) -> Result<(), Error> {
    let path = export_path(all, project)?;
    let document: Export = Client::from_env()?
        .with_timeout(TRANSFER_TIMEOUT)
        .get(&path)?;
    let json = serde_json::to_string_pretty(&document)
        .map_err(|err| Error::Output(err.to_string()))?;
    if let Some(path) = file {
        write_atomic(path, format!("{json}\n"))?;
    }
    output::emit(
        &ExportOutput {
            document,
            json,
            file: file.map(Path::to_path_buf),
        },
        format,
    )
}

/// `specdev service import`: restore a backup, optionally validating or
/// overwriting instead of refusing existing record keys.
pub fn import(
    file: &Path,
    dry_run: bool,
    replace: bool,
    format: Format,
) -> Result<(), Error> {
    let input = if file == Path::new("-") {
        let mut input = String::new();
        std::io::stdin().read_to_string(&mut input)?;
        input
    } else {
        fs::read_to_string(file)?
    };
    let export: Export = serde_json::from_str(&input).map_err(|err| {
        Error::Usage(format!(
            "{} is not an export document: {err}",
            file.display()
        ))
    })?;
    let response: ImportResponse =
        Client::from_env()?.with_timeout(TRANSFER_TIMEOUT).post(
            routes::IMPORT,
            &ImportRequest {
                export,
                dry_run,
                replace,
            },
        )?;
    output::emit(&ImportOutput(response), format)
}

/// The export route with its scope. A named project's slug is checked
/// before any request, then encoded as one query value.
fn export_path(all: bool, project: Option<&str>) -> Result<String, Error> {
    if let Some(slug) = project {
        let slug = check_slug(slug)?;
        Ok(format!("{}?project={}", routes::EXPORT, query_value(&slug)))
    } else if all {
        Ok(format!("{}?all=true", routes::EXPORT))
    } else {
        Ok(routes::EXPORT.to_string())
    }
}

/// A project slug as the CLI accepts it, refused before any request.
fn check_slug(slug: &str) -> Result<String, Error> {
    if valid_slug(slug) {
        Ok(slug.to_string())
    } else {
        Err(Error::Usage(format!(
            "invalid project slug {slug:?}; expected [a-z0-9-]{{1,32}} without edge hyphens"
        )))
    }
}

/// Percent-encode a query value, leaving only URL-unreserved bytes literal.
fn query_value(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// JSON and TOON keep the document itself. Text is the portable JSON when
/// writing to stdout, or the one-line summary when `-o` names a file.
#[derive(Serialize)]
struct ExportOutput {
    #[serde(flatten)]
    document: Export,
    #[serde(skip)]
    json: String,
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Report for ExportOutput {
    fn text(&self) -> String {
        match &self.file {
            Some(file) => format!(
                "exported {}: {} → {}",
                count(self.document.projects.len() as u64, "project"),
                export_counts(&self.document),
                file.display()
            ),
            None => self.json.clone(),
        }
    }
}

fn export_counts(document: &Export) -> String {
    let mut total = ImportCounts::default();
    for project in &document.projects {
        let counts = project.counts();
        total.task += counts.task;
        total.task_event += counts.task_event;
        total.task_link += counts.task_link;
        total.thread += counts.thread;
        total.message += counts.message;
        total.cursor += counts.cursor;
    }
    counts_text(total)
}

fn counts_text(counts: ImportCounts) -> String {
    [
        count(counts.task, "task"),
        count(counts.task_event, "event"),
        count(counts.task_link, "link"),
        count(counts.thread, "thread"),
        count(counts.message, "message"),
        count(counts.cursor, "cursor"),
    ]
    .join(", ")
}

fn count(n: u64, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// JSON and TOON keep the server's reply; text is one line per project.
#[derive(Serialize)]
#[serde(transparent)]
struct ImportOutput(ImportResponse);

impl Report for ImportOutput {
    fn text(&self) -> String {
        self.0
            .projects
            .iter()
            .map(project_line)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn project_line(project: &ProjectImport) -> String {
    let action = if project.written {
        "written"
    } else {
        "would be written"
    };
    let kept = if project.project_kept {
        "; existing project kept"
    } else {
        ""
    };
    format!(
        "{}: {} {action}{kept}",
        project.project,
        counts_text(project.counts)
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn empty_export() -> Export {
        Export {
            format: specdev_api::export::FORMAT,
            exported_at: 1,
            projects: Vec::new(),
        }
    }

    #[test]
    fn export_text_is_json_or_a_file_summary() {
        let document = empty_export();
        let json = serde_json::to_string_pretty(&document).unwrap();
        let stdout = ExportOutput {
            document: document.clone(),
            json: json.clone(),
            file: None,
        };
        assert_eq!(stdout.text(), json);
        let rendered = output::render(&stdout, Format::Json).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&rendered).unwrap(),
            json!(document.clone())
        );

        let file = ExportOutput {
            document,
            json,
            file: Some(PathBuf::from("backup.json")),
        };
        assert_eq!(
            file.text(),
            "exported 0 projects: 0 tasks, 0 events, 0 links, 0 threads, 0 messages, 0 cursors → backup.json"
        );
    }

    #[test]
    fn export_path_names_the_scope_and_checks_a_slug_before_the_request() {
        assert_eq!(export_path(false, None).unwrap(), "/export");
        assert_eq!(export_path(true, None).unwrap(), "/export?all=true");
        assert_eq!(
            export_path(false, Some("beta")).unwrap(),
            "/export?project=beta"
        );
        for bad in ["", "Bad", "-beta", "beta-", "beta two", "beta&all=true"] {
            let error = export_path(false, Some(bad)).unwrap_err().to_string();
            assert!(error.contains("invalid project slug"), "{bad:?}: {error}");
        }
        // Nothing that could reshape the query reaches the request line raw.
        assert_eq!(query_value("a b&c=d"), "a%20b%26c%3Dd");
    }

    #[test]
    fn import_text_reports_each_project_and_json_keeps_the_reply() {
        let response: ImportResponse = serde_json::from_value(json!({
            "projects": [{
                "project": "alpha",
                "counts": {
                    "project": 1, "task": 1, "task_event": 2,
                    "task_link": 0, "thread": 0, "message": 0, "cursor": 0
                },
                "written": false
            }]
        }))
        .unwrap();
        let report = ImportOutput(response);
        assert_eq!(
            report.text(),
            "alpha: 1 task, 2 events, 0 links, 0 threads, 0 messages, 0 cursors would be written"
        );
        let rendered = output::render(&report, Format::Json).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&rendered).unwrap(),
            json!(report.0)
        );
    }

    /// A reply that says the project was kept names it; an older server's
    /// reply without the flag reads as before.
    #[test]
    fn import_text_says_when_an_existing_project_was_kept() {
        let response: ImportResponse = serde_json::from_value(json!({
            "projects": [
                {"project": "alpha", "counts": {"project": 0, "task": 2, "task_event": 3,
                    "task_link": 1, "thread": 2, "message": 3, "cursor": 1},
                    "written": true, "project_kept": true},
                {"project": "beta", "counts": {"project": 1, "task": 0, "task_event": 0,
                    "task_link": 0, "thread": 0, "message": 0, "cursor": 0},
                    "written": true}
            ]
        }))
        .unwrap();
        assert_eq!(
            ImportOutput(response).text(),
            "alpha: 2 tasks, 3 events, 1 link, 2 threads, 3 messages, 1 cursor written; existing project kept\n\
             beta: 0 tasks, 0 events, 0 links, 0 threads, 0 messages, 0 cursors written"
        );
        // The flag is left out when false, so older clients see what they did.
        let full = json!({
            "project": 1, "task": 0, "task_event": 0, "task_link": 0,
            "thread": 0, "message": 0, "cursor": 0
        });
        let plain: ImportResponse = serde_json::from_value(json!({
            "projects": [{"project": "beta", "counts": full, "written": true,
                "project_kept": false}]
        }))
        .unwrap();
        assert!(!plain.projects[0].project_kept);
        assert_eq!(
            serde_json::to_value(plain).unwrap()["projects"][0],
            json!({"project": "beta", "counts": full, "written": true})
        );
    }
}

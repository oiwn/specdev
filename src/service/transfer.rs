//! Portable store backups: `specdev service export|import`.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use specdev_api::export::{
    Export, ImportCounts, ImportRequest, ImportResponse, ProjectImport,
};
use specdev_api::routes;

use crate::Error;
use crate::lock::write_atomic;
use crate::output::{self, Format, Report};

use super::Client;

/// Cloud transfers can take minutes for a large store.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// `specdev service export`: the caller's project, or the whole store.
pub fn export(all: bool, file: Option<&Path>, format: Format) -> Result<(), Error> {
    let path = if all {
        format!("{}?all=true", routes::EXPORT)
    } else {
        routes::EXPORT.to_string()
    };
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
    format!(
        "{}: {} {action}",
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
}

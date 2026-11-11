//! Commands served by `specdev-server` (the `service` feature). The CLI
//! never starts the server; when it isn't running, these commands fail with
//! the command that starts it.

mod client;

use std::io::Read;

use serde::Serialize;
use serde_json::Value;
use specdev_api::v1::{self, DecideRequest, DecideResponse, Status};

use crate::Error;
use crate::output::{self, Format, Report};
pub use client::Client;

/// `specdev service status`: server, model, queue, and this directory's
/// project as the server sees it.
pub fn status(format: Format) -> Result<(), Error> {
    let client = Client::from_env()?;
    let status: Status = client.get(v1::STATUS)?;
    output::emit(
        &StatusReport {
            socket: client.socket().display().to_string(),
            status,
        },
        format,
    )
}

#[derive(Serialize)]
struct StatusReport {
    socket: String,
    #[serde(flatten)]
    status: Status,
}

impl Report for StatusReport {
    fn text(&self) -> String {
        let Status {
            version,
            api,
            model,
            queue,
            project,
            project_error,
            storage,
        } = &self.status;
        let mut lines = vec![format!(
            "specdev-server {version} (api {api}) on {}",
            self.socket
        )];
        let mut model_line = format!("model: {} on {}", model.state, model.device);
        if model.loads > 0 {
            model_line.push_str(&format!(
                ", loaded in {:.0} ms, last inference {:.0} ms",
                model.load_ms, model.inference_ms
            ));
        }
        if model.active {
            model_line.push_str(", busy");
        }
        lines.push(model_line);
        if let Some(error) = &model.error {
            lines.push(format!("model error: {error}"));
        }
        lines.push(format!(
            "queue: {} waiting of {}, deadline {} s",
            queue.waiting, queue.capacity, queue.timeout_s
        ));
        lines.push(match (project, project_error) {
            (Some(project), _) => format!(
                "project: {} ({}, id {})",
                project.name,
                project.root.display(),
                project.id
            ),
            (None, Some(error)) => format!("project: none ({error})"),
            (None, None) => "project: none".to_string(),
        });
        if let Some(storage) = storage {
            lines.push(match &storage.error {
                Some(error) => {
                    format!("storage: {} failed ({error})", storage.engine)
                }
                None => format!(
                    "storage: {} (schema {}), {} projects, {} files, {} items",
                    storage.engine,
                    storage.schema,
                    storage.projects,
                    storage.files,
                    storage.items
                ),
            });
        }
        lines.join("\n")
    }
}

/// `specdev decide`: a JSON request on stdin (`{"state": "...",
/// "questions": {...}}`), advisory answers with probabilities on stdout.
pub fn decide(format: Format) -> Result<(), Error> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    crate::calllog::record_stdin(&input);
    let request = parse_request(&input)?;
    let response: DecideResponse =
        Client::from_env()?.post(v1::DECIDE, &request)?;
    output::emit(&DecideReport(response), format)
}

fn parse_request(input: &str) -> Result<DecideRequest, Error> {
    let value: Value = serde_json::from_str(input).map_err(|err| {
        Error::Usage(format!("stdin is not a JSON request: {err}"))
    })?;
    let state = value
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Usage("request needs a string \"state\"".into()))?;
    let questions = value
        .get("questions")
        .filter(|questions| questions.is_object())
        .ok_or_else(|| {
            Error::Usage("request needs a \"questions\" object".into())
        })?;
    Ok(DecideRequest {
        state: state.to_string(),
        questions: questions.clone(),
    })
}

/// JSON keeps the full answer shape; text is one line per question; toon is
/// the compact agent format.
#[derive(Serialize)]
#[serde(transparent)]
struct DecideReport(DecideResponse);

impl Report for DecideReport {
    fn text(&self) -> String {
        let mut lines = Vec::new();
        for (id, answer) in &self.0.answers {
            let top = answer["top"].as_str().unwrap_or("?");
            let top_p = answer["probabilities"]
                .get(top)
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let conf = answer["confidence"].as_f64().unwrap_or(0.0);
            lines.push(match answer.get("score").and_then(Value::as_f64) {
                Some(score) => format!(
                    "{id}: {score:.2} (top {top} at {top_p:.2}, conf {conf:.2})"
                ),
                None => format!("{id}: {top} ({top_p:.2}, conf {conf:.2})"),
            });
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report() -> DecideReport {
        let answers = json!({
            "route": {"probabilities": {"parser": 0.8, "docs": 0.2}, "top": "parser", "confidence": 0.6},
            "severity": {"probabilities": {"0": 0.25, "1": 0.5, "2": 0.25}, "top": "1", "confidence": 0.25, "score": 1.0}
        });
        DecideReport(DecideResponse {
            answers: answers.as_object().unwrap().clone(),
        })
    }

    #[test]
    fn decide_report_renders_each_format() {
        let text = output::render(&report(), Format::Text).unwrap();
        assert_eq!(
            text,
            "route: parser (0.80, conf 0.60)\nseverity: 1.00 (top 1 at 0.50, conf 0.25)"
        );
        let json: Value =
            serde_json::from_str(&output::render(&report(), Format::Json).unwrap())
                .unwrap();
        assert_eq!(json["answers"]["route"]["top"], "parser");
        let toon = output::render(&report(), Format::Toon).unwrap();
        assert!(toon.contains("route"), "{toon}");
    }

    #[test]
    fn requests_need_state_and_questions() {
        assert!(parse_request(r#"{"state":"x","questions":{}}"#).is_ok());
        for bad in [
            "nope",
            r#"{"questions":{}}"#,
            r#"{"state":"x","questions":[]}"#,
        ] {
            assert!(matches!(parse_request(bad), Err(Error::Usage(_))), "{bad}");
        }
    }
}

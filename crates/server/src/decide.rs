//! Hosted Jev decisions (0056). A [`Decider`] answers a [`DecideRequest`]
//! with probabilities only; [`OpenRouter`] is the only real implementation.
//! Calls run on the worker thread behind the bounded queue, so the queue is
//! also the rate guard. The server's `.env` is the only place the API key
//! lives.
//!
//! Request shape: `{"model", "state", "questions"}`, where question types
//! are `choice` (criteria object), `score` (criteria array) and `noul`
//! (criteria `{true, false}`). specdev calls the last one `boolean`; the
//! decider rewrites it.
//!
//! Response shape: `{answers: {id: {type, choice|score|noul, probabilities,
//! confidence, legend?}}, usage: {input_tokens, output_tokens, cost}}`. A
//! `noul` answer is the probability of true (`noul: 0.96`), not a bool, and
//! often carries no `probabilities` map or `confidence`; the mapper
//! synthesizes the `true`/`false` probabilities so callers always have both.
//! We map `choice` and `noul` to `top`, keep `type`, `score` and `legend`,
//! and drop the response `id`, `model` and `provider`.
//!
//! Known shape: zero-shot answers are advisory — coarse signals (stale
//! specs, sizing, triage) work well, pipeline-rule nuances less so (0013
//! Findings). Callers must show probabilities, never act on them silently.

use std::time::Duration;

use serde_json::{Map, Value, json};
use specdev_api::routes::DecideRequest;

/// Pinned OpenRouter model. The `~typesafe/jev-latest` alias is not pinned.
pub const MODEL: &str = "typesafe/jev-1.14";

/// The OpenRouter Decisions API endpoint.
pub const ENDPOINT: &str = "https://openrouter.ai/api/alpha/decisions";

/// What a call cost and used, from the response's `usage`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// USD, as billed by OpenRouter.
    pub cost_usd: f64,
}

/// One decision: the mapped answers plus the billed usage.
#[derive(Debug)]
pub struct Decision {
    pub answers: Map<String, Value>,
    pub usage: Usage,
}

/// A decision backend. It runs on one worker thread at a time, so `&self`
/// needs no interior lock of its own.
pub trait Decider: Send + Sync {
    fn decide(&self, request: &DecideRequest) -> Result<Decision, DecideError>;
}

#[derive(Debug, PartialEq)]
pub enum DecideError {
    /// The request breaks a size or shape rule (422).
    Invalid(String),
    /// The queue is full; retry later (503).
    Busy,
    /// Waited past the deadline (504).
    Deadline,
    /// No API key, so there is no decider (503).
    Unconfigured(String),
    /// The hosted decider refused or failed the call (502).
    Upstream(String),
    /// The worker is gone or failed unexpectedly (500).
    Internal(String),
}

impl std::fmt::Display for DecideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message)
            | Self::Unconfigured(message)
            | Self::Upstream(message)
            | Self::Internal(message) => f.write_str(message),
            Self::Busy => f.write_str("busy; retry later"),
            Self::Deadline => f.write_str("deadline exceeded"),
        }
    }
}

/// Hosted Jev through OpenRouter. Cheap to keep: the agent pools
/// connections and is not rebuilt per call.
pub struct OpenRouter {
    endpoint: String,
    key: String,
    agent: ureq::Agent,
}

impl OpenRouter {
    /// The key from `OPENROUTER_API_KEY`; the server loads `.env` first.
    pub fn from_env(timeout: Duration) -> Option<Self> {
        let key = std::env::var("OPENROUTER_API_KEY").ok()?;
        let key = key.trim();
        (!key.is_empty()).then(|| Self::new(key, timeout))
    }

    pub fn new(key: impl Into<String>, timeout: Duration) -> Self {
        Self::at(ENDPOINT, key, timeout)
    }

    /// `endpoint` is a parameter so tests can point at a local fake.
    fn at(
        endpoint: impl Into<String>,
        key: impl Into<String>,
        timeout: Duration,
    ) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build();
        Self {
            endpoint: endpoint.into(),
            key: key.into(),
            agent: config.into(),
        }
    }
}

impl Decider for OpenRouter {
    fn decide(&self, request: &DecideRequest) -> Result<Decision, DecideError> {
        let body = json!({
            "model": MODEL,
            "state": request.state,
            "questions": upstream_questions(&request.questions),
        });
        let mut response = self
            .agent
            .post(&self.endpoint)
            .header("Authorization", format!("Bearer {}", self.key))
            .send_json(&body)
            .map_err(|error| {
                DecideError::Upstream(format!("OpenRouter request failed: {error}"))
            })?;
        let status = response.status();
        let text = response.body_mut().read_to_string().map_err(|error| {
            DecideError::Upstream(format!("reading OpenRouter's reply: {error}"))
        })?;
        if !status.is_success() {
            return Err(DecideError::Upstream(format!(
                "OpenRouter returned {status}: {}",
                snippet(&text)
            )));
        }
        let value: Value = serde_json::from_str(&text).map_err(|error| {
            DecideError::Upstream(format!(
                "OpenRouter sent malformed JSON: {error}: {}",
                snippet(&text)
            ))
        })?;
        map_response(&value)
    }
}

/// Translate specdev's `boolean` into the hosted model's `noul`, with the
/// option keys the response uses. Other types pass through unchanged.
fn upstream_questions(questions: &Value) -> Value {
    let Some(questions) = questions.as_object() else {
        return json!({});
    };
    let mut out = Map::new();
    for (id, question) in questions {
        let mut question = question.as_object().cloned().unwrap_or_default();
        if question.get("type").and_then(Value::as_str) == Some("boolean") {
            question.insert("type".into(), json!("noul"));
            question.insert(
                "criteria".into(),
                json!({"true": "true", "false": "false"}),
            );
        }
        out.insert(id.clone(), Value::Object(question));
    }
    Value::Object(out)
}

fn map_response(value: &Value) -> Result<Decision, DecideError> {
    let answers =
        value
            .get("answers")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                DecideError::Upstream("response has no answers object".into())
            })?;
    let mapped = answers
        .iter()
        .map(|(id, answer)| {
            // The live shape drifts from the docs; keep the raw answer (the
            // provider's JSON only, never headers or the key) at debug so a
            // mismatch can be diagnosed from the server log.
            tracing::debug!(question = %id, answer = %answer, "raw decision answer");
            (id.clone(), map_answer(answer))
        })
        .collect();
    let usage = value.get("usage");
    Ok(Decision {
        answers: mapped,
        usage: Usage {
            input_tokens: usage
                .and_then(|u| u["input_tokens"].as_u64())
                .unwrap_or(0),
            output_tokens: usage
                .and_then(|u| u["output_tokens"].as_u64())
                .unwrap_or(0),
            cost_usd: usage.and_then(|u| u["cost"].as_f64()).unwrap_or(0.0),
        },
    })
}

/// Our answer shape: upstream's `choice`/`noul` (or a score's argmax) as
/// `top`, plus the fields the CLI renders. Upstream `id`, `model` and
/// `provider` never reach here.
fn map_answer(answer: &Value) -> Value {
    let kind = answer
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("choice");
    let mut probabilities = answer
        .get("probabilities")
        .map(probability_map)
        .unwrap_or_default();
    let top = match kind {
        "noul" => noul_top(answer, &mut probabilities),
        "choice" => answer
            .get("choice")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| argmax(&probabilities)),
        // Score answers keep their expectation; `top` stays the likeliest
        // level so the text format has a probability to show.
        _ => argmax(&probabilities),
    };
    let mut mapped = Map::new();
    mapped.insert("type".into(), json!(kind));
    mapped.insert("probabilities".into(), Value::Object(probabilities));
    mapped.insert("top".into(), json!(top));
    mapped.insert(
        "confidence".into(),
        answer.get("confidence").cloned().unwrap_or(Value::Null),
    );
    if let Some(legend) = answer.get("legend") {
        mapped.insert("legend".into(), legend.clone());
    }
    if let Some(score) = answer.get("score") {
        mapped.insert("score".into(), score.clone());
    }
    Value::Object(mapped)
}

/// A probability map from a JSON object. Numbers may come as strings, and
/// the boolean options may be keyed `true`/`false` in any case.
fn probability_map(value: &Value) -> Map<String, Value> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let probability = number(value)?;
            Some((boolean_key(key), json!(probability)))
        })
        .collect()
}

fn boolean_key(key: &str) -> String {
    if key.eq_ignore_ascii_case("true") {
        "true".into()
    } else if key.eq_ignore_ascii_case("false") {
        "false".into()
    } else {
        key.to_string()
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// The `top` for a `noul` answer, filling whichever side of the probability
/// map upstream omitted.
///
/// Live answers are just `{"type": "noul", "noul": 0.96}`: the number is
/// the probability of true, with no `probabilities` map and no
/// `confidence`. A provider may also send a bool or a string (the loopback
/// fake did), or the `{true, false}` map under `noul` itself. With none of
/// those, fall back to the highest probability.
fn noul_top(answer: &Value, probabilities: &mut Map<String, Value>) -> String {
    if let Some(Value::Object(map)) = answer.get("noul") {
        for (key, value) in probability_map(&Value::Object(map.clone())) {
            probabilities.entry(key).or_insert(value);
        }
    }
    if let Some((top, p_true)) = noul_value(answer.get("noul")) {
        if let Some(p_true) = p_true {
            probabilities.entry("true").or_insert(json!(p_true));
            probabilities.entry("false").or_insert(json!(1.0 - p_true));
        }
        return top;
    }
    argmax(probabilities)
}

/// A `noul` scalar as (`top`, probability of true). The probability is
/// `None` for a label that is neither `true` nor `false`.
fn noul_value(value: Option<&Value>) -> Option<(String, Option<f64>)> {
    match value? {
        Value::Bool(value) => {
            Some((value.to_string(), Some(if *value { 1.0 } else { 0.0 })))
        }
        Value::String(value) => {
            let probability = match value.trim().to_ascii_lowercase().as_str() {
                "true" => Some(1.0),
                "false" => Some(0.0),
                _ => None,
            };
            if let Some(probability) = probability {
                return Some((boolean_key(value.trim()), Some(probability)));
            }
            // A numeric string is the same probability of true.
            let p_true = value.trim().parse::<f64>().ok()?.clamp(0.0, 1.0);
            Some(((p_true >= 0.5).to_string(), Some(p_true)))
        }
        value => {
            let p_true = number(value)?.clamp(0.0, 1.0);
            Some(((p_true >= 0.5).to_string(), Some(p_true)))
        }
    }
}

fn argmax(probabilities: &Map<String, Value>) -> String {
    probabilities
        .iter()
        .max_by(|a, b| {
            a.1.as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b.1.as_f64().unwrap_or(0.0))
        })
        .map(|(key, _)| key.clone())
        .unwrap_or_default()
}

/// Enough of an upstream error body to be useful, without dumping pages
/// into a log or an HTTP error message.
fn snippet(text: &str) -> String {
    let text = text.trim();
    let cut: String = text.chars().take(300).collect();
    if cut.len() < text.len() {
        format!("{cut}…")
    } else {
        cut
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    use super::*;

    fn upstream_reply() -> String {
        json!({
            "id": "cmpl-1",
            "model": MODEL,
            "provider": "TypeSafe",
            "answers": {
                "ready": {
                    "type": "noul",
                    "noul": true,
                    "probabilities": {"true": 0.9, "false": 0.1},
                    "confidence": 0.8
                },
                "route": {
                    "type": "choice",
                    "choice": "parser",
                    "probabilities": {"parser": 0.8, "docs": 0.2},
                    "confidence": 0.6
                },
                "severity": {
                    "type": "score",
                    "score": 1.25,
                    "probabilities": {"0": 0.25, "1": 0.5, "2": 0.25},
                    "confidence": 0.2
                },
                "fresh": {
                    "type": "noul",
                    "noul": false,
                    "probabilities": {"true": 0.1, "false": 0.9},
                    "confidence": 0.8,
                    "legend": {"true": "current", "false": "stale"}
                },
                // The live shape: the probability of true, no probability
                // map and no confidence.
                "live": {
                    "type": "noul",
                    "noul": 0.96
                }
            },
            "usage": {"input_tokens": 100, "output_tokens": 4, "cost": 0.0000042}
        })
        .to_string()
    }

    /// Headers plus however many body bytes Content-Length announces.
    fn read_request(socket: &mut TcpStream) -> String {
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut data = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = socket.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            data.extend_from_slice(&chunk[..read]);
            let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= end + 4 + length {
                break;
            }
        }
        String::from_utf8(data).unwrap()
    }

    fn serve_once(
        status: &'static str,
        reply: String,
        listener: TcpListener,
    ) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let request = read_request(&mut socket);
            write!(
                socket,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
            socket.flush().unwrap();
            request
        })
    }

    fn decider_for(address: std::net::SocketAddr) -> OpenRouter {
        OpenRouter::at(
            format!("http://{address}/decisions"),
            "test-key",
            Duration::from_secs(5),
        )
    }

    fn request() -> DecideRequest {
        DecideRequest {
            state: "config file missing".into(),
            questions: json!({
                "ready": {"type": "boolean", "instructions": "Is it ready?"},
                "route": {
                    "type": "choice",
                    "instructions": "Where?",
                    "criteria": {"parser": "loading config", "docs": "requirements"}
                }
            }),
        }
    }

    #[test]
    fn openrouter_called_and_reply_mapped() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let fake = serve_once("200 OK", upstream_reply(), listener);

        let decision = decider_for(address).decide(&request()).unwrap();
        assert_eq!(decision.answers["ready"]["top"], "true");
        assert_eq!(decision.answers["ready"]["type"], "noul");
        assert_eq!(decision.answers["route"]["top"], "parser");
        assert_eq!(decision.answers["route"]["type"], "choice");
        assert!(decision.answers["route"].get("choice").is_none());
        assert_eq!(decision.answers["severity"]["top"], "1");
        assert_eq!(decision.answers["severity"]["score"], 1.25);
        assert_eq!(decision.answers["fresh"]["top"], "false");
        assert_eq!(decision.answers["fresh"]["legend"]["false"], "stale");
        assert_eq!(decision.answers["live"]["top"], "true");
        assert_eq!(decision.answers["live"]["type"], "noul");
        assert_eq!(decision.answers["live"]["probabilities"]["true"], 0.96);
        let p_false = decision.answers["live"]["probabilities"]["false"]
            .as_f64()
            .unwrap();
        assert!((p_false - 0.04).abs() < 1e-9, "{p_false}");
        assert!(decision.answers["live"]["confidence"].is_null());
        assert_eq!(
            decision.usage,
            Usage {
                input_tokens: 100,
                output_tokens: 4,
                cost_usd: 0.0000042
            }
        );

        let sent = fake.join().unwrap();
        let (head, body) = sent.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /decisions HTTP/1.1"), "{head}");
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer test-key"),
            "{head}"
        );
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["model"], MODEL);
        assert_eq!(body["state"], "config file missing");
        assert_eq!(body["questions"]["ready"]["type"], "noul");
        assert_eq!(
            body["questions"]["ready"]["criteria"],
            json!({"true": "true", "false": "false"})
        );
        assert_eq!(body["questions"]["route"]["type"], "choice");
        assert!(body["questions"]["route"].get("criteria").is_some());
    }

    #[test]
    fn upstream_failure_is_an_upstream_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let fake = serve_once(
            "401 Unauthorized",
            json!({"error": {"message": "invalid key"}}).to_string(),
            listener,
        );

        let error = decider_for(address).decide(&request()).unwrap_err();
        match error {
            DecideError::Upstream(message) => {
                assert!(message.contains("401"), "{message}");
                assert!(message.contains("invalid key"), "{message}");
            }
            other => panic!("expected upstream error, got {other:?}"),
        }
        fake.join().unwrap();
    }

    #[test]
    fn a_reply_without_answers_is_an_upstream_error() {
        let error = map_response(&json!({"usage": {}})).unwrap_err();
        assert!(matches!(error, DecideError::Upstream(_)), "{error}");
    }

    fn top_and_probabilities(answer: Value) -> (String, Value) {
        let mapped = map_answer(&answer);
        (
            mapped["top"].as_str().unwrap().to_string(),
            mapped["probabilities"].clone(),
        )
    }

    #[test]
    fn noul_bool_maps_to_true_and_false() {
        let (top, probabilities) = top_and_probabilities(
            json!({"type": "noul", "noul": true, "confidence": 0.8}),
        );
        assert_eq!(top, "true");
        assert_eq!(probabilities, json!({"true": 1.0, "false": 0.0}));
        let (top, probabilities) =
            top_and_probabilities(json!({"type": "noul", "noul": false}));
        assert_eq!(top, "false");
        assert_eq!(probabilities, json!({"true": 0.0, "false": 1.0}));
    }

    #[test]
    fn noul_string_maps_to_true_and_false() {
        let (top, probabilities) =
            top_and_probabilities(json!({"type": "noul", "noul": "false"}));
        assert_eq!(top, "false");
        assert_eq!(probabilities, json!({"true": 0.0, "false": 1.0}));
        let (top, _) =
            top_and_probabilities(json!({"type": "noul", "noul": "False"}));
        assert_eq!(top, "false");
        let (top, probabilities) =
            top_and_probabilities(json!({"type": "noul", "noul": "0.96"}));
        assert_eq!(top, "true");
        assert_eq!(probabilities["true"], 0.96);
    }

    #[test]
    fn noul_number_is_the_probability_of_true() {
        let (top, probabilities) =
            top_and_probabilities(json!({"type": "noul", "noul": 0.96}));
        assert_eq!(top, "true");
        assert_eq!(probabilities["true"], 0.96);
        let p_false = probabilities["false"].as_f64().unwrap();
        assert!((p_false - 0.04).abs() < 1e-9, "{p_false}");

        let (top, _) = top_and_probabilities(json!({"type": "noul", "noul": 0.04}));
        assert_eq!(top, "false");
        let (top, _) = top_and_probabilities(json!({"type": "noul", "noul": 0.5}));
        assert_eq!(top, "true");
    }

    #[test]
    fn noul_can_carry_the_true_false_map_itself() {
        let (top, probabilities) = top_and_probabilities(json!({
            "type": "noul",
            "noul": {"true": 0.2, "false": 0.8}
        }));
        assert_eq!(top, "false");
        assert_eq!(probabilities, json!({"true": 0.2, "false": 0.8}));
    }

    #[test]
    fn noul_falls_back_to_the_highest_probability() {
        // No scalar to read; the map is all there is.
        let (top, probabilities) = top_and_probabilities(json!({
            "type": "noul",
            "probabilities": {"true": 0.1, "false": 0.9}
        }));
        assert_eq!(top, "false");
        assert_eq!(probabilities, json!({"true": 0.1, "false": 0.9}));
    }

    #[test]
    fn probabilities_accept_strings_and_boolean_keys_any_case() {
        let (top, probabilities) = top_and_probabilities(json!({
            "type": "noul",
            "probabilities": {"True": "0.9", "False": "0.1"}
        }));
        assert_eq!(top, "true");
        assert_eq!(probabilities, json!({"true": 0.9, "false": 0.1}));
    }

    #[test]
    fn choice_and_score_stay_with_their_fields() {
        let choice = map_answer(&json!({
            "type": "choice",
            "choice": "parser",
            "probabilities": {"parser": 0.8, "docs": 0.2},
            "confidence": 0.6
        }));
        assert_eq!(choice["top"], "parser");
        assert!(choice.get("choice").is_none());
        let score = map_answer(&json!({
            "type": "score",
            "score": 1.25,
            "probabilities": {"0": 0.25, "1": 0.75},
            "confidence": 0.2
        }));
        assert_eq!(score["top"], "1");
        assert_eq!(score["score"], 1.25);
    }
}

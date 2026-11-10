use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::schemars;
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::decide::{Decide, DecideDevice, answer_json};
use crate::project;

#[derive(Deserialize, schemars::JsonSchema)]
struct Request {
    state: String,
    #[schemars(with = "std::collections::BTreeMap<String, QuestionSchema>")]
    questions: Value,
}

/// Schema for the validated JSON consumed by the existing inference runtime.
#[derive(schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
#[allow(dead_code)]
enum QuestionSchema {
    Boolean {
        instructions: String,
    },
    /// `criteria` maps each option key to a short description.
    Choice {
        instructions: String,
        criteria: std::collections::BTreeMap<String, String>,
    },
    /// `criteria` lists the score levels from lowest to highest.
    Score {
        instructions: String,
        criteria: Vec<String>,
    },
}

impl Request {
    fn validate(&self) -> Result<(), String> {
        if self.state.len() > 16_384 {
            return Err("state exceeds 16384 bytes".into());
        }
        let questions = self
            .questions
            .as_object()
            .ok_or("questions must be an object")?;
        if questions.is_empty() || questions.len() > 8 {
            return Err("expected 1 to 8 questions".into());
        }
        for question in questions.values() {
            let instructions = question
                .get("instructions")
                .and_then(Value::as_str)
                .ok_or("instructions must be a string")?;
            if instructions.len() > 4096 {
                return Err("instructions exceed 4096 bytes".into());
            }
            let count = match question.get("type").and_then(Value::as_str) {
                Some("boolean") => 2,
                Some("choice") => question
                    .get("criteria")
                    .and_then(Value::as_object)
                    .ok_or("choice criteria must be an object")?
                    .len(),
                Some("score") => question
                    .get("criteria")
                    .and_then(Value::as_array)
                    .ok_or("score criteria must be an array")?
                    .len(),
                _ => return Err("type must be boolean, choice, or score".into()),
            };
            if !(2..=16).contains(&count) {
                return Err("expected 2 to 16 criteria".into());
            }
        }
        Ok(())
    }
}

struct Job {
    request: Request,
    queued: Instant,
    deadline: Instant,
    reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Serialize)]
struct State {
    model: &'static str,
    device: &'static str,
    active: bool,
    loads: usize,
    load_ms: f64,
    queue_wait_ms: f64,
    inference_ms: f64,
    error: Option<String>,
}

impl State {
    fn new(device: DecideDevice) -> Self {
        Self {
            model: "absent",
            device: device_name(device),
            active: false,
            loads: 0,
            load_ms: 0.0,
            queue_wait_ms: 0.0,
            inference_ms: 0.0,
            error: None,
        }
    }
}

fn device_name(device: DecideDevice) -> &'static str {
    if device == DecideDevice::Metal {
        "metal"
    } else {
        "cpu"
    }
}

/// Logs go to stderr. `SPECDEV_MCP_LOG` takes a level or `target=level`
/// list; the default keeps rmcp's per-session chatter out. `RUST_LOG` is
/// ignored on purpose: a shell-wide `RUST_LOG=info` would turn that chatter on.
fn init_logging() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::IsTerminal;
    use tracing_subscriber::prelude::*;
    let spec = std::env::var("SPECDEV_MCP_LOG")
        .unwrap_or_else(|_| "info,rmcp=warn".into());
    let filter: tracing_subscriber::filter::Targets = spec
        .parse()
        .map_err(|error| format!("SPECDEV_MCP_LOG: {error}"))?;
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(std::io::stderr().is_terminal()),
        )
        .with(filter)
        .init();
    Ok(())
}

fn load_model(
    device: DecideDevice,
    state: &Mutex<State>,
) -> Result<Decide, String> {
    state.lock().unwrap().model = "loading";
    tracing::info!(device = device_name(device), "model load started");
    let start = Instant::now();
    let result = Decide::load(device).map_err(|error| error.to_string());
    let mut state = state.lock().unwrap();
    state.load_ms = start.elapsed().as_secs_f64() * 1000.0;
    match &result {
        Ok(_) => {
            tracing::info!(load_ms = state.load_ms as u64, "model ready");
            state.model = "ready";
            state.loads += 1;
            state.error = None;
        }
        Err(error) => {
            tracing::error!(%error, "model load failed");
            state.model = "failed";
            state.error = Some(error.clone());
        }
    }
    result
}

/// The project for this request, from the `X-Specdev-Root` header the HTTP
/// transport stored in the request extensions. Logs the outcome per call.
fn resolve_project(
    extensions: &rmcp::model::Extensions,
) -> Result<project::Project, project::IdentityError> {
    let header = extensions
        .get::<axum::http::request::Parts>()
        .and_then(|parts| parts.headers.get(project::HEADER))
        .map(|value| value.to_str().unwrap_or("<non-UTF-8>"));
    let result = project::load_trusted(&project::trust_file())
        .and_then(|trusted| project::resolve(header, &trusted));
    match &result {
        Ok(found) => tracing::info!(
            header = header.unwrap_or(""),
            root = %found.root.display(),
            id = %found.id,
            "project resolved"
        ),
        Err(error) => tracing::info!(
            header = header.unwrap_or(""),
            %error,
            "project unresolved"
        ),
    }
    result
}

#[derive(Clone)]
struct Server {
    tool_router: ToolRouter<Self>,
    jobs: mpsc::Sender<Job>,
    state: Arc<Mutex<State>>,
    deadline: Duration,
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let mut info = rmcp::model::ServerConfig::default();
        info.server_info = rmcp::model::Implementation::new(
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION"),
        );
        info.capabilities = rmcp::model::ServerCapabilities::builder()
            .enable_tools()
            .build();
        info
    }
    fn supported_protocol_versions(
        &self,
    ) -> std::borrow::Cow<'static, [rmcp::model::ProtocolVersion]> {
        // Newest first, so negotiation prefers it. Legacy revisions are
        // served statelessly too (`legacy_session_mode(false)`), so most
        // clients connect without pinning a protocol. 2024-11-05 predates
        // Streamable HTTP and is left out.
        use rmcp::model::ProtocolVersion;
        std::borrow::Cow::Owned(vec![
            ProtocolVersion::V_2026_07_28,
            ProtocolVersion::V_2025_11_25,
            ProtocolVersion::V_2025_06_18,
            ProtocolVersion::V_2025_03_26,
        ])
    }
}

#[tool_router]
impl Server {
    #[tool(
        description = "Report service and model readiness without loading weights"
    )]
    async fn server_status(&self, extensions: rmcp::model::Extensions) -> String {
        tracing::info!(tool = "server_status", "ok");
        // Status never fails on identity: it reports the project or why
        // there is none, so a client can check its header setup here.
        let (project, project_error) = match resolve_project(&extensions) {
            Ok(project) => (Some(project), None),
            Err(error) => (None, Some(error.to_string())),
        };
        // The revision this request uses, from its HTTP header.
        let protocol = extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.headers.get("mcp-protocol-version"))
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let state = self.state.lock().unwrap();
        json!({"version": env!("CARGO_PKG_VERSION"), "protocol": protocol, "capabilities": ["server_status", "decide"], "model": state.model, "device":state.device, "active":state.active, "model_loads":state.loads, "load_ms":state.load_ms, "queue_wait_ms":state.queue_wait_ms, "inference_ms":state.inference_ms, "error":state.error, "waiting": self.jobs.max_capacity() - self.jobs.capacity(), "project": project, "project_error": project_error}).to_string()
    }

    #[tool(
        description = "Local advisory decisions with complete option probabilities"
    )]
    async fn decide(
        &self,
        Parameters(request): Parameters<Request>,
    ) -> Result<String, String> {
        // Request content stays out of logs: state and questions can hold
        // project text. Only counts, timings, and errors are logged.
        let reject = |error: String| {
            tracing::warn!(tool = "decide", %error, "rejected");
            error
        };
        request.validate().map_err(reject)?;
        let deadline = Instant::now() + self.deadline;
        let (reply, response) = oneshot::channel();
        self.jobs
            .try_send(Job {
                request,
                queued: Instant::now(),
                deadline,
                reply,
            })
            .map_err(|_| reject("busy; retry later".into()))?;
        tokio::time::timeout(self.deadline, response)
            .await
            .map_err(|_| reject("deadline exceeded".into()))?
            .map_err(|_| reject("worker unavailable".into()))?
            .map(|result| result.to_string())
    }
}

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 1 {
        return Err("expected a single command; use --help".into());
    }
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            println!(
                "specdev-mcp [serve|prepare|decide|--version]\n\nserve (default): local loopback MCP HTTP service\nprepare: explicitly download model assets\ndecide: one-shot cached inference on stdin\n\nEnvironment: SPECDEV_MCP_PORT, SPECDEV_MCP_DEVICE, SPECDEV_MCP_PRELOAD (default 1: load the model at serve startup; 0 loads on first decide), SPECDEV_MCP_QUEUE_CAPACITY, SPECDEV_MCP_TIMEOUT_SECONDS, SPECDEV_MCP_LOG (default info,rmcp=warn), HF_HOME"
            );
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("specdev-mcp {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        None | Some("serve" | "prepare" | "decide") => {}
        Some(_) => return Err("unknown command; use --help".into()),
    }
    if std::env::args().nth(1).as_deref() == Some("decide") {
        let format = match std::env::var("SPECDEV_DECIDE_FORMAT").as_deref() {
            Ok("text") => crate::output::Format::Text,
            Ok("toon") => crate::output::Format::Toon,
            _ => crate::output::Format::Json,
        };
        crate::decide::cli(
            &std::env::var("SPECDEV_MCP_DEVICE").unwrap_or_else(|_| "cpu".into()),
            format,
        )?;
        return Ok(());
    }
    init_logging()?;
    if std::env::args().nth(1).as_deref() == Some("prepare") {
        let repo = hf_hub::api::sync::ApiBuilder::from_env()
            .build()?
            .model("AnkitAI/TinyJev-0.6B".into());
        for name in [
            "tinyjev.json",
            "tokenizer.json",
            "config.json",
            "model.safetensors",
            "head.safetensors",
        ] {
            tracing::info!(file = name, "fetching (cached files are reused)");
            let path = repo.get(name)?;
            tracing::info!(path = %path.display(), "ready");
        }
        return Ok(());
    }
    let device = match std::env::var("SPECDEV_MCP_DEVICE").as_deref() {
        Ok("metal") => DecideDevice::Metal,
        Ok("cpu") | Err(_) => DecideDevice::Cpu,
        _ => return Err("SPECDEV_MCP_DEVICE must be cpu or metal".into()),
    };
    let capacity = std::env::var("SPECDEV_MCP_QUEUE_CAPACITY")
        .unwrap_or_else(|_| "8".into())
        .parse::<usize>()?;
    let timeout = std::env::var("SPECDEV_MCP_TIMEOUT_SECONDS")
        .unwrap_or_else(|_| "30".into())
        .parse::<u64>()?;
    if capacity == 0 || capacity > 1024 || timeout == 0 || timeout > 3600 {
        return Err(
            "queue capacity must be 1..1024 and timeout 1..3600 seconds".into()
        );
    }
    let deadline = Duration::from_secs(timeout);
    let (jobs, mut receiver) = mpsc::channel::<Job>(capacity);
    let preload = match std::env::var("SPECDEV_MCP_PRELOAD").as_deref() {
        Ok("1") | Err(_) => true,
        Ok("0") => false,
        _ => return Err("SPECDEV_MCP_PRELOAD must be 0 or 1".into()),
    };
    let state = Arc::new(Mutex::new(State::new(device)));
    let worker_state = state.clone();
    let worker = std::thread::spawn(move || {
        let mut model = if preload {
            load_model(device, &worker_state).ok()
        } else {
            None
        };
        while let Some(job) = receiver.blocking_recv() {
            let wait = job.queued.elapsed();
            worker_state.lock().unwrap().queue_wait_ms =
                wait.as_secs_f64() * 1000.0;
            if job.reply.is_closed() || Instant::now() >= job.deadline {
                tracing::debug!(
                    tool = "decide",
                    "skipped: caller gone or deadline passed"
                );
                continue;
            }
            if model.is_none() {
                match load_model(device, &worker_state) {
                    Ok(loaded) => {
                        model = Some(loaded);
                    }
                    Err(error) => {
                        let _ = job.reply.send(Err(error.to_string()));
                        continue;
                    }
                }
            }
            if job.reply.is_closed() || Instant::now() >= job.deadline {
                continue;
            }
            let started = Instant::now();
            {
                let mut state = worker_state.lock().unwrap();
                state.active = true;
            }
            let result = model.as_ref().unwrap().predict(&job.request.state, &job.request.questions)
                .map(|answers| json!({"answers": answers.into_iter().map(|(id, probabilities)| (id, answer_json(&probabilities))).collect::<serde_json::Map<String, Value>>()}))
                .map_err(|error| error.to_string());
            let inference = started.elapsed();
            {
                let mut state = worker_state.lock().unwrap();
                state.active = false;
                state.inference_ms = inference.as_secs_f64() * 1000.0;
            }
            let questions =
                job.request.questions.as_object().map_or(0, |map| map.len());
            match &result {
                Ok(_) => tracing::info!(
                    tool = "decide",
                    questions,
                    wait_ms = wait.as_millis() as u64,
                    inference_ms = inference.as_millis() as u64,
                    "ok"
                ),
                Err(error) => {
                    tracing::warn!(tool = "decide", questions, %error, "failed")
                }
            }
            let _ = job.reply.send(result);
        }
    });
    use rmcp::transport::streamable_http_server::{
        StreamableHttpService, session::local::LocalSessionManager,
    };
    let service: StreamableHttpService<Server, LocalSessionManager> =
        StreamableHttpService::new(
            move || {
                Ok(Server {
                    tool_router: Server::tool_router(),
                    jobs: jobs.clone(),
                    state: state.clone(),
                    deadline,
                })
            },
            Default::default(),
            rmcp::transport::streamable_http_server::StreamableHttpServerConfig::default()
                // Every request is stateless, legacy ones included. Per-request
                // protocol metadata stays optional: legacy clients don't send it.
                .with_legacy_session_mode(false)
                .with_stateless_protocol_metadata_required(false)
                .with_json_response(true)
                .with_max_request_body_bytes(65_536),
        );
    let router = axum::Router::new().nest_service("/mcp", service);
    let port = std::env::var("SPECDEV_MCP_PORT")
        .unwrap_or_else(|_| "3847".into())
        .parse::<u16>()?;
    let listener =
        tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await?;
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        device = device_name(device),
        preload,
        queue = capacity,
        timeout_s = timeout,
        "listening on http://127.0.0.1:{port}/mcp"
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let mut terminate = tokio::signal::unix::signal(
                tokio::signal::unix::SignalKind::terminate(),
            )
            .expect("install SIGTERM handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            tracing::info!("shutting down");
        })
        .await?;
    worker.join().map_err(|_| "inference worker panicked")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_request() -> Request {
        Request {
            state: "context".into(),
            questions: json!({"q":{"type":"boolean","instructions":"ready?"}}),
        }
    }

    fn waiting_server(deadline: Duration) -> (Server, mpsc::Receiver<Job>) {
        let (jobs, receiver) = mpsc::channel(1);
        (
            Server {
                tool_router: Server::tool_router(),
                jobs,
                state: Arc::new(Mutex::new(State::new(DecideDevice::Cpu))),
                deadline,
            },
            receiver,
        )
    }

    #[tokio::test]
    async fn full_queue_is_retryable_and_deadline_closes_reply() {
        let (server, mut receiver) = waiting_server(Duration::from_millis(20));
        let first = server.clone();
        let pending =
            tokio::spawn(
                async move { first.decide(Parameters(valid_request())).await },
            );
        tokio::task::yield_now().await;
        assert_eq!(
            server
                .decide(Parameters(valid_request()))
                .await
                .unwrap_err(),
            "busy; retry later"
        );
        assert_eq!(pending.await.unwrap().unwrap_err(), "deadline exceeded");
        let job = receiver.recv().await.unwrap();
        assert!(job.reply.is_closed());
        assert!(Instant::now() >= job.deadline);
    }

    #[tokio::test]
    async fn cancellation_closes_queued_reply_without_loading_model() {
        let (server, mut receiver) = waiting_server(Duration::from_secs(30));
        let pending = tokio::spawn(async move {
            server.decide(Parameters(valid_request())).await
        });
        let job = receiver.recv().await.unwrap();
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        assert!(job.reply.is_closed());
    }

    #[test]
    fn invalid_questions_are_rejected_without_model_loading() {
        for questions in [
            json!(null),
            json!({}),
            json!({"q": {"type": "choice", "instructions": "pick", "criteria": {"a": "one"}}}),
            json!({"q": {"type": "unknown", "instructions": "pick"}}),
        ] {
            assert!(
                Request {
                    state: "context".into(),
                    questions
                }
                .validate()
                .is_err()
            );
        }
    }

    #[test]
    fn all_supported_question_types_validate() {
        let request = Request {
            state: "context".into(),
            questions: json!({"a": {"type": "boolean", "instructions": "ready?"}, "b": {"type": "choice", "instructions": "pick", "criteria": {"x": "one", "y": "two"}}, "c": {"type": "score", "instructions": "score", "criteria": ["low", "high"]}}),
        };
        assert!(request.validate().is_ok());
    }

    #[tokio::test]
    async fn status_does_not_wait_for_full_inference_queue() {
        let (jobs, mut receiver) = mpsc::channel(1);
        let server = Server {
            tool_router: Server::tool_router(),
            jobs,
            state: Arc::new(Mutex::new(State::new(DecideDevice::Cpu))),
            deadline: Duration::from_secs(30),
        };
        let (reply, _) = oneshot::channel();
        server
            .jobs
            .try_send(Job {
                request: Request {
                    state: String::new(),
                    questions: json!({}),
                },
                queued: Instant::now(),
                deadline: Instant::now(),
                reply,
            })
            .unwrap_or_else(|_| panic!("empty queue"));
        let status: Value = serde_json::from_str(
            &server
                .server_status(rmcp::model::Extensions::default())
                .await,
        )
        .unwrap();
        assert_eq!(status["model"], "absent");
        assert_eq!(status["waiting"], 1);
        assert!(
            status["project_error"]
                .as_str()
                .unwrap()
                .starts_with("missing X-Specdev-Root")
        );
        assert!(receiver.recv().await.is_some());
    }
}

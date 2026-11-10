//! TinyJev inference behind a bounded queue. One OS thread owns the model,
//! so inference runs one job at a time and the model needs no lock. Callers
//! wait on a oneshot reply with a deadline; a full queue is an immediate,
//! retryable `Busy`. Work whose caller left or whose deadline passed is
//! skipped; a running kernel always finishes.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use specdev_api::v1::{self, DecideRequest, DecideResponse};
use tokio::sync::{mpsc, oneshot};

use crate::decide::{Decide, DecideDevice, answer_json};

pub struct Config {
    pub device: DecideDevice,
    pub capacity: usize,
    pub deadline: Duration,
    pub preload: bool,
}

#[derive(Debug, PartialEq)]
pub enum DecideError {
    /// The request breaks a size or shape rule (422).
    Invalid(String),
    /// The queue is full; retry later (503).
    Busy,
    /// Waited past the deadline (504).
    Deadline,
    /// The model is absent or failed to load (503).
    Model(String),
    /// Inference failed on a loaded model, or the worker is gone (500).
    Internal(String),
}

impl std::fmt::Display for DecideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message)
            | Self::Model(message)
            | Self::Internal(message) => f.write_str(message),
            Self::Busy => f.write_str("busy; retry later"),
            Self::Deadline => f.write_str("deadline exceeded"),
        }
    }
}

/// Checks size and shape before a request reaches the queue.
pub fn validate(request: &DecideRequest) -> Result<(), String> {
    if request.state.len() > 16_384 {
        return Err("state exceeds 16384 bytes".into());
    }
    let questions = request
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

type Reply = Result<DecideResponse, DecideError>;

struct Job {
    request: DecideRequest,
    queued: Instant,
    deadline: Instant,
    reply: oneshot::Sender<Reply>,
}

struct State {
    model: &'static str,
    device: DecideDevice,
    active: bool,
    loads: usize,
    load_ms: f64,
    queue_wait_ms: f64,
    inference_ms: f64,
    error: Option<String>,
}

pub fn device_name(device: DecideDevice) -> &'static str {
    match device {
        DecideDevice::Metal => "metal",
        DecideDevice::Cpu => "cpu",
    }
}

/// A cheap, cloneable handle to the worker. The worker thread exits once
/// every handle is dropped.
#[derive(Clone)]
pub struct Inference {
    jobs: mpsc::Sender<Job>,
    state: Arc<Mutex<State>>,
    deadline: Duration,
}

impl Inference {
    /// Start the worker thread; with `preload` it loads the model first.
    pub fn spawn(config: Config) -> (Self, std::thread::JoinHandle<()>) {
        let (inference, receiver) = Self::new(&config);
        let state = inference.state.clone();
        let device = config.device;
        let preload = config.preload;
        let worker = std::thread::spawn(move || {
            run_worker(device, preload, &state, receiver);
        });
        (inference, worker)
    }

    fn new(config: &Config) -> (Self, mpsc::Receiver<Job>) {
        let (jobs, receiver) = mpsc::channel(config.capacity);
        let state = State {
            model: "absent",
            device: config.device,
            active: false,
            loads: 0,
            load_ms: 0.0,
            queue_wait_ms: 0.0,
            inference_ms: 0.0,
            error: None,
        };
        let inference = Self {
            jobs,
            state: Arc::new(Mutex::new(state)),
            deadline: config.deadline,
        };
        (inference, receiver)
    }

    pub async fn decide(&self, request: DecideRequest) -> Reply {
        validate(&request).map_err(DecideError::Invalid)?;
        let (reply, response) = oneshot::channel();
        self.jobs
            .try_send(Job {
                request,
                queued: Instant::now(),
                deadline: Instant::now() + self.deadline,
                reply,
            })
            .map_err(|_| DecideError::Busy)?;
        tokio::time::timeout(self.deadline, response)
            .await
            .map_err(|_| DecideError::Deadline)?
            .map_err(|_| DecideError::Internal("inference worker stopped".into()))?
    }

    pub fn model(&self) -> v1::Model {
        let state = self.state.lock().unwrap();
        v1::Model {
            state: state.model.into(),
            device: device_name(state.device).into(),
            active: state.active,
            loads: state.loads,
            load_ms: state.load_ms,
            queue_wait_ms: state.queue_wait_ms,
            inference_ms: state.inference_ms,
            error: state.error.clone(),
        }
    }

    pub fn queue(&self) -> v1::Queue {
        v1::Queue {
            waiting: self.jobs.max_capacity() - self.jobs.capacity(),
            capacity: self.jobs.max_capacity(),
            timeout_s: self.deadline.as_secs(),
        }
    }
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

fn skip(job: &Job) -> bool {
    job.reply.is_closed() || Instant::now() >= job.deadline
}

fn run_worker(
    device: DecideDevice,
    preload: bool,
    state: &Mutex<State>,
    mut receiver: mpsc::Receiver<Job>,
) {
    let mut model = if preload {
        load_model(device, state).ok()
    } else {
        None
    };
    while let Some(job) = receiver.blocking_recv() {
        let wait = job.queued.elapsed();
        state.lock().unwrap().queue_wait_ms = wait.as_secs_f64() * 1000.0;
        if skip(&job) {
            tracing::debug!(
                route = "decide",
                "skipped: caller gone or deadline passed"
            );
            continue;
        }
        let loaded = match model.take() {
            Some(loaded) => loaded,
            None => match load_model(device, state) {
                Ok(loaded) => loaded,
                Err(error) => {
                    let _ = job.reply.send(Err(DecideError::Model(error)));
                    continue;
                }
            },
        };
        let loaded = model.insert(loaded);
        if skip(&job) {
            continue;
        }
        let started = Instant::now();
        state.lock().unwrap().active = true;
        let result = loaded
            .predict(&job.request.state, &job.request.questions)
            .map(|answers| DecideResponse {
                answers: answers
                    .into_iter()
                    .map(|(id, probabilities)| (id, answer_json(&probabilities)))
                    .collect::<Map<String, Value>>(),
            })
            .map_err(|error| DecideError::Internal(error.to_string()));
        let inference = started.elapsed();
        {
            let mut state = state.lock().unwrap();
            state.active = false;
            state.inference_ms = inference.as_secs_f64() * 1000.0;
        }
        // Request content stays out of logs: state and questions can hold
        // project text. Only counts, timings, and errors are logged.
        let questions = job.request.questions.as_object().map_or(0, Map::len);
        match &result {
            Ok(_) => tracing::info!(
                route = "decide",
                questions,
                wait_ms = wait.as_millis() as u64,
                inference_ms = inference.as_millis() as u64,
                "ok"
            ),
            Err(error) => {
                tracing::warn!(route = "decide", questions, %error, "failed");
            }
        }
        let _ = job.reply.send(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(questions: Value) -> DecideRequest {
        DecideRequest {
            state: "context".into(),
            questions,
        }
    }

    fn valid() -> DecideRequest {
        request(json!({"q": {"type": "boolean", "instructions": "ready?"}}))
    }

    /// A handle whose queue nobody drains, so jobs stay waiting.
    fn waiting(deadline: Duration) -> (Inference, mpsc::Receiver<Job>) {
        Inference::new(&Config {
            device: DecideDevice::Cpu,
            capacity: 1,
            deadline,
            preload: false,
        })
    }

    #[tokio::test]
    async fn full_queue_is_retryable_and_deadline_closes_reply() {
        let (inference, mut receiver) = waiting(Duration::from_millis(20));
        let first = inference.clone();
        let pending = tokio::spawn(async move { first.decide(valid()).await });
        tokio::task::yield_now().await;
        assert_eq!(
            inference.decide(valid()).await.unwrap_err(),
            DecideError::Busy
        );
        assert_eq!(pending.await.unwrap().unwrap_err(), DecideError::Deadline);
        let job = receiver.recv().await.unwrap();
        assert!(job.reply.is_closed());
        assert!(Instant::now() >= job.deadline);
    }

    #[tokio::test]
    async fn cancellation_closes_queued_reply_without_loading_model() {
        let (inference, mut receiver) = waiting(Duration::from_secs(30));
        let pending = tokio::spawn(async move { inference.decide(valid()).await });
        let job = receiver.recv().await.unwrap();
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        assert!(job.reply.is_closed());
    }

    #[tokio::test]
    async fn invalid_requests_never_reach_the_queue() {
        let (inference, mut receiver) = waiting(Duration::from_secs(30));
        for questions in [
            json!(null),
            json!({}),
            json!({"q": {"type": "choice", "instructions": "pick", "criteria": {"a": "one"}}}),
            json!({"q": {"type": "unknown", "instructions": "pick"}}),
        ] {
            assert!(matches!(
                inference.decide(request(questions)).await,
                Err(DecideError::Invalid(_))
            ));
        }
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn all_supported_question_types_validate() {
        let questions = json!({
            "a": {"type": "boolean", "instructions": "ready?"},
            "b": {"type": "choice", "instructions": "pick", "criteria": {"x": "one", "y": "two"}},
            "c": {"type": "score", "instructions": "score", "criteria": ["low", "high"]}
        });
        assert!(validate(&request(questions)).is_ok());
    }

    #[tokio::test]
    async fn status_reads_do_not_wait_for_a_full_queue() {
        let (inference, mut receiver) = waiting(Duration::from_secs(30));
        let first = inference.clone();
        let pending = tokio::spawn(async move { first.decide(valid()).await });
        let job = receiver.recv().await.unwrap();
        // The job left the channel; refill it so the queue reads as full.
        let (reply, _) = oneshot::channel();
        inference
            .jobs
            .try_send(Job {
                request: valid(),
                queued: Instant::now(),
                deadline: Instant::now(),
                reply,
            })
            .unwrap_or_else(|_| panic!("queue had room"));
        assert_eq!(inference.model().state, "absent");
        let queue = inference.queue();
        assert_eq!((queue.waiting, queue.capacity, queue.timeout_s), (1, 1, 30));
        drop(job);
        pending.abort();
    }
}

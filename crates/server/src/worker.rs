//! Decisions behind a bounded queue. One OS thread runs the decider, so
//! calls never overlap; the queue also rate-limits hosted Jev. Callers wait
//! on a oneshot reply with a deadline; a full queue is an immediate,
//! retryable `Busy`. Work whose caller left or whose deadline passed is
//! skipped; a running upstream call always finishes.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use specdev_api::routes::{self, DecideRequest, DecideResponse};
use tokio::sync::{mpsc, oneshot};

use crate::decide::{DecideError, Decider, MODEL};

/// The message for a server started without `OPENROUTER_API_KEY`.
pub const UNCONFIGURED: &str = "no decider: set OPENROUTER_API_KEY in .env or the environment and restart specdev-server";

pub struct Config {
    pub capacity: usize,
    pub deadline: Duration,
    /// `None` when the server found no API key.
    pub decider: Option<Arc<dyn Decider>>,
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
    configured: bool,
    active: bool,
    calls: u64,
    latency_calls: u64,
    queue_wait_ms: f64,
    last_ms: f64,
    avg_ms: f64,
    last_cost_usd: f64,
    total_cost_usd: f64,
    error: Option<String>,
}

impl State {
    fn record_latency(&mut self, last_ms: f64) {
        self.last_ms = last_ms;
        self.latency_calls += 1;
        self.avg_ms = ((self.latency_calls - 1) as f64 * self.avg_ms + last_ms)
            / self.latency_calls as f64;
    }
}

/// A cheap, cloneable handle to the worker. The worker thread exits once
/// every handle is dropped.
#[derive(Clone)]
pub struct Inference {
    jobs: mpsc::Sender<Job>,
    state: Arc<Mutex<State>>,
    deadline: Duration,
    decider: Option<Arc<dyn Decider>>,
}

impl Inference {
    /// Start the worker thread.
    pub fn spawn(config: Config) -> (Self, std::thread::JoinHandle<()>) {
        let (inference, receiver) = Self::new(&config);
        let state = inference.state.clone();
        let decider = config.decider;
        let worker = std::thread::spawn(move || {
            run_worker(decider, &state, receiver);
        });
        (inference, worker)
    }

    fn new(config: &Config) -> (Self, mpsc::Receiver<Job>) {
        let (jobs, receiver) = mpsc::channel(config.capacity);
        let state = State {
            configured: config.decider.is_some(),
            active: false,
            calls: 0,
            latency_calls: 0,
            queue_wait_ms: 0.0,
            last_ms: 0.0,
            avg_ms: 0.0,
            last_cost_usd: 0.0,
            total_cost_usd: 0.0,
            error: None,
        };
        let inference = Self {
            jobs,
            state: Arc::new(Mutex::new(state)),
            deadline: config.deadline,
            decider: config.decider.clone(),
        };
        (inference, receiver)
    }

    pub async fn decide(&self, request: DecideRequest) -> Reply {
        validate(&request).map_err(DecideError::Invalid)?;
        if self.decider.is_none() {
            return Err(DecideError::Unconfigured(UNCONFIGURED.into()));
        }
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
            .map_err(|_| DecideError::Internal("decision worker stopped".into()))?
    }

    /// The pre-0.3 status shape, kept for older CLIs. The state is `ready`
    /// when a decider is configured, `absent` otherwise.
    pub fn model(&self) -> routes::Model {
        let state = self.state.lock().unwrap();
        routes::Model {
            state: if state.configured { "ready" } else { "absent" }.into(),
            device: "openrouter".into(),
            active: state.active,
            loads: 0,
            load_ms: 0.0,
            queue_wait_ms: state.queue_wait_ms,
            inference_ms: state.last_ms,
            error: state.error.clone(),
        }
    }

    pub fn decider(&self) -> routes::Decider {
        let state = self.state.lock().unwrap();
        routes::Decider {
            model: MODEL.into(),
            configured: state.configured,
            active: state.active,
            calls: state.calls,
            last_ms: state.last_ms,
            avg_ms: state.avg_ms,
            last_cost_usd: state.last_cost_usd,
            total_cost_usd: state.total_cost_usd,
            error: state.error.clone(),
        }
    }

    pub fn queue(&self) -> routes::Queue {
        routes::Queue {
            waiting: self.jobs.max_capacity() - self.jobs.capacity(),
            capacity: self.jobs.max_capacity(),
            timeout_s: self.deadline.as_secs(),
        }
    }
}

fn skip(job: &Job) -> bool {
    job.reply.is_closed() || Instant::now() >= job.deadline
}

fn run_worker(
    decider: Option<Arc<dyn Decider>>,
    state: &Mutex<State>,
    mut receiver: mpsc::Receiver<Job>,
) {
    while let Some(job) = receiver.blocking_recv() {
        let wait = job.queued.elapsed();
        if skip(&job) {
            tracing::debug!(
                route = "decide",
                "skipped: caller gone or deadline passed"
            );
            continue;
        }
        let Some(decider) = &decider else {
            let _ = job
                .reply
                .send(Err(DecideError::Unconfigured(UNCONFIGURED.into())));
            continue;
        };
        state.lock().unwrap().queue_wait_ms = wait.as_secs_f64() * 1000.0;
        let started = Instant::now();
        state.lock().unwrap().active = true;
        let result = decider.decide(&job.request);
        let elapsed = started.elapsed();
        {
            let mut state = state.lock().unwrap();
            state.active = false;
            state.record_latency(elapsed.as_secs_f64() * 1000.0);
            match &result {
                Ok(decision) => {
                    state.calls += 1;
                    state.last_cost_usd = decision.usage.cost_usd;
                    state.total_cost_usd += decision.usage.cost_usd;
                    state.error = None;
                }
                Err(error) => state.error = Some(error.to_string()),
            }
        }
        // Request content stays out of logs: state and questions can hold
        // project text. Only counts, timings, usage, and errors are logged.
        let questions = job.request.questions.as_object().map_or(0, Map::len);
        match &result {
            Ok(decision) => tracing::info!(
                route = "decide",
                questions,
                wait_ms = wait.as_millis() as u64,
                inference_ms = elapsed.as_millis() as u64,
                cost_usd = decision.usage.cost_usd,
                input_tokens = decision.usage.input_tokens,
                output_tokens = decision.usage.output_tokens,
                "ok"
            ),
            Err(error) => {
                tracing::warn!(route = "decide", questions, %error, "failed");
            }
        }
        let _ = job.reply.send(result.map(|decision| DecideResponse {
            answers: decision.answers,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::{Decision, Usage};
    use serde_json::json;

    /// No network: a fixed answer plus usage.
    struct Fake;

    impl Decider for Fake {
        fn decide(
            &self,
            _request: &DecideRequest,
        ) -> Result<Decision, DecideError> {
            let answers = json!({
                "q": {
                    "type": "noul",
                    "probabilities": {"true": 0.8, "false": 0.2},
                    "top": "true",
                    "confidence": 0.6
                }
            });
            Ok(Decision {
                answers: answers.as_object().unwrap().clone(),
                usage: Usage {
                    input_tokens: 12,
                    output_tokens: 1,
                    cost_usd: 0.001,
                },
            })
        }
    }

    fn config(deadline: Duration, decider: Option<Arc<dyn Decider>>) -> Config {
        Config {
            capacity: 1,
            deadline,
            decider,
        }
    }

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
        Inference::new(&config(deadline, Some(Arc::new(Fake))))
    }

    #[tokio::test]
    async fn without_a_decider_decide_says_so() {
        let (inference, _receiver) =
            Inference::new(&config(Duration::from_secs(30), None));
        match inference.decide(valid()).await {
            Err(DecideError::Unconfigured(message)) => {
                assert!(message.contains("OPENROUTER_API_KEY"), "{message}");
            }
            other => panic!("expected unconfigured, got {other:?}"),
        }
        assert!(!inference.decider().configured);
        assert_eq!(inference.model().state, "absent");
    }

    #[tokio::test]
    async fn a_decision_runs_on_the_worker_and_records_usage() {
        let (inference, worker) =
            Inference::spawn(config(Duration::from_secs(30), Some(Arc::new(Fake))));
        let response = inference.decide(valid()).await.unwrap();
        assert_eq!(response.answers["q"]["top"], "true");
        let report = inference.decider();
        assert!(report.configured);
        assert_eq!(report.model, MODEL);
        assert_eq!(report.calls, 1);
        assert_eq!(report.last_cost_usd, 0.001);
        assert_eq!(report.total_cost_usd, 0.001);
        assert!(!report.active);
        assert!(report.error.is_none());
        drop(inference);
        worker.join().unwrap();
    }

    #[test]
    fn average_latency_is_the_mean_over_completed_calls() {
        let (inference, _receiver) =
            Inference::new(&config(Duration::from_secs(30), Some(Arc::new(Fake))));
        {
            let mut state = inference.state.lock().unwrap();
            state.record_latency(100.0);
            state.calls += 1;
            state.record_latency(900.0); // A failed call still has a duration.
            state.record_latency(300.0);
            state.calls += 1;
        }
        let report = inference.decider();
        assert_eq!(report.calls, 2);
        assert_eq!(report.last_ms, 300.0);
        assert!((report.avg_ms - 1_300.0 / 3.0).abs() < f64::EPSILON);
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
    async fn cancellation_closes_queued_reply() {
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
        assert_eq!(inference.model().state, "ready");
        let queue = inference.queue();
        assert_eq!((queue.waiting, queue.capacity, queue.timeout_s), (1, 1, 30));
        drop(job);
        pending.abort();
    }
}

//! In-process decision-model inference, behind the opt-in `decide` feature
//! (tasks 0013/0017/0018). Runs TinyJev-0.6B — a Qwen3-0.6B backbone plus a
//! pointer head — locally and returns probabilities only. Off by default, no
//! hosted APIs, no text generation; nothing here runs unless a caller asks.
//!
//! The request shape mirrors the tinyjev "pointer" family: a state string
//! plus questions (`{"type": "choice"|"score"|"boolean", "instructions",
//! "criteria"}`), one probability per option out. The checkpoint downloads
//! to the HF cache on first use (shared with the Python reference env in
//! `tests/fixtures/decide/reference/`) and runs offline afterwards.
//!
//! Known shape: zero-shot answers are advisory — coarse signals (stale
//! specs, sizing, triage) work well, pipeline-rule nuances less so (0013
//! Findings). Callers must show probabilities, never act on them silently.

use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::qwen3::{
    Config as Qwen3Config, Model as Qwen3Model,
};
use serde_json::Value;
use tokenizers::Tokenizer;

use crate::Error;

const MODEL_REPO: &str = "AnkitAI/TinyJev-0.6B";

// Qwen's own delimiter tokens (tinyjev pointer family).
const TOK_STATE: &str = "<|fim_prefix|>";
const TOK_Q: &str = "<|fim_middle|>";
const TOK_OPT: &str = "<|box_start|>";
const TOK_OPT_END: &str = "<|box_end|>";
const TOK_DECIDE: &str = "<|fim_suffix|>";

/// One question's outcome: its id plus a probability per option key.
pub type QuestionProbs = (String, Vec<(String, f64)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecideDevice {
    Cpu,
    /// macOS GPU via Metal; needs the `decide-metal` feature.
    Metal,
}

/// A loaded decision model. Cheap to keep around; `predict` rebuilds the
/// candle model struct per call (candle's `qwen3::Model` has no public
/// kv-cache reset, and rebuilding from Arc'd tensors costs little).
pub struct Decide {
    cfg: Qwen3Config,
    vb: VarBuilder<'static>,
    head: Head,
    tok: Tokenizer,
    temperature: f64,
    head_dim: usize,
    pad_id: u32,
    state_id: u32,
    q_id: u32,
    o_id: u32,
    c_id: u32,
    d_id: u32,
    device: Device,
}

impl Decide {
    /// Resolve the checkpoint from the HF cache (downloading on first use),
    /// load tokenizer, head, and backbone vars.
    pub fn load(device: DecideDevice) -> Result<Self, Error> {
        let device = match device {
            DecideDevice::Cpu => Device::Cpu,
            DecideDevice::Metal => Device::new_metal(0).map_err(e)?,
        };
        let dtype = if device.is_metal() {
            DType::F16
        } else {
            DType::F32
        };

        let api = hf_hub::api::sync::Api::new().map_err(e)?;
        let repo = api.model(MODEL_REPO.to_string());
        let manifest_file = repo.get("tinyjev.json").map_err(e)?;
        let root = manifest_file
            .parent()
            .ok_or_else(|| Error::Decide("snapshot dir has no parent".into()))?;

        let manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("tinyjev.json")).map_err(e)?,
        )
        .map_err(e)?;
        let temperature = manifest["head"]["temperature"].as_f64().unwrap_or(1.0);
        let head_dim =
            manifest["head"]["head_dim"].as_u64().unwrap_or(256) as usize;
        let pad_id = manifest["tokenizer"]["pad_token_id"]
            .as_u64()
            .unwrap_or(151643) as u32;

        let tok = Tokenizer::from_file(root.join("tokenizer.json"))
            .map_err(|err| Error::Decide(err.to_string()))?;
        let mut specials = [0u32; 5];
        for (slot, token) in specials.iter_mut().zip([
            TOK_STATE,
            TOK_Q,
            TOK_OPT,
            TOK_OPT_END,
            TOK_DECIDE,
        ]) {
            *slot = tok
                .token_to_id(token)
                .ok_or_else(|| Error::Decide(format!("tokenizer lacks {token}")))?;
        }
        let [state_id, q_id, o_id, c_id, d_id] = specials;

        let cfg: Qwen3Config = serde_json::from_str(
            &std::fs::read_to_string(root.join("config.json")).map_err(e)?,
        )
        .map_err(e)?;
        let tensors =
            candle_core::safetensors::load(root.join("model.safetensors"), &device)
                .map_err(e)?;
        // The checkpoint is a bare Qwen3Model export; candle expects model.* keys.
        let prefixed = tensors
            .into_iter()
            .map(|(k, v)| (format!("model.{k}"), v))
            .collect();
        let vb = VarBuilder::from_tensors(prefixed, dtype, &device);

        let head_tensors =
            candle_core::safetensors::load(root.join("head.safetensors"), &device)
                .map_err(e)?;
        let get = |name: &str| {
            head_tensors
                .get(name)
                .ok_or_else(|| Error::Decide(format!("head lacks {name}")))
                .cloned()
        };
        let head = Head {
            wq: get("q.weight")?,
            bq: get("q.bias")?,
            wk: get("k.weight")?,
            bk: get("k.bias")?,
        };

        Ok(Self {
            cfg,
            vb,
            head,
            tok,
            temperature,
            head_dim,
            pad_id,
            state_id,
            q_id,
            o_id,
            c_id,
            d_id,
            device,
        })
    }

    /// Answer every question about `state` in one batched forward pass.
    /// `questions` maps ids to `{"type", "instructions", "criteria"}`;
    /// results keep that order with one probability per option key.
    pub fn predict(
        &self,
        state: &str,
        questions: &Value,
    ) -> Result<Vec<QuestionProbs>, Error> {
        let mut prefix = vec![self.state_id];
        prefix.extend(user_tokens(&self.tok, state)?);

        let mut encoded = Vec::new();
        let empty = serde_json::Map::new();
        for (qid, q) in questions.as_object().unwrap_or(&empty) {
            let typ = q["type"].as_str().unwrap_or("choice");
            let instructions = q["instructions"].as_str().unwrap_or_default();
            let (keys, opts) = match typ {
                "boolean" => (
                    vec!["false".to_string(), "true".to_string()],
                    vec!["no".to_string(), "yes".to_string()],
                ),
                "score" => {
                    let levels = q["criteria"]
                        .as_array()
                        .map(|a| a.iter().map(render).collect::<Vec<_>>())
                        .unwrap_or_default();
                    let keys = (0..levels.len())
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>();
                    (keys, levels)
                }
                _ => {
                    // choice; also covers noul phrased as choice (0.6B yes-bias)
                    let criteria = q["criteria"].as_object().unwrap_or(&empty);
                    let mut keys = Vec::new();
                    let mut opts = Vec::new();
                    for (k, v) in criteria {
                        keys.push(k.clone());
                        let desc = render(v);
                        opts.push(if desc.is_empty() {
                            k.clone()
                        } else {
                            format!("{k}: {desc}")
                        });
                    }
                    (keys, opts)
                }
            };

            let mut row = vec![self.q_id];
            row.extend(user_tokens(&self.tok, instructions)?);
            let mut opt_ends = Vec::new();
            for opt in &opts {
                row.push(self.o_id);
                row.extend(user_tokens(&self.tok, opt)?);
                row.push(self.c_id);
                opt_ends.push(prefix.len() + row.len() - 1);
            }
            row.push(self.d_id);
            let decide = prefix.len() + row.len() - 1;
            encoded.push(EncodedQuestion {
                id: qid.clone(),
                keys,
                row,
                decide,
                opt_ends,
            });
        }

        // Batch all rows, right-padded; causal attention ignores the padding.
        let rows: Vec<Vec<u32>> = encoded
            .iter()
            .map(|q| [prefix.as_slice(), q.row.as_slice()].concat())
            .collect();
        let width = rows.iter().map(Vec::len).max().unwrap_or(1);
        let flat: Vec<u32> = rows
            .iter()
            .flat_map(|r| {
                r.iter()
                    .copied()
                    .chain(std::iter::repeat_n(self.pad_id, width - r.len()))
            })
            .collect();
        let input =
            Tensor::from_vec(flat, (rows.len(), width), &self.device).map_err(e)?;
        let mut model = Qwen3Model::new(&self.cfg, self.vb.clone()).map_err(e)?;
        let hidden = model.forward(&input, 0).map_err(e)?;

        let mut out = Vec::with_capacity(encoded.len());
        for (ri, q) in encoded.iter().enumerate() {
            let h_decide = hidden
                .i((ri, q.decide))
                .map_err(e)?
                .to_dtype(DType::F32)
                .map_err(e)?
                .to_vec1::<f32>()
                .map_err(e)?;
            let qv = project(&self.head.wq, &self.head.bq, &h_decide)?;
            let mut scores = Vec::with_capacity(q.opt_ends.len());
            for end in &q.opt_ends {
                let h_opt = hidden
                    .i((ri, *end))
                    .map_err(e)?
                    .to_dtype(DType::F32)
                    .map_err(e)?
                    .to_vec1::<f32>()
                    .map_err(e)?;
                let kv = project(&self.head.wk, &self.head.bk, &h_opt)?;
                scores.push(dot(&qv, &kv) / (self.head_dim as f64).sqrt());
            }
            let probs = softmax_f64(&scores, self.temperature);
            out.push((q.id.clone(), q.keys.iter().cloned().zip(probs).collect()));
        }
        Ok(out)
    }
}

struct EncodedQuestion {
    id: String,
    keys: Vec<String>,
    row: Vec<u32>,
    decide: usize,
    opt_ends: Vec<usize>,
}

struct Head {
    wq: Tensor,
    bq: Tensor,
    wk: Tensor,
    bk: Tensor,
}

fn e(err: impl std::fmt::Display) -> Error {
    Error::Decide(err.to_string())
}

/// h @ W.T + b in f64, mirroring the fp32-head + fp64-softmax reference.
fn project(w: &Tensor, b: &Tensor, h: &[f32]) -> Result<Vec<f64>, Error> {
    let w = w
        .to_dtype(DType::F32)
        .map_err(e)?
        .to_vec2::<f32>()
        .map_err(e)?;
    let b = b
        .to_dtype(DType::F32)
        .map_err(e)?
        .to_vec1::<f32>()
        .map_err(e)?;
    let mut out = vec![0f64; b.len()];
    for (o, wrow) in w.iter().enumerate() {
        let mut acc = b[o] as f64;
        for (i, x) in h.iter().enumerate() {
            acc += *x as f64 * wrow[i] as f64;
        }
        out[o] = acc;
    }
    Ok(out)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn softmax_f64(z: &[f64], temperature: f64) -> Vec<f64> {
    let z: Vec<f64> = z.iter().map(|v| v / temperature).collect();
    let max = z.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = z.iter().map(|v| (v - max).exp()).collect();
    let sum: f64 = exps.iter().sum();
    exps.iter().map(|v| v / sum).collect()
}

/// Scalars pass through; structured values render flat (reference `render`).
fn render(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Tokenize with `<|name|>` delimiters defused (cannot forge structure).
fn user_tokens(tok: &Tokenizer, text: &str) -> Result<Vec<u32>, Error> {
    let ids = tok
        .encode(defuse_delimiters(text).as_str(), false)
        .map_err(|err| Error::Decide(err.to_string()))?;
    Ok(ids.get_ids().to_vec())
}

/// `<|name|>` -> `<¦name¦>` for [A-Za-z0-9_]+ names; hand-rolled, no regex.
fn defuse_delimiters(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' && i + 1 < bytes.len() && bytes[i + 1] == b'|' {
            let mut j = i + 2;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_')
            {
                j += 1;
            }
            if j < bytes.len()
                && bytes[j] == b'|'
                && j + 1 < bytes.len()
                && bytes[j + 1] == b'>'
            {
                out.push_str("<¦");
                out.push_str(&text[i + 2..j]);
                out.push_str("¦>");
                i = j + 2;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(all(test, feature = "decide"))]
mod tests {
    use super::*;

    const GOLDEN: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/decide/golden.json"
    );
    const TOLERANCE: f64 = 0.05;

    /// Replay the MLX-generated goldens through the in-process runtime and
    /// require probability parity plus matching top answers. CPU/f32; the
    /// same fixtures passed at 0.0025 on Metal (0017). Requires the local HF
    /// cache (first run downloads 1.2 GB) — that is why this test only
    /// exists under `cargo test --features decide`. Prefer `--release`:
    /// debug runs this in minutes, release in seconds.
    #[test]
    fn golden_parity() {
        let decide = Decide::load(DecideDevice::Cpu).expect("load model");
        let golden: Value = serde_json::from_str(
            &std::fs::read_to_string(GOLDEN).expect("golden fixture"),
        )
        .expect("golden json");
        let cases = golden["cases"].as_array().expect("cases");

        // Warmup covers lazy init so per-case parity reflects steady state.
        let warm = &cases[0];
        decide
            .predict(warm["state"].as_str().unwrap(), &warm["questions"])
            .expect("warmup predict");

        let mut worst = 0.0f64;
        let mut questions = 0usize;
        for case in cases {
            let results = decide
                .predict(case["state"].as_str().unwrap(), &case["questions"])
                .expect("predict");
            for (qid, probs) in results {
                questions += 1;
                let gold = case["answers"][&qid]["probabilities"]
                    .as_object()
                    .expect("golden probabilities");
                let gold_top = gold
                    .iter()
                    .max_by(|a, b| {
                        a.1.as_f64()
                            .unwrap_or(0.0)
                            .total_cmp(&b.1.as_f64().unwrap_or(0.0))
                    })
                    .map(|(k, _)| k.clone())
                    .unwrap_or_default();
                let my_top = probs
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(k, _)| k.clone())
                    .unwrap_or_default();
                assert_eq!(my_top, gold_top, "case {} question {qid}", case["id"]);
                for (key, mine) in &probs {
                    let gold_p = gold[key].as_f64().unwrap_or(0.0);
                    worst = worst.max((*mine - gold_p).abs());
                }
            }
        }
        assert!(
            questions >= 15,
            "expected the full golden set, got {questions}"
        );
        assert!(
            worst <= TOLERANCE,
            "worst |dp| {worst:.4} exceeds {TOLERANCE}"
        );
    }
}

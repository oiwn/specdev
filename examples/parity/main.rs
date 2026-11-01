//! Golden parity for the decide runtime (tasks 0018/0019).
//!
//! Not a test on purpose: parity loads the 1.2 GB model and crawls in debug
//! builds, which stalled every hook that enabled features. Run explicitly:
//!
//! ```text
//! cargo run --release --features decide --example parity [-- --device metal]
//! ```
//!
//! Each golden case is piped through the real `specdev decide` CLI (so the
//! check covers the public surface end to end, stdin/JSON included — one
//! model load per case, ~2 s each), every probability is compared against
//! the MLX-generated goldens, and the process exits non-zero on any argmax
//! mismatch or |dp| beyond the tolerance.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/decide/golden.json"
);
const TOLERANCE: f64 = 0.05;

fn top_of(map: &serde_json::Map<String, Value>) -> String {
    map.iter()
        .max_by(|a, b| {
            a.1.as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b.1.as_f64().unwrap_or(0.0))
        })
        .map(|(k, _)| k.clone())
        .unwrap_or_default()
}

fn main() {
    let mut device = "cpu".to_string();
    let mut bin = std::env::var("CARGO_BIN_EXE_specdev")
        .ok()
        .filter(|value| std::path::Path::new(value).exists())
        .unwrap_or_else(|| "specdev".to_string());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--device" => device = args.next().unwrap_or_default(),
            "--bin" => bin = args.next().unwrap_or_default(),
            other => panic!("unknown arg {other:?} (use --device, --bin)"),
        }
    }
    if !bin.contains('/') {
        println!(
            "note: driving the installed `{bin}` — it must be a decide-feature build"
        );
    }

    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(GOLDEN).expect("golden fixture"),
    )
    .expect("golden json");
    let cases = golden["cases"].as_array().expect("cases");
    println!(
        "goldens: {} cases via {bin} decide --device {device}",
        cases.len()
    );

    let mut worst = 0.0f64;
    let mut questions = 0usize;
    let mut mismatches = 0usize;
    let start = std::time::Instant::now();
    for case in cases {
        let id = case["id"].as_str().unwrap_or("?");
        let request = serde_json::json!({"state": case["state"], "questions": case["questions"]});
        let output = Command::new(&bin)
            .args(["decide", "--device", &device])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .and_then(|mut child| {
                let mut stdin = child.stdin.take().expect("stdin");
                stdin.write_all(request.to_string().as_bytes())?;
                drop(stdin);
                child.wait_with_output()
            })
            .expect("spawn specdev decide");
        if !output.status.success() {
            eprintln!("case {id}: specdev decide exited with failure");
            std::process::exit(1);
        }
        let answers: Value =
            serde_json::from_slice(&output.stdout).expect("answers json");
        for (qid, answer) in answers["answers"].as_object().expect("answers") {
            questions += 1;
            let gold = case["answers"][qid]["probabilities"]
                .as_object()
                .expect("golden probabilities");
            let mine = answer["probabilities"].as_object().expect("probabilities");
            let (gold_top, my_top) = (top_of(gold), top_of(mine));
            let mut dmax = 0.0f64;
            for (key, value) in gold {
                let d = (value.as_f64().unwrap_or(0.0)
                    - mine.get(key).and_then(Value::as_f64).unwrap_or(0.0))
                .abs();
                dmax = dmax.max(d);
            }
            worst = worst.max(dmax);
            let ok = gold_top == my_top && dmax <= TOLERANCE;
            if !ok {
                mismatches += 1;
            }
            println!(
                "{:<24} {:<12} {} dmax={:.4} top={}{}",
                id,
                qid,
                if ok { "ok " } else { "DIFF" },
                dmax,
                my_top,
                if ok {
                    String::new()
                } else {
                    format!(" (golden {gold_top})")
                },
            );
        }
    }

    let elapsed = start.elapsed().as_secs_f64();
    println!();
    println!(
        "questions={questions} mismatches={mismatches} worst |dp|={worst:.4} (tol {TOLERANCE}) in {elapsed:.0}s"
    );
    if mismatches > 0 || worst > TOLERANCE {
        eprintln!("parity failed");
        std::process::exit(1);
    }
    println!("parity ok");
}

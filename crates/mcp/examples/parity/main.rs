//! Golden parity for the decide runtime (tasks 0018/0019).
//!
//! Not a test on purpose: parity loads the 1.2 GB model and crawls in debug
//! builds, which stalled every hook that enabled features. Run explicitly:
//!
//! ```text
//! cargo run -p specdev-mcp --release --example parity
//! ```
//!
//! Each golden case calls the running MCP endpoint through curl; weights
//! stay shared in the server. Every probability is compared against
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
    let url = std::env::var("SPECDEV_MCP_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:3847/mcp".into());
    let token = std::env::var("SPECDEV_MCP_TOKEN").expect("SPECDEV_MCP_TOKEN");

    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(GOLDEN).expect("golden fixture"),
    )
    .expect("golden json");
    let cases = golden["cases"].as_array().expect("cases");
    println!("goldens: {} cases via {url}", cases.len());

    let mut worst = 0.0f64;
    let mut questions = 0usize;
    let mut mismatches = 0usize;
    let start = std::time::Instant::now();
    for case in cases {
        let id = case["id"].as_str().unwrap_or("?");
        let request = serde_json::json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"decide", "arguments":{"state": case["state"], "questions": case["questions"]}, "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28", "io.modelcontextprotocol/clientCapabilities":{}}}});
        let output = Command::new("curl")
            .args([
                "--silent",
                "--show-error",
                "--fail-with-body",
                "--max-time",
                "120",
                &url,
                "-H",
                &format!("Authorization: Bearer {token}"),
                "-H",
                "Content-Type: application/json",
                "-H",
                "Accept: application/json, text/event-stream",
                "-H",
                "MCP-Protocol-Version: 2026-07-28",
                "-H",
                "Mcp-Method: tools/call",
                "-H",
                "Mcp-Name: decide",
                "--data-binary",
                "@-",
            ])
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
            .expect("spawn curl for MCP parity");
        if !output.status.success() {
            eprintln!("case {id}: MCP call failed");
            std::process::exit(1);
        }
        let response: Value =
            serde_json::from_slice(&output.stdout).expect("MCP response JSON");
        assert_eq!(response["result"]["isError"], false, "{response}");
        let answers: Value = serde_json::from_str(
            response["result"]["content"][0]["text"]
                .as_str()
                .expect("tool result text"),
        )
        .expect("answers JSON");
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

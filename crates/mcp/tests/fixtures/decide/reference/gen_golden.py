"""Generate golden outputs for the Rust decide spike parity check.

Runs TinyJev-0.6B over specdev-shaped decisions, records inputs, answers,
probabilities, and warm per-case latency into ../golden/golden.json.

Dev-time reference only — the specdev runtime is Rust-only.
"""

import json
import time
from pathlib import Path

import tinyjev

GOLDEN = Path(__file__).resolve().parent.parent / "golden.json"

# Each case: id, state, questions. noul questions are phrased as two-option
# choice questions (0.6B yes-bias on statement-form noul).
CASES = [
    {
        "id": "priority-ready-queue",
        "state": (
            "specdev ready queue, all drafts approved: "
            "0013 local decision model spike (5 files, optional ML deps), "
            "0014 rust code stats (6 files, new syn dependency), "
            "0015 task priority ranking (5 files), "
            "0016 task complexity hint (4 files). "
            "No task in progress. 0015 and 0016 depend on 0013."
        ),
        "questions": {
            "next": {
                "type": "choice",
                "instructions": "Which task should be taken first?",
                "criteria": {
                    "0013": "the spike others depend on",
                    "0014": "independent stats work",
                    "0015": "depends on 0013",
                    "0016": "depends on 0013",
                },
            }
        },
    },
    {
        "id": "blocked-task-triage",
        "state": (
            "specdev task 0007 status blocked, blocked_reason: verify failed "
            "three times, attempts exhausted at max_attempts 3. All acceptance "
            "commands still fail with a linking error in tests."
        ),
        "questions": {
            "next": {
                "type": "choice",
                "instructions": "What should happen next?",
                "criteria": {
                    "human-decides": "the user must decide where the task goes",
                    "agent-fixes": "the agent tries another repair",
                    "archive": "drop the task",
                },
            },
            "urgency": {
                "type": "score",
                "instructions": "How urgent is resolving this blocked task?",
                "criteria": ["whenever", "this week", "today", "now"],
            },
        },
    },
    {
        "id": "draft-complexity",
        "state": (
            "specdev draft task: replace the hand-written YAML parser with a "
            "real one. Plan has 7 steps, scope lists 9 files including every "
            "task module and two test files. The quality gate warns on scope "
            "size and word count."
        ),
        "questions": {
            "size": {
                "type": "score",
                "instructions": "How large is this task really?",
                "criteria": ["tiny", "normal", "large", "split-it"],
            },
            "action": {
                "type": "choice",
                "instructions": "What should the planner do?",
                "criteria": {
                    "split": "break it into smaller ordered tasks",
                    "grade": "raise the size grade and keep one task",
                    "ignore": "ship it as is",
                },
            },
        },
    },
    {
        "id": "scope-violation",
        "state": (
            "specdev check reports out-of-scope: the active task 0014 has "
            "scope src/stats.rs, src/main.rs, src/output.rs, specdev.toml, "
            "README.md, tests/cli.rs but the working tree also modifies "
            "src/check.rs to register a new warning."
        ),
        "questions": {
            "in-scope": {
                "type": "choice",
                "instructions": "Is src/check.rs inside the declared scope?",
                "criteria": {
                    "yes": "the file is covered by the scope contract",
                    "no": "the file is outside the scope contract",
                },
            },
            "remedy": {
                "type": "choice",
                "instructions": "What is the correct remedy?",
                "criteria": {
                    "declare": "add the path with task scope add --reason",
                    "revert": "undo the change to the file",
                    "nothing": "leave it as is",
                },
            },
        },
    },
    {
        "id": "verify-failure",
        "state": (
            "specdev task at stage verify: cargo test fails with 2 broken "
            "tests in the new module, everything else passes. The plan boxes "
            "are all ticked."
        ),
        "questions": {
            "stage": {
                "type": "choice",
                "instructions": "Where should the task go?",
                "criteria": {
                    "fix": "back to fix for repairs",
                    "review": "forward to review anyway",
                    "blocked": "block the task",
                },
            }
        },
    },
    {
        "id": "stale-ctx",
        "state": (
            "specs/ctx.md still points at task 0009 as active, but 0009 was "
            "moved to done two days ago and 0013 is now in progress. The Next "
            "section references an approval that already happened."
        ),
        "questions": {
            "stale": {
                "type": "choice",
                "instructions": "Is ctx.md stale?",
                "criteria": {
                    "yes": "it no longer matches reality",
                    "no": "it is current",
                },
            },
            "action": {
                "type": "choice",
                "instructions": "What should the agent do first?",
                "criteria": {
                    "reconcile": "update pointer and Next to match reality",
                    "ask": "ask the user what the focus is",
                    "nothing": "leave it",
                },
            },
        },
    },
    {
        "id": "changelog-hygiene",
        "state": (
            "CHANGELOG.md has 412 lines. The quality gate warns past 400 "
            "lines. Entries older than the last release describe task files "
            "long archived."
        ),
        "questions": {
            "compress": {
                "type": "choice",
                "instructions": "Should older entries be compressed now?",
                "criteria": {
                    "yes": "fold old entries, history lives in git",
                    "no": "keep every entry forever",
                },
            }
        },
    },
    {
        "id": "grade-sizing",
        "state": (
            "specdev task proposes adding a vendored schema validator: "
            "14 files change, plan has 11 steps, two new dependencies. The "
            "project keeps a small dependency tree by policy."
        ),
        "questions": {
            "size": {
                "type": "score",
                "instructions": "How large is this task?",
                "criteria": ["tiny", "normal", "large", "split-it"],
            },
            "deps": {
                "type": "choice",
                "instructions": "Are two new dependencies acceptable here?",
                "criteria": {
                    "no": "justify each or drop them",
                    "yes": "take them without question",
                },
            },
        },
    },
    {
        "id": "depends-satisfied",
        "state": (
            "Task 0015 depends on 0013. 0013 sits in approval status: plan "
            "ticked, acceptance ticked, summary written, waiting for the "
            "user's word. No other task is in progress."
        ),
        "questions": {
            "start": {
                "type": "choice",
                "instructions": "May 0015 start now?",
                "criteria": {
                    "yes": "approval tasks do not hold the active slot",
                    "no": "a dependency must be fully done first",
                },
            }
        },
    },
    {
        "id": "review-verdict",
        "state": (
            "specdev review of task 0014: the diff adds src/stats.rs with "
            "unit tests, wires the command through the Report trait, and "
            "README documents it. One plan step promised e2e coverage of the "
            "JSON output shape, but tests/cli.rs only checks text output."
        ),
        "questions": {
            "verdict": {
                "type": "choice",
                "instructions": "What is the review verdict?",
                "criteria": {
                    "changes": "send back to fix for the missing e2e",
                    "approve": "accept and move to approval",
                },
            }
        },
    },
]


def main() -> None:
    agent = tinyjev.load("TinyJev-0.6B")

    # Warmup: first call pays MLX graph build; goldens measure warm calls.
    agent.predict({"state": "warmup", "questions": {"w": {
        "type": "choice", "instructions": "warm?",
        "criteria": {"a": "a", "b": "b"},
    }}})

    cases = []
    total_ms = 0.0
    for case in CASES:
        result = agent.predict({"state": case["state"], "questions": case["questions"]})
        model_ms = result["execution"]["model_ms"]
        total_ms += model_ms
        answers = result["states"][0]["answers"]
        cases.append({
            "id": case["id"],
            "state": case["state"],
            "questions": case["questions"],
            "answers": answers,
            "model_ms": model_ms,
        })
        top = {k: a.get("choice", a.get("score")) for k, a in answers.items()}
        print(f"{case['id']:24s} {model_ms:7.1f} ms  {top}")

    meta = agent.metadata if hasattr(agent, "metadata") else {}
    doc = {
        "schema_version": "specdev-golden-v1",
        "generated": time.strftime("%Y-%m-%d"),
        "model": {
            "name": "TinyJev-0.6B",
            "family": "kev",
            "backend": "mlx (python reference)",
            "snapshot": "c559c2f7ea95069f92af8b999f512345bbb87d22",
            "temperature": 1.0,
            "meta": meta,
        },
        "cases": cases,
        "total_model_ms": total_ms,
        "case_count": len(cases),
    }
    GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    GOLDEN.write_text(json.dumps(doc, indent=2) + "\n")
    print(f"\nwrote {GOLDEN} ({len(cases)} cases, {total_ms:.0f} ms total)")


if __name__ == "__main__":
    main()

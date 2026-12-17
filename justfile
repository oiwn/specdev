# specdev experiment kit — decision-model probes from the decide skill (0020).
# Recipes pipe a JSON request into `specdev decide`, which asks the running
# specdev-server (start it with `specdev service start`; Metal is the default
# device on Apple Silicon, `SPECDEV_SERVER_DEVICE=cpu` forces the CPU).
#
# The experiment: log every answer with its outcome, one line per probe in
# decisions.log — `date | probe | answer (p, conf) | RIGHT/WRONG/UNSURE`.

set positional-arguments := true

# Static website: Zola only (built-in Sass); no Node/npm.
site-build:
    sh website/scripts/build.sh build

site-dev:
    sh website/scripts/build.sh dev

site-check:
    sh website/scripts/build.sh check

site-frames:
    TZ=UTC cargo test -p specdev site_frames -- --ignored

# Install the CLI and the server with the embedded SurrealKV store (the
# default; the clean server build takes several minutes).
install-embedded:
    cargo install --locked --path .
    cargo install --locked --path crates/server
    specdev service restart

# Install the CLI and the small remote-only server, for a remote SurrealDB
# set with SURREALDB_* (advanced setup, docs/server.md).
install-remote:
    cargo install --locked --path .
    cargo install --locked --path crates/server --no-default-features
    specdev service restart


# Score how much an open (or done) task should be prioritized: just jev-priority 0012
jev-priority n:
    #!/bin/sh
    set -e
    f=$(ls specs/tasks/"$1"-*.md 2>/dev/null || ls specs/tasks/done/"$1"-*.md 2>/dev/null) || { echo "no task $1" >&2; exit 1; }
    jq -Rs '{state: ., questions: {priority: {type: "score", instructions: "How much should this task be prioritized right now?", criteria: ["do later", "whenever", "soon", "next up"]}}}' < "$f" \
        | specdev decide | sed "s/^/$(basename "$f" .md): /"

# Rank every open task by the same priority score
jev-rank:
    #!/bin/sh
    set -e
    for f in specs/tasks/0*.md; do
        [ -f "$f" ] || continue
        jq -Rs '{state: ., questions: {priority: {type: "score", instructions: "How much should this task be prioritized right now?", criteria: ["do later", "whenever", "soon", "next up"]}}}' < "$f" \
            | specdev decide | sed "s/^/$(basename "$f" .md)  /"
    done

# Read a claimed approval quote: just jev-approval "ok done, ship it"
jev-approval q:
    #!/bin/sh
    jq -Rn --arg q "$1" '{state: ("Agent claims this approval from the human: " + $q), questions: {reading: {type: "choice", instructions: "Is this a real acceptance of finished work?", criteria: {accept: "plain acceptance of the result", conditional: "acceptance only after further changes", reject: "rejects or asks for rework", not_an_approval: "a question, comment, or unrelated text"}}}}' \
        | specdev decide

# Classify an acceptance item: just jev-acceptance "cargo test"
jev-acceptance item:
    #!/bin/sh
    jq -Rn --arg q "$1" '{state: ("Acceptance item from a task file: " + $q), questions: {kind: {type: "choice", instructions: "What kind of acceptance item is this?", criteria: {runnable_command: "an exact command to run", observable_behavior: "a checkable outcome", vague: "not verifiable as written"}}}}' \
        | specdev decide

# Route a bullet to its spec home: just jev-route "some bullet text"
jev-route bullet:
    #!/bin/sh
    jq -Rn --arg q "$1" '{state: ("A bullet inside specs/ctx.md: " + $q), questions: {home: {type: "choice", instructions: "Where does this bullet belong?", criteria: {ctx: "the current focus, needed for active work", overview: "durable architecture or gotchas", roadmap: "committed future direction", ideas: "an uncommitted possibility", changelog: "finished work"}}}}' \
        | specdev decide

# Verdict of a task's ## Review section: just jev-review specs/tasks/done/0013-local-decision-model-spike.md
jev-review f:
    #!/bin/sh
    set -e
    awk '/^## Review/{flag=1;next}/^## /{flag=0}flag' "$1" | jq -Rs '{state: ., questions: {verdict: {type: "choice", instructions: "What does this review conclude?", criteria: {approve: "the work ships as is", request_changes: "changes are needed first"}}}}' \
        | specdev decide

# Triage a GitHub issue (kind + friction): just jev-issue 25
jev-issue n:
    #!/bin/sh
    set -e
    gh issue view "$1" --json title,body -q '"\(.title)\n---\n\(.body)"' \
        | jq -Rs '{state: ., questions: {kind: {type: "choice", instructions: "What kind of issue is this?", criteria: {bug: "something behaves wrongly", feature: "a new capability", chore: "cleanup, tooling, or hygiene", question: "asks or explores without demanding change"}}, heat: {type: "score", instructions: "How much friction is behind this issue?", criteria: ["none", "mild", "annoying", "painful"]}}}' \
        | specdev decide --format toon

# What to do with a file's worst hotspot: just jev-hotspot src/task/transition.rs
jev-hotspot f:
    #!/bin/sh
    set -e
    specdev stats "$1" --format json | jq -r '.files[0].functions | max_by(.complexity) | "Function \(.name) in a Rust codebase: cyclomatic complexity \(.complexity), nesting depth \(.nesting), \(.length) lines long."' \
        | jq -Rs '{state: ., questions: {action: {type: "choice", instructions: "What should be done with this function?", criteria: {refactor: "split it before touching it again", note: "record in cleanup notes, fix when next touched", leave: "the complexity is essential to the problem"}}}}' \
        | specdev decide

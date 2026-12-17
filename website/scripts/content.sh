#!/bin/sh
# Stage generated Zola pages. The Markdown guides in docs/ remain authoritative.
set -eu
cd "$(dirname "$0")/.."
rm -rf content
mkdir -p content/docs
printf '+++\ntitle = "specdev"\n+++\n' > content/_index.md
printf '+++\ntitle = "Documentation"\nsort_by = "weight"\n+++\n' > content/docs/_index.md
for slug in workflow tui crew; do
    case "$slug" in
        workflow) title=Workflow ;;
        tui) title=TUI ;;
        crew) title=Crew ;;
    esac
    printf '+++\ntitle = "%s"\ntemplate = "%s.html"\n+++\n' "$title" "$slug" > "content/$slug.md"
done
stage() {
    source_file=$1
    title=$2
    description=$3
    weight=$4
    {
        printf '+++\ntitle = "%s"\ndescription = "%s"\nweight = %s\n[extra]\nsource = "%s.md"\n+++\n\n' "$title" "$description" "$weight" "$source_file"
        cat "../docs/$source_file.md"
    } > "content/docs/$source_file.md"
}
stage getting-started 'Getting started' 'Install the CLI, set up a project, and point your agent at the specs.' 1
stage commands 'Commands & workflow' 'Every command and the task pipeline from draft to done.' 2
stage configuration 'Configuration' 'specdev.toml: task contract, acceptance defaults, scope, and quality limits.' 3
stage server 'Local server' 'Install and run specdev-server for Rust code stats and advisory hosted-Jev decisions.' 4

# Agent docs: one page per bundled skill, plus the specdev skill's references.
# The Markdown in skills/ stays the only source; nothing here is committed.
python3 scripts/stage_agents.py

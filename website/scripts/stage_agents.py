"""Stage agent docs: one page per bundled skill, plus the specdev skill's references.

The Markdown in skills/ stays the only source; nothing here is committed.
Run from website/ (content.sh does).
"""

import os
import sys
from glob import glob

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import markdown_publish as mp  # noqa: E402

website = os.getcwd()
repo = os.path.dirname(website)
skills_dir = os.path.join(repo, "skills")
agents_dir = os.path.join(website, "content", "agents")

REF_DESCRIPTIONS = {
    "cli.md": "Every command, flag, exit code, and output format of the specdev CLI.",
    "config.md": "Every specdev.toml key: the task contract, limits, scope, and TUI settings.",
    "examples.md": "Worked examples: spec editing, a stored task from draft to done, and compression.",
}


def toml_string(value):
    escaped = (
        str(value)
        .replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\r", "\\r")
        .replace("\n", "\\n")
        .replace("\t", "\\t")
    )
    return f'"{escaped}"'


def ref_title(text, fallback):
    first = text.split("\n", 1)[0]
    if first.startswith("#") and first[1:2].isspace() and first[1:].strip():
        return first[1:].strip()
    return fallback


def ref_description(text, filename, fallback):
    if filename in REF_DESCRIPTIONS:
        return REF_DESCRIPTIONS[filename]
    lines = text.splitlines(keepends=True)
    start = 0
    while start < len(lines) and (not lines[start].strip() or lines[start].startswith("#")):
        start += 1
    paragraph = []
    for line in lines[start:]:
        if not line.strip() or line.startswith("#"):
            break
        paragraph.append(line)
    description = mp.flatten(" ".join(paragraph))
    if not description:
        return fallback
    return description[:177].rstrip() + "..." if len(description) > 180 else description


def front(fields, extra):
    lines = ["+++"] + fields + ["", "[extra]"] + extra + ["+++", "", ""]
    return "\n".join(lines)


os.mkdir(agents_dir)
mp.write(os.path.join(agents_dir, "_index.md"), """+++
title = "Agent skills"
description = "The bundled skill files that teach coding agents the specdev workflow and their roles."
sort_by = "weight"
template = "agents.html"

[extra]
markdown = "agents/index.md"
+++

The same skill files `specdev skill install` writes to an agent's skills folder, straight
from `skills/` in this repository. Each skill teaches a role; `specdev` also has reference pages.
""")

for weight, skill_path in enumerate(sorted(glob(os.path.join(skills_dir, "*", "SKILL.md"))), 1):
    skill_dir = os.path.basename(os.path.dirname(skill_path))
    try:
        meta, body = mp.split_skill(mp.read(skill_path))
    except ValueError as error:
        sys.exit(f"{skill_dir}/SKILL.md: {error}")
    name = mp.flatten(meta.get("name") or skill_dir)
    description = mp.flatten(meta.get("description"))
    source = f"skills/{skill_dir}/SKILL.md"
    refs = sorted(glob(os.path.join(skills_dir, skill_dir, "references", "*.md")))
    head = [f"title = {toml_string(name)}", f"description = {toml_string(description)}", f"weight = {weight}"]
    if not refs:
        page = front(
            head + ['template = "agent.html"'],
            [f"skill_source = {toml_string(source)}", f"markdown = {toml_string(f'agents/{skill_dir}.md')}"],
        )
        mp.write(os.path.join(agents_dir, f"{skill_dir}.md"), page + body)
        continue
    section_dir = os.path.join(agents_dir, skill_dir)
    os.mkdir(section_dir)
    page = front(
        head + ['sort_by = "weight"', 'template = "agent-section.html"'],
        [f"skill_source = {toml_string(source)}", f"markdown = {toml_string(f'agents/{skill_dir}/index.md')}"],
    )
    mp.write(os.path.join(section_dir, "_index.md"), page + body)
    for ref_weight, ref_path in enumerate(refs, 1):
        ref_file = os.path.basename(ref_path)
        ref_text = mp.read(ref_path)
        title = ref_title(ref_text, ref_file[:-3])
        ref_front = front(
            [
                f"title = {toml_string(title)}",
                f"description = {toml_string(ref_description(ref_text, ref_file, title))}",
                f"weight = {ref_weight}",
                'template = "agent.html"',
            ],
            [
                f"skill_source = {toml_string(f'skills/{skill_dir}/references/{ref_file}')}",
                f"markdown = {toml_string(f'agents/{skill_dir}/{ref_file}')}",
                f"source_group = {toml_string(skill_dir)}",
            ],
        )
        mp.write(os.path.join(section_dir, ref_file), ref_front + ref_text)

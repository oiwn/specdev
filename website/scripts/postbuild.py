"""Publish the plain Markdown copies and llms.txt after `zola build`."""

import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import markdown_publish as mp  # noqa: E402

website = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
repo = os.path.dirname(website)
content_dir = os.path.join(website, "content")
public_dir = os.path.join(website, "public")

entries = mp.entries(content_dir)
mp.write_copies(entries, repo, public_dir)

zola = mp.read(os.path.join(website, "zola.toml"))


def zola_value(pattern):
    match = re.search(pattern, zola, re.M)
    return match.group(1) if match else ""


base_url = zola_value(r'^base_url\s*=\s*"([^"]+)"')
if not base_url.endswith("/"):
    base_url += "/"
site_title = zola_value(r'^title\s*=\s*"([^"]+)"')
site_description = zola_value(r'^description\s*=\s*"([^"]*)"')


def weight(entry):
    return mp.to_int(entry["meta"].get("weight"))


docs = [e for e in entries if e["rel"].startswith("docs/")]
docs.sort(key=lambda e: (0 if e["rel"] == "docs/_index.md" else 1, weight(e), e["rel"]))

agents = [e for e in entries if e["rel"].startswith("agents/")]
by_rel = {e["rel"]: e for e in agents}


def agent_key(entry):
    rel = entry["rel"]
    if rel == "agents/_index.md":
        return (0, 0, 0, 0, rel)
    child = re.fullmatch(r"agents/([^/]+)/([^/]+)\.md", rel)
    if child and child.group(2) != "_index":
        parent = by_rel.get(f"agents/{child.group(1)}/_index.md")
        return (1, weight(parent) if parent else 0, 1, weight(entry), rel)
    return (1, weight(entry), 0, 0, rel)


agents.sort(key=agent_key)


def llms_line(entry):
    title = entry["meta"].get("title", "")
    return f"- [{title}]({base_url}{entry['public_rel']}): {mp.llms_description(entry)}"


lines = [
    f"# {site_title}",
    "",
    f"> {site_description}",
    "",
    "Documentation and bundled agent skills, also available as plain Markdown at the links below.",
    "",
    "## For people",
    "",
]
lines += [llms_line(e) for e in docs]
lines += ["", "## For agents", ""]
lines += [llms_line(e) for e in agents]
lines.append("")

mp.write(os.path.join(public_dir, "llms.txt"), "\n".join(lines))

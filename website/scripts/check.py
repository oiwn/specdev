"""Validate generated local URLs, fragments, assets, agent docs, and Markdown copies."""

import html as htmllib
import json
import os
import re
import sys
from glob import glob
from urllib.parse import unquote_plus, urlsplit

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import markdown_publish as mp  # noqa: E402

scripts_dir = os.path.dirname(os.path.abspath(__file__))
website = os.path.dirname(scripts_dir)
repo = os.path.dirname(website)
root = os.path.join(website, "public")
content = os.path.join(website, "content")
base = "/specdev/"
errors = []
pages = glob(os.path.join(root, "**", "*.html"), recursive=True)


def expand(path, directory):
    return os.path.normpath(os.path.join(directory, path))


def inside(target):
    return target.startswith(root + "/") and os.path.isfile(target)


def first_group(match):
    return next((g for g in match.groups() if g is not None), None)


guides = ["getting-started", "commands", "configuration", "server"]
for name in guides:
    source = mp.read(os.path.join(repo, "docs", f"{name}.md"))
    staged = mp.read(os.path.join(content, "docs", f"{name}.md"))
    if staged.split("+++\n", 2)[-1] != "\n" + source:
        errors.append(f"{name}: staged content differs from source")
staged_names = [os.path.basename(p)[:-3] for p in glob(os.path.join(content, "docs", "*.md"))]
if sorted(staged_names) != sorted(guides + ["_index"]):
    errors.append("Unexpected stale staged guide")

# Every skill in skills/ has a staged agent page; the specdev references have pages too.
expected_agent_files = ["agents/_index.md"]
for skill_path in sorted(glob(os.path.join(repo, "skills", "*", "SKILL.md"))):
    skill_dir = os.path.basename(os.path.dirname(skill_path))
    try:
        front, body = mp.split_skill(mp.read(skill_path))
    except ValueError as error:
        errors.append(f"{skill_dir}/SKILL.md: invalid YAML front matter: {error}")
        continue
    name = str(front.get("name") or "").strip()
    description = mp.flatten(front.get("description"))
    refs = sorted(glob(os.path.join(repo, "skills", skill_dir, "references", "*.md")))
    staged_rel = f"agents/{skill_dir}/_index.md" if refs else f"agents/{skill_dir}.md"
    expected_agent_files.append(staged_rel)
    staged_path = os.path.join(content, staged_rel)
    if os.path.isfile(staged_path):
        meta, staged_body = mp.parse_frontmatter(mp.read(staged_path))
        if meta.get("title") != name:
            errors.append(f"{staged_rel}: title differs from SKILL.md name")
        if meta.get("description") != description:
            errors.append(f"{staged_rel}: description differs from SKILL.md description")
        if staged_body != body:
            errors.append(f"{staged_rel}: body differs from SKILL.md without its front matter")
        if meta.get("extra.skill_source") != f"skills/{skill_dir}/SKILL.md":
            errors.append(f"{staged_rel}: source differs from skills/{skill_dir}/SKILL.md")
    else:
        errors.append(f"missing staged agent page for {skill_dir}: {staged_rel}")
    for ref_path in refs:
        ref_file = os.path.basename(ref_path)
        ref_rel = f"agents/{skill_dir}/{ref_file}"
        ref_source = f"skills/{skill_dir}/references/{ref_file}"
        expected_agent_files.append(ref_rel)
        staged_ref_path = os.path.join(content, ref_rel)
        if not os.path.isfile(staged_ref_path):
            errors.append(f"missing staged reference page: {ref_rel}")
            continue
        ref_meta, ref_body = mp.parse_frontmatter(mp.read(staged_ref_path))
        if not ref_meta.get("title", "").strip():
            errors.append(f"{ref_rel}: title missing")
        if not ref_meta.get("description", "").strip():
            errors.append(f"{ref_rel}: description missing")
        if ref_body != mp.read(ref_path):
            errors.append(f"{ref_rel}: body differs from {ref_source}")
        if ref_meta.get("extra.skill_source") != ref_source:
            errors.append(f"{ref_rel}: source differs from {ref_source}")
actual_agent_files = [
    os.path.relpath(p, content) for p in glob(os.path.join(content, "agents", "**", "*.md"), recursive=True)
]
if sorted(actual_agent_files) != sorted(expected_agent_files):
    stale = sorted(set(actual_agent_files) - set(expected_agent_files))
    errors.append(f"Unexpected stale staged agent pages: {', '.join(stale)}")

content_files = glob(os.path.join(content, "docs", "**", "*.md"), recursive=True) + glob(
    os.path.join(content, "agents", "**", "*.md"), recursive=True
)
for path in content_files:
    rel = os.path.relpath(path, content)
    if os.path.basename(rel) == "_index.md":
        html_rel = os.path.join(os.path.dirname(rel), "index.html")
    else:
        html_rel = os.path.join(rel[:-3], "index.html")
    if not os.path.isfile(os.path.join(root, html_rel)):
        errors.append(f"missing generated page for {rel}: {html_rel}")

entries = mp.entries(content)
md_map = mp.source_map(entries)
for entry in entries:
    dest = os.path.join(root, entry["public_rel"])
    if not os.path.isfile(dest):
        errors.append(f"missing Markdown copy: {entry['public_rel']}")
        continue
    if mp.read(dest) != mp.published_copy(entry, md_map, repo):
        errors.append(f"Markdown copy differs from source: {entry['public_rel']}")

llms_path = os.path.join(root, "llms.txt")
if os.path.isfile(llms_path):
    expected_llms = {
        e["public_rel"]: (e["meta"].get("title", ""), mp.llms_description(e)) for e in entries
    }
    seen_llms = set()
    for lineno, line in enumerate(mp.read(llms_path).splitlines(), 1):
        if not line.startswith("- ["):
            continue
        match = re.fullmatch(r"- \[([^\]]+)\]\(([^)]+)\): (.+)", line)
        if not match:
            errors.append(f"llms.txt:{lineno}: expected '- [title](url): description'")
            continue
        title, raw_url, description = match.groups()
        url = urlsplit(raw_url)
        if not (url.hostname == "oiwn.github.io" and url.path.startswith(base) and not url.fragment and not url.query):
            errors.append(f"llms.txt:{lineno}: URL must be absolute under {base}: {raw_url}")
            continue
        rel_path = url.path[len(base):]
        if not inside(mp.join(root, rel_path)):
            errors.append(f"llms.txt:{lineno}: missing target: {raw_url}")
            continue
        if rel_path in seen_llms:
            errors.append(f"llms.txt:{lineno}: duplicate entry: {raw_url}")
        seen_llms.add(rel_path)
        expected = expected_llms.get(rel_path)
        if not expected:
            errors.append(f"llms.txt:{lineno}: unexpected entry: {raw_url}")
            continue
        if title != expected[0]:
            errors.append(f"llms.txt:{lineno}: title differs for {rel_path}")
        if description != expected[1]:
            errors.append(f"llms.txt:{lineno}: description differs for {rel_path}")
    for rel_path in sorted(set(expected_llms) - seen_llms):
        errors.append(f"llms.txt: missing entry for {rel_path}")
else:
    errors.append("missing llms.txt")


def unfenced_lines(text):
    in_fence = False
    for line in text.splitlines(keepends=True):
        if mp.is_fence(line):
            in_fence = not in_fence
        elif not in_fence:
            yield line


def markdown_links(text):
    links = []
    for line in unfenced_lines(text):
        visible = re.sub(r"`[^`]*`", "", line)
        links += re.findall(r'\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)', visible)
    return links


def heading_slugs(text):
    slugs = set()
    for line in unfenced_lines(text):
        match = re.fullmatch(r"#{1,6}\s+(.+?)\s*#*\s*", line)
        if match:
            title = match.group(1).strip()
            slugs.add(re.sub(r"\s+", "-", re.sub(r"[^\w\s-]", "", title.lower())))
    return slugs


slug_cache = {}
for entry in entries:
    copy_path = os.path.join(root, entry["public_rel"])
    if not os.path.isfile(copy_path):
        continue
    for raw in markdown_links(mp.read(copy_path)):
        url = urlsplit(raw)
        if url.scheme:
            if url.scheme not in ("http", "https"):
                errors.append(f"{entry['public_rel']}: unsupported Markdown link scheme: {raw}")
            continue
        if raw.startswith("//"):
            continue
        target = expand(url.path, os.path.dirname(copy_path)) if url.path else copy_path
        if not inside(target):
            errors.append(f"{entry['public_rel']}: missing Markdown link target: {raw}")
            continue
        if not url.fragment:
            continue
        if target not in slug_cache:
            slug_cache[target] = heading_slugs(mp.read(target))
        if unquote_plus(url.fragment).lower() not in slug_cache[target]:
            errors.append(f"{entry['public_rel']}: missing Markdown heading for fragment: {raw}")

SCRIPT_OPEN = re.compile(r"<script(?=[\s/>])", re.I)
SCRIPT = re.compile(r"""<script(?=[\s/>])((?:"[^"]*"|'[^']*'|[^'">])*)>(.*?)</script\s*>""", re.I | re.S)
ATTRIBUTE = re.compile(r"""\s+([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?""")
DEMO = re.compile(r"""\sdata-demo\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))""", re.I)
HREF = re.compile(r"""\b(?:href|src)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))""", re.I)
ID = re.compile(r"""\bid\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))""", re.I)
LOCAL_JS = re.compile(r"/specdev/js/(?:[\w-]+/)*[\w.-]+\.js")


def check_demo(page, raw):
    url = urlsplit(htmllib.unescape(raw))
    path = url.path
    if (
        (url.hostname and url.hostname != "oiwn.github.io")
        or (url.scheme and url.scheme not in ("http", "https"))
        or (path.startswith("/") and not path.startswith(base))
    ):
        errors.append(f"{page}: demo URL must be local: {raw}")
        return
    if path.startswith(base):
        target = expand(path[len(base):], root)
    else:
        target = expand(path, os.path.dirname(page))
    if not inside(target):
        errors.append(f"{page}: missing demo file: {raw}")
        return
    try:
        demo = json.loads(mp.read(target))
    except ValueError as error:
        errors.append(f"{page}: invalid demo {raw}: {error}")
        return
    sequence = "events" if isinstance(demo, dict) and demo.get("type") == "crew" else "frames"
    if not (isinstance(demo, dict) and isinstance(demo.get(sequence), list) and demo[sequence]):
        errors.append(f"{page}: demo JSON requires a nonempty {sequence} array: {raw}")
        return

    def bad_event(event):
        hold = event.get("hold_ms") if isinstance(event, dict) else None
        return (
            not isinstance(event, dict)
            or not isinstance(event.get("caption"), str)
            or not isinstance(hold, int)
            or isinstance(hold, bool)
            or hold <= 0
        )

    if sequence == "events" and any(bad_event(e) for e in demo[sequence]):
        errors.append(f"{page}: crew demo events require a caption and positive hold_ms: {raw}")


def check_link(page, raw):
    raw = htmllib.unescape(raw)
    url = urlsplit(raw)
    if url.scheme and url.scheme not in ("http", "https"):
        return
    if url.hostname and url.hostname != "oiwn.github.io":
        return
    path = url.path
    if path.startswith("/"):
        if not path.startswith(base):
            errors.append(f"{page}: URL escapes project base: {raw}")
            return
        target = mp.join(root, path[len(base):])
    else:
        target = expand(path, os.path.dirname(page)) if path else page
    if os.path.isdir(target):
        target = os.path.join(target, "index.html")
    if not inside(target):
        errors.append(f"{page}: missing local target: {raw}")
        return
    if url.fragment:
        ids = [htmllib.unescape(first_group(m)) for m in ID.finditer(mp.read(target))]
        if unquote_plus(url.fragment) not in ids:
            errors.append(f"{page}: missing fragment: {raw}")


for page in pages:
    html = mp.read(page)
    scripts = SCRIPT.findall(html)
    if len(SCRIPT_OPEN.findall(html)) != len(scripts):
        errors.append(f"{page}: malformed script tag")
    for attributes, body in scripts:
        sources = [
            next((g for g in m.groups()[1:] if g is not None), "")
            for m in ATTRIBUTE.finditer(attributes)
            if m.group(1).lower() == "src"
        ]
        source = htmllib.unescape(sources[0] if sources else "")
        path = source.removeprefix("https://oiwn.github.io")
        allowed = LOCAL_JS.fullmatch(path) is not None
        if not (len(sources) == 1 and not body.strip() and allowed and os.path.isfile(mp.join(root, path.removeprefix(base)))):
            errors.append(f"{page}: scripts must load a local /specdev/js/ asset and have no inline code")
    for match in DEMO.finditer(html):
        check_demo(page, first_group(match))
    for match in HREF.finditer(html):
        check_link(page, first_group(match))

if errors:
    sys.exit("\n".join(errors))
print(
    f"Checked {len(pages)} HTML pages: local links, fragments, assets, /specdev/ base, local script sources, "
    "demo JSON, agent docs, Markdown copies, and llms.txt."
)

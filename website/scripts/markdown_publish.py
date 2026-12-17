"""Shared Markdown publishing rules for content staging, the post-build step, and check.py.

Standard library only, so the site builds on any macOS or Linux machine with python3.
"""

import json
import os
import posixpath
import re
from glob import glob

FRONTMATTER = re.compile(r"\A\+\+\+\r?\n(.*?)\r?\n\+\+\+\r?\n?", re.S)
SKILL_FRONTMATTER = re.compile(r"\A---\r?\n(.*?)\r?\n---\r?\n?", re.S)
LEADING_NEWLINE = re.compile(r"\A\r?\n")
UNQUOTE_ESCAPES = {"n": "\n", "r": "\r", "t": "\t", '"': '"', "\\": "\\"}


def read(path):
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="") as f:
        f.write(text)


def join(root, rel):
    """Join like Ruby's File.join: a leading slash in rel never escapes root."""
    return root.rstrip("/") + "/" + rel.lstrip("/")


def flatten(value):
    return re.sub(r"\s+", " ", "" if value is None else str(value)).strip()


def to_int(value):
    match = re.match(r"\s*([+-]?\d+)", "" if value is None else str(value))
    return int(match.group(1)) if match else 0


def unquote(value):
    value = value.strip()
    if not (len(value) >= 2 and value.startswith('"') and value.endswith('"')):
        return value
    return re.sub(r"\\(.)", lambda m: UNQUOTE_ESCAPES.get(m.group(1), m.group(1)), value[1:-1])


def parse_frontmatter(text):
    """Parse a Zola TOML front matter block into flat keys (`extra.source`)."""
    match = FRONTMATTER.match(text)
    if not match:
        return {}, text
    meta = {}
    section = None
    for line in match.group(1).splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        header = re.fullmatch(r"\[(.+)\]", line)
        if header:
            section = header.group(1).strip()
            continue
        pair = re.fullmatch(r"([A-Za-z0-9_]+)\s*=\s*(.+)", line)
        if not pair:
            continue
        key = pair.group(1)
        meta[f"{section}.{key}" if section else key] = unquote(pair.group(2))
    body = LEADING_NEWLINE.sub("", text[match.end():], count=1)
    return meta, body


def parse_yaml_scalar(raw):
    raw = raw.strip()
    if raw.startswith('"'):
        return json.loads(raw)
    if raw.startswith("'"):
        if len(raw) < 2 or not raw.endswith("'"):
            raise ValueError(f"unterminated quoted value: {raw}")
        return raw[1:-1].replace("''", "'")
    return raw or None


def parse_simple_yaml(text):
    """Parse the flat `key: value` YAML that SKILL.md front matter uses.

    Supports plain, quoted, and block (`>` and `|`) scalars; anything else is an error.
    """
    meta = {}
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        line = lines[i]
        i += 1
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        pair = re.fullmatch(r"([A-Za-z0-9_-]+):(?:\s+(.*))?\s*", line)
        if not pair:
            raise ValueError(f"unsupported YAML line: {line}")
        key, raw = pair.group(1), (pair.group(2) or "").strip()
        block = re.fullmatch(r"([>|])([+-]?)", raw)
        if block:
            style, chomp = block.groups()
            body = []
            while i < len(lines) and (not lines[i].strip() or lines[i][:1] in (" ", "\t")):
                body.append(lines[i])
                i += 1
            indents = [len(l) - len(l.lstrip()) for l in body if l.strip()]
            cut = min(indents) if indents else 0
            body = [l[cut:] if l.strip() else "" for l in body]
            while body and not body[-1]:
                body.pop()
            if style == "|":
                value = "\n".join(body)
            else:
                value = ""
                for l in body:
                    if not l:
                        value += "\n"
                    elif value and not value.endswith("\n"):
                        value += " " + l
                    else:
                        value += l
            meta[key] = value if chomp == "-" else value + "\n"
            continue
        parts = [raw]
        while i < len(lines) and lines[i][:1] in (" ", "\t") and lines[i].strip():
            parts.append(lines[i].strip())
            i += 1
        meta[key] = parse_yaml_scalar(" ".join(parts))
    return meta


def split_skill(text):
    """Split a SKILL.md into its YAML front matter and body; raises ValueError."""
    match = SKILL_FRONTMATTER.match(text)
    if not match:
        raise ValueError("skill missing YAML front matter")
    meta = parse_simple_yaml(match.group(1))
    body = LEADING_NEWLINE.sub("", text[match.end():], count=1)
    return meta, body


def public_rel(rel):
    if posixpath.basename(rel) == "_index.md":
        return posixpath.join(posixpath.dirname(rel), "index.md")
    return rel


def source_repo(rel, meta):
    if rel.startswith("docs/"):
        source = meta.get("extra.source")
        return posixpath.join("docs", source) if source else None
    if rel.startswith("agents/"):
        return meta.get("extra.skill_source")
    return None


def entries(content_dir):
    files = []
    for section in ("docs", "agents"):
        files.extend(glob(os.path.join(content_dir, section, "**", "*.md"), recursive=True))
    result = []
    for path in sorted(files):
        rel = os.path.relpath(path, content_dir)
        meta, body = parse_frontmatter(read(path))
        result.append({
            "rel": rel,
            "public_rel": public_rel(rel),
            "meta": meta,
            "body": body,
            "source_repo": source_repo(rel, meta),
        })
    return result


def source_map(entries):
    return {e["source_repo"]: e["public_rel"] for e in entries if e["source_repo"]}


LINK = re.compile(r'(\]\()([^)\s]+)((?:\s+"[^"]*")?\))')
SCHEME = re.compile(r"\A[a-z][a-z0-9+.-]*:", re.I)


def is_fence(line):
    return line.lstrip().startswith(("```", "~~~"))


def rewrite_links(text, source, public, mapping):
    """Point links between source files at their published Markdown copies."""
    if not source:
        return text
    source_dir = posixpath.dirname(source)
    public_dir = posixpath.dirname(public)

    def replace(m):
        opening, target, closing = m.groups()
        if SCHEME.match(target) or target.startswith(("//", "#")):
            return m.group(0)
        path, _, fragment = target.partition("#")
        if not path:
            return m.group(0)
        if path.startswith("/"):
            clean = posixpath.normpath(path.lstrip("/"))
        else:
            clean = posixpath.normpath(posixpath.join(source_dir, path))
        mapped = mapping.get(clean)
        if not mapped:
            return m.group(0)
        rel = posixpath.relpath(mapped, public_dir or ".")
        return f"{opening}{rel}#{fragment}{closing}" if fragment else f"{opening}{rel}{closing}"

    out = []
    in_fence = False
    for line in text.splitlines(keepends=True):
        if is_fence(line):
            in_fence = not in_fence
            out.append(line)
        elif in_fence:
            out.append(line)
        else:
            out.append(LINK.sub(replace, line))
    return "".join(out)


def published_copy(entry, mapping, repo_root):
    source = entry["source_repo"]
    text = read(os.path.join(repo_root, source)) if source else entry["body"]
    return rewrite_links(text, source, entry["public_rel"], mapping)


def llms_description(entry):
    description = flatten(entry["meta"].get("description"))
    if description:
        return description
    return f"Overview of specdev {entry['meta'].get('title', '').lower()}."


def write_copies(entries, repo_root, public_dir):
    mapping = source_map(entries)
    for entry in entries:
        dest = os.path.join(public_dir, entry["public_rel"])
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        write(dest, published_copy(entry, mapping, repo_root))

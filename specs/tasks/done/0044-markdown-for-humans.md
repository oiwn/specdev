---
id: 0044-markdown-for-humans
status: done
scope: [skills/SKILL.md, crates/cli/src/tui/render.rs, references/examples.md, crates/cli/src/md.rs, crates/cli/src/tui/doc.rs, crates/cli/src/tui/mod.rs]
created: 2026-11-17
source: specs/ideas.md Rule to format markdown for humans; operator 2026-11-17
---
# Task: markdown for humans

## Plan

- [x] Research and record in Findings: bold lead-ins vs callout blocks on real passages, the bullet-spacing threshold and its line cost, `tui-markdown` vs walking comrak, whether `specdev fmt` should enforce spacing later
- [x] `md.rs`: inline span model (strong, emphasis, code, link) on blocks and list items; soft breaks become spaces
- [x] `md.rs`: nested lists become ordered rows with `depth` and `number`; a parent item's `end`, `text`, and markers stop before its first child
- [x] TUI: render inline styles with the Markdown syntax hidden in headings, paragraphs, and list items
- [x] TUI: numbered items, nesting indent, and blank rows where the source list has blank lines between bullets
- [x] Skill: "Formatting specs" rules for highlights, bullet spacing, and long paragraphs
- [x] `references/examples.md`: one before/after example from a real spec passage

## Acceptance

- [x] cargo fmt --check
- [x] cargo build
- [x] cargo test
- [x] cargo clippy --all-targets -- -D warnings
- [x] typos
- [x] specdev check

## Summary

Readable specs: the skill now tells agents to format actively (bold key words, lead-in labels, inline code, italics, links, page structure, long-bullet spacing), and `specdev tui` now renders inline styles with the Markdown syntax hidden, numbered lists, nested items as their own rows, and blank lines between bullets.

## Manual checks

- [x] Rendering looks right on real specs in a live terminal, and a comment on a nested item lands under it — user confirmed

## Context

Two sides of one problem (operator 2026-11-17): the skill should make agents write Markdown a human reads easily, and `specdev tui` should render that Markdown well.

Operator decisions (2026-11-19): research and build in this one task; blank lines between bullets only for long bullets; the TUI hides Markdown syntax and styles the text; research picks bold lead-ins or callouts, and callouts need the operator's agreement before they are built.

House rules already in force: no tables or ASCII diagrams in specs, soft wraps, one line per paragraph or bullet.

## Findings

- **Skill stance (operator revision 2026-11-19): format actively.** The first version only allowed one bold label per bullet under a "write for plain text" opener. "Formatting specs" now asks agents to highlight what matters: bold key words, lead-in labels, inline code, italics, links, and a clear page shape.

- **Highlights: bold, no callouts.** The specs already have 121 bullets with a bold lead-in and no block quotes at all. A `> [!NOTE]` callout takes three lines where a lead-in takes none, reads noisier raw in helix, and is a dead end for review: the TUI refuses comments on block quotes and `scan` doesn't see a remark behind `>`. Compared on the `specs/ideas.md` "LLM e2e tests" entry, condensed into `references/examples.md` Example 2c.

- **Spacing threshold: 160 characters.** Measured over the 79 lists in `specs/`: 46 lists get spaced and files grow by 269 lines in total. No file passes its line limit; the largest growth is `overview.md`, 100 → 160 against 200. Thresholds of 240 and 320 add 176 and 123 lines but leave two-to-three-row bullets packed together.

- **Rendering crate: none.** `tui-markdown` 0.3.13 parses with `pulldown-cmark`, a second Markdown parser next to comrak, against the rule that all Markdown analysis goes through `md.rs`. Its default feature adds `syntect` and `ansi-to-tui`. It also returns finished text, which would lose the source lines that block selection and remark insertion need. Walking comrak's inline nodes took about 100 lines and adds no dependency.

- **`specdev fmt`: don't enforce spacing yet.** Enforcing it would rewrite 46 lists in one diff and take the call away from the writer. Revisit if agents don't follow the skill rule.

- **TUI gaps closed:** inline styles and hidden syntax in headings, paragraphs, and list items; numbered items; nested items as their own pickable rows; soft breaks; blank rows between bullets.

- **TUI gaps left open:** block quotes and tables still show as written (none in specs, tables are forbidden); code blocks inside list items are not shown (none in specs); links show their text only.

## Review

Same session as the implementation, so not an independent review. The diff matches the Plan and stays in scope, with no new dependency and no `[tui.palette]` change. Remark targeting is covered for nested and loose items, and a parent's remark lands above its children. Rendering was inspected in a detached terminal on `specs/binaries.md` and `specs/factory.md`; the operator's live check is still open.

## Log

- 2026-11-17 created: markdown for humans
- 2026-11-17 set source specs/ideas.md Rule to format markdown for humans; operator 2026-11-17
- 2026-11-17 scope add skills/SKILL.md — skill writing rules and TUI rendering; firm up after research
- 2026-11-17 scope add crates/cli/src/tui/render.rs — skill writing rules and TUI rendering; firm up after research
- 2026-11-19 scope add references/examples.md — inline model, nested list rows, item targeting, skill example
- 2026-11-19 scope add crates/cli/src/md.rs — inline model, nested list rows, item targeting, skill example
- 2026-11-19 scope add crates/cli/src/tui/doc.rs — inline model, nested list rows, item targeting, skill example
- 2026-11-19 scope add crates/cli/src/tui/mod.rs — inline model, nested list rows, item targeting, skill example
- 2026-11-19 draft approved: Approved 0044-markdown-for-humans: skill rules for readable Markdown with examples from real specs, and TUI rendering of inline styles, numbered and nested lists, and source bullet spacing; scope skills/SKILL.md, references/examples.md, crates/cli/src/md.rs, crates/cli/src/tui/render.rs, crates/cli/src/tui/doc.rs, crates/cli/src/tui/mod.rs.
- 2026-11-19 advance draft → ready
- 2026-11-19 scope approved: skills/SKILL.md, crates/cli/src/tui/render.rs, references/examples.md, crates/cli/src/md.rs, crates/cli/src/tui/doc.rs, crates/cli/src/tui/mod.rs
- 2026-11-19 advance ready → in-progress/implement
- 2026-11-19 advance in-progress/implement → in-progress/verify
- 2026-11-19 advance in-progress/verify → in-progress/review
- 2026-11-19 advance in-progress/review → approval
- 2026-11-19 advance approval → in-progress/fix (revision)
- 2026-11-19 baseline: .agents/skills/code-health/specdev.meta@18dad45850b3, .agents/skills/decide/specdev.meta@18dad45850b3
- 2026-11-19 advance in-progress/fix → in-progress/verify
- 2026-11-19 advance in-progress/verify → in-progress/review
- 2026-11-19 advance in-progress/review → approval
- 2026-11-19 approved: Accepted 0044-markdown-for-humans: skill tells agents to format actively with bold key words, lead-in labels, inline code, italics, links, page structure, and long-bullet spacing; TUI renders inline styles with syntax hidden, numbered lists, nested items as rows, and source bullet spacing; excluded: fmt enforcement of spacing.
- 2026-11-19 advance approval → done

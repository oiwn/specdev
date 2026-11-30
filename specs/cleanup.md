# Cleanup

Code smells, duplication, and refactor notes spotted while working. Read on demand only — not session context. Each entry is a `##` heading with the file or component, followed by 1-3 sentences. Not a commitment.

## Project detection (`service status`, `trust.rs` NotTrusted)

`specdev_api::trust::locate` now classifies a directory as trusted project, candidate (untrusted git repo, init hint names its git root), or outside; the server's `resolve` and the CLI's `project_slug` use it. Not yet switched: the "no specs, run specdev init" hints in scan/status/fmt/list/check/track/tui, init's own cwd check, and the cwd sent as the root header.

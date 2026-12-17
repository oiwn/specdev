//! `specdev tui`: an interactive viewer for the specs directory. Browse
//! files, read them as blocks, and drop a one-line `^^^` remark on a block.
//!
//! The TUI is the operator's instrument: it writes `^^^` lines only (the
//! agent answers with `&&&` later). It holds no project lock while running —
//! agents keep working — and takes it only for the moment of a write. Files
//! are re-parsed when they change on disk, so agent edits appear live.
//!
//! The screen is a set of tui-realm components. `app.rs` is the model — ids,
//! messages, the update that applies them, the event loop — and wires one
//! module per component: `files.rs`, `view.rs`, `composer.rs`, `help.rs`,
//! `picker.rs`, `palette.rs`, `stats_popup.rs`, `confirm.rs`. The document
//! model (`doc.rs`), the file list (`browser.rs`), the color palette
//! (`theme.rs`), and the composer's editor (`input.rs`) stay plain Rust.

pub mod app;
pub mod browser;
mod composer;
mod confirm;
pub mod doc;
mod files;
mod help;
pub mod input;
mod mail;
mod palette;
mod picker;
mod stats;
mod stats_popup;
mod stored;
pub mod theme;
pub mod themes;
mod view;

#[cfg(test)]
mod tests_behavior;

use std::path::Path;
use std::time::Duration;

use crate::Error;

/// How long the event loop waits for a key before it looks at the disk again.
const POLL: Duration = Duration::from_millis(250);

/// A pending confirmation, answered with `y`, `n`, or Esc: one slot, so
/// delete and quit prompts can never be open at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    /// Delete the `^^^` remark on this line, with its original text.
    Delete(usize, String),
    /// Delete a stored task's newest unanswered remark through the worker.
    DeleteStored {
        id: String,
        version: u64,
        block: usize,
        item: Option<usize>,
        quote: String,
        line: usize,
        original: String,
    },
    /// Approve the stored draft the operator is reading, at that version.
    Approve {
        id: String,
        version: u64,
        title: String,
    },
    DeleteTask {
        id: String,
        slug: String,
        version: u64,
        title: String,
    },
    Quit,
}

/// `specdev tui` on the project at `root`, until the operator quits.
pub fn run(root: &Path) -> Result<(), Error> {
    app::run(root)
}

/// A file's stamp for the reload check: its modification time in
/// nanoseconds, and its size.
fn stamp(meta: &std::fs::Metadata) -> (u128, u64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (mtime, meta.len())
}

/// The start of a remark for a notice: its first 40 characters, with an
/// ellipsis when there is more.
fn short(text: &str) -> String {
    let taken: String = text.chars().take(40).collect();
    if text.chars().count() > 40 {
        format!("{taken}…")
    } else {
        taken
    }
}

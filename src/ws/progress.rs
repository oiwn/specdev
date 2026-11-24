//! Live progress for `specdev ws up`: the steps of a build, shown the
//! moment they happen when stdout is a terminal, collected silently
//! otherwise. One line at a time; the single updating line (the agent
//! settle wait) is rewritten with `\r` and the ANSI clear-line sequence,
//! nothing fancier and no new crates.

use std::io::Write;

/// Owns the step list of `ws up` and, in live mode (text format on a
/// terminal), writes each step to `out` the moment it is pushed. Generic
/// over the writer so tests run over a `Vec<u8>`.
pub struct Progress<W: Write> {
    live: bool,
    out: W,
    steps: Vec<String>,
    /// A line is on screen without a trailing newline, waiting to be
    /// replaced by the next `push` on the same line.
    open: bool,
}

impl<W: Write> Progress<W> {
    pub fn new(live: bool, out: W) -> Self {
        Progress {
            live,
            out,
            steps: Vec::new(),
            open: false,
        }
    }

    /// Record a finished step; live mode prints it now, replacing any
    /// waiting line on screen.
    pub fn push(&mut self, step: String) {
        self.steps.push(step.clone());
        if self.live {
            self.clear_open();
            // Cosmetic output: a failing terminal (closed pipe) must not
            // fail the build.
            let _ = writeln!(self.out, "{step}");
            let _ = self.out.flush();
        }
    }

    /// Show (or refresh) the line of a step still in progress. Live mode
    /// only; the next `push` replaces it, non-live output stays empty.
    pub fn waiting(&mut self, line: &str) {
        if self.live {
            self.clear_open();
            let _ = write!(self.out, "{line}");
            let _ = self.out.flush();
            self.open = true;
        }
    }

    /// End the line a wait left open, so a message that follows (an error,
    /// say) starts on its own line instead of after the half-drawn one.
    pub fn end_line(&mut self) {
        if self.open {
            let _ = write!(self.out, "\r\x1b[2K\n");
            let _ = self.out.flush();
            self.open = false;
        }
    }

    /// End a redrawn line: cursor home, then the ANSI clear-line.
    fn clear_open(&mut self) {
        if self.open {
            let _ = write!(self.out, "\r\x1b[2K");
            self.open = false;
        }
    }

    /// The collected steps and the writer, for the final report.
    pub fn into_inner(self) -> (Vec<String>, W) {
        (self.steps, self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(progress: &Progress<Vec<u8>>) -> String {
        String::from_utf8(progress.out.clone()).unwrap()
    }

    #[test]
    fn live_writes_each_step_as_it_is_pushed() {
        let mut p = Progress::new(true, Vec::new());
        p.push("created workspace specdev (w1) in /repo".into());
        assert_eq!(written(&p), "created workspace specdev (w1) in /repo\n");
        p.push("tab crew (tab-2)".into());
        assert_eq!(
            written(&p),
            "created workspace specdev (w1) in /repo\ntab crew (tab-2)\n"
        );
        // Collected too, for the report's step list — printed once, never
        // again by a final summary.
        assert_eq!(p.steps.len(), 2);
        assert_eq!(written(&p).matches("tab crew").count(), 1);
    }

    #[test]
    fn non_live_writes_nothing_and_collects() {
        let mut p = Progress::new(false, Vec::new());
        p.push("tab crew (tab-2)".into());
        p.waiting("  coder: waiting for opencode… 3 s");
        p.push("  coder: opencode agent ready (idle)".into());
        let (steps, out) = p.into_inner();
        assert!(out.is_empty());
        assert_eq!(
            steps,
            [
                "tab crew (tab-2)".to_string(),
                "  coder: opencode agent ready (idle)".to_string(),
            ]
        );
    }

    #[test]
    fn waiting_line_is_cleared_and_replaced_by_the_step() {
        let mut p = Progress::new(true, Vec::new());
        p.push("tab crew (tab-2)".into());
        p.waiting("  coder: waiting for opencode… 6 s");
        p.waiting("  coder: waiting for opencode… 7 s");
        p.push("  coder: opencode agent ready (idle)".into());
        let out = written(&p);
        // What follows the last clear is the settled step alone; the
        // waiting redraws happened but none survived it.
        let (_, tail) = out.rsplit_once("\r\x1b[2K").unwrap();
        assert_eq!(tail, "  coder: opencode agent ready (idle)\n");
        assert_eq!(out.matches("waiting for").count(), 2);
    }

    #[test]
    fn end_line_clears_the_wait_and_ends_the_line() {
        let mut p = Progress::new(true, Vec::new());
        p.push("tab crew (tab-2)".into());
        p.waiting("  coder: waiting for opencode… 6 s");
        p.end_line();
        // The half-drawn wait is erased and the line closed, so an error
        // printed next starts at column 0 of a fresh line.
        assert_eq!(
            written(&p),
            "tab crew (tab-2)\n  coder: waiting for opencode… 6 s\r\x1b[2K\n"
        );
        // Nothing is left open: the next step is written as is.
        p.push("  coder: opencode agent ready (idle)".into());
        assert_eq!(
            written(&p),
            "tab crew (tab-2)\n  coder: waiting for opencode… 6 s\r\x1b[2K\n  coder: opencode agent ready (idle)\n"
        );
    }

    #[test]
    fn end_line_does_nothing_without_an_open_line() {
        let mut p = Progress::new(true, Vec::new());
        p.push("tab crew (tab-2)".into());
        p.end_line();
        assert_eq!(written(&p), "tab crew (tab-2)\n");

        let mut quiet = Progress::new(false, Vec::new());
        quiet.waiting("  coder: waiting for opencode… 6 s");
        quiet.end_line();
        assert!(quiet.out.is_empty());
    }
}

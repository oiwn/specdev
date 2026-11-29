//! `specdev stats`: per-function code statistics for Rust sources.
//!
//! `specdev-server` parses the files and caches the raw metrics (see its
//! `code` module for the metric definitions); this command asks for them,
//! applies the `[stats.rust]` thresholds from `specdev.toml`, and renders.
//! Read-only and never a gate: hotspot flags are the refactoring signal,
//! and the command exits 0 on hotspots and parse errors alike.

use std::path::{Path, PathBuf};

use serde::Serialize;
use specdev_api::routes::{self, CodeStats, CodeStatsRequest, FileMetrics};

use crate::Error;
use crate::config::{Config, StatsRust};
use crate::output::{self, Format, Report};
use crate::service::Client;

/// Analyze `paths` (files or directories, relative to the current
/// directory; the directory itself when empty) and emit the report.
pub fn run(root: &Path, paths: &[PathBuf], format: Format) -> Result<(), Error> {
    let cfg = Config::load(root)?;
    let mut request = CodeStatsRequest { paths: Vec::new() };
    for path in paths {
        let text = path.to_str().ok_or_else(|| {
            Error::Usage(format!("{} is not valid UTF-8", path.display()))
        })?;
        request.paths.push(text.to_string());
    }
    if request.paths.is_empty() {
        request.paths.push(".".to_string());
    }
    let stats: CodeStats =
        Client::from_env()?.post(routes::CODE_STATS, &request)?;
    output::emit(&StatsReport::new(stats, &cfg.stats.rust), format)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FnStats {
    pub name: String,
    /// First line of the fn item.
    pub line: u32,
    pub complexity: u32,
    pub nesting: u32,
    pub length: u32,
    /// Which thresholds this fn meets or exceeds.
    pub hotspots: Vec<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileStats {
    pub path: String,
    pub total_functions: usize,
    pub max_complexity: u32,
    pub max_nesting: u32,
    pub max_length: u32,
    pub functions: Vec<FnStats>,
    pub parse_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StatsReport {
    pub files: Vec<FileStats>,
}

impl StatsReport {
    fn new(stats: CodeStats, thresholds: &StatsRust) -> Self {
        Self {
            files: stats
                .files
                .into_iter()
                .map(|file| file_stats(file, thresholds))
                .collect(),
        }
    }
}

fn file_stats(file: FileMetrics, thresholds: &StatsRust) -> FileStats {
    let functions: Vec<FnStats> = file
        .functions
        .into_iter()
        .map(|f| {
            let mut hotspots = Vec::new();
            if f.complexity >= thresholds.complexity_warn {
                hotspots.push("complexity");
            }
            if f.nesting >= thresholds.nesting_warn {
                hotspots.push("nesting");
            }
            if f.length >= thresholds.length_warn {
                hotspots.push("length");
            }
            FnStats {
                name: f.name,
                line: f.line,
                complexity: f.complexity,
                nesting: f.nesting,
                length: f.length,
                hotspots,
            }
        })
        .collect();
    FileStats {
        path: file.path,
        total_functions: functions.len(),
        max_complexity: functions.iter().map(|f| f.complexity).max().unwrap_or(0),
        max_nesting: functions.iter().map(|f| f.nesting).max().unwrap_or(0),
        max_length: functions.iter().map(|f| f.length).max().unwrap_or(0),
        functions,
        parse_error: file.parse_error,
    }
}

impl Report for StatsReport {
    fn text(&self) -> String {
        let mut lines = Vec::new();
        let mut hotspot_total = 0usize;
        let mut fn_total = 0usize;
        for file in &self.files {
            fn_total += file.total_functions;
            let hot: Vec<&FnStats> = file
                .functions
                .iter()
                .filter(|f| !f.hotspots.is_empty())
                .collect();
            hotspot_total += hot.len();
            let flagged = if hot.is_empty() {
                String::new()
            } else {
                format!(", {} hotspot(s)", hot.len())
            };
            lines.push(format!(
                "{}: {} fns, max cc {}, deepest nesting {}, longest {} lines{}",
                file.path,
                file.total_functions,
                file.max_complexity,
                file.max_nesting,
                file.max_length,
                flagged,
            ));
            let mut hot = hot;
            hot.sort_by_key(|f| std::cmp::Reverse(f.complexity));
            for f in hot {
                lines.push(format!(
                    "  ! {}:{}  cc {}  nest {}  len {}  ({})",
                    f.name,
                    f.line,
                    f.complexity,
                    f.nesting,
                    f.length,
                    f.hotspots.join(", "),
                ));
            }
            if let Some(err) = &file.parse_error {
                lines.push(format!("  ? {err}"));
            }
        }
        lines.push(if hotspot_total == 0 {
            format!("no hotspots across {fn_total} fn(s)")
        } else {
            format!(
                "{hotspot_total} hotspot(s) across {fn_total} fn(s) — signal only, never a gate"
            )
        });
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use specdev_api::routes::FnMetrics;

    fn metrics(complexity: u32, nesting: u32, length: u32) -> FileMetrics {
        FileMetrics {
            path: "src/lib.rs".into(),
            functions: vec![FnMetrics {
                name: "a".into(),
                line: 7,
                complexity,
                nesting,
                length,
            }],
            parse_error: None,
        }
    }

    #[test]
    fn hotspots_flag_at_thresholds() {
        let thresholds = StatsRust {
            complexity_warn: 2,
            nesting_warn: 2,
            length_warn: 2,
        };
        let file = file_stats(metrics(2, 1, 1), &thresholds);
        assert_eq!(
            file.functions[0].hotspots,
            vec!["complexity"],
            "cc 2 meets warn 2"
        );
        assert_eq!((file.total_functions, file.max_complexity), (1, 2));
        let file = file_stats(metrics(1, 3, 9), &thresholds);
        assert_eq!(file.functions[0].hotspots, vec!["nesting", "length"]);
        let file = file_stats(metrics(1, 1, 1), &thresholds);
        assert!(file.functions[0].hotspots.is_empty());
    }

    #[test]
    fn report_lists_hotspots_and_parse_errors() {
        let mut broken = metrics(1, 0, 1);
        broken.path = "src/broken.rs".into();
        broken.functions.clear();
        broken.parse_error = Some("parse error: expected `)`".into());
        let report = StatsReport::new(
            CodeStats {
                files: vec![metrics(12, 1, 5), broken],
            },
            &StatsRust::default(),
        );
        let text = report.text();
        assert!(
            text.contains("src/lib.rs: 1 fns, max cc 12, deepest nesting 1, longest 5 lines, 1 hotspot(s)"),
            "{text}"
        );
        assert!(
            text.contains("  ! a:7  cc 12  nest 1  len 5  (complexity)"),
            "{text}"
        );
        assert!(text.contains("  ? parse error: expected `)`"), "{text}");
        assert!(
            text.ends_with(
                "1 hotspot(s) across 1 fn(s) — signal only, never a gate"
            )
        );
    }
}

//! Per-function code statistics parsed from the Rust AST (issue #25).
//!
//! Read-only: files are parsed, nothing is run, nothing is gated — hotspot
//! flags in the output are the refactoring signal (`stats` always exits 0).
//! Extension dispatch keeps the door open for other languages; Rust is the
//! first and only one for now.
//!
//! Metric definitions (v1, pinned by unit tests):
//! - **cyclomatic complexity** — 1 per fn, plus each `if`/`if let`/`while`/
//!   `while let`/`for`, each match arm (per arm, `|`-patterns included in
//!   their arm), each `&&`/`||` anywhere in the body, and each `?`.
//!   Closures fold into the enclosing fn; nested fns get their own entry.
//! - **max nesting depth** — deepest chain of if/loop/match blocks.
//!   `else`/`else if` nest syntactically, so an else-if chain counts deeper.
//! - **length** — span lines of the fn item, first to last, inclusive.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

use crate::Error;
use crate::config::Config;
use crate::output::{self, Format, Report};

/// Analyze `paths` (files or directories walked for `.rs`) and emit the
/// report in `format`. Never fails on hotspots or parse errors — both are
/// findings in the output, not failures of the command.
pub fn run(root: &Path, paths: &[PathBuf], format: Format) -> Result<(), Error> {
    let cfg = Config::load(root)?;
    let mut files = Vec::new();
    for path in paths {
        for file in collect_rust_files(path) {
            files.push(analyze(&file, &cfg.stats.rust));
        }
    }
    output::emit(&StatsReport { files }, format)
}

/// `.rs` files under `path`: the file itself, or a sorted recursive walk.
fn collect_rust_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut out = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    out
}

fn analyze(path: &Path, thresholds: &crate::config::StatsRust) -> FileStats {
    let entry = |functions: Vec<FnStats>, parse_error: Option<String>| FileStats {
        path: path.display().to_string(),
        total_functions: functions.len(),
        max_complexity: functions.iter().map(|f| f.complexity).max().unwrap_or(0),
        max_nesting: functions.iter().map(|f| f.nesting).max().unwrap_or(0),
        max_length: functions.iter().map(|f| f.length).max().unwrap_or(0),
        functions,
        parse_error,
    };
    if path.extension().is_some_and(|e| e != "rs") {
        return entry(
            Vec::new(),
            Some("unsupported language (Rust only for now)".to_string()),
        );
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => return entry(Vec::new(), Some(format!("read error: {err}"))),
    };
    match syn::parse_file(&source) {
        Ok(file) => entry(visit_file(&file, thresholds), None),
        Err(err) => entry(Vec::new(), Some(format!("parse error: {err}"))),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FnStats {
    pub name: String,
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
                    "  ! {}  cc {}  nest {}  len {}  ({})",
                    f.name,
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

/// Parse a source string and return per-fn stats with default thresholds.
#[cfg(test)]
fn parse_str(source: &str) -> Vec<FnStats> {
    let file = syn::parse_file(source).expect("test source parses");
    visit_file(&file, &crate::config::StatsRust::default())
}

/// Walk one file, collecting an entry per fn (free, method, trait default).
fn visit_file(
    file: &syn::File,
    thresholds: &crate::config::StatsRust,
) -> Vec<FnStats> {
    let mut visitor = FnVisitor {
        stack: Vec::new(),
        fns: Vec::new(),
    };
    visitor.visit_file(file);
    let mut fns = visitor.fns;
    for f in &mut fns {
        if f.complexity >= thresholds.complexity_warn {
            f.hotspots.push("complexity");
        }
        if f.nesting >= thresholds.nesting_warn {
            f.hotspots.push("nesting");
        }
        if f.length >= thresholds.length_warn {
            f.hotspots.push("length");
        }
    }
    fns
}

struct FnCtx {
    name: String,
    complexity: u32,
    nesting: u32,
    max_nesting: u32,
    start_line: usize,
    end_line: usize,
}

struct FnVisitor {
    stack: Vec<FnCtx>,
    fns: Vec<FnStats>,
}

impl FnVisitor {
    /// Count a decision point in the innermost fn, if any.
    fn bump(&mut self) {
        if let Some(ctx) = self.stack.last_mut() {
            ctx.complexity += 1;
        }
    }

    /// Enter an if/loop/match block: one level deeper in the innermost fn.
    fn enter(&mut self) {
        if let Some(ctx) = self.stack.last_mut() {
            ctx.nesting += 1;
            ctx.max_nesting = ctx.max_nesting.max(ctx.nesting);
        }
    }

    fn exit(&mut self) {
        if let Some(ctx) = self.stack.last_mut() {
            ctx.nesting = ctx.nesting.saturating_sub(1);
        }
    }

    fn push_fn(&mut self, name: &str, span: proc_macro2::Span) {
        self.stack.push(FnCtx {
            name: name.to_string(),
            complexity: 1,
            nesting: 0,
            max_nesting: 0,
            start_line: span.start().line,
            end_line: span.end().line,
        });
    }

    fn pop_fn(&mut self) {
        if let Some(ctx) = self.stack.pop() {
            self.fns.push(FnStats {
                name: ctx.name,
                complexity: ctx.complexity,
                nesting: ctx.max_nesting,
                length: (ctx.end_line.saturating_sub(ctx.start_line) + 1) as u32,
                hotspots: Vec::new(),
            });
        }
    }
}

impl Visit<'_> for FnVisitor {
    fn visit_item_fn(&mut self, i: &syn::ItemFn) {
        self.push_fn(&i.sig.ident.to_string(), i.span());
        visit::visit_item_fn(self, i);
        self.pop_fn();
    }

    fn visit_impl_item_fn(&mut self, i: &syn::ImplItemFn) {
        self.push_fn(&i.sig.ident.to_string(), i.span());
        visit::visit_impl_item_fn(self, i);
        self.pop_fn();
    }

    fn visit_trait_item_fn(&mut self, i: &syn::TraitItemFn) {
        if i.default.is_some() {
            self.push_fn(&i.sig.ident.to_string(), i.span());
            visit::visit_trait_item_fn(self, i);
            self.pop_fn();
        } else {
            visit::visit_trait_item_fn(self, i);
        }
    }

    fn visit_expr_if(&mut self, i: &syn::ExprIf) {
        self.bump();
        self.enter();
        visit::visit_expr_if(self, i);
        self.exit();
    }

    fn visit_expr_while(&mut self, i: &syn::ExprWhile) {
        self.bump();
        self.enter();
        visit::visit_expr_while(self, i);
        self.exit();
    }

    fn visit_expr_for_loop(&mut self, i: &syn::ExprForLoop) {
        self.bump();
        self.enter();
        visit::visit_expr_for_loop(self, i);
        self.exit();
    }

    fn visit_expr_loop(&mut self, i: &syn::ExprLoop) {
        // A loop is not a branch, but its body nests.
        self.enter();
        visit::visit_expr_loop(self, i);
        self.exit();
    }

    fn visit_expr_match(&mut self, i: &syn::ExprMatch) {
        for _ in &i.arms {
            self.bump();
        }
        self.enter();
        visit::visit_expr_match(self, i);
        self.exit();
    }

    fn visit_expr_binary(&mut self, i: &syn::ExprBinary) {
        if matches!(i.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            self.bump();
        }
        visit::visit_expr_binary(self, i);
    }

    fn visit_expr_try(&mut self, i: &syn::ExprTry) {
        self.bump();
        visit::visit_expr_try(self, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(source: &str) -> FnStats {
        let mut fns = parse_str(source);
        assert_eq!(fns.len(), 1, "expected exactly one fn: {fns:?}");
        fns.remove(0)
    }

    #[test]
    fn empty_fn_is_complexity_one() {
        let f = one("fn a() {}");
        assert_eq!(f.complexity, 1);
        assert_eq!(f.nesting, 0);
        assert_eq!(f.length, 1);
        assert!(f.hotspots.is_empty());
    }

    #[test]
    fn if_and_else_if_count_each() {
        let f =
            one("fn a(x: bool) -> u32 { if x { 1 } else if !x { 2 } else { 3 } }");
        assert_eq!(f.complexity, 3, "1 + two ifs");
    }

    #[test]
    fn match_counts_each_arm() {
        let f =
            one("fn a(x: u32) -> u32 { match x { 1 => 1, 2 | 3 => 2, _ => 3 } }");
        assert_eq!(f.complexity, 4, "1 + three arms, | folds into its arm");
    }

    #[test]
    fn boolean_ops_count() {
        let f = one("fn a(x: bool, y: bool, z: bool) -> bool { x && y || z }");
        assert_eq!(f.complexity, 3, "1 + one && + one ||");
    }

    #[test]
    fn try_operator_counts() {
        let f = one(
            "fn a() -> Result<u32, std::io::Error> { let f = std::fs::read_to_string(\"x\")?; Ok(f.len() as u32) }",
        );
        assert_eq!(f.complexity, 2, "1 + one ?");
    }

    #[test]
    fn closures_fold_into_enclosing_fn() {
        let f = one(
            "fn a(x: u32) -> u32 { let g = |v| if v > 1 { v } else { 1 }; g(x) }",
        );
        assert_eq!(f.complexity, 2, "the closure's if lands in a");
    }

    #[test]
    fn nested_fn_gets_its_own_entry() {
        let fns =
            parse_str("fn outer() { fn inner(x: bool) -> bool { x && true } }");
        assert_eq!(fns.len(), 2);
        let inner = fns.iter().find(|f| f.name == "inner").unwrap();
        assert_eq!(inner.complexity, 2);
        let outer = fns.iter().find(|f| f.name == "outer").unwrap();
        assert_eq!(outer.complexity, 1, "inner's && does not leak into outer");
    }

    #[test]
    fn loop_nests_but_does_not_branch() {
        let f = one("fn a() { loop { for _ in 0..2 {} } }");
        assert_eq!(f.complexity, 2, "1 + the for only");
        assert_eq!(f.nesting, 2);
    }

    #[test]
    fn nesting_is_deepest_control_chain() {
        let f = one(
            "fn a(x: u32) { if x > 0 { while x > 0 { match x { _ => {} } } } }",
        );
        assert_eq!(f.nesting, 3, "if > while > match");
        assert_eq!(f.complexity, 4, "1 + if + while + one arm");
    }

    #[test]
    fn length_is_span_lines() {
        let f = one("fn a() {\n    let x = 1;\n}\n");
        assert_eq!(f.length, 3);
    }

    #[test]
    fn impl_and_trait_methods_get_entries() {
        let fns = parse_str(
            "struct S;\nimpl S {\n    fn m(&self, x: bool) -> bool { x && true }\n}\ntrait T {\n    fn d(&self, x: bool) -> bool { x || false }\n}",
        );
        let m = fns.iter().find(|f| f.name == "m").unwrap();
        assert_eq!(m.complexity, 2);
        let d = fns.iter().find(|f| f.name == "d").unwrap();
        assert_eq!(d.complexity, 2);
    }

    #[test]
    fn hotspots_flag_at_thresholds() {
        let thresholds = crate::config::StatsRust {
            complexity_warn: 2,
            nesting_warn: 2,
            length_warn: 2,
        };
        let file =
            syn::parse_file("fn a(x: bool) -> u32 { if x { 1 } else { 2 } }")
                .unwrap();
        let fns = visit_file(&file, &thresholds);
        assert_eq!(fns[0].hotspots, vec!["complexity"], "cc 2 meets warn 2");
    }
}

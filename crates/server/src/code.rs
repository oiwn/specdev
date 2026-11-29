//! Per-function code statistics parsed from the Rust AST, cached per file.
//!
//! Read-only: files are parsed, nothing is run. The server returns raw
//! metrics; thresholds and hotspot flags are the CLI's business, so the
//! cache doesn't depend on project config. Rust is the only language.
//!
//! Metric definitions (v1, pinned by unit tests):
//! - **cyclomatic complexity** — 1 per fn, plus each `if`/`if let`/`while`/
//!   `while let`/`for`, each match arm (per arm, `|`-patterns included in
//!   their arm), each `&&`/`||` anywhere in the body, and each `?`.
//!   Closures fold into the enclosing fn; nested fns get their own entry.
//! - **max nesting depth** — deepest chain of if/loop/match blocks.
//!   `else`/`else if` nest syntactically, so an else-if chain counts deeper.
//! - **length** — span lines of the fn item, first to last, inclusive.
//!
//! A cached file is reused while its mtime and size are unchanged. A
//! refresh holds one lock from listing to storing, and parses on a
//! blocking thread (syn trees aren't `Send`, so only owned metrics leave).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use specdev_api::paths::{self, PathError};
use specdev_api::routes::{CodeStats, FileMetrics, FnMetrics};
use specdev_api::trust::Project;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

use crate::store::{CachedFile, Store};

/// Directory names never walked into, on top of dot-directories.
const SKIPPED_DIRS: [&str; 1] = ["target"];

#[derive(Debug, thiserror::Error)]
pub enum CodeError {
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("code stats failed: {0}")]
    Internal(String),
}

/// Stats for `requested` files and directories, spelled relative to `base`
/// (the caller's working directory, inside the project).
pub async fn stats(
    store: &Store,
    project: &Project,
    base: PathBuf,
    requested: Vec<String>,
) -> Result<CodeStats, CodeError> {
    let _refresh = store.refresh_lock().await;
    let store = store.clone();
    let project = project.clone();
    tokio::task::spawn_blocking(move || {
        refresh(&store, &project, &base, &requested)
    })
    .await
    .map_err(|error| CodeError::Internal(error.to_string()))?
}

/// One file to report: how the caller spells it, where it is, and its
/// cache key (the path relative to the canonical project root).
struct Target {
    display: String,
    full: PathBuf,
    key: String,
}

fn refresh(
    store: &Store,
    project: &Project,
    base: &Path,
    requested: &[String],
) -> Result<CodeStats, CodeError> {
    let not_found = |path: &Path| PathError::NotFound(path.display().to_string());
    let root = project
        .root
        .canonicalize()
        .map_err(|_| not_found(&project.root))?;
    let base = base.canonicalize().map_err(|_| not_found(base))?;
    if !base.starts_with(&root) {
        return Err(PathError::Escapes(base.display().to_string()).into());
    }
    let key = |full: &Path| {
        full.strip_prefix(&root)
            .unwrap_or(full)
            .to_string_lossy()
            .into_owned()
    };

    let mut targets = Vec::new();
    // Cache keys of the walked directories, each ending in `/` (empty for
    // the root): cached files under them that the walk didn't see are gone.
    let mut walked = Vec::new();
    for request in requested {
        let rel = paths::relative(request)?;
        let full = base
            .join(&rel)
            .canonicalize()
            .map_err(|_| PathError::NotFound(request.clone()))?;
        if !full.starts_with(&root) {
            return Err(PathError::Escapes(request.clone()).into());
        }
        if full.is_dir() {
            let mut prefix = key(&full);
            if !prefix.is_empty() {
                prefix.push('/');
            }
            walked.push(prefix);
            for file in rust_files(&full) {
                let below = file.strip_prefix(&full).unwrap_or(&file);
                targets.push(Target {
                    display: rel.join(below).display().to_string(),
                    key: key(&file),
                    full: file,
                });
            }
        } else {
            targets.push(Target {
                display: rel.display().to_string(),
                key: key(&full),
                full,
            });
        }
    }

    let files = targets
        .iter()
        .map(|target| file_metrics(store, &project.id, target))
        .collect();
    let seen: HashSet<&str> = targets.iter().map(|t| t.key.as_str()).collect();
    store.retain_files(&project.id, |path| {
        seen.contains(path) || !walked.iter().any(|dir| path.starts_with(dir))
    });
    Ok(CodeStats { files })
}

/// `.rs` files under `dir`, sorted by path. Symlinks are not followed, so
/// the walk can't leave the project or loop.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_ref())
                {
                    stack.push(path);
                }
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "rs")
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// The file's metrics, from the cache when its mtime and size match.
fn file_metrics(store: &Store, project_id: &str, target: &Target) -> FileMetrics {
    let entry = |functions, parse_error| FileMetrics {
        path: target.display.clone(),
        functions,
        parse_error,
    };
    if target.full.extension().is_none_or(|e| e != "rs") {
        return entry(
            Vec::new(),
            Some("unsupported language (Rust only for now)".to_string()),
        );
    }
    let stamp = fs::metadata(&target.full)
        .and_then(|meta| Ok((meta.modified()?, meta.len())));
    let (mtime, size) = match stamp {
        Ok(stamp) => stamp,
        Err(error) => {
            return entry(Vec::new(), Some(format!("read error: {error}")));
        }
    };
    if let Some(cached) = store.fresh_file(project_id, &target.key, mtime, size) {
        return entry(cached.functions, cached.parse_error);
    }
    let (functions, parse_error) = match fs::read_to_string(&target.full) {
        Ok(source) => match parse(&source) {
            Ok(functions) => (functions, None),
            Err(error) => (Vec::new(), Some(format!("parse error: {error}"))),
        },
        Err(error) => (Vec::new(), Some(format!("read error: {error}"))),
    };
    store.put_file(
        project_id,
        target.key.clone(),
        CachedFile {
            mtime,
            size,
            functions: functions.clone(),
            parse_error: parse_error.clone(),
        },
    );
    entry(functions, parse_error)
}

/// One entry per fn in `source` (free, method, trait default).
fn parse(source: &str) -> Result<Vec<FnMetrics>, syn::Error> {
    let file = syn::parse_file(source)?;
    let mut visitor = FnVisitor {
        stack: Vec::new(),
        fns: Vec::new(),
    };
    visitor.visit_file(&file);
    Ok(visitor.fns)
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
    fns: Vec<FnMetrics>,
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
            self.fns.push(FnMetrics {
                name: ctx.name,
                line: ctx.start_line as u32,
                complexity: ctx.complexity,
                nesting: ctx.max_nesting,
                length: (ctx.end_line.saturating_sub(ctx.start_line) + 1) as u32,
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

    fn parse_str(source: &str) -> Vec<FnMetrics> {
        parse(source).expect("test source parses")
    }

    fn one(source: &str) -> FnMetrics {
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
        assert_eq!(f.line, 1);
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
        let f = one("\nfn a() {\n    let x = 1;\n}\n");
        assert_eq!(f.length, 3);
        assert_eq!(f.line, 2);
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
    fn walk_skips_target_dot_dirs_and_symlinks() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path();
        for dir in ["src/deep", "target/debug", ".git", "other"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "src/b.rs",
            "src/deep/a.rs",
            "target/debug/gen.rs",
            ".git/x.rs",
            "src/notes.txt",
            "other/o.rs",
        ] {
            fs::write(root.join(file), "fn f() {}").unwrap();
        }
        std::os::unix::fs::symlink(root.join("other"), root.join("src/link"))
            .unwrap();
        let found: Vec<String> = rust_files(root)
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().display().to_string())
            .collect();
        assert_eq!(found, ["other/o.rs", "src/b.rs", "src/deep/a.rs"]);
    }
}

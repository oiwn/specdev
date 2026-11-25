use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_specdev");

/// Run the specdev binary in `cwd` with `args`, returning (stdout, stderr, exit_code).
fn run(cwd: &Path, args: &[&str]) -> (String, String, i32) {
    run_env(cwd, args, &[])
}

/// Variables git exports to hooks; inherited, they'd point a test's git (and
/// specdev's scope check) at this repository instead of the tempdir.
const GIT_HOOK_ENV: [&str; 3] = ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"];

/// A command isolated from any enclosing repository: hook variables removed,
/// and repository discovery stops at `cwd` (a tempdir is never inside one).
/// The server socket points at a path that never exists, so no test reaches
/// a real specdev-server; tests with a fake server override it.
fn isolated(program: &str, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    for var in GIT_HOOK_ENV {
        cmd.env_remove(var);
    }
    cmd.env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd))
        .env("SPECDEV_SERVER_SOCKET", cwd.join("no-server.sock"))
        // Never write to the real ~/.specdev; call-log tests opt back in.
        .env("SPECDEV_CALL_LOG", "0")
        .env_remove("SPECDEV_SESSION")
        // herdr's config dir moves into the tempdir, so `specdev ws` never
        // reaches a real herdr session.
        .env("XDG_CONFIG_HOME", cwd.join("xdg"))
        .env_remove("HERDR_SOCKET_PATH")
        .env_remove("HERDR_SESSION")
        .current_dir(cwd);
    cmd
}

/// Like `run`, with extra environment variables (e.g. `HOME` for skill tests).
fn run_env(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &Path)],
) -> (String, String, i32) {
    let output = isolated(BIN, cwd)
        .args(args)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to spawn specdev");
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

/// `out` with the runs of spaces that align columns reduced to one. Rows are
/// matched through it: their column widths follow the widest bundled skill
/// name, which depends on the build's features.
fn squeezed(out: &str) -> String {
    out.lines()
        .map(|line| {
            line.split(' ')
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Create a tempdir and run `specdev init` in it.
fn init_tmp() -> TempDir {
    let tmp = TempDir::new().unwrap();
    let (_, _, code) = run(tmp.path(), &["init"]);
    assert_eq!(code, 0, "`init` should exit 0");
    tmp
}

#[test]
fn init_creates_all_files() {
    let tmp = init_tmp();
    let specs = tmp.path().join("specs");
    for name in [
        "overview.md",
        "ctx.md",
        "roadmap.md",
        "ideas.md",
        "cleanup.md",
    ] {
        assert!(specs.join(name).exists(), "missing specs/{name}");
    }
    assert!(
        tmp.path().join("CHANGELOG.md").exists(),
        "missing CHANGELOG.md"
    );
    assert!(tmp.path().join("AGENTS.md").exists(), "missing AGENTS.md");

    let ctx = fs::read_to_string(specs.join("ctx.md")).unwrap();
    assert_eq!(ctx, "# Current Task Context\n");

    assert!(
        tmp.path().join("specdev.toml").exists(),
        "missing specdev.toml"
    );
    assert!(
        specs.join("tasks").join("done").is_dir(),
        "missing specs/tasks/done/"
    );
}

#[test]
fn init_is_idempotent_no_overwrite() {
    let tmp = TempDir::new().unwrap();
    let specs = tmp.path().join("specs");
    fs::create_dir_all(&specs).unwrap();
    fs::write(specs.join("overview.md"), "KEEP ME").unwrap();

    let (_, _, code) = run(tmp.path(), &["init"]);
    assert_eq!(code, 0);

    assert_eq!(
        fs::read_to_string(specs.join("overview.md")).unwrap(),
        "KEEP ME"
    );
    // second run also clean
    let (_, _, code) = run(tmp.path(), &["init"]);
    assert_eq!(code, 0);
}

#[test]
fn init_trusts_git_root_only_when_asked() {
    let project = TempDir::new().unwrap();
    fs::create_dir(project.path().join(".git")).unwrap();
    let home = TempDir::new().unwrap();
    let specdev_home = home.path().join(".specdev");
    let env = [("SPECDEV_HOME", specdev_home.as_path())];
    let file = specdev_home.join("trusted.toml");

    // No terminal and no -y: hint only, nothing written, never hangs.
    let (out, _, code) = run_env(project.path(), &["init"], &env);
    assert_eq!(code, 0);
    assert!(out.contains("is not trusted"), "{out}");
    assert!(!specdev_home.exists());

    let (out, _, code) = run_env(project.path(), &["init", "-y"], &env);
    assert_eq!(code, 0);
    assert!(out.contains("Trusted"), "{out}");
    let root = fs::canonicalize(project.path()).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&format!("path = \"{}\"", root.display())),
        "{text}"
    );

    // Already trusted: no prompt, no second entry.
    let (_, _, code) = run_env(project.path(), &["init", "-y"], &env);
    assert_eq!(code, 0);
    assert_eq!(
        fs::read_to_string(&file)
            .unwrap()
            .matches("[[root]]")
            .count(),
        1
    );

    // Not a git root: skipped even with -y.
    let plain = TempDir::new().unwrap();
    let (out, _, code) = run_env(plain.path(), &["init", "-y"], &env);
    assert_eq!(code, 0);
    assert!(out.contains("not a git project root"), "{out}");
    assert_eq!(
        fs::read_to_string(&file)
            .unwrap()
            .matches("[[root]]")
            .count(),
        1
    );
}

#[test]
fn scan_runs_in_initialized_dir() {
    let tmp = init_tmp();
    let (out, _err, code) = run(tmp.path(), &["scan"]);
    assert_eq!(code, 0);
    assert!(out.contains("Total:"), "scan should print a total line");
}

#[test]
fn status_runs_in_initialized_dir() {
    let tmp = init_tmp();
    let (out, _err, code) = run(tmp.path(), &["status"]);
    assert_eq!(code, 0);
    assert!(out.contains("Core spec files"));
}

#[test]
fn list_shows_descriptions_and_lines() {
    let tmp = init_tmp();
    let (out, _err, code) = run(tmp.path(), &["list"]);
    assert_eq!(code, 0);
    assert!(out.contains("File"));
    assert!(out.contains("Description"));
    assert!(out.contains("Lines"));
    assert!(out.contains("overview.md"));
    assert!(out.contains("Project Overview"));
    assert!(out.contains("ctx.md"));
    assert!(out.contains("Current Task Context"));
}

#[test]
fn list_stats_shows_breakdown_columns() {
    let tmp = init_tmp();
    let (out, _err, code) = run(tmp.path(), &["list", "--stats"]);
    assert_eq!(code, 0);
    for col in ["H1", "H2", "H3", "H4+", "[x]", "[ ]", "^^^", "words"] {
        assert!(out.contains(col), "stats header missing {col}");
    }
    assert!(out.contains("overview.md"));
}

#[test]
fn help_and_version_exit_zero() {
    let tmp = TempDir::new().unwrap();
    let (out, _err, code) = run(tmp.path(), &["--help"]);
    assert_eq!(code, 0);
    assert!(out.contains("specdev"));

    let (out, _err, code) = run(tmp.path(), &["--version"]);
    assert_eq!(code, 0);
    assert!(out.contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn unknown_command_exits_nonzero() {
    let tmp = TempDir::new().unwrap();
    let (_out, err, code) = run(tmp.path(), &["frobnicate"]);
    assert_ne!(code, 0);
    assert!(!err.is_empty());
}

#[test]
fn task_new_creates_numbered_files_and_index() {
    let tmp = init_tmp();
    let tasks = tmp.path().join("specs").join("tasks");

    let (out, err, code) = run(tmp.path(), &["task", "new", "status-freshness"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        out.contains("specs/tasks/0001-status-freshness.md"),
        "got {out}"
    );
    let (_, _, code) = run(tmp.path(), &["task", "new", "scan-groups"]);
    assert_eq!(code, 0);

    let first = fs::read_to_string(tasks.join("0001-status-freshness.md")).unwrap();
    assert!(
        first.starts_with(
            "---\nid: 0001-status-freshness\nstatus: draft\nscope: []\n"
        )
    );
    assert!(first.contains(
        "# Task: status freshness\n\n## Plan\n\n## Acceptance\n\n## Log\n\n- "
    ));
    assert!(first.ends_with(" created: status freshness\n"));
    assert!(tasks.join("0002-scan-groups.md").exists());

    let index = fs::read_to_string(tasks.join("_index.md")).unwrap();
    assert!(index.contains("## Draft"));
    assert!(
        index.contains("- **0001-status-freshness** — draft — status freshness")
    );
    assert!(index.contains("- **0002-scan-groups** — draft — scan groups"));
}

#[test]
fn task_list_and_show() {
    let tmp = init_tmp();
    run(tmp.path(), &["task", "new", "status-freshness"]);
    run(tmp.path(), &["task", "new", "scan-groups"]);

    let (out, _, code) = run(tmp.path(), &["task", "list"]);
    assert_eq!(code, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "got {out}");
    assert_eq!(lines[0], "0001  draft  status freshness");
    assert_eq!(lines[1], "0002  draft  scan groups");

    let (out, _, code) = run(tmp.path(), &["task", "show", "1"]);
    assert_eq!(code, 0);
    assert!(
        out.starts_with("0001-status-freshness — draft"),
        "got {out}"
    );
    assert!(out.contains("Plan:     0/0 steps done"));
    assert!(out.contains("Next:     Fill Plan, scope, and Acceptance"));
}

#[test]
fn task_output_formats() {
    let tmp = init_tmp();
    run(tmp.path(), &["task", "new", "status-freshness"]);

    let (out, _, code) = run(
        tmp.path(),
        &["task", "show", "status-freshness", "--format", "json"],
    );
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
    assert_eq!(json["id"], "0001-status-freshness");
    assert_eq!(json["status"], "draft");
    assert_eq!(json["plan"]["total"], 0);

    let (out, _, code) = run(tmp.path(), &["--format", "json", "task", "list"]);
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
    assert_eq!(json["tasks"][0]["id"], "0001-status-freshness");
    assert_eq!(json["tasks"][0]["title"], "status freshness");

    let (out, _, code) = run(tmp.path(), &["--format", "toon", "task", "list"]);
    assert_eq!(code, 0);
    assert!(out.contains("status freshness"), "got {out}");

    let (out, _, code) = run(tmp.path(), &["list", "--stats", "--format", "json"]);
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
    assert_eq!(json["files"][0]["file"], "overview.md");
}

#[test]
fn unmigrated_commands_reject_structured_formats() {
    let tmp = init_tmp();
    let (_, err, code) = run(tmp.path(), &["init", "--format", "json"]);
    assert_eq!(code, 1);
    assert!(err.contains("does not support --format"), "got {err}");
}

#[test]
fn scan_and_status_support_structured_formats() {
    let tmp = init_tmp();
    fs::write(tmp.path().join("specs/ideas.md"), "^^^ open\n").unwrap();

    let (out, err, code) = run(tmp.path(), &["--format", "json", "scan"]);
    assert_eq!(code, 0, "stderr: {err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["open"], 1);
    assert!(
        json["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "ideas.md")
    );

    let (out, err, code) = run(tmp.path(), &["--format", "json", "status"]);
    assert_eq!(code, 0, "stderr: {err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["open"], 1);
    assert_eq!(json["core"][0]["name"], "overview.md");
    assert!(json["warnings"].is_array());

    let (out, _, code) = run(tmp.path(), &["--format", "toon", "scan"]);
    assert_eq!(code, 0);
    assert!(out.contains("open: 1"), "got {out}");
}

#[test]
fn task_errors_exit_nonzero() {
    let tmp = init_tmp();
    let (_, err, code) = run(tmp.path(), &["task", "new", "Bad_Slug"]);
    assert_eq!(code, 1);
    assert!(err.contains("invalid slug"), "got {err}");

    let (_, err, code) = run(tmp.path(), &["task", "show", "42"]);
    assert_eq!(code, 1);
    assert!(err.contains("no task matching"), "got {err}");

    let bare = TempDir::new().unwrap();
    let (_, err, code) = run(bare.path(), &["task", "list"]);
    assert_eq!(code, 1);
    assert!(err.contains("specdev init"), "got {err}");
}

#[test]
fn broken_task_file_is_a_warning_not_a_failure() {
    let tmp = init_tmp();
    let tasks = tmp.path().join("specs").join("tasks");
    fs::write(tasks.join("0005-broken.md"), "no frontmatter\n").unwrap();

    let (_, err, code) = run(tmp.path(), &["task", "new", "next-one"]);
    assert_eq!(code, 0);
    assert!(
        err.contains("0005-broken.md:1: warning[frontmatter]"),
        "got {err}"
    );
    assert!(
        tasks.join("0006-next-one.md").exists(),
        "number 5 stays reserved"
    );
}

#[test]
fn scan_without_specs_dir_is_ok() {
    let tmp = TempDir::new().unwrap();
    let (_out, err, code) = run(tmp.path(), &["scan"]);
    assert_eq!(code, 0);
    assert!(err.contains("No specs/ directory"));
}

#[test]
fn status_without_specs_dir_is_ok() {
    let tmp = TempDir::new().unwrap();
    let (_out, err, code) = run(tmp.path(), &["status"]);
    assert_eq!(code, 0);
    assert!(err.contains("No specs/ directory found"), "got {err}");
}

#[test]
fn task_index_regenerates_index() {
    let tmp = init_tmp();
    let tasks = tmp.path().join("specs").join("tasks");
    let index = tasks.join("_index.md");

    let (_, err, code) = run(tmp.path(), &["task", "index"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        fs::read_to_string(&index)
            .unwrap()
            .contains("No tasks yet.")
    );

    run(tmp.path(), &["task", "new", "a-one"]);
    run(tmp.path(), &["task", "new", "b-two"]);
    fs::remove_file(&index).unwrap();
    let (out, err, code) = run(tmp.path(), &["task", "index"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("specs/tasks/_index.md (2 tasks)"), "got {out}");
    let text = fs::read_to_string(&index).unwrap();
    assert!(text.contains("**0001-a-one**"), "got {text}");
    assert!(text.contains("**0002-b-two**"), "got {text}");

    fs::remove_file(tasks.join("0002-b-two.md")).unwrap();
    fs::write(&index, "junk\n").unwrap();
    let (_, _, code) = run(tmp.path(), &["task", "index"]);
    assert_eq!(code, 0);
    let text = fs::read_to_string(&index).unwrap();
    assert!(text.starts_with("<!-- generated by specdev; do not edit -->\n"));
    assert!(!text.contains("junk"));
    assert!(text.contains("**0001-a-one**"));
    assert!(!text.contains("b-two"), "got {text}");

    let (out, _, code) = run(tmp.path(), &["--format", "json", "task", "index"]);
    assert_eq!(code, 0);
    assert!(out.contains("\"path\""), "got {out}");
    assert!(out.contains("\"tasks\": 1"), "got {out}");
}

#[test]
fn skill_install_local_and_global() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let env = [("HOME", home.path())];
    let version = env!("CARGO_PKG_VERSION");
    let files = [
        "SKILL.md",
        "references/examples.md",
        "references/config.md",
        "specdev.meta",
    ];

    let (_, err, code) =
        run_env(project.path(), &["skill", "install", "--local"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    let local = project.path().join(".agents/skills/specdev");
    for f in files {
        assert!(local.join(f).exists(), "local {f} missing");
    }
    for extra in ["decide", "code-health"] {
        let dir = project.path().join(".agents/skills").join(extra);
        assert!(dir.join("SKILL.md").exists(), "local {extra} missing");
        assert!(dir.join("specdev.meta").exists(), "local {extra} meta");
    }
    let meta = fs::read_to_string(local.join("specdev.meta")).unwrap();
    assert!(meta.contains(&format!("specdev_version={version}")));
    assert!(
        !home.path().join(".agents").exists(),
        "--local touched HOME"
    );

    let (_, err, code) = run_env(project.path(), &["skill", "install"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    let global = home.path().join(".agents/skills/specdev");
    for f in files {
        assert!(global.join(f).exists(), "global {f} missing");
    }
    for extra in ["decide", "code-health"] {
        let dir = home.path().join(".agents/skills").join(extra);
        assert!(dir.join("SKILL.md").exists(), "global {extra} missing");
    }
}

#[test]
fn skill_install_reports_changes() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let env = [("HOME", home.path())];

    let (out, err, code) =
        run_env(project.path(), &["skill", "install", "--local"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        out.contains("Local   .agents/skills"),
        "scope header: {out}"
    );
    let rows = squeezed(&out);
    assert!(
        rows.contains("specdev installed"),
        "first install installs: {out}"
    );
    assert!(
        rows.contains("code-health installed"),
        "every bundled skill is reported: {out}"
    );
    assert!(!out.contains("unchanged"), "nothing was unchanged: {out}");

    let (out, err, code) =
        run_env(project.path(), &["skill", "install", "--local"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        squeezed(&out).contains("specdev unchanged"),
        "reinstall leaves files alone: {out}"
    );
    assert!(!out.contains("installed"), "nothing was new: {out}");

    let local = project.path().join(".agents/skills/specdev");
    fs::write(local.join("specdev.meta"), "specdev_version=0.0.1\n").unwrap();
    fs::remove_file(local.join("references/config.md")).unwrap();
    let skill = local.join("SKILL.md");
    let mut content = fs::read_to_string(&skill).unwrap();
    content.push_str("\nlocal edit\n");
    fs::write(&skill, content).unwrap();

    let (out, err, code) =
        run_env(project.path(), &["skill", "install", "--local"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(squeezed(&out).contains("specdev updated"), "got {out}");
    assert!(out.contains("1 added, 1 changed"), "counts: {out}");
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        out.contains(&format!("0.0.1 → {version}")),
        "old version shown: {out}"
    );
}

#[test]
fn skill_check_reports_states() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let env = [("HOME", home.path())];
    let check = |what: &str| {
        let (out, err, code) = run_env(project.path(), &["skill", "check"], &env);
        assert_eq!(code, 0, "stderr: {err}");
        assert!(out.contains(what), "expected {what:?}, got {out}");
        out
    };

    let out = squeezed(&check("not installed"));
    assert!(
        out.contains("Global ~/.agents/skills not installed")
            && out.contains("Local .agents/skills not installed"),
        "empty scopes collapse: {out}"
    );

    run_env(project.path(), &["skill", "install", "--local"], &env);
    let version = env!("CARGO_PKG_VERSION");
    let out = check("up to date");
    assert!(out.contains(version), "version shown: {out}");
    assert!(
        !out.contains("needs update"),
        "fresh install is clean: {out}"
    );
    assert!(!out.contains("run:"), "nothing to fix: {out}");

    let local = project.path().join(".agents/skills/specdev");
    let skill = local.join("SKILL.md");
    let mut content = fs::read_to_string(&skill).unwrap();
    content.push_str("\nlocal edit\n");
    fs::write(&skill, content).unwrap();
    check("1 modified");
    // One command fixes every scope, so the hint names no flag.
    let out = check("run: specdev skill update");
    assert!(!out.contains("skill install"), "got the old hint: {out}");

    fs::write(local.join("specdev.meta"), "specdev_version=0.0.1\n").unwrap();
    check("1 stale");

    fs::remove_file(local.join("specdev.meta")).unwrap();
    check("1 unknown");
    check("no version stamp");
}

#[test]
fn skill_update_skips_scopes_that_are_not_installed() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let env = [("HOME", home.path())];
    let version = env!("CARGO_PKG_VERSION");
    // `skill update` in `cwd`: exit 0, output with the columns squeezed.
    let update = |cwd: &Path| {
        let (out, err, code) = run_env(cwd, &["skill", "update"], &env);
        assert_eq!(code, 0, "stderr: {err}");
        squeezed(&out)
    };
    let global = home.path().join(".agents/skills");
    let local = project.path().join(".agents/skills");
    let skipped_global = "Global ~/.agents/skills not installed, skipped\n";
    let skipped_local = "Local .agents/skills not installed, skipped";

    // Nothing installed, in a project whose folder holds a copy of a bundled
    // skill under another name: both scopes are skipped, nothing is written.
    fs::create_dir_all(local.join("decide-d5d955b1")).unwrap();
    fs::write(local.join("decide-d5d955b1/SKILL.md"), "# copied\n").unwrap();
    assert_eq!(
        update(project.path()),
        format!("{skipped_global}{skipped_local}")
    );
    assert!(!global.exists(), "update created the global scope");
    let mut left: Vec<_> = fs::read_dir(&local)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["decide-d5d955b1"], "something was written");

    // A global install alone: the local scope is skipped and gets nothing,
    // here and in a project without an `.agents/` folder.
    let (_, err, code) = run_env(project.path(), &["skill", "install"], &env);
    assert_eq!(code, 0, "stderr: {err}");
    let bare = TempDir::new().unwrap();
    for cwd in [project.path(), bare.path()] {
        let out = update(cwd);
        assert!(
            out.starts_with(&format!(
                "Global ~/.agents/skills\nspecdev unchanged {version}\n"
            )) && out.ends_with(skipped_local),
            "{}: {out}",
            cwd.display()
        );
        for name in ["specdev", "decide", "code-health"] {
            assert!(
                !cwd.join(".agents/skills").join(name).exists(),
                "{}: update installed {name}",
                cwd.display()
            );
        }
    }
    assert!(
        !bare.path().join(".agents").exists(),
        "update created a local scope"
    );
}

#[test]
fn skill_update_updates_stale_scopes() {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    let env = [("HOME", home.path())];
    let version = env!("CARGO_PKG_VERSION");
    // `specdev skill …` in the project: exit 0, output with the columns squeezed.
    let skill = |args: &[&str]| {
        let (out, err, code) = run_env(project.path(), args, &env);
        assert_eq!(code, 0, "stderr: {err}");
        squeezed(&out)
    };
    let global = home.path().join(".agents/skills");
    let local = project.path().join(".agents/skills");
    let specdev = local.join("specdev");
    let skipped_global = "Global ~/.agents/skills not installed, skipped\n";
    let updated = format!("specdev updated {version} 1 changed\n");

    // A stale local install: an older stamp, a hand-edited file, a reference
    // gone, and one bundled skill removed. Vendor skills and a plugin sync's
    // files sit next to it.
    skill(&["skill", "install", "--local"]);
    fs::write(specdev.join("specdev.meta"), "specdev_version=0.0.1\n").unwrap();
    fs::write(specdev.join("SKILL.md"), "# old skill\n").unwrap();
    fs::remove_file(specdev.join("references/config.md")).unwrap();
    fs::remove_dir_all(local.join("decide")).unwrap();
    fs::write(specdev.join(".symposium"), "").unwrap();
    fs::create_dir_all(local.join("decide-d5d955b1")).unwrap();
    fs::write(local.join("decide-d5d955b1/SKILL.md"), "# copied\n").unwrap();
    fs::create_dir_all(local.join("application-errors")).unwrap();
    fs::write(local.join("application-errors/SKILL.md"), "vendor skill\n").unwrap();
    fs::write(
        local.join("application-errors/specdev.meta"),
        "specdev_version=0.0.1\n",
    )
    .unwrap();
    assert!(
        skill(&["skill", "check"]).contains("run: specdev skill update"),
        "check points at update"
    );

    // Only the local scope is installed: the global one is skipped. The stale
    // skill is updated, and the one that was removed is installed again.
    let out = skill(&["skill", "update"]);
    assert!(
        out.starts_with(&format!(
            "{skipped_global}Local .agents/skills\nspecdev updated 0.0.1 → {version} 1 added, 1 changed\ndecide installed {version}\n"
        )),
        "got {out}"
    );

    // Restored, by check's own comparison.
    let out = skill(&["skill", "check"]);
    assert!(
        !out.contains("needs update") && !out.contains("run:"),
        "still drifted: {out}"
    );
    assert!(out.contains("decide up to date"), "decide is back: {out}");
    // The foreign skills and files are as they were.
    assert_eq!(
        fs::read_to_string(local.join("application-errors/SKILL.md")).unwrap(),
        "vendor skill\n"
    );
    assert_eq!(
        fs::read_to_string(local.join("application-errors/specdev.meta")).unwrap(),
        "specdev_version=0.0.1\n"
    );
    assert_eq!(
        fs::read_to_string(local.join("decide-d5d955b1/SKILL.md")).unwrap(),
        "# copied\n"
    );
    assert!(
        specdev.join(".symposium").exists(),
        "a foreign file inside a bundled skill survives"
    );
    assert!(!global.exists(), "update created the global scope");

    // A second run has nothing to do: every skill row says unchanged.
    let out = skill(&["skill", "update"]);
    assert!(
        out.starts_with(&format!(
            "{skipped_global}Local .agents/skills\nspecdev unchanged {version}\n"
        )),
        "got {out}"
    );
    let rows: Vec<&str> = out.lines().skip(2).collect();
    assert!(!rows.is_empty(), "got {out}");
    assert!(
        rows.iter().all(|row| row.contains(" unchanged ")),
        "got {out}"
    );

    // With a global install too, both stale scopes are updated, global first.
    skill(&["skill", "install"]);
    fs::write(global.join("specdev/SKILL.md"), "# old skill\n").unwrap();
    fs::write(specdev.join("SKILL.md"), "# old skill\n").unwrap();
    let out = skill(&["skill", "update"]);
    assert!(
        out.starts_with(&format!("Global ~/.agents/skills\n{updated}"))
            && out.contains(&format!("Local .agents/skills\n{updated}")),
        "got {out}"
    );
    assert!(!out.contains("skipped"), "got {out}");
    assert_eq!(out.matches("specdev updated").count(), 2, "got {out}");
    let out = skill(&["skill", "update"]);
    assert!(
        !out.contains("updated") && !out.contains(" installed"),
        "got {out}"
    );

    // Text only, like the other skill commands.
    let (_, err, code) = run_env(
        project.path(),
        &["--format", "json", "skill", "update"],
        &env,
    );
    assert_eq!(code, 1);
    assert!(err.contains("does not support --format"), "got {err}");
}

#[test]
fn scan_reports_markers() {
    let tmp = init_tmp();
    let specs = tmp.path().join("specs");
    fs::write(
        specs.join("ideas.md"),
        "# Ideas\n\n^^^ open question\n\n^^^ answered\n&&& yes\n\n```\n^^^ in code\n```\n",
    )
    .unwrap();
    let files = fs::read_dir(&specs)
        .unwrap()
        .filter(|e| {
            let p = e.as_ref().unwrap().path();
            p.is_file() && p.extension().is_some_and(|x| x == "md")
        })
        .count();

    let (out, err, code) = run(tmp.path(), &["scan"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("[    open]  open question"), "got {out}");
    assert!(out.contains("[resolved]  answered"), "got {out}");
    assert!(!out.contains("in code"), "got {out}");
    assert!(
        out.contains(&format!("Total: 1 open, 1 resolved across {files} files")),
        "got {out}"
    );
}

#[test]
fn status_reports_warnings() {
    let tmp = init_tmp();
    let specs = tmp.path().join("specs");
    fs::write(
        specs.join("ctx.md"),
        "# Current Task Context: demo\n\n- [x] a\n- [x] b\n\n## Gotchas\n\n^^^ pending\n\n```\n## Deferred\n```\n",
    )
    .unwrap();
    fs::write(specs.join("extra.md"), "# Extra\n").unwrap();
    fs::remove_file(tmp.path().join("CHANGELOG.md")).unwrap();

    let (out, err, code) = run(tmp.path(), &["status"]);
    assert_eq!(code, 0, "stderr: {err}");
    for want in [
        "task progress: 2/2 steps done",
        "Additional specs:",
        "extra.md",
        "Markers: 1 open, 0 resolved",
        "all 2 plan steps are checked",
        "forbidden content (Gotchas/Quirks block)",
        "CHANGELOG.md: missing at project root",
    ] {
        assert!(out.contains(want), "expected {want:?}, got {out}");
    }
    assert!(!out.contains("Deferred section"), "got {out}");

    // Header drift is flagged with its line; `check` carries the same warning.
    fs::write(specs.join("ctx.md"), "# Current Task: demo\n").unwrap();
    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 0, "warning only: {err}");
    assert!(
        out.contains("specs/ctx.md:1: warning[ctx-header]"),
        "got {out}"
    );
    assert!(
        out.contains("must start with `# Current Task Context`"),
        "got {out}"
    );
}

/// A valid task, as the Phase 4 commands would leave it, at `ready`.
fn ready_task(id: &str) -> String {
    let title = id.split_once('-').unwrap().1;
    format!(
        "---\nid: {id}\nstatus: ready\nscope: [src/a.rs]\ncreated: 2026-10-03\n---\n# Task: {title}\n\n## Plan\n\n- [ ] do it\n\n## Acceptance\n\n- [ ] cargo test\n\n## Log\n\n- 2026-10-03 created: {title}\n- 2026-10-03 advance draft → ready\n- 2026-10-03 scope approved: src/a.rs\n"
    )
}

/// `ready_task` advanced to in-progress/implement.
fn active_task(id: &str) -> String {
    format!(
        "{}- 2026-10-04 advance ready → in-progress/implement\n",
        ready_task(id)
    )
    .replace("status: ready", "status: in-progress\nstage: implement")
}

#[test]
fn check_fresh_project_and_new_task() {
    let tmp = init_tmp();
    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert_eq!(out, "OK\n");

    run(tmp.path(), &["task", "new", "x"]);
    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("warning[scope-empty]"), "got {out}");
    assert!(out.contains("0 errors, 3 warnings"), "got {out}");
}

#[test]
fn check_catches_hand_edited_state() {
    let tmp = init_tmp();
    run(tmp.path(), &["task", "new", "x"]);
    let path = tmp.path().join("specs/tasks/0001-x.md");
    let content = fs::read_to_string(&path).unwrap();
    fs::write(&path, content.replace("status: draft", "status: ready")).unwrap();

    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("0001-x.md: error[log-mismatch]: frontmatter status is `ready` but the log replays to `draft`"),
        "got {out}"
    );
    assert!(err.contains("check failed"), "got {err}");
}

#[test]
fn check_valid_task_passes_and_repo_rules_fail() {
    let tmp = init_tmp();
    fs::create_dir(tmp.path().join("src")).unwrap();
    let tasks = tmp.path().join("specs/tasks");
    fs::write(tasks.join("0001-a.md"), ready_task("0001-a")).unwrap();
    run(tmp.path(), &["task", "index"]);
    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert_eq!(out, "OK\n");

    fs::write(tasks.join("0001-a.md"), active_task("0001-a")).unwrap();
    fs::write(tasks.join("0002-b.md"), active_task("0002-b")).unwrap();
    fs::remove_file(tasks.join("_index.md")).unwrap();
    let (out, _, code) = run(tmp.path(), &["--format", "json", "check"]);
    assert_eq!(code, 1);
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["errors"], 3, "got {out}");
    assert_eq!(json["warnings"], 0, "got {out}");
    let codes: Vec<&str> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["active-tasks", "active-tasks", "index-stale"]);
}

#[test]
fn check_without_specs_dir_fails() {
    let tmp = TempDir::new().unwrap();
    let (_, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 1);
    assert!(err.contains("specdev init"), "got {err}");
}

/// Run a command that must succeed, then `check`, which must pass too.
fn step(dir: &Path, args: &[&str]) -> String {
    let (out, err, code) = run(dir, args);
    assert_eq!(code, 0, "{args:?} failed: {err}");
    let (check, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "check failed after {args:?}:\n{check}");
    out
}

/// Run a command that must be refused, leaving `file` unchanged.
fn refused(dir: &Path, file: &Path, args: &[&str], why: &str) {
    let before = fs::read_to_string(file).unwrap();
    let (_, err, code) = run(dir, args);
    assert_eq!(code, 1, "{args:?} should be refused");
    assert!(err.contains(why), "{args:?}: expected {why:?}, got {err}");
    assert_eq!(fs::read_to_string(file).unwrap(), before, "{args:?} wrote");
}

/// Replace text in a task file, as an agent editing prose would.
fn edit(file: &Path, from: &str, to: &str) {
    let content = fs::read_to_string(file).unwrap();
    assert!(content.contains(from), "{from:?} not in {content}");
    fs::write(file, content.replacen(from, to, 1)).unwrap();
}

/// `init` + `task new x` with a scope and one Plan and Acceptance item.
fn drafted() -> (TempDir, std::path::PathBuf) {
    let tmp = init_tmp();
    fs::create_dir(tmp.path().join("src")).unwrap();
    step(tmp.path(), &["task", "new", "x"]);
    let file = tmp.path().join("specs/tasks/0001-x.md");
    step(
        tmp.path(),
        &["task", "scope", "x", "add", "src/a.rs", "--reason", "core"],
    );
    step(
        tmp.path(),
        &["task", "approve", "x", "--note", "plan looks good"],
    );
    edit(&file, "## Plan\n\n", "## Plan\n\n- [ ] build it\n\n");
    edit(
        &file,
        "## Acceptance\n\n",
        "## Acceptance\n\n- [ ] cargo test\n\n",
    );
    (tmp, file)
}

#[test]
fn draft_approval_gate() {
    // An unapproved draft can't move to ready; `task approve` records the
    // human's words, and a trip back to draft voids the approval.
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    step(dir, &["task", "new", "x"]);
    let file = dir.join("specs/tasks/0001-x.md");
    edit(&file, "## Plan\n\n", "## Plan\n\n- [ ] build it\n\n");
    edit(
        &file,
        "## Acceptance\n\n",
        "## Acceptance\n\n- [ ] cargo test\n\n",
    );

    // No approval recorded: draft → ready refuses, with or without scope.
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "no recorded human approval",
    );
    step(
        dir,
        &["task", "scope", "x", "add", "src/a.rs", "--reason", "core"],
    );
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "no recorded human approval",
    );

    // Approve records the quote; the advance moves.
    step(dir, &["task", "approve", "x", "--note", "ship it"]);
    let content = fs::read_to_string(&file).unwrap();
    assert!(
        content.contains("draft approved: ship it\n"),
        "got {content}"
    );
    step(dir, &["task", "advance", "x"]);

    // Approve is for drafts only.
    refused(
        dir,
        &file,
        &["task", "approve", "x", "--note", "too late"],
        "only a draft can be approved",
    );

    // A bounce back to draft voids the approval; the note is optional.
    step(dir, &["task", "advance", "x", "--to", "draft"]);
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "no recorded human approval",
    );
    step(dir, &["task", "approve", "x"]);
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("draft approved\n"), "got {content}");
    step(dir, &["task", "advance", "x"]);
}

#[test]
fn task_grades_shape_the_quality_gate() {
    let tmp = init_tmp();
    let dir = tmp.path();
    // A tight default grade and a roomy named one.
    fs::write(
        dir.join("specdev.toml"),
        "[quality.task]\nmax_lines = 10\n\n[quality.grade.big]\nmax_lines = 30\n",
    )
    .unwrap();
    step(dir, &["task", "new", "manual"]);
    let file = dir.join("specs/tasks/0001-manual.md");
    edit(
        &file,
        "## Plan\n\n",
        "## Plan\n\n- [ ] a step\n\n## Context\n\nA working manual that legitimately runs long.\n",
    );

    // Over the default grade: a warning naming the remedies.
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "warning: {out}");
    assert!(out.contains("warning[quality-lines]"), "got {out}");
    assert!(
        out.contains("raise the grade (`specdev task set <id> grade <name>`)"),
        "got {out}"
    );

    // Unknown grades are refused by `set` and flagged by `check` when
    // hand-edited into the frontmatter.
    refused(
        dir,
        &file,
        &["task", "set", "manual", "grade", "enormous"],
        "unknown grade `enormous`",
    );
    edit(&file, "status: draft", "status: draft\ngrade: enormous");
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1, "got {out}");
    assert!(
        out.contains("error[grade]: unknown grade `enormous`"),
        "got {out}"
    );
    edit(&file, "grade: enormous\n", "");

    // The grade raises the limits; clearing it restores them.
    step(dir, &["task", "set", "manual", "grade", "big"]);
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("grade: big\n"), "got {content}");
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("quality-lines"), "got {out}");
    step(dir, &["task", "set", "manual", "grade", ""]);
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("quality-lines"), "cleared: {out}");
}

#[test]
fn skill_stale_warns_from_check() {
    let tmp = init_tmp();
    let dir = tmp.path();

    // No local install: nothing to say.
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("skill-stale"), "got {out}");

    // Fresh install: still silent.
    let (_, err, code) = run(dir, &["skill", "install", "--local"]);
    assert_eq!(code, 0, "{err}");
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("skill-stale"), "got {out}");

    // Drift = content differs; an old stamp explains it as stale. The
    // warning is a warning, points at the installed file, names the remedy.
    let meta = dir.join(".agents/skills/specdev/specdev.meta");
    fs::write(&meta, "specdev_version=0.0.1\n").unwrap();
    let skill = dir.join(".agents/skills/specdev/SKILL.md");
    let installed = fs::read_to_string(&skill).unwrap();
    fs::write(&skill, format!("{installed}\nhand-edited\n")).unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "warning only: {out}");
    assert!(
        out.contains("warning[skill-stale]: local skill file is stale"),
        "got {out}"
    );
    assert!(out.contains("run `specdev skill update`"), "got {out}");
    assert!(!out.contains("skill install"), "got {out}");

    // Status carries the same warning (filename + message, no code there).
    let (out, _, _) = run(dir, &["status"]);
    assert!(
        out.contains("SKILL.md: local skill file is stale"),
        "got {out}"
    );

    // The remedy clears it. `update` looks at the global scope too, so HOME
    // is a tempdir here.
    let home = TempDir::new().unwrap();
    let (_, err, code) =
        run_env(dir, &["skill", "update"], &[("HOME", home.path())]);
    assert_eq!(code, 0, "{err}");
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("skill-stale"), "got {out}");
}

/// A command cut off from the user's and the system's git configuration, so
/// an `excludesFile` there can't decide what the tests below check.
fn plain_git(program: &str, cwd: &Path) -> Command {
    let mut cmd = isolated(program, cwd);
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    cmd
}

/// Whether git ignores `path` in the repository at `dir`, by git's own
/// answer (`git check-ignore`), whatever file or pattern decides.
fn git_ignores(dir: &Path, path: &str) -> bool {
    plain_git("git", dir)
        .args(["check-ignore", "--no-index", "-q", "--", path])
        .output()
        .expect("git must be installed for these tests")
        .status
        .success()
}

/// `specdev` with `HOME` in a tempdir (`skill update` reads the global
/// scope): must succeed; its output with the columns squeezed.
fn skill_run(dir: &Path, home: &Path, args: &[&str]) -> String {
    let output = plain_git(BIN, dir)
        .args(args)
        .env("HOME", home)
        .output()
        .expect("failed to spawn specdev");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{args:?}: {}{out}",
        String::from_utf8_lossy(&output.stderr)
    );
    squeezed(&out)
}

const SKILL_FILE: &str = ".agents/skills/specdev/SKILL.md";

#[test]
fn skill_install_local_unignores_skills_in_a_git_repo() {
    let home = TempDir::new().unwrap();
    // What a plugin sync leaves, and what other projects wrote by hand: under
    // each, the installed skills are ignored until specdev's block is added.
    for existing in ["*\n", "/*\n!/.gitignore\n", "*\n!/.gitignore\n!/skills/\n"] {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        git(dir, &["init", "-q"]);
        fs::create_dir_all(dir.join(".agents")).unwrap();
        let ignore = dir.join(".agents/.gitignore");
        fs::write(&ignore, existing).unwrap();
        assert!(
            git_ignores(dir, SKILL_FILE),
            "{existing:?}: ignored to begin with"
        );

        let out = skill_run(dir, home.path(), &["skill", "install", "--local"]);
        assert!(
            out.contains(
                ".agents/.gitignore ignored the installed skills; exceptions added"
            ),
            "{existing:?}: {out}"
        );
        // Files and folders, deep and shallow, of more than one skill.
        for path in [
            SKILL_FILE,
            ".agents/skills/specdev/references/cli.md",
            ".agents/skills/specdev/specdev.meta",
            ".agents/skills/decide/SKILL.md",
            ".agents/skills/code-health/specdev.meta",
        ] {
            assert!(
                !git_ignores(dir, path),
                "{existing:?}: {path} is still ignored"
            );
        }

        // The user's lines come first, byte for byte; the block is last.
        let text = fs::read_to_string(&ignore).unwrap();
        assert!(text.starts_with(existing), "{text:?}");
        let block = &text[existing.len()..];
        assert!(
            block.starts_with("# BEGIN specdev\n!/skills/\n")
                && block.ends_with("# END specdev\n"),
            "{text:?}"
        );

        // Nothing is ignored any more: another install or an update leaves
        // the file as it is and has nothing to say.
        for args in [vec!["skill", "install", "--local"], vec!["skill", "update"]] {
            let out = skill_run(dir, home.path(), &args);
            assert!(!out.contains(".gitignore"), "{args:?}: {out}");
        }
        assert_eq!(fs::read_to_string(&ignore).unwrap(), text);
    }
}

#[test]
fn skill_install_local_leaves_other_gitignores_alone() {
    let home = TempDir::new().unwrap();
    // No `.agents/.gitignore`: none is written, in a repository or out of one.
    for repository in [true, false] {
        let tmp = TempDir::new().unwrap();
        if repository {
            git(tmp.path(), &["init", "-q"]);
        }
        let out =
            skill_run(tmp.path(), home.path(), &["skill", "install", "--local"]);
        assert!(!out.contains(".gitignore"), "{out}");
        assert!(
            !tmp.path().join(".agents/.gitignore").exists(),
            "repository: {repository}"
        );
    }

    // Out of a repository, git isn't there to say: the file stays as it is.
    let bare = TempDir::new().unwrap();
    fs::create_dir_all(bare.path().join(".agents")).unwrap();
    fs::write(bare.path().join(".agents/.gitignore"), "*\n").unwrap();
    let out = skill_run(bare.path(), home.path(), &["skill", "install", "--local"]);
    assert!(!out.contains(".gitignore"), "{out}");
    assert_eq!(
        fs::read_to_string(bare.path().join(".agents/.gitignore")).unwrap(),
        "*\n"
    );

    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-q"]);
    fs::create_dir_all(dir.join(".agents")).unwrap();
    let ignore = dir.join(".agents/.gitignore");

    // A file that already lets the skills through.
    fs::write(&ignore, "/*\n!/.gitignore\n!/skills/\n").unwrap();
    let out = skill_run(dir, home.path(), &["skill", "install", "--local"]);
    assert!(!git_ignores(dir, SKILL_FILE));
    assert_eq!(
        fs::read_to_string(&ignore).unwrap(),
        "/*\n!/.gitignore\n!/skills/\n"
    );
    assert!(!out.contains(".gitignore"), "{out}");

    // A root `.gitignore` that ignores `.agents/` as a whole can't be undone
    // from inside: the project's file stays as it is, and nothing is claimed.
    fs::write(dir.join(".gitignore"), ".agents/\n").unwrap();
    fs::write(&ignore, "*\n").unwrap();
    let out = skill_run(dir, home.path(), &["skill", "update"]);
    assert!(git_ignores(dir, SKILL_FILE));
    assert_eq!(fs::read_to_string(&ignore).unwrap(), "*\n");
    assert!(!out.contains(".gitignore"), "{out}");
}

#[test]
fn skill_update_rewrites_a_stale_block_in_place() {
    let tmp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    // The project is a subdirectory of the repository, where git names the
    // file that decides relative to the repository root. Repository
    // discovery has to reach past the project, hence the ceiling.
    let repo = tmp.path().join("repo");
    let dir = repo.join("project");
    fs::create_dir_all(dir.join(".agents/skills/decide-000000")).unwrap();
    git(&repo, &["init", "-q"]);
    let in_repo = |program: &str| {
        let mut cmd = plain_git(program, &dir);
        cmd.env("GIT_CEILING_DIRECTORIES", tmp.path());
        cmd
    };
    let ignores = |path: &str| {
        in_repo("git")
            .args(["check-ignore", "--no-index", "-q", "--", path])
            .output()
            .unwrap()
            .status
            .success()
    };
    let specdev = |args: &[&str]| {
        let output = in_repo(BIN)
            .args(args)
            .env("HOME", home.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        squeezed(&String::from_utf8_lossy(&output.stdout))
    };
    let ignore = dir.join(".agents/.gitignore");
    fs::write(&ignore, "*\n").unwrap();
    // A plugin's own copy of a skill carries its own `.gitignore`.
    let copy = dir.join(".agents/skills/decide-000000");
    fs::write(copy.join("SKILL.md"), "# copied\n").unwrap();
    fs::write(copy.join(".gitignore"), "*\n").unwrap();
    let copied = ".agents/skills/decide-000000/SKILL.md";

    let out = specdev(&["skill", "install", "--local"]);
    assert!(out.contains("exceptions added"), "{out}");
    assert!(!ignores(SKILL_FILE));
    // The copy isn't specdev's: still ignored, its `.gitignore` untouched.
    assert!(ignores(copied));

    // The block goes stale, here by losing the lines of one skill, and a
    // line of the user's follows it. The file ignores that skill's files
    // again, so `update` rewrites the block where it stands.
    let current = fs::read_to_string(&ignore).unwrap();
    fs::write(
        &ignore,
        format!(
            "{}# mine\n*.tmp\n",
            current.replace("!/skills/specdev/**\n", "")
        ),
    )
    .unwrap();
    assert!(ignores(SKILL_FILE));
    let out = specdev(&["skill", "update"]);
    assert!(
        out.contains(
            ".agents/.gitignore ignored the installed skills; exceptions updated"
        ),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(&ignore).unwrap(),
        format!("{current}# mine\n*.tmp\n")
    );
    assert!(!ignores(SKILL_FILE));
    assert_eq!(fs::read_to_string(copy.join(".gitignore")).unwrap(), "*\n");
    assert!(ignores(copied));

    // A line added after the block overrides it. specdev says so and leaves
    // the file alone: the block is current, the rest isn't its to move.
    let overridden = format!("{current}*\n");
    fs::write(&ignore, &overridden).unwrap();
    let out = specdev(&["skill", "install", "--local"]);
    assert!(
        out.contains(
            ".agents/.gitignore: its specdev block is current, but a later line still ignores the installed skills"
        ),
        "{out}"
    );
    assert_eq!(fs::read_to_string(&ignore).unwrap(), overridden);
    assert!(ignores(SKILL_FILE));
}

#[test]
fn task_lifecycle_through_commands() {
    let (tmp, file) = drafted();
    let dir = tmp.path();

    let out = step(dir, &["task", "advance", "x"]);
    assert_eq!(out, "0001-x — draft → ready\n", "one line per move");
    let content = fs::read_to_string(&file).unwrap();
    assert!(
        content.contains(" scope approved: src/a.rs\n"),
        "got {content}"
    );
    step(dir, &["task", "advance", "1"]);
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "1 of 1 `## Plan` items unticked",
    );
    edit(&file, "- [ ] build it", "- [x] build it");
    step(dir, &["task", "advance", "x"]);
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "`## Acceptance` items unticked",
    );
    step(dir, &["task", "advance", "x", "--to", "fix"]);
    step(dir, &["task", "advance", "x"]);
    edit(&file, "- [ ] cargo test", "- [x] cargo test");
    // One walk from verify to approval; each step's gate still applies.
    refused(
        dir,
        &file,
        &["task", "advance", "x", "--to", "approval"],
        "stopped at `in-progress/review → approval`: `0001-x` needs a `## Review`",
    );
    edit(&file, "## Log", "## Review\n\nMatches the plan.\n\n## Log");
    let out = step(dir, &["task", "advance", "x", "--to", "approval"]);
    assert_eq!(
        out,
        "0001-x — in-progress/verify → approval (via in-progress/review)\n"
    );

    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("status: approval\n"), "got {content}");
    assert!(content.contains("attempts: 1\n"), "got {content}");
    let log: Vec<&str> = content
        .split("## Log\n\n")
        .nth(1)
        .unwrap()
        .lines()
        .map(|l| l.split_once(' ').unwrap().1.split_once(' ').unwrap().1)
        .collect();
    assert_eq!(
        log,
        [
            "created: x",
            "scope add src/a.rs — core",
            "draft approved: plan looks good",
            "advance draft → ready",
            "scope approved: src/a.rs",
            "advance ready → in-progress/implement",
            "advance in-progress/implement → in-progress/verify",
            "advance in-progress/verify → in-progress/fix (attempts 1)",
            "advance in-progress/fix → in-progress/verify",
            "advance in-progress/verify → in-progress/review",
            "advance in-progress/review → approval",
        ]
    );
    let index = fs::read_to_string(dir.join("specs/tasks/_index.md")).unwrap();
    assert!(index.contains("## Active"), "got {index}");

    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "choose where it goes with --to",
    );
    refused(
        dir,
        &file,
        &["task", "advance", "x", "--to", "done"],
        "task done",
    );
}

#[test]
fn state_commands_refuse_bad_changes() {
    let tmp = init_tmp();
    let dir = tmp.path();
    step(dir, &["task", "new", "x"]);
    let file = dir.join("specs/tasks/0001-x.md");

    // Safety net: draft → ready with empty scope/Plan/Acceptance adds errors.
    step(dir, &["task", "approve", "x"]);
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "would make `specdev check` fail",
    );
    refused(
        dir,
        &file,
        &["task", "advance", "x", "--to", "fix"],
        "can't move from `draft`",
    );
    refused(
        dir,
        &file,
        &["task", "set", "x", "status", "ready"],
        "use `task advance`",
    );
    refused(
        dir,
        &file,
        &["task", "set", "x", "owner", "me"],
        "unknown field `owner`",
    );
    refused(
        dir,
        &file,
        &["task", "scope", "x", "add", "**", "--reason", "all"],
        "scope-glob",
    );
    refused(
        dir,
        &file,
        &["task", "scope", "x", "rm", "src/a.rs"],
        "not in scope",
    );
    refused(
        dir,
        &file,
        &["task", "set", "x", "depends", "9"],
        "no task matching `9`",
    );

    let (tmp, file) = drafted();
    let dir = tmp.path();
    edit(&file, "- [ ] build it", "- [ ] build it\n\n^^^ really?");
    refused(dir, &file, &["task", "advance", "x"], "open ^^^ remark");
    edit(&file, "\n\n^^^ really?", "");

    step(dir, &["task", "advance", "x"]);
    step(dir, &["task", "advance", "x"]);
    step(dir, &["task", "new", "y"]);
    let y = dir.join("specs/tasks/0002-y.md");
    step(
        dir,
        &["task", "scope", "y", "add", "src/b.rs", "--reason", "r"],
    );
    edit(&y, "## Plan\n\n", "## Plan\n\n- [ ] b\n\n");
    edit(&y, "## Acceptance\n\n", "## Acceptance\n\n- [ ] t\n\n");
    step(dir, &["task", "approve", "y", "--note", "ok"]);
    step(dir, &["task", "advance", "y"]);
    refused(
        dir,
        &y,
        &["task", "advance", "y"],
        "`0001-x` is already in progress",
    );

    // A hand edit breaks the log; commands refuse until it's repaired.
    edit(&y, "status: ready", "status: draft");
    refused(
        dir,
        &y,
        &["task", "set", "y", "source", "gh-1"],
        "disagrees with its own log",
    );
}

#[test]
fn attempts_cap_blocks_the_task() {
    let (tmp, file) = drafted();
    let dir = tmp.path();
    fs::write(dir.join("specdev.toml"), "[pipeline]\nmax_attempts = 1\n").unwrap();
    edit(&file, "- [ ] build it", "- [x] build it");
    for _ in 0..3 {
        step(dir, &["task", "advance", "x"]);
    }
    step(dir, &["task", "advance", "x", "--to", "fix"]);
    step(dir, &["task", "advance", "x"]);
    // Review notes and user feedback are revisions: they never hit the cap.
    edit(&file, "- [ ] cargo test", "- [x] cargo test");
    for _ in 0..3 {
        step(dir, &["task", "advance", "x"]);
        step(dir, &["task", "advance", "x", "--to", "fix"]);
        step(dir, &["task", "advance", "x"]);
    }
    let content = fs::read_to_string(&file).unwrap();
    assert_eq!(
        content.matches("in-progress/fix (revision)").count(),
        3,
        "got {content}"
    );
    // A second failed verify is a second repair: blocked.
    let out = step(dir, &["task", "advance", "x", "--to", "fix"]);
    assert!(out.contains("in-progress/verify → blocked"), "got {out}");
    assert!(
        out.contains("Note: not moved to fix: repair attempts cap reached (1)"),
        "got {out}"
    );
    let content = fs::read_to_string(&file).unwrap();
    assert!(
        content.contains("blocked_reason: repair attempts cap reached (1)\n"),
        "got {content}"
    );
    assert!(content.contains("attempts: 1\n"), "got {content}");
}

#[test]
fn block_set_and_scope_commands() {
    let (tmp, file) = drafted();
    let dir = tmp.path();
    step(dir, &["task", "advance", "x"]);

    let out = step(
        dir,
        &["task", "block", "x", "--reason", "waiting on design"],
    );
    assert!(out.contains("ready → blocked"), "got {out}");
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("blocked_reason: waiting on design\n"));
    refused(
        dir,
        &file,
        &["task", "advance", "x"],
        "choose where it goes with --to",
    );
    step(dir, &["task", "advance", "x", "--to", "ready"]);
    let content = fs::read_to_string(&file).unwrap();
    assert!(!content.contains("blocked_reason"), "got {content}");

    step(dir, &["task", "new", "y"]);
    step(dir, &["task", "set", "y", "source", "gh issue 12"]);
    step(dir, &["task", "set", "y", "depends", "x"]);
    let y = fs::read_to_string(dir.join("specs/tasks/0002-y.md")).unwrap();
    assert!(y.contains("source: gh issue 12\n"), "got {y}");
    assert!(y.contains("depends: [0001-x]\n"), "got {y}");
    assert!(y.contains("set depends 0001-x\n"), "got {y}");
    step(dir, &["task", "set", "y", "depends", ""]);
    let y = fs::read_to_string(dir.join("specs/tasks/0002-y.md")).unwrap();
    assert!(!y.contains("depends: ["), "got {y}");
    assert!(y.contains("set depends \"\"\n"), "got {y}");

    // After approval, scope changes are measured against the approved scope.
    step(
        dir,
        &[
            "task",
            "scope",
            "x",
            "add",
            "tests/cli.rs",
            "--reason",
            "e2e",
        ],
    );
    step(dir, &["task", "scope", "x", "rm", "src/a.rs"]);
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("scope: [tests/cli.rs]\n"), "got {content}");

    let (out, _, code) = run(
        dir,
        &["--format", "json", "task", "set", "y", "source", "x"],
    );
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["id"], "0002-y");
    assert_eq!(json["to"], "draft");
    assert!(json["log"][0].as_str().unwrap().ends_with("set source x"));
}

#[test]
fn drop_closes_open_tasks_without_a_changelog_entry() {
    let (tmp, file) = drafted();
    let dir = tmp.path();
    step(dir, &["task", "advance", "x"]);
    step(dir, &["task", "block", "x", "--reason", "waiting"]);
    step(dir, &["task", "new", "y"]);
    let changelog = fs::read_to_string(dir.join("CHANGELOG.md")).unwrap();
    let drop = ["task", "drop", "x", "y", "--reason", "superseded by 0003"];

    // A bad id stops the whole batch; a dry run writes nothing.
    refused(
        dir,
        &file,
        &["task", "drop", "x", "nope", "--reason", "r"],
        "nothing dropped",
    );
    let out = step(dir, &[&drop[..], &["--dry-run"]].concat());
    assert!(out.contains("Would drop"), "got {out}");
    assert!(file.exists());

    let out = step(dir, &drop);
    assert!(out.contains("0001-x — blocked → dropped"), "got {out}");
    assert!(out.contains("0002-y — draft → dropped"), "got {out}");
    assert!(!file.exists());
    let x = fs::read_to_string(dir.join("specs/tasks/done/0001-x.md")).unwrap();
    assert!(x.contains("status: dropped\n"), "got {x}");
    assert!(!x.contains("blocked_reason"), "got {x}");
    assert!(x.contains(" dropped: superseded by 0003\n"), "got {x}");
    assert!(dir.join("specs/tasks/done/0002-y.md").exists());
    let index = fs::read_to_string(dir.join("specs/tasks/_index.md")).unwrap();
    assert!(index.contains("## Dropped\n"), "got {index}");
    assert!(!index.contains("## Done\n"), "got {index}");
    assert_eq!(
        fs::read_to_string(dir.join("CHANGELOG.md")).unwrap(),
        changelog
    );

    let (_, err, code) = run(dir, &["task", "drop", "x", "--reason", "again"]);
    assert_eq!(code, 1);
    assert!(err.contains("archived in done/"), "got {err}");
}

/// Run git in `dir` (isolated from this repository); must succeed.
fn git(dir: &Path, args: &[&str]) {
    let out = isolated("git", dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git must be installed for these tests");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `drafted()` advanced to in-progress/implement.
fn implementing(dir: &Path) {
    step(dir, &["task", "advance", "x"]);
    step(dir, &["task", "advance", "x"]);
}

#[test]
fn scope_check_against_git_working_tree() {
    let (tmp, _) = drafted();
    let dir = tmp.path();
    fs::write(dir.join("src/a.rs"), "// a\n").unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "baseline"]);
    implementing(dir);

    // In scope, under specs/, or allowlisted: fine (`init`'s default config
    // allowlists nothing extra but exempts specs/).
    fs::write(dir.join("src/a.rs"), "// a, edited\n").unwrap();
    fs::write(dir.join("specs/ctx.md"), "# Current Task Context: x\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!((code, out.as_str()), (0, "OK\n"));

    // Default (`explicit_only = true`): a stray file is a warning — a small
    // direct fix must not pressure the agent into creating a task.
    fs::write(dir.join("src/b.rs"), "// b\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "warnings don't fail: {out}");
    assert!(out.contains("src/b.rs: warning[out-of-scope]"), "got {out}");

    // Strict projects (`explicit_only = false`) keep the error.
    fs::write(
        dir.join("specdev.toml"),
        "[task]\nexplicit_only = false\n\n[scope]\nalways_allowed = [\"Cargo.lock\"]\n",
    )
    .unwrap();
    git(dir, &["add", "specdev.toml"]);
    git(dir, &["commit", "-q", "-m", "strict config"]);
    fs::write(dir.join("Cargo.lock"), "# lock\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1);
    assert!(out.contains("src/b.rs: error[out-of-scope]"), "got {out}");
    assert!(out.contains("task scope 0001-x add src/b.rs"), "got {out}");
    assert!(!out.contains("Cargo.lock"), "allowlisted: {out}");
    step(
        dir,
        &[
            "task", "scope", "x", "add", "src/b.rs", "--reason", "helper",
        ],
    );

    // --staged looks only at the index and only warns.
    fs::write(dir.join("README.md"), "staged\n").unwrap();
    fs::write(dir.join("NOTES.md"), "not staged\n").unwrap();
    git(dir, &["add", "README.md"]);
    let (out, _, code) = run(dir, &["check", "--staged"]);
    assert_eq!(code, 0, "got {out}");
    assert!(
        out.contains("README.md: warning[out-of-scope]"),
        "got {out}"
    );
    assert!(!out.contains("NOTES.md"), "got {out}");
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1);
    assert!(out.contains("README.md: error[out-of-scope]"), "got {out}");
    assert!(out.contains("NOTES.md: error[out-of-scope]"), "got {out}");

    // A file another open task covers: the error names that task. (`step`
    // can't be used here: this test keeps standing out-of-scope errors.)
    let (_, err, code) = run(dir, &["task", "new", "other-thing"]);
    assert_eq!(code, 0, "{err}");
    let (_, err, code) = run(
        dir,
        &[
            "task",
            "scope",
            "other-thing",
            "add",
            "src/z.rs",
            "--reason",
            "lives there",
        ],
    );
    assert_eq!(code, 0, "{err}");
    fs::write(dir.join("src/z.rs"), "// z\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("in scope of `0002-other-thing` (draft)"),
        "got {out}"
    );

    // `scope rm` takes an optional reason and logs it (the change itself is
    // reverted first, so the removal adds no out-of-scope error).
    fs::remove_file(dir.join("src/b.rs")).unwrap();
    let (_, err, code) = run(
        dir,
        &[
            "task",
            "scope",
            "x",
            "rm",
            "src/b.rs",
            "--reason",
            "never touched",
        ],
    );
    assert_eq!(code, 0, "{err}");
    let content = fs::read_to_string(dir.join("specs/tasks/0001-x.md")).unwrap();
    assert!(
        content.contains("scope rm src/b.rs — never touched"),
        "got {content}"
    );
}

#[test]
fn scope_check_before_the_first_commit() {
    // Without a commit every file is a change, `init`'s own files included.
    // Those predate the task: its start baseline keeps them out of scope
    // until they change again.
    let (tmp, file) = drafted();
    let dir = tmp.path();
    fs::write(dir.join("specdev.toml"), "[task]\nexplicit_only = false\n").unwrap();
    git(dir, &["init", "-q"]);
    for _ in 0..2 {
        let (_, err, code) = run(dir, &["task", "advance", "x"]);
        assert_eq!(code, 0, "{err}");
    }
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains(" baseline: AGENTS.md@"), "got {content}");
    fs::write(dir.join("src/a.rs"), "// a\n").unwrap();
    fs::write(dir.join("src/z.rs"), "// z\n").unwrap();
    git(dir, &["add", "src/a.rs"]);
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1, "got {out}");
    assert!(out.contains("src/z.rs: error[out-of-scope]"), "got {out}");
    assert!(!out.contains("AGENTS.md"), "baseline file: {out}");
    assert!(!out.contains("src/a.rs:"), "got {out}");
    assert!(!out.contains("specs/"), "got {out}");
    assert!(!out.contains("scope-skipped"), "got {out}");

    fs::write(dir.join("AGENTS.md"), "# AGENTS.md\n\nedited by the task\n")
        .unwrap();
    // `task done` writes CHANGELOG.md: specdev's file, never out of scope.
    fs::write(dir.join("CHANGELOG.md"), "# Changelog\n\n## new entry\n").unwrap();
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("AGENTS.md: error[out-of-scope]"), "got {out}");
    assert!(!out.contains("CHANGELOG.md: error"), "got {out}");
}

#[test]
fn scope_check_skipped_without_git() {
    let (tmp, _) = drafted();
    let dir = tmp.path();
    implementing(dir);
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(
        out.contains("warning[scope-skipped]: scope check skipped"),
        "got {out}"
    );
}

#[test]
fn task_new_prefills_acceptance_defaults() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::write(
        dir.join("specdev.toml"),
        "[acceptance]\ndefault = [\"cargo test\", \"cargo clippy\"]\n",
    )
    .unwrap();
    step(dir, &["task", "new", "x"]);
    let content = fs::read_to_string(dir.join("specs/tasks/0001-x.md")).unwrap();
    assert!(
        content.contains(
            "## Acceptance\n\n- [ ] `cargo test`\n- [ ] `cargo clippy`\n\n## Log\n"
        ),
        "got {content}"
    );
}

/// A new task `slug` with scope, ticked Plan and Acceptance, and a Summary:
/// everything `advance` and `done` need, walked to `ready`.
fn ready_to_go(dir: &Path, slug: &str) -> std::path::PathBuf {
    step(dir, &["task", "new", slug]);
    let file = fs::read_dir(dir.join("specs/tasks"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with(&format!("-{slug}.md")))
        .unwrap();
    step(
        dir,
        &["task", "scope", slug, "add", "src/a.rs", "--reason", "r"],
    );
    step(dir, &["task", "approve", slug, "--note", "go"]);
    edit(&file, "## Plan\n\n", "## Plan\n\n- [x] build it\n\n");
    edit(
        &file,
        "## Acceptance\n\n",
        "## Acceptance\n\n- [x] cargo test\n\n## Review\n\nMatches the plan.\n\n",
    );
    step(dir, &["task", "advance", slug]);
    file
}

/// ready → in-progress → … → approval.
fn to_approval(dir: &Path, slug: &str) {
    for _ in 0..4 {
        step(dir, &["task", "advance", slug]);
    }
}

#[test]
fn advance_walks_forward_checking_every_gate() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();

    // Never out of draft: approving the draft is the user's step.
    step(dir, &["task", "new", "d"]);
    let d = dir.join("specs/tasks/0001-d.md");
    refused(
        dir,
        &d,
        &["task", "advance", "d", "--to", "implement"],
        "can't move from `draft` to `in-progress/implement`",
    );

    // A failing gate on the way refuses the whole walk.
    let x = ready_to_go(dir, "x");
    edit(&x, "- [x] cargo test", "- [ ] cargo test");
    refused(
        dir,
        &x,
        &["task", "advance", "x", "--to", "approval"],
        "stopped at `in-progress/verify → in-progress/review`: `0002-x`: 1 of 1 `## Acceptance` items unticked",
    );

    // All gates pass: ready to approval in one call, one log line per step.
    edit(&x, "- [ ] cargo test", "- [x] cargo test");
    let out = step(dir, &["task", "advance", "x", "--to", "approval"]);
    assert_eq!(
        out,
        "0002-x — ready → approval (via in-progress/implement, in-progress/verify, in-progress/review)\n"
    );
    let content = fs::read_to_string(&x).unwrap();
    for line in [
        " advance ready → in-progress/implement\n",
        " advance in-progress/implement → in-progress/verify\n",
        " advance in-progress/verify → in-progress/review\n",
        " advance in-progress/review → approval\n",
    ] {
        assert!(content.contains(line), "missing {line:?} in {content}");
    }
}

#[test]
fn task_done_walks_an_accepted_task_to_done() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    let changelog = dir.join("CHANGELOG.md");
    let before = fs::read_to_string(&changelog).unwrap();

    // Draft and blocked never walk: those moves are the user's.
    step(dir, &["task", "new", "d"]);
    let d = dir.join("specs/tasks/0001-d.md");
    refused(
        dir,
        &d,
        &["task", "done", "d", "--approval", "ok"],
        "only ready or in-progress tasks walk to done",
    );
    let b = ready_to_go(dir, "b");
    step(
        dir,
        &["task", "block", "b", "--reason", "waiting on a decision"],
    );
    refused(
        dir,
        &b,
        &["task", "done", "b", "--approval", "ok"],
        "only ready or in-progress tasks walk to done",
    );

    // A failing gate on the way writes nothing, changelog included.
    let x = ready_to_go(dir, "x");
    edit(&x, "## Log", "## Summary\n\nShips x.\n\n## Log");
    edit(&x, "- [x] cargo test", "- [ ] cargo test");
    refused(
        dir,
        &x,
        &["task", "done", "x", "--approval", "Accepted 0003: ships x."],
        "stopped at `in-progress/verify → in-progress/review`: `0003-x`: 1 of 1 `## Acceptance` items unticked",
    );
    assert_eq!(fs::read_to_string(&changelog).unwrap(), before);

    // All gates pass: one call from ready, every step logged.
    edit(&x, "- [ ] cargo test", "- [x] cargo test");
    let (out, _, code) = run(
        dir,
        &[
            "task",
            "done",
            "x",
            "--approval",
            "Accepted 0003: ships x.",
            "--dry-run",
        ],
    );
    assert_eq!(code, 0);
    assert!(out.contains("via in-progress/implement"), "got {out}");
    assert!(x.exists());
    let out = step(
        dir,
        &["task", "done", "x", "--approval", "Accepted 0003: ships x."],
    );
    assert!(
        out.starts_with(
            "0003-x — ready → done (via in-progress/implement, in-progress/verify, in-progress/review, approval)"
        ),
        "got {out}"
    );
    let archived =
        fs::read_to_string(dir.join("specs/tasks/done/0003-x.md")).unwrap();
    assert!(
        archived.contains(" advance ready → in-progress/implement\n")
            && archived.contains(" advance in-progress/review → approval\n")
            && archived.contains(" approved: Accepted 0003: ships x.\n")
            && archived.ends_with(" advance approval → done\n"),
        "got {archived}"
    );
}

#[test]
fn task_done_closes_a_batch_all_or_nothing() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    let changelog = dir.join("CHANGELOG.md");
    let x = ready_to_go(dir, "x");
    let y = ready_to_go(dir, "y");
    let z = ready_to_go(dir, "z");
    // Tasks waiting in approval don't hold the slot: all three get there.
    for slug in ["x", "y", "z"] {
        to_approval(dir, slug);
    }
    edit(&x, "## Log", "## Summary\n\nShips x.\n\n## Log");
    edit(
        &y,
        "## Log",
        "## Manual checks\n\n- [ ] look at it\n\n## Summary\n\nShips y.\n\n## Log",
    );

    // One blocked task stops the batch; every blocker is reported.
    let before = fs::read_to_string(&changelog).unwrap();
    let (_, err, code) = run(dir, &["task", "done", "x", "y", "z"]);
    assert_eq!(code, 1);
    assert!(err.contains("nothing closed"), "got {err}");
    assert!(
        err.contains("`0002-y`: 1 of 1 `## Manual checks`"),
        "got {err}"
    );
    assert!(
        err.contains("`0003-z` needs a one-line `## Summary`"),
        "got {err}"
    );
    assert!(x.exists() && y.exists() && z.exists());
    assert_eq!(fs::read_to_string(&changelog).unwrap(), before);

    edit(
        &y,
        "- [ ] look at it",
        "- [x] look at it — waived by user: \"skip\"",
    );
    edit(&z, "## Log", "## Summary\n\nShips z.\n\n## Log");
    let (out, _, code) = run(dir, &["task", "done", "x", "y", "--dry-run"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("Dry run: nothing written"), "got {out}");
    assert!(x.exists() && y.exists());
    assert_eq!(fs::read_to_string(&changelog).unwrap(), before);

    let out = step(
        dir,
        &["task", "done", "x", "y", "--approval", "both look good"],
    );
    assert!(out.contains("0002-y — approval → done"), "got {out}");
    let archived =
        fs::read_to_string(dir.join("specs/tasks/done/0001-x.md")).unwrap();
    assert!(
        archived.contains(" approved: both look good\n- ")
            && archived.ends_with(" advance approval → done\n"),
        "got {archived}"
    );

    // A retry after a partial close (changelog written, file not moved)
    // doesn't duplicate the entry.
    let (with_z, _, _) = run(dir, &["task", "done", "z", "--dry-run"]);
    assert!(with_z.contains("0003-z"), "got {with_z}");
    let log = fs::read_to_string(&changelog).unwrap();
    fs::write(
        &changelog,
        log.replacen(
            "\n## ",
            "\n## 2026-10-08 — z\n\n- Ships z.\n- Task `0003-z`\n\n## ",
            1,
        ),
    )
    .unwrap();
    step(dir, &["task", "done", "z"]);
    let log = fs::read_to_string(&changelog).unwrap();
    assert_eq!(log.matches("- Task `0003-z`").count(), 1, "got {log}");
    assert_eq!(log.matches("- Task `0001-x`").count(), 1, "got {log}");
}

#[test]
fn task_done_archives_and_writes_changelog() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    let changelog = dir.join("CHANGELOG.md");
    let original = fs::read_to_string(&changelog).unwrap();

    let x = ready_to_go(dir, "x");
    let y = ready_to_go(dir, "y");
    refused(
        dir,
        &x,
        &["task", "done", "x"],
        "`0001-x` is `ready`, not in approval; show the user the result and pass their acceptance with --approval",
    );
    to_approval(dir, "x");
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("warning[summary-missing]"), "got {out}");

    // Gates: a Summary is required; Manual checks must be ticked.
    refused(
        dir,
        &x,
        &["task", "done", "x"],
        "needs a one-line `## Summary`",
    );
    edit(
        &x,
        "## Log",
        "## Manual checks\n\n- [ ] try it by hand\n\n## Summary\n\nShips x.\n\n## Log",
    );
    refused(
        dir,
        &x,
        &["task", "done", "x"],
        "1 of 1 `## Manual checks` items unticked",
    );
    edit(&x, "- [ ] try it", "- [x] try it");
    // x waits for acceptance without holding the slot: y may start, and then
    // x can't go back to in-progress while y is there.
    step(dir, &["task", "advance", "y"]);
    refused(
        dir,
        &x,
        &["task", "advance", "x", "--to", "fix"],
        "`0002-y` is already in progress",
    );

    fs::write(
        dir.join("specs/ctx.md"),
        "# Current Task Context: x\n\nTask: specs/tasks/0001-x.md\n",
    )
    .unwrap();
    let out = step(dir, &["task", "done", "x"]);
    assert_eq!(
        out,
        "0001-x — approval → done (specs/tasks/done/0001-x.md)\nUpdated CHANGELOG.md\n"
    );

    let archived = dir.join("specs/tasks/done/0001-x.md");
    assert!(!x.exists(), "old file must be gone");
    let content = fs::read_to_string(&archived).unwrap();
    assert!(content.contains("status: done\n"), "got {content}");
    assert!(
        content.ends_with(" advance approval → done\n"),
        "got {content}"
    );

    let log = fs::read_to_string(&changelog).unwrap();
    assert!(
        log.starts_with(&original),
        "existing content must stay intact"
    );
    assert!(
        log.contains(" — x\n\n- Ships x.\n- Task `0001-x`\n"),
        "got {log}"
    );
    let index = fs::read_to_string(dir.join("specs/tasks/_index.md")).unwrap();
    assert!(
        index.contains("## Done\n\n- **0001-x** — done — x"),
        "got {index}"
    );
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("warning[ctx-task-inactive]"), "got {out}");

    let (_, err, code) = run(dir, &["task", "done", "x"]);
    assert_eq!(code, 1);
    assert!(err.contains("archived in done/"), "got {err}");

    // The queue moves on; the newer entry goes above the older one.
    for _ in 0..3 {
        step(dir, &["task", "advance", "y"]);
    }
    edit(&y, "## Log", "## Summary\n\n- Ships y.\n\n## Log");
    step(dir, &["task", "done", "y"]);
    let log = fs::read_to_string(&changelog).unwrap();
    let (at_y, at_x) = (
        log.find("- Ships y.").unwrap(),
        log.find("- Ships x.").unwrap(),
    );
    assert!(at_y < at_x, "newest entry first: {log}");
}

#[test]
fn quality_gate_in_check() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    step(dir, &["task", "new", "x"]);
    let file = dir.join("specs/tasks/0001-x.md");
    let steps: String = (0..9).map(|i| format!("- [ ] step {i}\n")).collect();
    edit(&file, "## Plan\n\n", &format!("## Plan\n\n{steps}\n"));

    // Warnings by default: check passes.
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(
        out.contains(
            "warning[quality-plan-steps]: 9 plan steps (max 8 for task files)"
        ),
        "got {out}"
    );

    // Errors when configured; the safety net then refuses growing scope.
    let config = "[quality]\nerrors = true\n\n[quality.task]\nmax_scope = 1\n";
    fs::write(dir.join("specdev.toml"), config).unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 1, "got {out}");
    assert!(out.contains("error[quality-plan-steps]"), "got {out}");
    let (_, err, code) = run(
        dir,
        &["task", "scope", "x", "add", "src/a.rs", "--reason", "r"],
    );
    assert_eq!(code, 0, "first entry is within max_scope: {err}");
    refused(
        dir,
        &file,
        &["task", "scope", "x", "add", "src/b.rs", "--reason", "r"],
        "quality-scope",
    );
}

#[test]
fn quality_gate_for_spec_files() {
    let tmp = init_tmp();
    let dir = tmp.path();
    let changelog = dir.join("CHANGELOG.md");
    let mut content = fs::read_to_string(&changelog).unwrap();
    content.push_str(&"- old entry line\n".repeat(400));
    fs::write(&changelog, content).unwrap();
    fs::write(
        dir.join("specs/ideas.md"),
        "# Ideas\n\n| idea | why |\n|---|---|\n| a | b |\n",
    )
    .unwrap();

    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(
        out.contains("CHANGELOG.md: warning[quality-lines]"),
        "got {out}"
    );
    assert!(out.contains("compress older entries"), "got {out}");
    assert!(
        !out.contains("md-table"),
        "tables are allowed by default: {out}"
    );

    fs::write(
        dir.join("specdev.toml"),
        "[quality]\nforbid_tables = true\n",
    )
    .unwrap();
    let (out, _, _) = run(dir, &["check"]);
    assert!(
        out.contains("specs/ideas.md:3: warning[md-table]"),
        "got {out}"
    );

    let (out, _, code) = run(dir, &["list", "--stats"]);
    assert_eq!(code, 0);
    for col in ["lines", "code", "tbl"] {
        assert!(out.contains(col), "stats header missing {col}: {out}");
    }

    // Committed, the CHANGELOG warning is old news: one summary line, unless
    // --verbose. Touch the file and it's listed again.
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "baseline"]);
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("warning[quality-lines]"), "got {out}");
    assert!(
        out.contains("1 existing size warning in unchanged files"),
        "got {out}"
    );
    let (out, _, _) = run(dir, &["check", "--verbose"]);
    assert!(out.contains("warning[quality-lines]"), "got {out}");
    fs::write(
        &changelog,
        format!("{}- new\n", fs::read_to_string(&changelog).unwrap()),
    )
    .unwrap();
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("warning[quality-lines]"), "got {out}");
}

#[test]
fn scan_and_stats_include_open_task_files() {
    let tmp = init_tmp();
    let dir = tmp.path();
    step(dir, &["task", "new", "x"]);
    let task = dir.join("specs/tasks/0001-x.md");
    edit(&task, "## Plan\n\n", "## Plan\n\n^^^ which locale?\n\n");
    let (out, _, code) = run(dir, &["scan"]);
    assert_eq!(code, 0);
    assert!(out.contains("tasks/0001-x.md\n"), "got {out}");
    assert!(out.contains("[    open]  which locale?"), "got {out}");
    let (out, _, _) = run(dir, &["list", "--stats"]);
    assert!(out.contains("tasks/0001-x.md "), "got {out}");
    assert!(!out.contains("_index"), "got {out}");
}

#[test]
fn fmt_normalizes_specs_and_check_flags_unformatted() {
    let tmp = init_tmp();
    let dir = tmp.path();
    let (out, _, _) = run(dir, &["check"]);
    assert_eq!(out, "OK\n", "init's templates are already formatted");

    let ideas = dir.join("specs/ideas.md");
    let roadmap = dir.join("specs/roadmap.md");
    fs::write(&ideas, "# Ideas\n* one idea that\n  wraps\n^^^ keep me\n").unwrap();
    fs::write(&roadmap, "# Roadmap\nA paragraph that\nwraps.\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "unformatted is a warning: {out}");
    assert!(
        out.contains("specs/ideas.md: warning[unformatted]"),
        "got {out}"
    );
    assert!(
        out.contains("specs/roadmap.md: warning[unformatted]"),
        "got {out}"
    );

    // One file at a time.
    let (out, err, code) = run(dir, &["fmt", "specs/ideas.md"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "Formatted specs/ideas.md\n1 formatted, 0 already formatted\n"
    );
    assert_eq!(
        fs::read_to_string(&ideas).unwrap(),
        "# Ideas\n\n- one idea that wraps\n^^^ keep me\n"
    );
    assert!(
        fs::read_to_string(&roadmap)
            .unwrap()
            .contains("that\nwraps")
    );

    // Everything; then nothing left to do.
    let (out, _, _) = run(dir, &["fmt"]);
    assert!(out.contains("Formatted specs/roadmap.md"), "got {out}");
    let (out, _, _) = run(dir, &["fmt"]);
    assert!(out.starts_with("All "), "got {out}");
    let (out, _, _) = run(dir, &["check"]);
    assert_eq!(out, "OK\n");

    // Task files are covered and stay valid.
    step(dir, &["task", "new", "x"]);
    let task = dir.join("specs/tasks/0001-x.md");
    edit(
        &task,
        "## Plan\n\n",
        "## Plan\n\n* [ ] a step\n  wrapped\n\n",
    );
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("0001-x.md: warning[unformatted]"), "got {out}");
    let (_, err, code) = run(dir, &["fmt"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        fs::read_to_string(&task)
            .unwrap()
            .contains("- [ ] a step wrapped\n")
    );
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(!out.contains("unformatted"), "got {out}");

    let (_, err, code) = run(dir, &["fmt", "specs/missing.md"]);
    assert_eq!(code, 1);
    assert!(err.contains("specs/missing.md"), "got {err}");

    // Explicit paths outside the default set are refused, nothing is read.
    fs::write(dir.join("README.md"), "# Read\nA paragraph\nwrapped.\n").unwrap();
    let (_, err, code) = run(dir, &["fmt", "README.md"]);
    assert_eq!(code, 1);
    assert!(err.contains("README.md"), "got {err}");
    assert!(err.contains("specs/*.md"), "got {err}");
    assert!(
        fs::read_to_string(dir.join("README.md"))
            .unwrap()
            .contains("paragraph\nwrapped"),
        "README untouched"
    );

    // --check reports without writing; clean tree exits 0.
    let (out, _, code) = run(dir, &["fmt", "--check"]);
    assert_eq!(code, 0, "got {out}");
    assert!(out.starts_with("All "), "got {out}");

    fs::write(&ideas, "# Ideas\n* one idea\n").unwrap();
    let (out, _, code) = run(dir, &["fmt", "--check"]);
    assert_eq!(code, 1, "got {out}");
    assert!(out.contains("Would reformat specs/ideas.md"), "got {out}");
    assert_eq!(fs::read_to_string(&ideas).unwrap(), "# Ideas\n* one idea\n");
    run(dir, &["fmt"]);
}

/// `stats`, `decide`, and `service` are always built; their tests use a fake
/// server or exercise the missing-server paths.
#[test]
fn stats_asks_the_server_and_applies_project_thresholds() {
    let tmp = TempDir::new().unwrap();
    // A tight specdev.toml so the reply actually trips thresholds.
    fs::write(
        tmp.path().join("specdev.toml"),
        "[stats.rust]\ncomplexity_warn = 5\nnesting_warn = 2\nlength_warn = 50\n",
    )
    .unwrap();
    let reply = r#"{"files":[{"path":"src/lib.rs","functions":[{"name":"hot","line":1,"complexity":6,"nesting":2,"length":11},{"name":"calm","line":13,"complexity":1,"nesting":0,"length":1}],"parse_error":null},{"path":"src/broken.rs","functions":[],"parse_error":"parse error: expected `)`"}]}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", reply.into()), ("200 OK", reply.into())],
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["stats", "src"], "");
    assert_eq!(code, 0, "stats is a signal, never a gate: {out}{err}");
    assert!(out.contains("src/lib.rs: 2 fns, max cc 6"), "got {out}");
    assert!(
        out.contains("! hot:1  cc 6  nest 2  len 11  (complexity, nesting)"),
        "got {out}"
    );
    assert!(out.contains("? parse error"), "got {out}");
    assert!(out.contains("1 hotspot(s)"), "got {out}");

    let (json, _, code) =
        run_with_socket(tmp.path(), &socket, &["stats", "--format", "json"], "");
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hot = &v["files"][0]["functions"][0];
    assert_eq!(hot["complexity"], 6);
    assert_eq!(
        hot["hotspots"],
        serde_json::json!(["complexity", "nesting"])
    );
    assert_eq!(v["files"][0]["total_functions"], 2);

    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("POST /v1/code/stats HTTP/1.1\r\n"));
    assert!(
        requests[0].ends_with(r#"{"paths":["src"]}"#),
        "{}",
        requests[0]
    );
    assert!(
        requests[1].ends_with(r#"{"paths":["."]}"#),
        "no path means the current directory: {}",
        requests[1]
    );

    // No server: the error names the command that starts one.
    let (_, err, code) = run(tmp.path(), &["stats", "src"]);
    assert_eq!(code, 1);
    assert!(err.contains("specdev-server is not running"), "{err}");
}

#[test]
fn sample_project_commands_work_without_a_server() {
    let project = init_tmp();
    // Each process runs in the disposable project rather than this repository.
    for args in [
        vec!["check", "--format", "json"],
        vec!["status", "--format", "json"],
        vec!["task", "list", "--format", "json"],
        vec!["track", "list", "--format", "json"],
    ] {
        let output = isolated(BIN, project.path()).args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    }
}

/// A one-connection-per-reply fake specdev-server on a Unix socket. Each
/// reply is `(status line, JSON body)`; the thread returns the raw requests.
fn fake_server(
    dir: &Path,
    replies: Vec<(&'static str, String)>,
) -> (std::path::PathBuf, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let socket = dir.join("fake.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let handle = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) =
                    line.to_ascii_lowercase().strip_prefix("content-length:")
                {
                    length = value.trim().parse().unwrap();
                }
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut payload = vec![0; length];
            reader.read_exact(&mut payload).unwrap();
            request.push_str(&String::from_utf8(payload).unwrap());
            requests.push(request);
            let mut stream = reader.into_inner();
            write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });
    (socket, handle)
}

fn run_with_socket(
    cwd: &Path,
    socket: &Path,
    args: &[&str],
    stdin: &str,
) -> (String, String, i32) {
    use std::io::Write;
    let mut child = isolated(BIN, cwd)
        .args(args)
        .env("SPECDEV_SERVER_SOCKET", socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

const STATUS_BODY: &str = r#"{"version":"0.1.0","api":"v1","model":{"state":"ready","device":"metal","active":false,"loads":1,"load_ms":911.0,"queue_wait_ms":0.0,"inference_ms":68.8,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":{"id":"0112b05bb7f02bc9","name":"proj","root":"/x/proj"},"project_error":null,"cache":{"projects":2,"files":1,"functions":0}}"#;

#[test]
fn service_status_sends_the_root_header_and_renders() {
    let tmp = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", STATUS_BODY.into()),
            ("200 OK", STATUS_BODY.into()),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["service", "status"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("specdev-server 0.1.0 (api v1)"), "{out}");
    assert!(
        out.contains("model: ready on metal, loaded in 911 ms"),
        "{out}"
    );
    assert!(
        out.contains("queue: 0 waiting of 8, deadline 30 s"),
        "{out}"
    );
    assert!(
        out.contains("project: proj (/x/proj, id 0112b05bb7f02bc9)"),
        "{out}"
    );
    assert!(
        out.contains("cache: 2 projects, 1 file, 0 functions"),
        "{out}"
    );
    let (out, _, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "status", "--format", "json"],
        "",
    );
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["model"]["state"], "ready");
    assert_eq!(json["socket"], socket.display().to_string());

    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /v1/status HTTP/1.1\r\n"));
    let cwd = tmp.path().canonicalize().unwrap();
    assert!(
        requests[0].contains(&format!("specdev-root: {}\r\n", cwd.display())),
        "{}",
        requests[0]
    );
}

#[test]
fn service_health_reports_components_and_exit_status() {
    for (store, code, last_line) in [
        (
            serde_json::json!({"state": "connected", "version": "4.0.1", "round_trip_ms": 12.5}),
            0,
            "store: connected (SurrealDB 4.0.1, 12.50 ms)",
        ),
        (
            serde_json::json!({"state": "unconfigured"}),
            1,
            "store: unconfigured (set SURREALDB_* in .env)",
        ),
        (
            serde_json::json!({"state": "error", "message": "database\nrefused"}),
            1,
            "store: error (database refused)",
        ),
    ] {
        let tmp = TempDir::new().unwrap();
        let body = serde_json::json!({
            "version": "0.3.0",
            "uptime_s": 7,
            "store": store,
        })
        .to_string();
        let (socket, server) = fake_server(tmp.path(), vec![("200 OK", body)]);
        let (out, err, actual) =
            run_with_socket(tmp.path(), &socket, &["service", "health"], "");
        assert_eq!(actual, code, "{out}{err}");
        assert!(err.is_empty(), "{err}");
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec!["server: up (specdev-server 0.3.0, uptime 7s)", last_line,]
        );
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /v1/health HTTP/1.1\r\n"));
    }

    let tmp = TempDir::new().unwrap();
    let body = serde_json::json!({
        "version": "0.3.0",
        "uptime_s": 7,
        "store": {"state": "connected", "version": "4.0.1", "round_trip_ms": 12.5},
    })
    .to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", body)]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "health", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["server"]["state"], "up");
    assert_eq!(json["server"]["uptime_s"], 7);
    assert_eq!(json["store"]["state"], "connected");
    assert_eq!(json["store"]["version"], "4.0.1");
    server.join().unwrap();

    let missing = TempDir::new().unwrap();
    let (out, err, code) = run(missing.path(), &["service", "health"]);
    assert_eq!(code, 1);
    assert!(err.is_empty(), "{err}");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("server: not running"), "{out}");
    assert!(out.contains("specdev service start"), "{out}");

    let (out, err, code) =
        run(missing.path(), &["service", "health", "--format", "json"]);
    assert_eq!(code, 1);
    assert!(err.is_empty(), "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["server"]["state"], "down");
    assert!(json["server"]["error"].is_string());
    assert!(json["store"].is_null());
}

#[test]
fn decide_posts_stdin_and_renders_answers() {
    let tmp = TempDir::new().unwrap();
    let answer = r#"{"answers":{"ready":{"probabilities":{"false":0.2,"true":0.8},"top":"true","confidence":0.6}}}"#;
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", answer.into())]);
    let request = r#"{"state":"tests pass","questions":{"ready":{"type":"boolean","instructions":"Ready?"}}}"#;
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["decide"], request);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "ready: true (0.80, conf 0.60)");
    let sent = server.join().unwrap().remove(0);
    assert!(sent.starts_with("POST /v1/decide HTTP/1.1\r\n"), "{sent}");
    let body: serde_json::Value =
        serde_json::from_str(sent.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["state"], "tests pass");
    assert_eq!(body["questions"]["ready"]["type"], "boolean");
}

#[test]
fn service_errors_are_clear() {
    let tmp = TempDir::new().unwrap();
    // No server at the default isolated socket.
    let (_, err, code) = run(tmp.path(), &["service", "status"]);
    assert_eq!(code, 1);
    assert!(err.contains("specdev-server is not running"), "{err}");
    assert!(err.contains("specdev service start"), "{err}");

    // `status` reports the missing server and still succeeds; so does `stop`.
    let project = init_tmp();
    let (out, _, code) = run(project.path(), &["status"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("Server: not running (start with `specdev service start`)"),
        "{out}"
    );
    let (out, _, code) = run(tmp.path(), &["service", "stop"]);
    assert_eq!(code, 0);
    assert!(out.contains("specdev-server not running"), "{out}");

    // `start` explains a missing binary and one that dies at startup, with
    // the tail of its log.
    let home = TempDir::new().unwrap();
    let missing = tmp.path().join("no-such-server");
    let (_, err, code) = run_env(
        tmp.path(),
        &["service", "start"],
        &[
            ("SPECDEV_HOME", home.path()),
            ("SPECDEV_SERVER_BIN", &missing),
        ],
    );
    assert_eq!(code, 1);
    assert!(err.contains("cargo install specdev-server"), "{err}");
    let dying = tmp.path().join("dying-server");
    fs::write(&dying, "#!/bin/sh\necho 'boom: no model' >&2\nexit 3\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dying, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (_, err, code) = run_env(
        tmp.path(),
        &["service", "start"],
        &[
            ("SPECDEV_HOME", home.path()),
            ("SPECDEV_SERVER_BIN", &dying),
        ],
    );
    assert_eq!(code, 1);
    assert!(err.contains("exited at startup"), "{err}");
    assert!(err.contains("boom: no model"), "{err}");
    assert!(home.path().join("logs/server.log").exists());

    // A full queue is retried after the server's 1 s hint.
    let busy = r#"{"error":{"code":"busy","message":"busy; retry later"}}"#;
    let answer = r#"{"answers":{"q":{"probabilities":{"false":0.2,"true":0.8},"top":"true","confidence":0.6}}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("503 Service Unavailable", busy.into()),
            ("200 OK", answer.into()),
        ],
    );
    let request =
        r#"{"state":"x","questions":{"q":{"type":"boolean","instructions":"?"}}}"#;
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["decide"], request);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "q: true (0.80, conf 0.60)");
    assert_eq!(server.join().unwrap().len(), 2, "one retry");

    // Other 503s are not retried.
    let absent =
        r#"{"error":{"code":"model_unavailable","message":"model absent"}}"#;
    let second = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        second.path(),
        vec![("503 Service Unavailable", absent.into())],
    );
    let (_, err, code) = run_with_socket(tmp.path(), &socket, &["decide"], request);
    assert_eq!(code, 1);
    assert!(err.contains("model absent (model_unavailable)"), "{err}");
    server.join().unwrap();

    // A malformed request never reaches the server.
    let (_, err, code) = run(tmp.path(), &["decide"]);
    assert_eq!(code, 1);
    assert!(err.contains("stdin is not a JSON request"), "{err}");
}

/// Several agents in one checkout: parallel `task new` gets distinct
/// numbers, and parallel state changes all land in the index.
#[test]
fn parallel_task_commands_neither_collide_nor_lose_updates() {
    let tmp = init_tmp();
    let spawn_all = |args: &dyn Fn(usize) -> Vec<String>| {
        let children: Vec<_> = (0..8)
            .map(|i| {
                isolated(BIN, tmp.path())
                    .args(args(i))
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for child in children {
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    };

    spawn_all(&|i| vec!["task".into(), "new".into(), format!("job-{i}")]);
    let dir = tmp.path().join("specs/tasks");
    let mut seqs: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("-job-"))
        .map(|name| name[..4].to_string())
        .collect();
    seqs.sort();
    let expected: Vec<String> = (1..=8).map(|n| format!("{n:04}")).collect();
    assert_eq!(seqs, expected, "every task got its own number");

    spawn_all(&|i| {
        ["task", "block", &format!("job-{i}"), "--reason", "parallel"]
            .map(String::from)
            .to_vec()
    });
    let index = fs::read_to_string(dir.join("_index.md")).unwrap();
    let blocked = index.split("## Blocked").nth(1).unwrap_or_default();
    for i in 0..8 {
        assert!(blocked.contains(&format!("job-{i}")), "job-{i}:\n{index}");
    }
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        })
        .collect();
    assert!(leftovers.is_empty(), "temp files left behind");
}

/// Run with the call log on, writing under `home`.
fn run_logged(
    cwd: &Path,
    home: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> (String, String, i32) {
    let output = isolated(BIN, cwd)
        .args(args)
        .env_remove("SPECDEV_CALL_LOG")
        .env("SPECDEV_HOME", home)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

/// Every call-log line under `home`, parsed.
fn call_log(home: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = fs::read_dir(home.join("logs")) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for entry in entries {
        let text = fs::read_to_string(entry.unwrap().path()).unwrap();
        lines.extend(text.lines().map(|line| serde_json::from_str(line).unwrap()));
    }
    lines
}

#[test]
fn call_log_writes_one_envelope_per_call() {
    let tmp = init_tmp();
    let home = TempDir::new().unwrap();
    run_logged(tmp.path(), home.path(), &["task", "new", "x"], &[]);
    let (_, err, code) = run_logged(
        tmp.path(),
        home.path(),
        &["task", "block", "x", "--reason", "why it waits"],
        &[("SPECDEV_SESSION", "abc")],
    );
    assert_eq!(code, 0, "{err}");
    let log = call_log(home.path());
    assert_eq!(log.len(), 2, "{log:?}");
    let project = tmp.path().canonicalize().unwrap();
    let event = &log[0];
    assert_eq!(event["v"], 1, "{event}");
    assert_eq!(event["source"], "cli");
    assert_eq!(event["kind"], "cli.call");
    assert_eq!(event["outcome"], "ok");
    assert!(event.get("error_code").is_none(), "{event}");
    assert_eq!(event["actor"], "operator");
    assert_eq!(
        event["session"],
        project.to_str().unwrap(),
        "falls back to the root"
    );
    assert_eq!(
        event["data"]["argv"],
        serde_json::json!(["task", "new", "x"])
    );
    assert_eq!(event["data"]["exit"], 0);
    assert_eq!(event["data"]["cwd"], project.to_str().unwrap());
    assert!(event["ms"].is_u64());
    assert_eq!(event["summary"], "task new x");

    // Nothing is trusted: the directory is its own project.
    let id = event["project"]["id"].as_str().unwrap();
    assert_eq!(id.len(), 16, "{event}");
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        event["project"]["name"],
        project.file_name().unwrap().to_str().unwrap()
    );

    // Ids order by time, and `at` is the id's time to the millisecond.
    let first = event["id"].as_str().unwrap();
    let second = log[1]["id"].as_str().unwrap();
    assert!(first.split_once('-').is_some_and(|(ms, _)| ms.len() == 13));
    assert!(first < second, "{first} {second}");
    let at = chrono::DateTime::parse_from_rfc3339(event["at"].as_str().unwrap())
        .unwrap();
    assert_eq!(at.timestamp_millis(), first[..13].parse::<i64>().unwrap());
    let drift =
        (chrono::Utc::now().timestamp_millis() - at.timestamp_millis()).abs();
    assert!(drift < 300_000, "{at}");

    // Each call has its own request id: `r` and ten characters.
    let request =
        |event: &serde_json::Value| event["request"].as_str().unwrap().to_string();
    assert!(request(event).starts_with('r') && request(event).len() == 11);
    assert_ne!(request(event), request(&log[1]));

    assert_eq!(log[1]["data"]["argv"][4], "why it waits", "prose kept");
    assert_eq!(log[1]["session"], "abc");

    let path = fs::read_dir(home.path().join("logs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("calls-") && name.ends_with(".jsonl"),
        "{name}"
    );
}

#[test]
fn call_log_records_refusals_and_bad_flags() {
    let tmp = init_tmp();
    let home = TempDir::new().unwrap();
    run_logged(tmp.path(), home.path(), &["task", "new", "x"], &[]);
    let (_, err, code) =
        run_logged(tmp.path(), home.path(), &["task", "advance", "x"], &[]);
    assert_eq!(code, 1);
    let (_, _, bad) =
        run_logged(tmp.path(), home.path(), &["task", "new", "--nope"], &[]);
    assert_eq!(bad, 2);
    let log = call_log(home.path());
    assert_eq!(log.len(), 3, "{log:?}");
    let refusal = &log[1];
    assert_eq!(refusal["outcome"], "refused");
    assert_eq!(refusal["error_code"], "usage");
    assert_eq!(refusal["data"]["exit"], 1);
    let text = err.trim().strip_prefix("error: ").unwrap();
    assert_eq!(
        refusal["summary"],
        format!("task advance x → {text}"),
        "the refusal text is the readable line"
    );
    assert_eq!(log[2]["outcome"], "refused");
    assert_eq!(log[2]["error_code"], "clap");
    assert_eq!(log[2]["data"]["exit"], 2);
    let summary = log[2]["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("task new --nope → ") && summary.contains("'--nope'"),
        "{summary}"
    );
    assert!(!summary.contains('\n'), "one line");
}

#[test]
fn call_log_opt_outs_and_write_failures() {
    let tmp = init_tmp();
    let home = TempDir::new().unwrap();
    run_logged(
        tmp.path(),
        home.path(),
        &["task", "list"],
        &[("SPECDEV_CALL_LOG", "0")],
    );
    assert!(call_log(home.path()).is_empty(), "env opt-out");

    let config = tmp.path().join("specdev.toml");
    let original = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{original}\n[log]\ncalls = false\n")).unwrap();
    let (_, err, code) =
        run_logged(tmp.path(), home.path(), &["task", "list"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(call_log(home.path()).is_empty(), "config opt-out");
    fs::write(&config, original).unwrap();

    // A regular file where the log directory should go: logging fails,
    // the command doesn't.
    let blocked = home.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    let (_, err, code) = run_logged(tmp.path(), &blocked, &["task", "list"], &[]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn call_log_logs_stdin_as_its_length_and_sends_the_session() {
    let tmp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let answer = r#"{"answers":{"q":{"probabilities":{"false":0.2,"true":0.8},"top":"true","confidence":0.6}}}"#;
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", answer.into())]);
    let request =
        r#"{"state":"x","questions":{"q":{"type":"boolean","instructions":"?"}}}"#;
    let mut child = isolated(BIN, tmp.path())
        .arg("decide")
        .env_remove("SPECDEV_CALL_LOG")
        .env("SPECDEV_HOME", home.path())
        .env("SPECDEV_SESSION", "s1")
        .env("SPECDEV_SERVER_SOCKET", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.as_bytes())
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let sent = server.join().unwrap().remove(0);
    assert!(sent.contains("specdev-session: s1\r\n"), "{sent}");
    assert!(sent.contains("\r\nspecdev-request: r"), "{sent}");
    let log = call_log(home.path());
    assert_eq!(log.len(), 1, "{log:?}");
    let event = &log[0];
    assert_eq!(event["data"]["stdin_chars"], request.chars().count());
    assert_eq!(event["summary"], "decide");
    assert!(
        !event.to_string().contains("questions"),
        "the request text stays out: {event}"
    );
}

#[test]
fn call_log_keeps_message_bodies_out() {
    let tmp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let sent = r#"{"id":"mxyz01","thread":"tabcde"}"#.to_string();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", sent.clone()),
            ("200 OK", sent.clone()),
            ("200 OK", sent),
        ],
    );
    let send = |args: &[&str], stdin: &str, env: &[(&str, &str)]| {
        let (_, err, code) = msg_with_env(tmp.path(), &socket, args, stdin, env);
        assert_eq!(code, 0, "{err}");
    };
    let home = home.path().to_str().unwrap();
    send(
        &[
            "msg",
            "send",
            "--as",
            "coder",
            "--to",
            "orch",
            "--subject",
            "s",
            "--body",
            "secret words",
        ],
        "",
        &[("SPECDEV_CALL_LOG", "1"), ("SPECDEV_HOME", home)],
    );
    send(
        &[
            "msg",
            "send",
            "--as",
            "coder",
            "--to=orch",
            "--subject=s",
            "--body=secret words",
        ],
        "",
        &[("SPECDEV_CALL_LOG", "1"), ("SPECDEV_HOME", home)],
    );
    send(
        &["msg", "send", "--to", "orch", "--subject", "s"],
        "secret words\n",
        &[
            ("SPECDEV_CALL_LOG", "1"),
            ("SPECDEV_HOME", home),
            ("SPECDEV_AGENT", "coder"),
        ],
    );
    // A name that isn't an agent name is not kept as the actor.
    let (_, _, code) = msg_with_env(
        tmp.path(),
        &socket,
        &["msg", "inbox", "--as", "Coder"],
        "",
        &[("SPECDEV_CALL_LOG", "1"), ("SPECDEV_HOME", home)],
    );
    assert_eq!(code, 1);
    server.join().unwrap();

    let log = call_log(Path::new(home));
    assert_eq!(log.len(), 4, "{log:?}");
    for event in &log {
        assert!(!event.to_string().contains("secret"), "{event}");
    }
    assert_eq!(
        log[0]["data"]["argv"],
        serde_json::json!([
            "msg",
            "send",
            "--as",
            "coder",
            "--to",
            "orch",
            "--subject",
            "s",
            "--body",
            "<12 chars>",
        ])
    );
    assert_eq!(log[0]["actor"], "coder", "--as names the actor");
    assert_eq!(
        log[0]["summary"],
        "msg send --as coder --to orch --subject s --body <12 chars>"
    );
    assert_eq!(
        log[1]["data"]["argv"],
        serde_json::json!([
            "msg",
            "send",
            "--as",
            "coder",
            "--to=orch",
            "--subject=s",
            "--body=<12 chars>",
        ])
    );
    assert_eq!(
        log[2]["data"]["argv"],
        serde_json::json!(["msg", "send", "--to", "orch", "--subject", "s"])
    );
    assert_eq!(log[2]["data"]["stdin_chars"], 13);
    assert_eq!(log[2]["actor"], "coder", "SPECDEV_AGENT names the actor");
    assert_eq!(log[3]["actor"], "operator");
}

#[test]
fn call_log_names_the_trusted_project_of_a_subdirectory() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir(tmp.path().join(".git")).unwrap();
    fs::create_dir(tmp.path().join("sub")).unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let sub = root.join("sub");
    let home = TempDir::new().unwrap();
    let version = format!("specdev {}\n", env!("CARGO_PKG_VERSION"));
    let project = |cwd: &Path| {
        let before = call_log(home.path()).len();
        let (out, err, code) = run_logged(cwd, home.path(), &["--version"], &[]);
        assert_eq!((code, out.as_str()), (0, version.as_str()), "{err}");
        let log = call_log(home.path());
        assert_eq!(log.len(), before + 1, "{log:?}");
        assert_eq!(log[before]["outcome"], "ok");
        log[before]["project"].clone()
    };

    // Nothing trusted: each directory is its own project.
    let at_root = project(&root);
    let at_sub = project(&sub);
    assert_ne!(at_root["id"], at_sub["id"]);
    assert_eq!(at_root["name"], root.file_name().unwrap().to_str().unwrap());

    // Trusted: a subdirectory belongs to the root's project, as the server
    // resolves it.
    fs::write(
        home.path().join("trusted.toml"),
        format!(
            "[[root]]\npath = \"{}\"\nadded = \"2026-11-25\"\n",
            root.display()
        ),
    )
    .unwrap();
    assert_eq!(project(&sub), at_root);
}

/// Run `specdev msg` against `socket` with more environment (the agent's
/// name) and stdin; see `run_with_socket`.
fn msg_with_env(
    cwd: &Path,
    socket: &Path,
    args: &[&str],
    stdin: &str,
    env: &[(&str, &str)],
) -> (String, String, i32) {
    use std::io::Write;
    let mut child = isolated(BIN, cwd)
        .args(args)
        .env("SPECDEV_SERVER_SOCKET", socket)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        output.status.code().unwrap_or(-1),
    )
}

#[test]
fn msg_names_the_caller_and_prints_one_line_per_item() {
    use serde_json::json;

    let tmp = TempDir::new().unwrap();
    let sent = json!({"id": "mxyz01", "thread": "tabcde"});
    let thread = json!({
        "id": "tabcde", "project": "p", "subject": "Implement unit 2",
        "task": "task-store/2", "participants": ["orch", "coder"], "status": "open",
        "created_by": "orch", "created": 1, "updated": 2,
    });
    let first = json!({
        "id": "mabc12", "project": "p", "thread": "tabcde", "from": "orch", "to": "coder",
        "kind": "prompt", "body": "first", "created": 1_700_000_000_000_i64,
    });
    let reply = json!({
        "id": "mxyz01", "project": "p", "thread": "tabcde", "from": "coder", "to": "",
        "kind": "report", "body": "done", "reply_to": "mabc12", "created": 1_700_000_000_001_i64,
    });
    let shown = json!({"message": reply, "thread": thread, "count": 2});
    let view =
        json!({"thread": thread, "messages": [first, reply], "unseen": ["mxyz01"]});
    let inbox =
        json!({"threads": [{"thread": thread, "unseen": 2, "latest": "mxyz01"}]});
    let closed = json!({
        "id": "tabcde", "project": "p", "subject": "Implement unit 2",
        "participants": ["orch", "coder"], "status": "closed", "created_by": "orch",
        "created": 1, "updated": 3,
    });
    let text = |value: serde_json::Value| value.to_string();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", text(sent.clone())),         // send, --as
            ("200 OK", text(sent.clone())),         // send, SPECDEV_AGENT, stdin
            ("200 OK", text(shown.clone())),        // reply: reads the message
            ("200 OK", text(sent.clone())),         // reply: posts
            ("200 OK", text(shown.clone())),        // show
            ("200 OK", text(shown.clone())),        // show --format json
            ("200 OK", text(view)),                 // thread --last 2
            ("200 OK", text(inbox)),                // inbox --wait
            ("200 OK", r#"{"threads":[]}"#.into()), // inbox
            ("200 OK", text(closed)),               // close
        ],
    );
    let run = |args: &[&str], stdin: &str, env: &[(&str, &str)]| {
        msg_with_env(tmp.path(), &socket, args, stdin, env)
    };

    // `--as` names the caller; `--body` is the message.
    let (out, err, code) = run(
        &[
            "msg",
            "send",
            "--as",
            "orch",
            "--to",
            "coder",
            "--subject",
            "Unit 2",
            "--task",
            "task-store/2",
            "--body",
            "go",
        ],
        "",
        &[],
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "mxyz01 in tabcde", "")
    );

    // Without `--as`, SPECDEV_AGENT names the caller; without `--body`,
    // stdin is the message, its trailing whitespace dropped.
    let (out, err, code) = run(
        &[
            "msg", "send", "--to", "orch", "--thread", "tabcde", "--format", "json",
        ],
        "done\n\n",
        &[("SPECDEV_AGENT", "coder")],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        sent
    );

    // A reply reads the message, then answers its sender in its thread.
    let (out, err, code) = run(
        &["msg", "reply", "mabc12"],
        "ok\n",
        &[("SPECDEV_AGENT", "coder")],
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "mxyz01 in tabcde", "")
    );

    // `show` prints the header, the line, and the body; json keeps the record.
    let (out, err, code) = run(&["msg", "show", "mxyz01", "--as", "orch"], "", &[]);
    assert_eq!(code, 0, "{err}");
    let lines = out.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3, "{out}");
    assert_eq!(
        lines[0],
        "tabcde  Implement unit 2  (task task-store/2)  [orch, coder]  2 messages"
    );
    assert!(
        lines[1].starts_with("mxyz01  coder → all  report  "),
        "{out}"
    );
    assert!(lines[1].ends_with("  (reply to mabc12)"), "{out}");
    assert_eq!(lines[2], "done");
    let (out, err, code) = run(
        &["msg", "show", "mxyz01", "--as", "orch", "--format", "json"],
        "",
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let json: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(
        (json["message"]["id"].as_str(), json["count"].as_u64()),
        (Some("mxyz01"), Some(2))
    );
    assert_eq!(json["thread"]["subject"], "Implement unit 2");

    // `thread` prints a line per message, then the bodies of the unseen ones.
    let (out, err, code) = run(
        &["msg", "thread", "tabcde", "--last", "2", "--as", "orch"],
        "",
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let lines = out.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 6, "{out}");
    assert_eq!(
        lines[0],
        "tabcde  Implement unit 2  (task task-store/2)  [orch, coder]  2 messages"
    );
    assert!(
        lines[1].starts_with("mabc12  orch → coder  prompt  "),
        "{out}"
    );
    assert!(
        lines[2].starts_with("mxyz01  coder → all  report  "),
        "{out}"
    );
    assert_eq!(lines[3], "", "a blank line before the bodies");
    assert!(
        lines[4].starts_with("mxyz01  coder → all  report  "),
        "{out}"
    );
    assert_eq!(lines[5], "done");

    // `inbox` prints one line per thread with unseen mail, or `nothing new`.
    let (out, err, code) =
        run(&["msg", "inbox", "--wait", "5", "--as", "orch"], "", &[]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "tabcde: 2 new, latest mxyz01 (Implement unit 2; task task-store/2; coder)",
            ""
        )
    );
    let (out, err, code) = run(&["msg", "inbox", "--as", "orch"], "", &[]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "nothing new", ""));

    // `close` prints the thread.
    let (out, err, code) =
        run(&["msg", "close", "tabcde", "--as", "orch"], "", &[]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "tabcde closed", ""));

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 10);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            head.contains("\r\nspecdev-agent: coder\r\n"),
            serde_json::from_str::<serde_json::Value>(body).ok(),
        )
    };
    let (line, coder, body) = request(0);
    assert_eq!(line, "POST /v1/mail/send HTTP/1.1");
    assert!(!coder, "sent as orch");
    assert_eq!(
        body,
        Some(
            json!({"to": "coder", "body": "go", "kind": "prompt", "subject": "Unit 2", "task": "task-store/2"})
        )
    );
    let (line, coder, body) = request(1);
    assert_eq!(line, "POST /v1/mail/send HTTP/1.1");
    assert!(coder, "SPECDEV_AGENT names the caller");
    assert_eq!(
        body,
        Some(
            json!({"to": "orch", "body": "done", "kind": "prompt", "thread": "tabcde"})
        )
    );
    let (line, coder, body) = request(2);
    assert_eq!(line, "GET /v1/mail/message/mabc12 HTTP/1.1");
    assert!(coder);
    assert_eq!(body, None, "a read sends no body");
    let (_, _, body) = request(3);
    assert_eq!(
        body,
        Some(
            json!({"to": "coder", "body": "ok", "kind": "report", "thread": "tabcde", "reply_to": "mxyz01"})
        ),
        "answered to the sender of the message the server returned"
    );
    assert_eq!(request(4).0, "GET /v1/mail/message/mxyz01 HTTP/1.1");
    assert_eq!(request(6).0, "GET /v1/mail/thread/tabcde HTTP/1.1");
    assert_eq!(request(7).0, "GET /v1/mail/inbox?wait=5 HTTP/1.1");
    assert_eq!(request(8).0, "GET /v1/mail/inbox?wait=0 HTTP/1.1");
    assert_eq!(request(9).0, "POST /v1/mail/close HTTP/1.1");
    assert_eq!(request(9).2, Some(json!({"thread": "tabcde"})));

    // Nothing reaches the server without a name, with a bad one, or with
    // flags that make no sense.
    let (out, err, code) = run(&["msg", "inbox"], "", &[("SPECDEV_AGENT", "")]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.contains("pass --as <name> or set SPECDEV_AGENT"),
        "{err}"
    );
    let (_, err, code) = run(&["msg", "inbox", "--as", "Coder"], "", &[]);
    assert_eq!(code, 1);
    assert!(err.contains("agent names match [a-z0-9-]{1,32}"), "{err}");
    let (_, err, code) = run(
        &[
            "msg", "send", "--as", "orch", "--to", "coder", "--thread", "tabcde",
            "--task", "x", "--body", "go",
        ],
        "",
        &[],
    );
    assert_eq!(code, 1);
    assert!(err.contains("--subject instead of --thread"), "{err}");
    let (_, err, code) = run(
        &["msg", "inbox", "--wait", "99999", "--as", "orch"],
        "",
        &[],
    );
    assert_eq!(code, 1);
    assert!(err.contains("--wait must be 0..=3600 seconds"), "{err}");
}

#[test]
fn events_reindex_posts_and_prints_what_the_server_read() {
    use serde_json::json;

    let tmp = TempDir::new().unwrap();
    let report =
        json!({"files": 2, "events": 3, "skipped": 1944, "failed": 0, "ms": 340});
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", report.to_string()), // text
            ("200 OK", report.to_string()), // json
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["events", "reindex"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "reindexed 3 events from 2 files in 340 ms; 1944 skipped, 0 failed"
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["events", "reindex", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        report
    );

    // One `POST` of nothing to the route the server defines.
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(
            request.starts_with("POST /v1/events/reindex HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.ends_with("null"),
            "the route takes no body: {request}"
        );
    }

    // A store that is missing is reported with its code. (A second fake
    // server needs its own directory: the first one's socket file stays.)
    let missing = r#"{"error":{"code":"store_unconfigured","message":"the task store is unconfigured: set SURREALDB_HOST"}}"#;
    let other = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        other.path(),
        vec![("503 Service Unavailable", missing.into())],
    );
    let (out, err, code) =
        run_with_socket(other.path(), &socket, &["events", "reindex"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.contains("the task store is unconfigured: set SURREALDB_HOST (store_unconfigured)"),
        "{err}"
    );
    server.join().unwrap();

    // No server at all: the command that starts one.
    let (out, err, code) = run(tmp.path(), &["events", "reindex"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("specdev-server is not running"), "{err}");
    assert!(err.contains("specdev service start"), "{err}");
}

#[test]
fn track_new_list_show_checkpoint() {
    let project = init_tmp();
    let dir = project.path();
    let (out, err, code) = run(dir, &["track", "list"]);
    assert_eq!((code, out.trim()), (0, "No tracks."), "{err}");

    let (out, err, code) = run(dir, &["track", "new", "socket-service"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("specs/tracks/socket-service.md"), "{out}");
    let (_, err, code) = run(dir, &["track", "new", "socket-service"]);
    assert_eq!(code, 1);
    assert!(err.contains("already exists"), "{err}");
    let (_, err, code) = run(dir, &["track", "new", "Bad Slug"]);
    assert_eq!(code, 1, "{err}");

    let path = dir.join("specs/tracks/socket-service.md");
    let scaffold = fs::read_to_string(&path).unwrap();
    let body = scaffold
        .replace("## Goal\n", "## Goal\n\nServe the API on a socket.\n")
        .replace(
            "## Units\n",
            "## Units\n\n### bind the socket\n\n- [x] bind\n- [ ] permissions\n\n### routes\n\n- [ ] status\n",
        );
    fs::write(&path, &body).unwrap();

    let (out, _, code) = run(dir, &["track", "list"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("socket-service — current: bind the socket (2 units left)"),
        "{out}"
    );
    let (out, _, code) = run(dir, &["track", "show", "socket-service"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("Goal:        Serve the API on a socket."),
        "{out}"
    );
    assert!(
        out.contains("Current:     bind the socket (1/2 steps done)"),
        "{out}"
    );
    assert!(out.contains("Later:       routes"), "{out}");
    let (json, _, _) = run(
        dir,
        &["track", "show", "socket-service", "--format", "json"],
    );
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["current"]["plan"]["total"], 2);
    let (_, err, code) = run(dir, &["track", "show", "nope"]);
    assert_eq!(code, 1);
    assert!(err.contains("open tracks: socket-service"), "{err}");

    let (out, err, code) = run(
        dir,
        &["track", "checkpoint", "socket-service", "socket bound"],
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("socket bound"), "{out}");
    let after = fs::read_to_string(&path).unwrap();
    let (kept, added) = after.split_once("## Checkpoints\n").unwrap();
    assert_eq!(kept, body.split_once("## Checkpoints\n").unwrap().0);
    assert!(added.starts_with("\n- 20"), "{added}");
    assert!(added.trim_end().ends_with("— socket bound"), "{added}");
    run(dir, &["track", "checkpoint", "socket-service", "routes up"]);
    let changelog = fs::read_to_string(dir.join("CHANGELOG.md")).unwrap();
    assert!(
        changelog
            .contains("— socket service\n\n- socket bound\n- routes up\n- Track `socket-service`\n"),
        "{changelog}"
    );
    let (out, _, _) = run(dir, &["track", "show", "socket-service"]);
    assert!(out.contains("— routes up\n  - "), "newest first: {out}");

    // check, fmt, scan, and status all see the track.
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("socket-service.md"), "clean track: {out}");
    let (out, _, _) = run(dir, &["status"]);
    assert!(
        out.contains("Tracks:\n  socket-service — current: bind the socket"),
        "{out}"
    );
    fs::write(&path, "# Track: x\n* hard\n  wrapped\n\n^^^ why?\n").unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "warnings only: {out}");
    assert!(
        out.contains("warning[track-section]: missing `## Goal`"),
        "{out}"
    );
    assert!(out.contains("warning[unformatted]"), "{out}");
    let (out, _, _) = run(dir, &["scan"]);
    assert!(out.contains("tracks/socket-service.md"), "{out}");
    assert!(out.contains("why?"), "{out}");
    let (out, _, code) = run(dir, &["fmt"]);
    assert_eq!(code, 0);
    assert!(out.contains("socket-service.md"), "{out}");
}

/// `specdev tui` is text-only and refuses without specs/; the interactive
/// surface itself is covered headlessly by the render tests.
#[test]
fn tui_is_text_only_and_needs_specs() {
    let tmp = TempDir::new().unwrap();
    let (out, err, code) = run(tmp.path(), &["tui", "--format", "json"]);
    assert_eq!(code, 1);
    assert!(out.is_empty(), "no json on stdout: {out}");
    assert!(
        err.contains("does not support --format"),
        "expected text-only note: {err}"
    );

    let tmp = init_tmp();
    let (_, err, code) = run(tmp.path(), &["tui", "--format", "toon"]);
    assert_eq!(code, 1);
    assert!(err.contains("does not support --format"), "{err}");
}

/// `specdev ws` exists only with the `herdr` feature (on by default).
#[cfg(feature = "herdr")]
mod ws {
    use super::*;

    const WS_RON: &str = r#"(
    session: "wstest",
    tabs: [
        (label: "spec", layout: Cmd("specdev tui")),
        (label: "crew", focus: true, layout: Split(Right, 0.5,
            Agent(name: "orch", kind: "claude"),
            Agent(name: "coder", kind: "opencode"),
        )),
    ],
)"#;

    /// `ws` needs a `.ws.ron`; the message says what the file is for.
    #[test]
    fn ws_status_without_ws_ron() {
        let tmp = TempDir::new().unwrap();
        let (_, err, code) = run(tmp.path(), &["ws", "status"]);
        assert_eq!(code, 1);
        assert!(err.contains("no .ws.ron"), "{err}");
    }

    /// Syntax errors carry a position; the old rmux format names its stray field.
    #[test]
    fn ws_status_with_invalid_ws_ron() {
        let tmp = TempDir::new().unwrap();
        fs::write(
            tmp.path().join(".ws.ron"),
            "(\n  session: \"s\",\n  tabs: [ oops ],\n)",
        )
        .unwrap();
        let (_, err, code) = run(tmp.path(), &["ws", "status"]);
        assert_eq!(code, 1);
        assert!(err.contains(".ws.ron:3:"), "{err}");

        fs::write(
            tmp.path().join(".ws.ron"),
            r#"(session: "s", windows: [(name: "a", commands: ["x"])])"#,
        )
        .unwrap();
        let (_, err, code) = run(tmp.path(), &["ws", "status"]);
        assert_eq!(code, 1);
        assert!(err.contains("windows"), "{err}");
    }

    /// No herdr server for the session (the config dir is a tempdir): a normal
    /// report, exit 0, in text and JSON.
    #[test]
    fn ws_status_of_a_stopped_session() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".ws.ron"), WS_RON).unwrap();
        let (out, err, code) = run(tmp.path(), &["ws", "status"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.starts_with("session wstest: stopped"), "{out}");

        let (out, _, code) = run(tmp.path(), &["ws", "status", "--format", "json"]);
        assert_eq!(code, 0);
        let json: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(json["running"], false);
        assert_eq!(json["tabs"][1]["panes"][1]["label"], "coder");
    }

    /// `up` on a stopped session starts herdr; without the binary it fails
    /// cleanly and names the override.
    #[test]
    fn ws_up_without_herdr_fails_cleanly() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".ws.ron"), WS_RON).unwrap();
        let missing = tmp.path().join("no-herdr");
        let (out, err, code) = run_env(
            tmp.path(),
            &["ws", "up", "--no-attach"],
            &[("SPECDEV_HERDR_BIN", &missing)],
        );
        assert_eq!(code, 1, "{out}");
        assert!(err.contains("not found"), "{err}");
        assert!(err.contains("SPECDEV_HERDR_BIN"), "{err}");
    }

    /// `down` with no server running: nothing to close, exit 0.
    #[test]
    fn ws_down_of_a_stopped_session() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join(".ws.ron"), WS_RON).unwrap();
        let (out, err, code) = run(tmp.path(), &["ws", "down"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("stopped; nothing to close"), "{out}");
    }
}

fn issue_task() -> serde_json::Value {
    serde_json::json!({
        "id": "k7f3",
        "project": "p",
        "title": "Ship task commands",
        "kind": "feature",
        "status": "in-progress",
        "stage": "implement",
        "priority": "p1",
        "risk": "needs-approval",
        "labels": ["api", "task-store"],
        "assignee": "worker-2",
        "parent": "a2b3",
        "source": "specs/tracks/task-store.md",
        "scope": ["src", "crates/api"],
        "goal": "Create and read stored tasks.",
        "plan": "Call the task routes.",
        "acceptance": "The CLI tests pass.",
        "review": "Pending.",
        "summary": "Done.",
        "created": 1,
        "updated": 2,
        "version": 3,
    })
}

#[test]
fn issue_new_posts_the_task_and_names_the_caller() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task.to_string()),
            ("200 OK", task.to_string()),
            ("200 OK", task.to_string()),
        ],
    );
    let goal = "Create and read stored tasks.\nKeep the long text intact.\n";
    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "issue",
            "new",
            "Ship task commands",
            "--as",
            "worker-2",
            "--kind",
            "feature",
            "--priority",
            "p1",
            "--risk",
            "needs-approval",
            "--label",
            "api",
            "--label",
            "task-store",
            "--parent",
            "a2b3",
            "--source",
            "specs/tracks/task-store.md",
            "--scope",
            "src",
            "--scope",
            "crates/api",
            "--goal",
            goal,
            "--plan",
            "Call the task routes.",
            "--acceptance",
            "The CLI tests pass.",
        ],
        "",
        &[],
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 created: Ship task commands", "")
    );

    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "issue",
            "new",
            "Ship task commands",
            "--kind",
            "feature",
            "--format",
            "json",
        ],
        "",
        &[("SPECDEV_AGENT", "worker-1")],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        task
    );

    // A human needs no agent setup: issue calls default to `operator`.
    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &["issue", "new", "Ship task commands", "--kind", "feature"],
        "",
        &[("SPECDEV_AGENT", "")],
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 created: Ship task commands", "")
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            head.contains("\r\nspecdev-agent: worker-2\r\n"),
            head.contains("\r\nspecdev-agent: worker-1\r\n"),
            head.contains("\r\nspecdev-agent: operator\r\n"),
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
        )
    };
    let (line, worker2, worker1, operator, body) = request(0);
    assert_eq!(line, "POST /v1/tasks HTTP/1.1");
    assert!(worker2 && !worker1 && !operator);
    assert_eq!(
        body,
        serde_json::json!({
            "title": "Ship task commands",
            "kind": "feature",
            "priority": "p1",
            "risk": "needs-approval",
            "labels": ["api", "task-store"],
            "parent": "a2b3",
            "source": "specs/tracks/task-store.md",
            "scope": ["src", "crates/api"],
            "goal": goal,
            "plan": "Call the task routes.",
            "acceptance": "The CLI tests pass.",
        })
    );
    let (line, worker2, worker1, operator, body) = request(1);
    assert_eq!(line, "POST /v1/tasks HTTP/1.1");
    assert!(worker1 && !worker2 && !operator);
    assert_eq!(
        body,
        serde_json::json!({
            "title": "Ship task commands",
            "kind": "feature",
            "priority": "p2",
            "risk": "safe",
            "labels": [],
            "scope": [],
            "goal": "",
            "plan": "",
            "acceptance": "",
        })
    );
    let (line, worker2, worker1, operator, _) = request(2);
    assert_eq!(line, "POST /v1/tasks HTTP/1.1");
    assert!(operator && !worker2 && !worker1);
}

#[test]
fn issue_show_prints_fields_and_passes_json_through() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let view = serde_json::json!({
        "task": task,
        "links": [
            {"from": "k7f3", "to": "a2b3", "kind": "relates"},
            {"from": "k7f3", "to": "c4d5", "kind": "blocks"},
        ],
    });
    let fields = serde_json::json!({
        "task": {
            "title": "Ship task commands",
            "goal": "Create and read stored tasks.",
            "labels": ["api", "task-store"],
            "version": 3,
        },
        "links": [],
    });
    let missing =
        r#"{"error":{"code":"not_found","message":"task zzzz not found"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", view.to_string()),
            ("200 OK", view.to_string()),
            ("200 OK", fields.to_string()),
            ("200 OK", fields.to_string()),
            ("404 Not Found", missing.into()),
        ],
    );
    let run = |args: &[&str]| msg_with_env(tmp.path(), &socket, args, "", &[]);

    let (out, err, code) = run(&["issue", "show", "k7f3"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3 [in-progress/implement] p1 feature \"Ship task commands\"\n\
         labels: api, task-store  assignee: worker-2  parent: a2b3  version: 3\n\
         ## goal\nCreate and read stored tasks.\n\
         ## plan\nCall the task routes.\n\
         ## acceptance\nThe CLI tests pass.\n\
         ## review\nPending.\n\
         ## summary\nDone.\n\
         relates a2b3\nblocks c4d5"
    );

    let (out, err, code) = run(&["issue", "show", "k7f3", "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        view
    );

    let (out, err, code) = run(&[
        "issue", "show", "k7f3", "--field", "title", "--field", "goal", "--field",
        "labels", "--field", "version",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "Ship task commands\nCreate and read stored tasks.\napi, task-store\n3"
    );

    let (out, err, code) = run(&[
        "issue", "show", "k7f3", "--field", "title", "--field", "goal", "--field",
        "labels", "--field", "version", "--format", "json",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        fields
    );

    let (out, err, code) = run(&["issue", "show", "zzzz"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert_eq!(
        err,
        "error: specdev-server: task zzzz not found (not_found)\n"
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 5);
    let request = |index: usize| {
        requests[index]
            .split_once("\r\n\r\n")
            .unwrap()
            .0
            .to_string()
    };
    assert!(request(0).starts_with("GET /v1/tasks/k7f3 HTTP/1.1\r\n"));
    assert!(request(1).starts_with("GET /v1/tasks/k7f3 HTTP/1.1\r\n"));
    assert!(request(2).starts_with(
        "GET /v1/tasks/k7f3?fields=title,goal,labels,version HTTP/1.1\r\n"
    ));
    assert!(request(3).starts_with(
        "GET /v1/tasks/k7f3?fields=title,goal,labels,version HTTP/1.1\r\n"
    ));
    assert!(request(4).starts_with("GET /v1/tasks/zzzz HTTP/1.1\r\n"));
    for head in (0..5).map(request) {
        assert!(head.contains("\r\nspecdev-agent: operator\r\n"), "{head}");
    }
}

#[test]
fn issue_list_sends_filters_and_prints_one_line_per_task() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let mut ready = task.clone();
    ready["id"] = serde_json::json!("a2b3");
    ready["title"] = serde_json::json!("Verify the routes");
    ready["status"] = serde_json::json!("ready");
    ready["stage"] = serde_json::Value::Null;
    ready["priority"] = serde_json::json!("p3");
    ready["kind"] = serde_json::json!("chore");
    let list = serde_json::json!({"tasks": [task, ready]});
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", list.to_string()),
            ("200 OK", list.to_string()),
            ("200 OK", r#"{"tasks":[]}"#.into()),
        ],
    );
    let run = |args: &[&str]| {
        msg_with_env(
            tmp.path(),
            &socket,
            args,
            "",
            &[("SPECDEV_AGENT", "worker-2")],
        )
    };
    let filters = [
        "issue",
        "list",
        "--status",
        "in-progress",
        "--kind",
        "feature",
        "--priority",
        "p1",
        "--label",
        "task-store",
        "--assignee",
        "worker-2",
    ];

    let (out, err, code) = run(&filters);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3  in-progress  p1  feature  Ship task commands\n\
         a2b3  ready  p3  chore  Verify the routes"
    );

    let mut json_args = filters.to_vec();
    json_args.extend(["--format", "json"]);
    let (out, err, code) = run(&json_args);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        list
    );

    let (out, err, code) = run(&["issue", "list"]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "no tasks", ""));

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let query = "status=in-progress&kind=feature&priority=p1&label=task-store&assignee=worker-2";
    for request in requests.iter().take(2) {
        assert!(
            request.starts_with(&format!("GET /v1/tasks?{query} HTTP/1.1\r\n")),
            "{request}"
        );
    }
    assert!(requests[2].starts_with("GET /v1/tasks HTTP/1.1\r\n"));
    for request in &requests {
        assert!(
            request.contains("\r\nspecdev-agent: worker-2\r\n"),
            "{request}"
        );
    }
}

#[test]
fn issue_set_posts_only_the_given_fields_and_refuses_an_empty_patch() {
    let tmp = TempDir::new().unwrap();
    let mut changed = issue_task();
    changed["title"] = serde_json::json!("Ship stored-task writes");
    changed["plan"] = serde_json::json!("Use the versioned set route.");
    changed["version"] = serde_json::json!(4);
    let mut relisted = changed.clone();
    relisted["labels"] = serde_json::json!(["cli", "store"]);
    relisted["scope"] = serde_json::json!(["src/issue.rs", "tests/cli.rs"]);
    relisted["version"] = serde_json::json!(5);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", changed.to_string()),
            ("200 OK", relisted.to_string()),
        ],
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "issue",
            "set",
            "k7f3",
            "--version",
            "3",
            "--title",
            "Ship stored-task writes",
            "--plan",
            "Use the versioned set route.",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v4: set title, plan", "")
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "issue",
            "set",
            "k7f3",
            "--version",
            "4",
            "--label",
            "cli",
            "--label",
            "store",
            "--scope",
            "src/issue.rs",
            "--scope",
            "tests/cli.rs",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v5: set labels, scope", "")
    );

    // No field is a usage refusal, not an attempted connection.
    let (out, err, code) =
        run(tmp.path(), &["issue", "set", "k7f3", "--version", "3"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("issue set needs at least one field"), "{err}");
    assert!(!err.contains("not running"), "{err}");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
        )
    };
    let (line, body) = request(0);
    assert_eq!(line, "POST /v1/tasks/k7f3/set HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 3,
            "patch": {
                "title": "Ship stored-task writes",
                "plan": "Use the versioned set route.",
            },
        })
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /v1/tasks/k7f3/set HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 4,
            "patch": {
                "labels": ["cli", "store"],
                "scope": ["src/issue.rs", "tests/cli.rs"],
            },
        })
    );
}

#[test]
fn issue_move_posts_status_and_stage_and_uses_an_old_status_when_given() {
    let tmp = TempDir::new().unwrap();
    let mut moved = issue_task();
    moved["version"] = serde_json::json!(5);
    let mut ready = moved.clone();
    ready["status"] = serde_json::json!("ready");
    ready["stage"] = serde_json::Value::Null;
    ready["version"] = serde_json::json!(6);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            (
                "200 OK",
                serde_json::json!({"task": moved, "from": "ready"}).to_string(),
            ),
            ("200 OK", ready.to_string()),
        ],
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "issue",
            "move",
            "k7f3",
            "in-progress/implement",
            "--version",
            "4",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v5: ready -> in-progress/implement", "")
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "move", "k7f3", "ready", "--version", "5"],
        "",
    );
    assert_eq!((code, out.trim(), err.as_str()), (0, "k7f3 v6: ready", ""));

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
        )
    };
    let (line, body) = request(0);
    assert_eq!(line, "POST /v1/tasks/k7f3/move HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 4,
            "status": "in-progress",
            "stage": "implement",
        })
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /v1/tasks/k7f3/move HTTP/1.1");
    assert_eq!(body, serde_json::json!({"version": 5, "status": "ready"}));
}

#[test]
fn issue_comment_reads_stdin_and_refuses_empty_or_oversized_bodies() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", task.to_string()), ("200 OK", task.to_string())],
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "issue",
            "comment",
            "k7f3",
            "--kind",
            "report",
            "--body",
            "Ready for review.",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3: report added", "")
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "comment", "k7f3"],
        "Implemented the route.\nKept the tests green.\n",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3: comment added", "")
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
        )
    };
    let (line, body) = request(0);
    assert_eq!(line, "POST /v1/tasks/k7f3/comment HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"kind": "report", "body": "Ready for review."})
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /v1/tasks/k7f3/comment HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "kind": "comment",
            "body": "Implemented the route.\nKept the tests green.",
        })
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &tmp.path().join("no-server.sock"),
        &["issue", "comment", "k7f3", "--body", ""],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err, "error: comment body must not be empty\n");
    let too_long = "é".repeat(specdev_api::task::MAX_COMMENT + 1);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &tmp.path().join("no-server.sock"),
        &["issue", "comment", "k7f3", "--body", &too_long],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("maximum is 4000"), "{err}");
    assert!(!err.contains("not running"), "{err}");
}

#[test]
fn issue_link_adds_and_removes_the_requested_relationship() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", task.to_string()), ("200 OK", task.to_string())],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "link", "k7f3", "blocks", "m2q9", "--version", "3"],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 blocks m2q9", "")
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "issue",
            "link",
            "k7f3",
            "relates",
            "a2b3",
            "--version",
            "4",
            "--remove",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 no longer relates a2b3", "")
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    let request = |index: usize| {
        let (head, body) = requests[index].split_once("\r\n\r\n").unwrap();
        (
            head.lines().next().unwrap().to_string(),
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
        )
    };
    let (line, body) = request(0);
    assert_eq!(line, "POST /v1/tasks/k7f3/link HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"version": 3, "to": "m2q9", "kind": "blocks", "remove": false})
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /v1/tasks/k7f3/link HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"version": 4, "to": "a2b3", "kind": "relates", "remove": true})
    );
}

fn issue_event(
    id: &str,
    at: i64,
    actor: &str,
    kind: &str,
    body: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "task": "k7f3",
        "at": at,
        "actor": actor,
        "kind": kind,
        "body": body,
    })
}

fn issue_clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%H:%M")
        .to_string()
}

#[test]
fn issue_log_prints_one_compact_line_per_event() {
    let tmp = TempDir::new().unwrap();
    let at = 1_700_000_000_000;
    let long = "x".repeat(81);
    let events = serde_json::json!({
        "events": [
            issue_event("e1", at, "orch", "created", ""),
            issue_event("e2", at + 60_000, "worker-1", "report", "Implemented the route.\nMore detail."),
            issue_event("e3", at + 120_000, "orch", "transition", ""),
            issue_event("e4", at + 180_000, "worker-2", "remark", &long),
        ],
    });
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", events.to_string()),
            ("200 OK", events.to_string()),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["issue", "log", "k7f3"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        format!(
            "{} orch created\n{} worker-1 report  Implemented the route.…\n{} orch transition\n{} worker-2 remark  {}…",
            issue_clock(at),
            issue_clock(at + 60_000),
            issue_clock(at + 120_000),
            issue_clock(at + 180_000),
            "x".repeat(80),
        )
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "log", "k7f3", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        events
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert!(
            request.starts_with("GET /v1/tasks/k7f3/events HTTP/1.1\r\n"),
            "{request}"
        );
    }
}

#[test]
fn issue_brief_prints_the_working_fields_and_last_comments() {
    let tmp = TempDir::new().unwrap();
    let task = issue_task();
    let view = serde_json::json!({
        "task": task,
        "links": [
            {"from": "k7f3", "to": "a2b3", "kind": "relates"},
            {"from": "k7f3", "to": "c4d5", "kind": "blocks"},
        ],
    });
    let at = 1_700_000_000_000;
    let events = serde_json::json!({
        "events": [
            issue_event("e1", at, "orch", "created", ""),
            issue_event("e2", at + 60_000, "worker-1", "report", "Old report."),
            issue_event("e3", at + 120_000, "worker-1", "review", "Looks good.\nOne concern."),
            issue_event("e4", at + 180_000, "worker-2", "remark", "Use the API types."),
            issue_event("e5", at + 240_000, "orch", "approval", "Approved."),
        ],
    });
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", view.to_string()),
            ("200 OK", events.to_string()),
            ("200 OK", view.to_string()),
            ("200 OK", events.to_string()),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "brief", "k7f3", "--last", "2"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        format!(
            "k7f3 [in-progress/implement] p1 feature \"Ship task commands\"\n\
             labels: api, task-store  assignee: worker-2  parent: a2b3  version: 3\n\
             ## goal\nCreate and read stored tasks.\n\
             ## plan\nCall the task routes.\n\
             ## acceptance\nThe CLI tests pass.\n\
             scope: src, crates/api\n\
             relates a2b3\nblocks c4d5\n\
             ## comments\n{} worker-2 remark\nUse the API types.\n\n{} orch approval\nApproved.",
            issue_clock(at + 180_000),
            issue_clock(at + 240_000),
        )
    );
    assert!(!out.contains("Old report."), "{out}");
    assert!(!out.contains("One concern."), "{out}");
    assert!(
        !out.contains("Pending."),
        "review is not part of a brief: {out}"
    );
    assert!(
        !out.contains("Done."),
        "summary is not part of a brief: {out}"
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["issue", "brief", "k7f3", "--last", "2", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        serde_json::json!({"task": view["task"], "links": view["links"], "events": events["events"]})
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    for (index, request) in requests.iter().enumerate() {
        let expected = if index % 2 == 0 {
            "GET /v1/tasks/k7f3 HTTP/1.1\r\n"
        } else {
            "GET /v1/tasks/k7f3/events HTTP/1.1\r\n"
        };
        assert!(request.starts_with(expected), "{request}");
    }
}

#[test]
fn issue_version_conflicts_print_one_recovery_line_and_exit_nonzero() {
    for args in [
        vec!["issue", "set", "k7f3", "--version", "3", "--title", "new"],
        vec!["issue", "move", "k7f3", "ready", "--version", "3"],
        vec!["issue", "link", "k7f3", "blocks", "m2q9", "--version", "3"],
    ] {
        let tmp = TempDir::new().unwrap();
        let conflict = r#"{"error":{"code":"conflict","message":"task k7f3 is at version 5; reload it and retry"}}"#;
        let (socket, server) =
            fake_server(tmp.path(), vec![("409 Conflict", conflict.into())]);
        let (out, err, code) = run_with_socket(tmp.path(), &socket, &args, "");
        assert_eq!((code, out.as_str()), (1, ""), "{args:?}: {err}");
        assert_eq!(
            err, "k7f3: stale version 3, current is 5; re-read with issue show\n",
            "{args:?}"
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1, "{args:?}");
    }
}

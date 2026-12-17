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
        .env_remove("SPECDEV_AGENT")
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
    assert!(!specs.join("tasks").exists(), "no Markdown task directory");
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
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Trusted"), "{out}");
    let root = fs::canonicalize(project.path()).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&format!("path = \"{}\"\n", root.display())),
        "{text}"
    );
    // The folder names the project: no slug line is written.
    assert!(!text.contains("slug"), "{text}");
    let trusted = specdev_api::trust::load_trusted(&file).unwrap();
    assert_eq!(trusted[0].slug, None);

    // Already trusted: no prompt, no second entry.
    let (_, _, code) = run_env(project.path(), &["init", "-y"], &env);
    assert_eq!(code, 0);
    assert_eq!(fs::read_to_string(&file).unwrap(), text);

    // There is no --slug any more; the trust file stays as it is.
    let (_, err, code) = run_env(
        project.path(),
        &["init", "-y", "--slug", "stable-project"],
        &env,
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--slug"), "{err}");
    assert_eq!(fs::read_to_string(&file).unwrap(), text);

    // Not a git root: skipped even with -y.
    let plain = TempDir::new().unwrap();
    let (out, _, code) = run_env(plain.path(), &["init", "-y"], &env);
    assert_eq!(code, 0);
    assert!(out.contains("not a git project root"), "{out}");
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn init_derives_the_folder_slug_and_shows_a_running_server_project() {
    let parent = TempDir::new().unwrap();
    let project = parent.path().join("Project.Name");
    fs::create_dir_all(project.join(".git")).unwrap();
    let home = TempDir::new().unwrap();
    let specdev_home = home.path().join(".specdev");
    let env = [("SPECDEV_HOME", specdev_home.as_path())];

    let (_, err, code) = run_env(&project, &["init", "-y"], &env);
    assert_eq!(code, 0, "{err}");
    let file = specdev_home.join("trusted.toml");
    // No slug line is written; the project is named by its folder.
    let trusted = specdev_api::trust::load_trusted(&file).unwrap();
    assert_eq!(trusted[0].slug, None);
    assert!(!fs::read_to_string(&file).unwrap().contains("slug"));

    let record = serde_json::json!({
        "slug": "project-name", "name": "Project.Name", "description": "",
        "status": "active", "created": 1, "updated": 2,
    });
    let (socket, server) =
        fake_server(&project, vec![("200 OK", record.to_string())]);
    let home = specdev_home.to_str().unwrap();
    let (out, err, code) = msg_with_env(
        &project,
        &socket,
        &["init", "-y"],
        "",
        &[("SPECDEV_HOME", home)],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("project-name · active · Project.Name"),
        "{out}"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("GET /projects/project-name HTTP/1.1\r\n"));
}

#[test]
fn init_points_at_the_rename_of_a_trusted_folder_that_no_longer_exists() {
    let project = TempDir::new().unwrap();
    fs::create_dir(project.path().join(".git")).unwrap();
    let home = TempDir::new().unwrap();
    let specdev_home = home.path().join(".specdev");
    fs::create_dir(&specdev_home).unwrap();
    let file = specdev_home.join("trusted.toml");
    let before = "[[root]]\npath = \"/code/alpha\"\nslug = \"alpha\"\nadded = \"2026-11-02\"\n\n[[root]]\npath = \"/gone/Project.Name\"\nadded = \"2026-11-10\"\n";
    fs::write(&file, before).unwrap();
    let env = [("SPECDEV_HOME", specdev_home.as_path())];
    let hints = [
        "trusted folder /code/alpha no longer exists; if this folder is it, run `specdev project rename alpha`",
        "trusted folder /gone/Project.Name no longer exists; if this folder is it, run `specdev project rename project-name`",
    ];

    // Printed next to the hint and next to the prompt's answer alike; it is
    // all `init` does about it: the stale entry stays, and only the folder
    // `init` runs in gets trusted.
    for (args, entries) in [(vec!["init"], 2), (vec!["init", "-y"], 3)] {
        let (out, err, code) = run_env(project.path(), &args, &env);
        assert_eq!(code, 0, "{err}");
        for hint in hints {
            assert!(out.contains(&format!("{hint}\n")), "{args:?}: {out}");
        }
        assert_eq!(out.matches("no longer exists").count(), 2, "{out}");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(before), "{text}");
        assert_eq!(text.matches("[[root]]").count(), entries, "{text}");
    }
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
fn nested_specs_appear_in_list_status_scan_and_quality_checks() {
    let tmp = init_tmp();
    let dir = tmp.path();
    let nested = dir.join("specs/research/latency.md");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fs::write(
        &nested,
        "# Latency\n\n| case | ms |\n|---|---|\n| p50 | 10 |\n",
    )
    .unwrap();

    for args in [
        vec!["list"],
        vec!["list", "--stats"],
        vec!["status"],
        vec!["scan"],
    ] {
        let (out, err, code) = run(dir, &args);
        assert_eq!(code, 0, "{args:?}: {err}");
        assert!(
            out.contains("research/latency.md"),
            "{args:?} omitted the nested spec: {out}"
        );
    }

    fs::write(
        dir.join("specdev.toml"),
        "[quality]\nforbid_tables = true\n",
    )
    .unwrap();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "quality violations are warnings: {out}");
    assert!(
        out.contains("specs/research/latency.md:3: warning[md-table]"),
        "got {out}"
    );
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
fn task_commands_and_the_hidden_issue_alias_reach_the_store() {
    let tmp = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", r#"{"tasks":[]}"#.into()),
            ("200 OK", r#"{"tasks":[]}"#.into()),
        ],
    );
    for command in ["task", "issue"] {
        let (out, err, code) =
            run_with_socket(tmp.path(), &socket, &[command, "list"], "");
        assert_eq!((code, out.trim(), err.as_str()), (0, "no tasks", ""));
    }
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(
        requests
            .iter()
            .all(|request| { request.starts_with("GET /tasks HTTP/1.1\r\n") })
    );

    let (help, _, code) = run(tmp.path(), &["--help"]);
    assert_eq!(code, 0);
    assert!(
        help.lines()
            .any(|line| line.trim_start().starts_with("task "))
    );
    assert!(!help.contains("issue"), "alias stays hidden: {help}");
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

#[test]
fn check_without_a_server_warns_once_and_still_passes() {
    let tmp = init_tmp();
    let (out, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 0, "stderr: {err}");
    assert_eq!(out.matches("store-unreachable").count(), 1, "{out}");
    assert!(out.contains("0 errors, 1 warning"), "{out}");
}

#[test]
fn legacy_task_directory_is_ignored() {
    let tmp = init_tmp();
    let legacy = tmp.path().join("specs").join("tasks");
    fs::create_dir_all(legacy.join("done")).unwrap();
    fs::write(legacy.join("0001-broken.md"), [0xff, 0xfe]).unwrap();
    fs::write(legacy.join("done/0000-old.md"), [0xff, 0xfe]).unwrap();

    for args in [
        vec!["check"],
        vec!["scan"],
        vec!["list"],
        vec!["fmt", "--check"],
    ] {
        let (out, err, code) = run(tmp.path(), &args);
        assert_eq!(code, 0, "{args:?}: {err}");
        assert!(!out.contains("0001-broken"), "{args:?}: {out}");
        assert!(!out.contains("0000-old"), "{args:?}: {out}");
    }
}

#[test]
fn check_without_specs_dir_fails() {
    let tmp = TempDir::new().unwrap();
    let (_, err, code) = run(tmp.path(), &["check"]);
    assert_eq!(code, 1);
    assert!(err.contains("specdev init"), "got {err}");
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
fn fmt_check_covers_nested_specs() {
    let tmp = init_tmp();
    let dir = tmp.path();
    let nested = dir.join("specs/research/latency.md");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    let unformatted = "# Latency\nA paragraph that\nwraps.\n";
    fs::write(&nested, unformatted).unwrap();

    let (out, _, code) = run(dir, &["fmt", "--check"]);
    assert_eq!(code, 1, "got {out}");
    assert!(
        out.contains("Would reformat specs/research/latency.md"),
        "got {out}"
    );
    assert_eq!(fs::read_to_string(&nested).unwrap(), unformatted);

    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "unformatted is a warning: {out}");
    assert!(
        out.contains("specs/research/latency.md: warning[unformatted]"),
        "got {out}"
    );

    let (out, err, code) = run(dir, &["fmt"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("Formatted specs/research/latency.md"),
        "got {out}"
    );
    assert_eq!(
        fs::read_to_string(&nested).unwrap(),
        "# Latency\n\nA paragraph that wraps.\n"
    );
    let (out, _, code) = run(dir, &["fmt", "--check"]);
    assert_eq!(code, 0, "got {out}");
}

#[test]
fn fmt_normalizes_specs_and_check_flags_unformatted() {
    let tmp = init_tmp();
    let dir = tmp.path();
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "init's templates are already formatted: {out}");
    assert!(out.contains("store-unreachable"), "{out}");
    assert!(!out.contains("unformatted"), "{out}");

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
    let (out, _, code) = run(dir, &["check"]);
    assert_eq!(code, 0, "formatted specs should pass: {out}");
    assert!(out.contains("store-unreachable"), "{out}");
    assert!(!out.contains("unformatted"), "{out}");

    // Open tracks are covered too.
    let tracks = dir.join("specs/tracks");
    fs::create_dir_all(&tracks).unwrap();
    let track = tracks.join("sample.md");
    fs::write(
        &track,
        "# Track: sample\n\n## Goal\n\n* aim\n\n## Units\n\n## Acceptance\n\n## Checkpoints\n",
    )
    .unwrap();
    let (out, _, _) = run(dir, &["check"]);
    assert!(out.contains("sample.md: warning[unformatted]"), "got {out}");
    let (_, err, code) = run(dir, &["fmt"]);
    assert_eq!(code, 0, "{err}");
    assert!(fs::read_to_string(&track).unwrap().contains("- aim\n"));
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
    assert!(err.contains("Markdown under specs/"), "got {err}");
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
    assert!(requests[0].starts_with("POST /code/stats HTTP/1.1\r\n"));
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

fn project_record(slug: &str, name: &str, status: &str) -> serde_json::Value {
    serde_json::json!({
        "slug": slug, "name": name, "description": "Stored metadata.",
        "status": status, "created": 1, "updated": 2,
    })
}

#[test]
fn project_list_show_and_set_use_the_store_records() {
    let tmp = TempDir::new().unwrap();
    let alpha = project_record("alpha", "Alpha", "active");
    let beta = project_record("beta", "Beta", "paused");
    let list = serde_json::json!({"projects": [alpha, beta]});
    let mut changed = project_record("alpha", "Alpha renamed", "paused");
    changed["description"] = serde_json::json!("New description.");
    changed["remote"] = serde_json::json!("https://example.com/alpha.git");
    changed["updated"] = serde_json::json!(3);
    let mut cleared = changed.clone();
    cleared["remote"] = serde_json::Value::Null;
    cleared["updated"] = serde_json::json!(4);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", list.to_string()),
            ("200 OK", list.to_string()),
            ("200 OK", r#"{"projects":[]}"#.into()),
            ("200 OK", alpha.to_string()),
            ("200 OK", changed.to_string()),
            ("200 OK", cleared.to_string()),
        ],
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["project", "list"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "alpha · active · Alpha\nbeta · paused · Beta");

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["project", "list", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        list
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["project", "list"], "");
    assert_eq!((code, out.trim(), err.as_str()), (0, "no projects", ""));

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["project", "show", "alpha"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "alpha · active · Alpha");

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "project",
            "set",
            "alpha",
            "--name",
            "Alpha renamed",
            "--description",
            "New description.",
            "--status",
            "paused",
            "--remote",
            "https://example.com/alpha.git",
        ],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "alpha · paused · Alpha renamed");

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["project", "set", "alpha", "--remote", ""],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "alpha · paused · Alpha renamed");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 6);
    assert!(requests[0].starts_with("GET /projects HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("GET /projects HTTP/1.1\r\n"));
    assert!(requests[2].starts_with("GET /projects HTTP/1.1\r\n"));
    assert!(requests[3].starts_with("GET /projects/alpha HTTP/1.1\r\n"));
    assert!(requests[4].starts_with("POST /projects/alpha/set HTTP/1.1\r\n"));
    assert_eq!(
        task_request_json(&requests[4]),
        serde_json::json!({
            "name": "Alpha renamed", "description": "New description.",
            "status": "paused", "remote": "https://example.com/alpha.git"
        })
    );
    assert!(requests[5].starts_with("POST /projects/alpha/set HTTP/1.1\r\n"));
    assert_eq!(
        task_request_json(&requests[5]),
        serde_json::json!({"remote": null})
    );

    let (_, err, code) = run(tmp.path(), &["project", "set", "alpha"]);
    assert_eq!(code, 1);
    assert!(err.contains("needs at least one field"), "{err}");
    let (_, err, code) = run(tmp.path(), &["project", "show", "Not_Valid"]);
    assert_eq!(code, 1);
    assert!(err.contains("invalid project slug"), "{err}");
    assert!(!err.contains("not running"), "{err}");
}

#[test]
fn project_defaults_to_the_trusted_slug_from_a_subfolder() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir(tmp.path().join(".git")).unwrap();
    let sub = tmp.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let sub = fs::canonicalize(&sub).unwrap();
    let home = TempDir::new().unwrap();
    fs::write(
        home.path().join("trusted.toml"),
        format!(
            "[[root]]\npath = \"{}\"\nslug = \"stable-project\"\n",
            root.display()
        ),
    )
    .unwrap();
    let shown = project_record("stable-project", "Stable", "active");
    let mut changed = shown.clone();
    changed["name"] = serde_json::json!("Renamed");
    changed["updated"] = serde_json::json!(3);
    let (socket, server) = fake_server(
        &sub,
        vec![
            ("200 OK", shown.to_string()),
            ("200 OK", changed.to_string()),
        ],
    );
    let env = [("SPECDEV_HOME", home.path().to_str().unwrap())];

    let (out, err, code) =
        msg_with_env(&sub, &socket, &["project", "show"], "", &env);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "stable-project · active · Stable");
    let (out, err, code) = msg_with_env(
        &sub,
        &socket,
        &["project", "set", "--name", "Renamed"],
        "",
        &env,
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "stable-project · active · Renamed");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].starts_with("GET /projects/stable-project HTTP/1.1\r\n"));
    assert!(
        requests[1].starts_with("POST /projects/stable-project/set HTTP/1.1\r\n")
    );
    assert_eq!(
        task_request_json(&requests[1]),
        serde_json::json!({"name": "Renamed"})
    );
    for request in requests {
        assert!(
            request.contains(&format!("specdev-root: {}\r\n", sub.display())),
            "{request}"
        );
    }
}

/// The slug `specdev` derives from a folder name, the way the API does.
fn folder_slug(root: &Path) -> String {
    let mut slug = String::new();
    for character in root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase()
        .chars()
    {
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').chars().take(32).collect()
}

#[test]
fn project_rename_needs_a_terminal_and_then_writes_nothing() {
    let project = TempDir::new().unwrap();
    fs::create_dir(project.path().join(".git")).unwrap();
    let root = fs::canonicalize(project.path()).unwrap();
    // The tempdir is the renamed folder, so its name is the default new slug.
    let mine = folder_slug(&root);
    let home = TempDir::new().unwrap();
    let specdev_home = home.path().join(".specdev");
    fs::create_dir(&specdev_home).unwrap();
    let file = specdev_home.join("trusted.toml");
    let before = "[[root]]\npath = \"/gone/alpha\"\nslug = \"alpha\"\nadded = \"2026-11-02\"\n";
    fs::write(&file, before).unwrap();
    let env = [("SPECDEV_HOME", specdev_home.to_str().unwrap())];
    let preview = |to: &str| {
        serde_json::json!({
            "from": "alpha", "to": to, "dry_run": true,
            "tasks": 3, "threads": 1, "messages": 2, "cursors": 1
        })
        .to_string()
    };

    // `y` on a piped stdin is no terminal: the dry run shows what would
    // move, then the command refuses. One reply is queued per run, so a
    // write request would take the next run's reply and show in the exit
    // code, the output, and the request count.
    let (socket, server) = fake_server(
        project.path(),
        vec![("200 OK", preview("beta")), ("200 OK", preview(&mine))],
    );
    for (args, to) in [
        (vec!["project", "rename", "alpha", "beta"], "beta"),
        (vec!["project", "rename", "alpha"], mine.as_str()),
    ] {
        let (out, err, code) =
            msg_with_env(root.as_path(), &socket, &args, "y\n", &env);
        assert_eq!(code, 1, "{args:?}: {out}{err}");
        assert!(
            out.contains(&format!(
                "Rename project alpha → {to} (3 tasks, 1 thread, 2 messages)? [y/N] "
            )),
            "{args:?}: {out}"
        );
        assert!(!out.contains("Renamed alpha"), "{args:?}: {out}");
        assert!(err.contains("needs a terminal"), "{args:?}: {err}");
        assert!(!err.contains("not running"), "{args:?}: {err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), before, "{args:?}");
    }

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "dry runs only: {requests:?}");
    for (request, to) in requests.iter().zip(["beta", mine.as_str()]) {
        assert!(
            request.starts_with("POST /projects/alpha/rename HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains(&format!("specdev-root: {}\r\n", root.display())),
            "{request}"
        );
        assert_eq!(
            task_request_json(request),
            serde_json::json!({"to": to, "dry_run": true})
        );
    }

    // Both slugs are checked before any request; the prompt is text only.
    let offline = project.path().join("no-server.sock");
    for (args, expected) in [
        (
            vec!["project", "rename", "Not_Valid"],
            "invalid project slug \"Not_Valid\"",
        ),
        (
            vec!["project", "rename", "alpha", "Bad Slug"],
            "invalid project slug \"Bad Slug\"",
        ),
        (
            vec!["project", "rename", "alpha", "--format", "json"],
            "does not support --format",
        ),
    ] {
        let (_, err, code) =
            msg_with_env(root.as_path(), &offline, &args, "", &env);
        assert_eq!(code, 1, "{args:?}: {err}");
        assert!(err.contains(expected), "{args:?}: {err}");
        assert!(!err.contains("not running"), "{args:?}: {err}");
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

fn transfer_task(key: &str, id: &str, title: &str) -> serde_json::Value {
    let mut task = serde_json::json!({
        "id": id,
        "project": "alpha",
        "title": title,
        "kind": "feature",
        "status": "in-progress",
        "stage": "implement",
        "priority": "p1",
        "risk": "safe",
        "labels": ["api"],
        "scope": ["src"],
        "body": "Portable task body.",
        "goal": "",
        "plan": "",
        "acceptance": "",
        "review": "",
        "attempts": 0,
        "approved": false,
        "approved_scope": [],
        "baseline": [],
        "created": 1,
        "updated": 2,
        "version": 1
    });
    task["key"] = serde_json::json!(key);
    task
}

fn transfer_document() -> serde_json::Value {
    serde_json::json!({
        "format": 1,
        "exported_at": 2,
        "projects": [
            {
                "project": {
                    "slug": "alpha", "name": "Alpha", "description": "",
                    "status": "active", "created": 1, "updated": 2
                },
                "tasks": [
                    transfer_task("task-one", "a234", "First"),
                    transfer_task("task-two", "b234", "Second")
                ],
                "task_events": [{
                    "id": "event-one", "task": "task-one", "at": 2,
                    "actor": "orch", "kind": "created", "body": ""
                }],
                "task_links": [{
                    "in_key": "task-one", "out_key": "task-two", "kind": "relates"
                }],
                "threads": [{
                    "id": "tabcde", "project": "alpha", "subject": "Backup",
                    "task": "task-one", "participants": ["orch@alpha"],
                    "status": "open", "created_by": "orch@alpha",
                    "created": 2, "updated": 2
                }],
                "messages": [{
                    "id": "mabcde", "project": "alpha", "thread": "tabcde",
                    "from": "orch@alpha", "to": "", "kind": "note",
                    "body": "Saved.", "created": 2
                }],
                "cursors": [{
                    "key": "cursor-one", "project": "alpha",
                    "reader": "orch@alpha", "thread": "tabcde", "seen_at": 2
                }]
            },
            {
                "project": {
                    "slug": "beta", "name": "Beta", "description": "",
                    "status": "active", "created": 1, "updated": 2
                },
                "tasks": [], "task_events": [], "task_links": [],
                "threads": [], "messages": [], "cursors": []
            }
        ]
    })
}

fn transfer_reply(written: bool) -> String {
    serde_json::json!({
        "projects": [
            {
                "project": "alpha",
                "counts": {
                    "project": 1, "task": 2, "task_event": 1,
                    "task_link": 1, "thread": 1, "message": 1, "cursor": 1
                },
                "written": written
            },
            {
                "project": "beta",
                "counts": {
                    "project": 1, "task": 0, "task_event": 0,
                    "task_link": 0, "thread": 0, "message": 0, "cursor": 0
                },
                "written": written
            }
        ]
    })
    .to_string()
}

#[test]
fn service_export_writes_json_to_stdout_or_an_atomic_file() {
    let tmp = TempDir::new().unwrap();
    let document = transfer_document();
    let served = serde_json::to_string_pretty(&document).unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", served.clone()),
            ("200 OK", served.clone()),
            ("200 OK", served),
        ],
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["service", "export"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with('\n'), "{out}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap(),
        document
    );

    let (json, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "export", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(json, out);

    let backup = tmp.path().join("backup.json");
    let (summary, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "export", "--all", "-o", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        summary.trim(),
        format!(
            "exported 2 projects: 2 tasks, 1 event, 1 link, 1 thread, 1 message, 1 cursor → {}",
            backup.display()
        )
    );
    assert_eq!(fs::read_to_string(&backup).unwrap(), out);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(&backup).unwrap()
        )
        .unwrap(),
        document
    );

    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /export HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("GET /export HTTP/1.1\r\n"));
    assert!(requests[2].starts_with("GET /export?all=true HTTP/1.1\r\n"));
}

#[test]
fn service_export_names_one_project_and_refuses_bad_scopes_before_the_server() {
    let tmp = TempDir::new().unwrap();
    // Only the second project of the usual document, as `--project beta` asks.
    let document = transfer_document();
    let beta = serde_json::json!({
        "format": 1,
        "exported_at": 2,
        "projects": [document["projects"][1]]
    });
    let served = serde_json::to_string_pretty(&beta).unwrap();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", served)]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "export", "--project", "beta"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&out).unwrap(),
        beta
    );
    let requests = server.join().unwrap();
    assert!(
        requests[0].starts_with("GET /export?project=beta HTTP/1.1\r\n"),
        "{}",
        requests[0]
    );

    // Every project and one named project are different scopes, and a slug
    // is checked here: both fail while the server's socket points at
    // nothing, so no request was made. (A value that starts with `-` has
    // to be spelled `--project=<slug>`; apart from that, clap refuses it.)
    let (_, err, code) = run(
        tmp.path(),
        &["service", "export", "--all", "--project", "beta"],
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("cannot be used with"), "{err}");
    for slug in ["", "Bad", "-beta", "beta-", "beta two", "beta&all=true"] {
        let flag = format!("--project={slug}");
        let (_, err, code) = run(tmp.path(), &["service", "export", &flag]);
        assert_eq!(code, 1, "{slug:?}: {err}");
        assert!(err.contains("invalid project slug"), "{slug:?}: {err}");
        assert!(!err.contains("not running"), "{slug:?}: {err}");
    }
}

/// `--all`, `--project`, and `import` are sent from a folder that is no
/// project: the CLI refuses none of them before the request, and each
/// request still names that folder as its root for the server to pass over.
#[test]
fn service_export_scopes_and_import_are_sent_from_a_folder_that_is_no_project() {
    let tmp = TempDir::new().unwrap();
    // A folder like a home directory: no `.git`, and inside no project.
    let home = tmp.path().join("home");
    fs::create_dir(&home).unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", transfer_document().to_string()),
            ("200 OK", transfer_document().to_string()),
            ("200 OK", transfer_reply(true)),
        ],
    );

    let backup = home.join("backup.json");
    let (_, err, code) = run_with_socket(
        &home,
        &socket,
        &[
            "service",
            "export",
            "--project",
            "beta",
            "-o",
            backup.to_str().unwrap(),
        ],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert!(backup.is_file(), "the request was answered");

    let (out, err, code) =
        run_with_socket(&home, &socket, &["service", "export", "--all"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("\"projects\""), "{out}");

    let (out, err, code) = run_with_socket(
        &home,
        &socket,
        &["service", "import", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("alpha: "), "{out}");

    let requests = server.join().unwrap();
    let root = home.canonicalize().unwrap();
    for request in &requests {
        assert!(
            request.contains(&format!("specdev-root: {}\r\n", root.display())),
            "{request}"
        );
    }
    assert!(
        requests[0].starts_with("GET /export?project=beta HTTP/1.1\r\n"),
        "{}",
        requests[0]
    );
    assert!(requests[1].starts_with("GET /export?all=true HTTP/1.1\r\n"));
    assert!(requests[2].starts_with("POST /import HTTP/1.1\r\n"));
}

#[test]
fn service_import_round_trips_an_export_file_and_renders_the_reply() {
    let tmp = TempDir::new().unwrap();
    let document = transfer_document();
    let reply = transfer_reply(true);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", serde_json::to_string_pretty(&document).unwrap()),
            ("200 OK", reply.clone()),
            ("200 OK", reply.clone()),
        ],
    );
    let backup = tmp.path().join("backup.json");
    let (_, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "export", "-o", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0, "{err}");

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "import", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        vec![
            "alpha: 2 tasks, 1 event, 1 link, 1 thread, 1 message, 1 cursor written",
            "beta: 0 tasks, 0 events, 0 links, 0 threads, 0 messages, 0 cursors written",
        ]
    );

    let (json, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "service",
            "import",
            backup.to_str().unwrap(),
            "--format",
            "json",
        ],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap(),
        serde_json::from_str::<serde_json::Value>(&reply).unwrap()
    );

    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /export HTTP/1.1\r\n"));
    for request in &requests[1..] {
        assert!(request.starts_with("POST /import HTTP/1.1\r\n"));
        let body: serde_json::Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap())
                .unwrap();
        assert_eq!(body["export"], document);
        assert_eq!(body["dry_run"], false);
        assert_eq!(body["replace"], false);
    }
}

#[test]
fn service_import_reads_stdin_and_passes_dry_run_and_replace() {
    let tmp = TempDir::new().unwrap();
    let document = transfer_document();
    let (socket, server) =
        fake_server(tmp.path(), vec![("200 OK", transfer_reply(false))]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "import", "-", "--dry-run", "--replace"],
        &document.to_string(),
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("would be written"), "{out}");
    let request = server.join().unwrap().remove(0);
    let body: serde_json::Value =
        serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["export"], document);
    assert_eq!(body["dry_run"], true);
    assert_eq!(body["replace"], true);
}

/// A project the store already had is kept; the server's reply says so and
/// the text line repeats it after the counts.
#[test]
fn service_import_text_says_when_an_existing_project_was_kept() {
    let tmp = TempDir::new().unwrap();
    let backup = tmp.path().join("backup.json");
    fs::write(&backup, transfer_document().to_string()).unwrap();
    let reply = serde_json::json!({
        "projects": [{
            "project": "alpha",
            "counts": {
                "project": 0, "task": 2, "task_event": 1,
                "task_link": 1, "thread": 1, "message": 1, "cursor": 1
            },
            "written": true,
            "project_kept": true
        }]
    })
    .to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", reply)]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "import", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "alpha: 2 tasks, 1 event, 1 link, 1 thread, 1 message, 1 cursor written; existing project kept"
    );
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn service_import_refusal_exits_nonzero_with_the_existing_key() {
    let tmp = TempDir::new().unwrap();
    let backup = tmp.path().join("backup.json");
    fs::write(&backup, transfer_document().to_string()).unwrap();
    let message = "project \"alpha\": task key \"task-one\" already exists; use replace to overwrite it";
    let refusal = serde_json::json!({
        "error": {"code": "conflict", "message": message}
    })
    .to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("409 Conflict", refusal)]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["service", "import", backup.to_str().unwrap()],
        "",
    );
    assert_eq!(code, 1);
    assert!(out.is_empty(), "{out}");
    assert!(err.contains(message), "{err}");
    assert!(err.contains("task-one"), "{err}");
    server.join().unwrap();
}

const STATUS_BODY: &str = r#"{"version":"0.1.0","model":{"state":"ready","device":"metal","active":false,"loads":1,"load_ms":911.0,"queue_wait_ms":0.0,"inference_ms":68.8,"error":null},"queue":{"waiting":0,"capacity":8,"timeout_s":30},"project":{"id":"proj","name":"proj","root":"/x/proj"},"project_error":null,"store":{"endpoint":"ws://db.example.net:8000","namespace":"specdev","database":"tasks","auth_level":"root"},"cache":{"projects":2,"files":1,"functions":0}}"#;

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
    assert!(out.contains("specdev-server 0.1.0 ·"), "{out}");
    assert!(
        out.contains(
            "decider  metal · ready · 1 load · loaded in 911 ms · last inference 69 ms"
        ),
        "{out}"
    );
    assert!(
        out.contains("queue    0 waiting of 8 · deadline 30 s"),
        "{out}"
    );
    assert!(out.contains("project  proj · /x/proj · id proj"), "{out}");
    assert!(
        out.contains(
            "store    configured · ws://db.example.net:8000 · namespace specdev · database tasks"
        ),
        "{out}"
    );
    assert!(
        out.contains("cache    2 projects · 1 file · 0 functions"),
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
    assert_eq!(json["store"]["endpoint"], "ws://db.example.net:8000");
    assert_eq!(json["store"]["namespace"], "specdev");
    assert_eq!(json["store"]["database"], "tasks");
    assert_eq!(json["store"]["auth_level"], "root");

    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /status HTTP/1.1\r\n"));
    let cwd = tmp.path().canonicalize().unwrap();
    assert!(
        requests[0].contains(&format!("specdev-root: {}\r\n", cwd.display())),
        "{}",
        requests[0]
    );
}

#[test]
fn service_status_renders_untrusted_and_non_project_rows() {
    let tmp = TempDir::new().unwrap();
    let mut candidate: serde_json::Value =
        serde_json::from_str(STATUS_BODY).unwrap();
    candidate["project"] = serde_json::Value::Null;
    candidate["project_error"] =
        serde_json::json!("not trusted: run `specdev init` in /private/project");
    let mut outside = candidate.clone();
    outside["project_error"] = serde_json::json!(
        "not in a project: /Users/alexch is not inside a git repository"
    );
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", candidate.to_string()),
            ("200 OK", outside.to_string()),
        ],
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["service", "status"], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains(
            "project  none · not trusted, run specdev init in /private/project"
        ),
        "{out}"
    );

    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["service", "status"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("project  none · not in a project"), "{out}");
    assert!(!out.contains("specdev init"), "{out}");
    assert!(!out.contains("/Users/alexch"), "{out}");
    assert!(!out.contains('\x1b'), "{out}");

    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn service_health_reports_components_and_exit_status() {
    let connected = serde_json::json!({
        "state": "connected",
        "endpoint": "ws://db.example.net:8000",
        "namespace": "specdev",
        "database": "tasks",
        "auth_level": "root",
        "version": "4.0.1",
        "round_trip_ms": 12.5,
    });
    for (store, configured, code, store_line) in [
        (
            connected.clone(),
            true,
            0,
            "store    connected · SurrealDB 4.0.1 · 12 ms · ws://db.example.net:8000 · namespace specdev · database tasks",
        ),
        (
            connected.clone(),
            false,
            0,
            "store    connected · SurrealDB 4.0.1 · 12 ms · ws://db.example.net:8000 · namespace specdev · database tasks",
        ),
        (
            serde_json::json!({"state": "unconfigured"}),
            false,
            1,
            "store    unconfigured · set SURREALDB_* in .env",
        ),
        (
            serde_json::json!({"state": "error", "message": "database\nrefused"}),
            false,
            1,
            "store    error · database refused",
        ),
    ] {
        let tmp = TempDir::new().unwrap();
        let body = serde_json::json!({
            "version": "0.3.0",
            "uptime_s": 7,
            "store": store,
            "decider": {
                "model": "typesafe/jev-1.14",
                "configured": configured,
                "active": false,
                "calls": 0,
                "last_ms": 0.0,
                "last_cost_usd": 0.0,
                "total_cost_usd": 0.0,
                "error": null,
            },
        })
        .to_string();
        let (socket, server) = fake_server(tmp.path(), vec![("200 OK", body)]);
        let (out, err, actual) =
            run_with_socket(tmp.path(), &socket, &["service", "health"], "");
        assert_eq!(actual, code, "{out}{err}");
        assert!(err.is_empty(), "{err}");
        let decider_line = if configured {
            "decider  typesafe/jev-1.14 · ready"
        } else {
            "decider  typesafe/jev-1.14 · unconfigured · set OPENROUTER_API_KEY"
        };
        assert_eq!(
            out.lines().collect::<Vec<_>>(),
            vec![
                "specdev-server 0.3.0 · up · uptime 7 s",
                store_line,
                decider_line,
            ]
        );
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /health HTTP/1.1\r\n"));
    }

    let tmp = TempDir::new().unwrap();
    let body = serde_json::json!({
        "version": "0.3.0",
        "uptime_s": 7,
        "store": connected,
        "decider": {
            "model": "typesafe/jev-1.14",
            "configured": true,
            "active": false,
            "calls": 0,
            "last_ms": 0.0,
            "last_cost_usd": 0.0,
            "total_cost_usd": 0.0,
            "error": null,
        },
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
    assert_eq!(json["store"]["endpoint"], "ws://db.example.net:8000");
    assert_eq!(json["store"]["namespace"], "specdev");
    assert_eq!(json["store"]["database"], "tasks");
    assert_eq!(json["store"]["auth_level"], "root");
    assert_eq!(json["decider"]["model"], "typesafe/jev-1.14");
    assert_eq!(json["decider"]["configured"], true);
    assert!(!out.contains("secret"), "{out}");
    server.join().unwrap();

    let missing = TempDir::new().unwrap();
    let (out, err, code) = run(missing.path(), &["service", "health"]);
    assert_eq!(code, 1);
    assert!(err.is_empty(), "{err}");
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("specdev-server · not running"), "{out}");
    assert!(out.contains("specdev service start"), "{out}");

    let (out, err, code) =
        run(missing.path(), &["service", "health", "--format", "json"]);
    assert_eq!(code, 1);
    assert!(err.is_empty(), "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["server"]["state"], "down");
    assert!(json["server"]["error"].is_string());
    assert!(json["store"].is_null());
    assert!(json["decider"].is_null());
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
    assert!(sent.starts_with("POST /decide HTTP/1.1\r\n"), "{sent}");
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

/// The line a stale server gets in `service status` and `service health`.
const STALE_LINE: &str =
    "specdev-server was reinstalled after it started; run specdev service restart";

/// Both service reports name a stale server from the flag the server sends,
/// in text as the last line and in JSON as a field, and say nothing without
/// it, as from a server that predates the flag.
#[test]
fn service_status_and_health_name_a_stale_server() {
    let tmp = TempDir::new().unwrap();
    let status: serde_json::Value = serde_json::from_str(STATUS_BODY).unwrap();
    let health = serde_json::json!({
        "version": "0.3.0",
        "uptime_s": 7,
        "store": {
            "state": "connected",
            "endpoint": "ws://db.example.net:8000",
            "namespace": "specdev",
            "database": "tasks",
            "auth_level": "root",
            "version": "4.0.1",
            "round_trip_ms": 12.5
        },
        "decider": {
            "model": "typesafe/jev-1.14",
            "configured": true,
            "active": false,
            "calls": 0,
            "last_ms": 0.0,
            "last_cost_usd": 0.0,
            "total_cost_usd": 0.0,
            "error": null
        }
    });
    let mut stale_status = status.clone();
    let mut stale_health = health.clone();
    stale_status["stale"] = serde_json::json!(true);
    stale_health["stale"] = serde_json::json!(true);
    let (socket, server) = fake_server(
        tmp.path(),
        // One reply per run: each command runs in text and in JSON.
        vec![
            ("200 OK", stale_status.to_string()),
            ("200 OK", stale_status.to_string()),
            ("200 OK", stale_health.to_string()),
            ("200 OK", stale_health.to_string()),
            ("200 OK", status.to_string()),
            ("200 OK", status.to_string()),
            ("200 OK", health.to_string()),
            ("200 OK", health.to_string()),
        ],
    );
    // The part of a report's JSON that describes the server.
    fn server_part(health: bool, json: &serde_json::Value) -> &serde_json::Value {
        if health { &json["server"] } else { json }
    }
    let run = |command: &str, format: &str| -> String {
        let (out, err, code) = run_with_socket(
            tmp.path(),
            &socket,
            &["service", command, "--format", format],
            "",
        );
        assert_eq!(code, 0, "{command} {format}: {out}{err}");
        out
    };

    for (command, health) in [("status", false), ("health", true)] {
        let out = run(command, "text");
        assert_eq!(out.lines().last(), Some(STALE_LINE), "{command}: {out}");
        assert_eq!(out.matches("reinstalled").count(), 1, "{command}: {out}");
        let json: serde_json::Value =
            serde_json::from_str(&run(command, "json")).unwrap();
        assert_eq!(
            server_part(health, &json)["stale"],
            true,
            "{command}: {json}"
        );
    }
    for (command, health) in [("status", false), ("health", true)] {
        let out = run(command, "text");
        assert!(!out.contains("reinstalled"), "{command}: {out}");
        let json: serde_json::Value =
            serde_json::from_str(&run(command, "json")).unwrap();
        assert!(
            server_part(health, &json).get("stale").is_none(),
            "{command}: {json}"
        );
    }

    assert_eq!(server.join().unwrap().len(), 8);
}

/// A service command against a server of this test's own: its binary, home,
/// and socket are under `tmp`, so it never reaches the operator's.
fn own_server(tmp: &Path, args: &[&str]) -> (String, String, i32) {
    let home = tmp.join("home");
    let output = isolated(BIN, tmp)
        .args(args)
        .env("SPECDEV_HOME", &home)
        .env("SPECDEV_SERVER_SOCKET", home.join("specdev-server.sock"))
        .env("SPECDEV_SERVER_BIN", tmp.join("bin").join("specdev-server"))
        // No store to open: a quicker start, and no data directory to hold.
        .env("SPECDEV_DB_PATH", "off")
        .env_remove("OPENROUTER_API_KEY")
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

/// Stops the test's own server when dropped, so a failed assertion leaves
/// none running.
struct OwnServer(std::path::PathBuf);

impl Drop for OwnServer {
    fn drop(&mut self) {
        let _ = own_server(&self.0, &["service", "stop"]);
    }
}

/// `service restart` against the real server binary, run from a copy. After
/// a reinstall replaced the file the server runs from, `status` and
/// `health` name the stale server and `restart` brings up the new build;
/// with no server running it just starts one and says so. It runs the server
/// binary built next to the CLI, as it is (`cargo build -p specdev-server`
/// after a change to the server); when none is built there is nothing to
/// run and the test is skipped.
#[test]
fn service_restart_replaces_a_stale_server_and_starts_one_from_none() {
    let built = std::path::Path::new(BIN).with_file_name("specdev-server");
    if !built.is_file() {
        eprintln!("skipped: {} is not built", built.display());
        return;
    }
    let tmp = TempDir::new().unwrap();
    std::fs::create_dir(tmp.path().join("bin")).unwrap();
    let installed = tmp.path().join("bin").join("specdev-server");
    // An install: the new build is moved over the old file's name.
    let install = || {
        let incoming = tmp.path().join("bin").join(".incoming");
        std::fs::copy(&built, &incoming).unwrap();
        std::fs::rename(&incoming, &installed).unwrap();
    };
    let service = |args: &[&str]| own_server(tmp.path(), args);
    let json = |args: &[&str]| -> serde_json::Value {
        let (out, err, code) = service(args);
        assert_eq!(code, 0, "{args:?}: {err}");
        serde_json::from_str(&out).unwrap()
    };
    let socket = tmp.path().join("home").join("specdev-server.sock");
    let _stop_on_drop = OwnServer(tmp.path().to_path_buf());

    install();
    let (out, err, code) = service(&["service", "start"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(" started on "), "{out}");

    // A reinstall while the server runs: the old build keeps serving, and
    // both reports say so.
    install();
    let (out, err, code) = service(&["service", "status"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().last(), Some(STALE_LINE), "{out}");
    assert_eq!(
        json(&["service", "status", "--format", "json"])["stale"],
        true
    );
    let (out, _, _) = service(&["service", "health"]);
    assert_eq!(out.lines().last(), Some(STALE_LINE), "{out}");
    let (health, _, _) = service(&["service", "health", "--format", "json"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&health).unwrap()["server"]["stale"],
        true
    );

    // The restart brings up the new build, and the line is gone.
    let (out, err, code) = service(&["service", "restart"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(" restarted on "), "{out}");
    let (out, err, code) = service(&["service", "status"]);
    assert_eq!(code, 0, "{err}");
    assert!(!out.contains("reinstalled"), "{out}");
    let status = json(&["service", "status", "--format", "json"]);
    assert!(status.get("stale").is_none(), "{status}");
    let (out, _, _) = service(&["service", "health"]);
    assert!(!out.contains("reinstalled"), "{out}");

    // The old server shut down cleanly and a new one answered.
    let log = fs::read_to_string(tmp.path().join("home/logs/server.log")).unwrap();
    assert_eq!(log.matches("shutting down").count(), 1, "{log}");
    assert_eq!(log.matches("listening").count(), 2, "{log}");
    let (out, _, code) = service(&["service", "stop"]);
    assert_eq!(code, 0);
    assert!(out.contains("specdev-server stopped"), "{out}");
    assert!(!socket.exists(), "{out}");

    // With no server running, restart only starts one and says so; with one
    // running again, its report says it restarted.
    let (out, err, code) = service(&["service", "restart"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("specdev-server was not running; ")
            && out.contains(" started on "),
        "{out}"
    );
    let report = json(&["service", "restart", "--format", "json"]);
    assert_eq!(report["state"], "restarted");
    assert_eq!(report["socket"], socket.display().to_string());
    assert!(report["version"].is_string());
    let (out, _, code) = service(&["service", "stop"]);
    assert_eq!(code, 0);
    assert!(out.contains("specdev-server stopped"), "{out}");
    // Four starts, each ended by a clean shutdown.
    let log = fs::read_to_string(tmp.path().join("home/logs/server.log")).unwrap();
    assert_eq!(log.matches("shutting down").count(), 4, "{log}");
    assert_eq!(log.matches("listening").count(), 4, "{log}");
}

/// `restart` names a missing binary the way `start` does.
#[test]
fn service_restart_explains_a_missing_binary() {
    let tmp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let missing = tmp.path().join("no-such-server");
    let (_, err, code) = run_env(
        tmp.path(),
        &["service", "restart"],
        &[
            ("SPECDEV_HOME", home.path()),
            ("SPECDEV_SERVER_BIN", &missing),
        ],
    );
    assert_eq!(code, 1);
    assert!(err.contains("cargo install specdev-server"), "{err}");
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
    run_logged(tmp.path(), home.path(), &["track", "new", "x"], &[]);
    let (_, err, code) = run_logged(
        tmp.path(),
        home.path(),
        &["track", "checkpoint", "x", "why it waits"],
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
        serde_json::json!(["track", "new", "x"])
    );
    assert_eq!(event["data"]["exit"], 0);
    assert_eq!(event["data"]["cwd"], project.to_str().unwrap());
    assert!(event["ms"].is_u64());
    assert_eq!(event["summary"], "track new x");

    // Nothing is trusted: the directory is its own project, identified by the
    // slug derived from its folder name.
    let id = event["project"]["id"].as_str().unwrap();
    assert_eq!(id, specdev_api::trust::Project::at(&project).id);
    assert!(specdev_api::project::valid_slug(id), "{event}");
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

    assert_eq!(log[1]["data"]["argv"][3], "why it waits", "prose kept");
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
    run_logged(tmp.path(), home.path(), &["track", "new", "x"], &[]);
    let (_, err, code) = run_logged(
        tmp.path(),
        home.path(),
        &["track", "checkpoint", "missing", "summary"],
        &[],
    );
    assert_eq!(code, 1);
    let (_, _, bad) =
        run_logged(tmp.path(), home.path(), &["track", "new", "--nope"], &[]);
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
        format!("track checkpoint missing summary → {text}"),
        "the refusal text is the readable line"
    );
    assert_eq!(log[2]["outcome"], "refused");
    assert_eq!(log[2]["error_code"], "clap");
    assert_eq!(log[2]["data"]["exit"], 2);
    let summary = log[2]["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("track new --nope → ") && summary.contains("'--nope'"),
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
        &["track", "list"],
        &[("SPECDEV_CALL_LOG", "0")],
    );
    assert!(call_log(home.path()).is_empty(), "env opt-out");

    let config = tmp.path().join("specdev.toml");
    let original = fs::read_to_string(&config).unwrap();
    fs::write(&config, format!("{original}\n[log]\ncalls = false\n")).unwrap();
    let (_, err, code) =
        run_logged(tmp.path(), home.path(), &["track", "list"], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(call_log(home.path()).is_empty(), "config opt-out");
    fs::write(&config, original).unwrap();

    // A regular file where the log directory should go: logging fails,
    // the command doesn't.
    let blocked = home.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    let (_, err, code) = run_logged(tmp.path(), &blocked, &["track", "list"], &[]);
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
            "[[root]]\npath = \"{}\"\nslug = \"stable-project\"\nadded = \"2026-11-25\"\n",
            root.display()
        ),
    )
    .unwrap();
    let trusted_root = project(&root);
    assert_eq!(trusted_root["id"], "stable-project");
    assert_eq!(project(&sub), trusted_root);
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
        "task": "task-store/2", "participants": ["orch@p", "coder@p"], "status": "open",
        "created_by": "orch@p", "created": 1, "updated": 2,
    });
    let first = json!({
        "id": "mabc12", "project": "p", "thread": "tabcde", "from": "orch@p", "to": "coder@p",
        "kind": "prompt", "body": "first", "created": 1_700_000_000_000_i64,
    });
    let reply = json!({
        "id": "mxyz01", "project": "p", "thread": "tabcde", "from": "coder@p", "to": "",
        "kind": "report", "body": "done", "reply_to": "mabc12", "created": 1_700_000_000_001_i64,
    });
    let shown = json!({"message": reply, "thread": thread, "count": 2});
    let view =
        json!({"thread": thread, "messages": [first, reply], "unseen": ["mxyz01"]});
    let inbox =
        json!({"threads": [{"thread": thread, "unseen": 2, "latest": "mxyz01"}]});
    let closed = json!({
        "id": "tabcde", "project": "p", "subject": "Implement unit 2",
        "participants": ["orch@p", "coder@p"], "status": "closed", "created_by": "orch@p",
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
        "tabcde  Implement unit 2  (task task-store/2)  [orch@p, coder@p]  2 messages"
    );
    assert!(
        lines[1].starts_with("mxyz01  coder@p → all  report  "),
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
        "tabcde  Implement unit 2  (task task-store/2)  [orch@p, coder@p]  2 messages"
    );
    assert!(
        lines[1].starts_with("mabc12  orch@p → coder@p  prompt  "),
        "{out}"
    );
    assert!(
        lines[2].starts_with("mxyz01  coder@p → all  report  "),
        "{out}"
    );
    assert_eq!(lines[3], "", "a blank line before the bodies");
    assert!(
        lines[4].starts_with("mxyz01  coder@p → all  report  "),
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
            "tabcde: 2 new, latest mxyz01 (Implement unit 2; task task-store/2; coder@p)",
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
    assert_eq!(line, "POST /mail/send HTTP/1.1");
    assert!(!coder, "sent as orch");
    assert_eq!(
        body,
        Some(
            json!({"to": "coder", "body": "go", "kind": "prompt", "subject": "Unit 2", "task": "task-store/2"})
        )
    );
    let (line, coder, body) = request(1);
    assert_eq!(line, "POST /mail/send HTTP/1.1");
    assert!(coder, "SPECDEV_AGENT names the caller");
    assert_eq!(
        body,
        Some(
            json!({"to": "orch", "body": "done", "kind": "prompt", "thread": "tabcde"})
        )
    );
    let (line, coder, body) = request(2);
    assert_eq!(line, "GET /mail/message/mabc12 HTTP/1.1");
    assert!(coder);
    assert_eq!(body, None, "a read sends no body");
    let (_, _, body) = request(3);
    assert_eq!(
        body,
        Some(
            json!({"to": "coder@p", "body": "ok", "kind": "report", "thread": "tabcde", "reply_to": "mxyz01"})
        ),
        "answered to the sender of the message the server returned"
    );
    assert_eq!(request(4).0, "GET /mail/message/mxyz01 HTTP/1.1");
    assert_eq!(request(6).0, "GET /mail/thread/tabcde HTTP/1.1");
    assert_eq!(request(7).0, "GET /mail/inbox?wait=5 HTTP/1.1");
    assert_eq!(request(8).0, "GET /mail/inbox?wait=0 HTTP/1.1");
    assert_eq!(request(9).0, "POST /mail/close HTTP/1.1");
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
fn msg_send_preserves_qualified_recipients_and_refuses_unknown_projects() {
    let tmp = TempDir::new().unwrap();
    let sent = serde_json::json!({"id": "mxyz01", "thread": "tabcde"});
    let missing = serde_json::json!({
        "error": {"code": "not_found", "message": "project missing not found"}
    });
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", sent.to_string()),
            ("404 Not Found", missing.to_string()),
        ],
    );

    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "msg",
            "send",
            "--as",
            "worker-2",
            "--to",
            "orch@other",
            "--subject",
            "cross-project",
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

    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "msg",
            "send",
            "--as",
            "worker-2",
            "--to",
            "orch@missing",
            "--subject",
            "cross-project",
            "--body",
            "go",
        ],
        "",
        &[],
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("project missing not found"), "{err}");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].starts_with("POST /mail/send HTTP/1.1\r\n"));
    assert_eq!(
        task_request_json(&requests[0]),
        serde_json::json!({
            "to": "orch@other", "body": "go", "kind": "prompt",
            "subject": "cross-project"
        })
    );
    assert!(requests[1].starts_with("POST /mail/send HTTP/1.1\r\n"));

    for address in ["Coder", "coder@", "@other", "coder@Bad", "coder@a@b"] {
        let (out, err, code) = msg_with_env(
            tmp.path(),
            &tmp.path().join("no-server.sock"),
            &[
                "msg",
                "send",
                "--as",
                "worker-2",
                "--to",
                address,
                "--subject",
                "bad",
                "--body",
                "go",
            ],
            "",
            &[],
        );
        assert_eq!((code, out.as_str()), (2, ""), "{address}: {err}");
        assert!(err.contains("invalid recipient"), "{address}: {err}");
        assert!(!err.contains("not running"), "{address}: {err}");
    }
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
            request.starts_with("POST /events/reindex HTTP/1.1\r\n"),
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

fn task_at(
    status: &str,
    stage: Option<&str>,
    version: u64,
    body: &str,
) -> serde_json::Value {
    let mut task = task_fixture();
    task["status"] = serde_json::json!(status);
    task["stage"] =
        stage.map_or(serde_json::Value::Null, |stage| serde_json::json!(stage));
    task["version"] = serde_json::json!(version);
    task["body"] = serde_json::json!(body);
    task
}

fn task_move_reply(mut task: serde_json::Value, from: &str) -> String {
    task["from"] = serde_json::json!(from);
    task.to_string()
}

fn task_view(task: serde_json::Value) -> String {
    serde_json::json!({"task": task, "links": []}).to_string()
}

/// A `FilesReply`: the stored set of one task's files.
fn files_reply(id: &str, files: &[&str]) -> String {
    serde_json::json!({"task": id, "files": files}).to_string()
}

fn task_fixture() -> serde_json::Value {
    serde_json::json!({
        "id": "k7f3",
        "project": "p",
        "slug": "ship-task-cli",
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
        "body": "## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n",
        "goal": "Create and read stored tasks.",
        "plan": "Call the task routes.",
        "acceptance": "The CLI tests pass.",
        "review": "Pending.",
        "summary": "Done.",
        "attempts": 0,
        "approved": false,
        "approved_scope": [],
        "baseline": [],
        "created": 1,
        "updated": 2,
        "version": 3,
    })
}

#[test]
fn check_uses_stored_scope_baseline_and_staged_changes() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/owned.rs"), "// owned\n").unwrap();
    fs::write(dir.join("src/prior.rs"), "// prior\n").unwrap();
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "baseline"]);

    let mut active = task_at("in-progress", Some("implement"), 3, "");
    active["scope"] = serde_json::json!(["src/owned.rs"]);
    active["baseline"] = serde_json::json!(["src/prior.rs"]);
    let list = serde_json::json!({"tasks": [active]}).to_string();
    let (socket, server) =
        fake_server(dir, vec![("200 OK", list.clone()), ("200 OK", list)]);

    fs::write(dir.join("src/owned.rs"), "// owned, edited\n").unwrap();
    fs::write(dir.join("src/prior.rs"), "// prior, already changed\n").unwrap();
    fs::write(dir.join("src/stray.rs"), "// stray\n").unwrap();
    fs::write(dir.join("src/staged.rs"), "// staged\n").unwrap();
    git(dir, &["add", "src/staged.rs"]);

    let (out, err, code) = run_with_socket(dir, &socket, &["check"], "");
    assert_eq!(code, 0, "warnings do not fail: {err}");
    assert!(out.contains("src/stray.rs: warning[out-of-scope]"), "{out}");
    assert!(
        out.contains("src/staged.rs: warning[out-of-scope]"),
        "{out}"
    );
    assert!(!out.contains("src/prior.rs"), "baseline: {out}");
    assert!(!out.contains("src/owned.rs:"), "in scope: {out}");

    let (out, err, code) =
        run_with_socket(dir, &socket, &["check", "--staged"], "");
    assert_eq!(code, 0, "staged warnings do not fail: {err}");
    assert!(
        out.contains("src/staged.rs: warning[out-of-scope]"),
        "{out}"
    );
    assert!(!out.contains("src/stray.rs"), "unstaged: {out}");
    assert!(!out.contains("src/prior.rs"), "baseline: {out}");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "one list request per check");
    assert!(
        requests
            .iter()
            .all(|request| request.starts_with("GET /tasks HTTP/1.1\r\n"))
    );
}

#[test]
fn check_warns_when_ctx_points_at_a_done_stored_task() {
    let tmp = init_tmp();
    fs::write(
        tmp.path().join("specs/ctx.md"),
        "# Current Task Context\n\nActive task: k7f3\n",
    )
    .unwrap();
    let done = task_at("done", None, 3, "");
    let list = serde_json::json!({"tasks": [done]}).to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", list)]);

    let (out, err, code) = run_with_socket(tmp.path(), &socket, &["check"], "");
    assert_eq!(code, 0, "warning only: {err}");
    assert!(
        out.contains("specs/ctx.md:3: warning[ctx-task-inactive]"),
        "{out}"
    );
    assert!(out.contains("`done`, not in progress or approval"), "{out}");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn check_reports_open_remarks_from_open_stored_bodies() {
    let tmp = init_tmp();
    let draft = task_at("draft", None, 1, "## Plan\n\n^^^ open question\n");
    let mut done = task_at("done", None, 2, "^^^ closed question\n");
    done["id"] = serde_json::json!("a2b3");
    let list = serde_json::json!({"tasks": [draft, done]}).to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", list)]);

    let (out, err, code) = run_with_socket(tmp.path(), &socket, &["check"], "");
    assert_eq!(code, 0, "remark warning only: {err}");
    assert!(
        out.contains(
            "task k7f3:3: warning[task-remark]: open ^^^ remark: open question"
        ),
        "{out}"
    );
    assert!(!out.contains("closed question"), "{out}");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn scan_includes_open_stored_task_bodies_only() {
    let tmp = init_tmp();
    let body = "\
## Plan

^^^ open question

^^^ answered question
&&& yes

```
^^^ code example
```
";
    let draft = task_at("draft", None, 1, body);
    let mut done = task_at("done", None, 2, "^^^ closed task\n");
    done["id"] = serde_json::json!("a2b3");
    let list = serde_json::json!({"tasks": [draft, done]}).to_string();
    let (socket, server) = fake_server(tmp.path(), vec![("200 OK", list)]);

    let (out, err, code) = run_with_socket(tmp.path(), &socket, &["scan"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("task k7f3"), "{out}");
    assert!(out.contains("[    open]  open question"), "{out}");
    assert!(out.contains("[resolved]  answered question"), "{out}");
    assert!(!out.contains("code example"), "{out}");
    assert!(!out.contains("closed task"), "{out}");
    assert!(
        out.contains("Total: 1 open, 1 resolved across 6 files"),
        "{out}"
    );
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn check_store_failure_warns_once_and_skips_store_rules() {
    let tmp = init_tmp();
    fs::write(
        tmp.path().join("specs/ctx.md"),
        "# Current Task Context\n\nActive task: k7f3\n",
    )
    .unwrap();
    let failure =
        r#"{"error":{"code":"store_unavailable","message":"store is down"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("503 Service Unavailable", failure.into())],
    );

    let (out, err, code) = run_with_socket(tmp.path(), &socket, &["check"], "");
    assert_eq!(code, 0, "store failure is a warning: {err}");
    assert_eq!(out.matches("store-unreachable").count(), 1, "{out}");
    assert!(!out.contains("ctx-task-inactive"), "{out}");
    assert!(!out.contains("out-of-scope"), "{out}");
    assert_eq!(server.join().unwrap().len(), 1);
}

#[test]
fn scan_without_a_server_keeps_local_remarks_and_warns_once() {
    let tmp = init_tmp();
    fs::write(tmp.path().join("specs/ideas.md"), "^^^ local question\n").unwrap();

    let (out, err, code) = run(tmp.path(), &["scan"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.matches("store-unreachable").count(), 1, "{out}");
    assert!(out.contains("[    open]  local question"), "{out}");
}

#[test]
fn task_new_requires_a_valid_slug_before_contacting_the_server() {
    let tmp = TempDir::new().unwrap();
    let socket = tmp.path().join("no-server.sock");
    for (args, expected) in [
        (
            vec!["task", "new", "No slug", "--kind", "feature"],
            "required arguments were not provided",
        ),
        (
            vec![
                "task", "new", "Bad slug", "--slug", "Bad_Slug", "--kind",
                "feature",
            ],
            "invalid task slug 'Bad_Slug'",
        ),
    ] {
        let (out, err, code) = run_with_socket(tmp.path(), &socket, &args, "");
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
        assert!(err.contains(expected), "{err}");
        if expected.starts_with("invalid task slug") {
            assert!(
                err.contains(
                    "5–40 characters: lowercase letters, digits, single hyphens, e.g. sync-pi-store"
                ),
                "{err}"
            );
        } else {
            assert!(err.contains("--slug <SLUG>"), "{err}");
        }
        assert!(!err.contains("not running"), "{err}");
        assert!(!err.contains("specdev-server"), "{err}");
    }
}

#[test]
fn task_new_posts_the_task_and_names_the_caller() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
    // Created without a scope, the later two tasks plan no files.
    let mut unscoped = task.clone();
    unscoped["scope"] = serde_json::json!([]);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task.to_string()),
            ("200 OK", unscoped.to_string()),
            ("200 OK", unscoped.to_string()),
        ],
    );
    let task_body = "## Plan\n\nCall the task routes.\nKeep the long text intact.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n";
    // A scope syncs the task's files; outside a git repository there is
    // nothing to resolve, which is a warning, not a failed create.
    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "task",
            "new",
            "Ship task commands",
            "--slug",
            "ship-task-cli",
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
            "--body",
            task_body,
        ],
        "",
        &[],
    );
    assert_eq!(
        (code, out.trim()),
        (0, "k7f3 created: Ship task commands"),
        "{err}"
    );
    assert_eq!(
        err,
        "warning: task files not synced: not inside a git work tree\n"
    );

    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "task",
            "new",
            "Ship task commands",
            "--slug",
            "ship-task-cli",
            "--kind",
            "feature",
            "--format",
            "json",
        ],
        "",
        &[("SPECDEV_AGENT", "worker-1")],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(err, "", "no scope, so no files to sync");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        unscoped
    );

    // A human needs no agent setup: task calls default to `operator`.
    let (out, err, code) = msg_with_env(
        tmp.path(),
        &socket,
        &[
            "task",
            "new",
            "Ship task commands",
            "--slug",
            "ship-task-cli",
            "--kind",
            "feature",
        ],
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
    assert_eq!(line, "POST /tasks HTTP/1.1");
    assert!(worker2 && !worker1 && !operator);
    assert_eq!(
        body,
        serde_json::json!({
            "title": "Ship task commands",
            "slug": "ship-task-cli",
            "kind": "feature",
            "priority": "p1",
            "risk": "needs-approval",
            "labels": ["api", "task-store"],
            "parent": "a2b3",
            "source": "specs/tracks/task-store.md",
            "scope": ["src", "crates/api"],
            "body": task_body,
            "goal": "",
            "plan": "",
            "acceptance": "",
        })
    );
    let (line, worker2, worker1, operator, body) = request(1);
    assert_eq!(line, "POST /tasks HTTP/1.1");
    assert!(worker1 && !worker2 && !operator);
    assert_eq!(
        body,
        serde_json::json!({
            "title": "Ship task commands",
            "slug": "ship-task-cli",
            "kind": "feature",
            "priority": "p2",
            "risk": "safe",
            "labels": [],
            "scope": [],
            "body": "## Plan\n\n## Acceptance\n\n",
            "goal": "",
            "plan": "",
            "acceptance": "",
        })
    );
    let (line, worker2, worker1, operator, _) = request(2);
    assert_eq!(line, "POST /tasks HTTP/1.1");
    assert!(operator && !worker2 && !worker1);
}

#[test]
fn task_show_prints_fields_and_passes_json_through() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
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
            "slug": "ship-task-cli",
            "body": "## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n",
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

    let (out, err, code) = run(&["task", "show", "k7f3"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "# Ship task commands\n\
         k7f3 · ship-task-cli · in-progress/implement · feature · p1 · version 3\n\
         labels: api, task-store\n\
         owner: worker-2\n\
         scope: src, crates/api\n\n\
         ## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass."
    );

    let (out, err, code) = run(&["task", "show", "k7f3", "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        view
    );

    let (out, err, code) = run(&[
        "task", "show", "k7f3", "--field", "title", "--field", "slug", "--field",
        "body", "--field", "labels", "--field", "version",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "Ship task commands\nship-task-cli\n## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n\napi, task-store\n3"
    );

    let (out, err, code) = run(&[
        "task", "show", "k7f3", "--field", "title", "--field", "slug", "--field",
        "body", "--field", "labels", "--field", "version", "--format", "json",
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        fields
    );

    let (out, err, code) = run(&["task", "show", "zzzz"]);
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
    assert!(request(0).starts_with("GET /tasks/k7f3 HTTP/1.1\r\n"));
    assert!(request(1).starts_with("GET /tasks/k7f3 HTTP/1.1\r\n"));
    assert!(request(2).starts_with(
        "GET /tasks/k7f3?fields=title,slug,body,labels,version HTTP/1.1\r\n"
    ));
    assert!(request(3).starts_with(
        "GET /tasks/k7f3?fields=title,slug,body,labels,version HTTP/1.1\r\n"
    ));
    assert!(request(4).starts_with("GET /tasks/zzzz HTTP/1.1\r\n"));
    for head in (0..5).map(request) {
        assert!(head.contains("\r\nspecdev-agent: operator\r\n"), "{head}");
    }
}

#[test]
fn task_show_accepts_a_slug_and_projects_its_slug_field() {
    let tmp = TempDir::new().unwrap();
    let fields =
        serde_json::json!({"task": {"slug": "ship-task-cli"}, "links": []});
    let (socket, server) =
        fake_server(tmp.path(), vec![("200 OK", fields.to_string())]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "show", "ship-task-cli", "--field", "slug"],
        "",
    );
    assert_eq!((code, out.trim(), err.as_str()), (0, "ship-task-cli", ""));
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]
            .starts_with("GET /tasks/ship-task-cli?fields=slug HTTP/1.1\r\n")
    );
}

#[test]
fn task_list_sends_filters_and_prints_one_line_per_task() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
    let mut ready = task.clone();
    ready["id"] = serde_json::json!("a2b3");
    ready["title"] = serde_json::json!("Verify the routes");
    ready["status"] = serde_json::json!("ready");
    ready["stage"] = serde_json::Value::Null;
    ready["priority"] = serde_json::json!("p3");
    ready["kind"] = serde_json::json!("chore");
    ready.as_object_mut().unwrap().remove("slug");
    // No one has been assigned: the owner column is empty.
    ready.as_object_mut().unwrap().remove("assignee");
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
        "task",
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
        "k7f3  ship-task-cli  worker-2  in-progress  p1  feature  Ship task commands\n\
         a2b3  -  -  ready  p3  chore  Verify the routes"
    );

    let mut json_args = filters.to_vec();
    json_args.extend(["--format", "json"]);
    let (out, err, code) = run(&json_args);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        list
    );

    let (out, err, code) = run(&["task", "list"]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "no tasks", ""));

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    let query = "status=in-progress&kind=feature&priority=p1&label=task-store&assignee=worker-2";
    for request in requests.iter().take(2) {
        assert!(
            request.starts_with(&format!("GET /tasks?{query} HTTP/1.1\r\n")),
            "{request}"
        );
    }
    assert!(requests[2].starts_with("GET /tasks HTTP/1.1\r\n"));
    for request in &requests {
        assert!(
            request.contains("\r\nspecdev-agent: worker-2\r\n"),
            "{request}"
        );
    }
}

#[test]
fn task_show_brief_and_list_mark_an_approved_draft_in_text_only() {
    let tmp = TempDir::new().unwrap();
    let mut draft = task_fixture();
    draft["status"] = serde_json::json!("draft");
    draft["stage"] = serde_json::Value::Null;
    draft["version"] = serde_json::json!(1);
    draft["approved"] = serde_json::json!(true);
    let mut fresh = draft.clone();
    fresh["id"] = serde_json::json!("a2b3");
    fresh["slug"] = serde_json::json!("fresh-draft");
    fresh["title"] = serde_json::json!("Fresh draft");
    fresh["approved"] = serde_json::json!(false);
    // Approved in the store, but past draft: the status says it, no mark.
    let mut started = task_fixture();
    started["id"] = serde_json::json!("c4d5");
    started["approved"] = serde_json::json!(true);
    let view = serde_json::json!({"task": draft, "links": []});
    let events = serde_json::json!({"events": []});
    let list = serde_json::json!({"tasks": [view["task"].clone(), fresh, started]});
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", view.to_string()),
            ("200 OK", view.to_string()),
            ("200 OK", view.to_string()),
            ("200 OK", events.to_string()),
            ("200 OK", list.to_string()),
            ("200 OK", list.to_string()),
        ],
    );
    let run = |args: &[&str]| msg_with_env(tmp.path(), &socket, args, "", &[]);
    let header = |status: &str| {
        format!(
            "# Ship task commands\nk7f3 · ship-task-cli · {status} · feature · p1 · version 1\n"
        )
    };

    let (out, err, code) = run(&["task", "show", "k7f3"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&header("draft · approved")), "{out}");
    let (out, err, code) = run(&["task", "show", "k7f3", "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        view
    );

    // The agent's brief carries the approval in its first lines.
    let (out, err, code) = run(&["task", "brief", "k7f3"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&header("draft · approved")), "{out}");

    let (out, err, code) = run(&["task", "list"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3  ship-task-cli  worker-2  draft · approved  p1  feature  Ship task commands\n\
         a2b3  fresh-draft  worker-2  draft  p1  feature  Fresh draft\n\
         c4d5  ship-task-cli  worker-2  in-progress  p1  feature  Ship task commands"
    );
    let (out, err, code) = run(&["task", "list", "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        list
    );

    let requests = server.join().unwrap();
    let expected = [
        "GET /tasks/k7f3 HTTP/1.1\r\n",
        "GET /tasks/k7f3 HTTP/1.1\r\n",
        "GET /tasks/k7f3 HTTP/1.1\r\n",
        "GET /tasks/k7f3/events HTTP/1.1\r\n",
        "GET /tasks HTTP/1.1\r\n",
        "GET /tasks HTTP/1.1\r\n",
    ];
    for (request, head) in requests.iter().zip(expected) {
        assert!(request.starts_with(head), "{request}");
    }
}

#[test]
fn task_set_posts_only_the_given_fields_and_refuses_an_empty_patch() {
    let tmp = TempDir::new().unwrap();
    let mut initial = task_fixture();
    initial["body"] = serde_json::json!(
        "## Plan\n\nDraft plan.\n\n## Acceptance\n\n- [ ] Tests pass.\n"
    );
    initial["version"] = serde_json::json!(3);
    let mut changed = initial.clone();
    changed["title"] = serde_json::json!("Ship stored-task writes");
    changed["body"] = serde_json::json!(
        "## Plan\n\nUse the versioned set route.\n\n## Acceptance\n\n- [ ] Tests pass.\n"
    );
    changed["version"] = serde_json::json!(4);
    let mut relisted = changed.clone();
    relisted["labels"] = serde_json::json!(["cli", "store"]);
    relisted["scope"] = serde_json::json!(["src/task.rs", "tests/cli.rs"]);
    relisted["version"] = serde_json::json!(5);
    let mut renamed = relisted.clone();
    renamed["slug"] = serde_json::json!("ship-task-writes");
    renamed["version"] = serde_json::json!(6);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(initial)),
            ("200 OK", changed.to_string()),
            ("200 OK", relisted.to_string()),
            ("200 OK", renamed.to_string()),
        ],
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
            "set",
            "k7f3",
            "--version",
            "3",
            "--title",
            "Ship stored-task writes",
            "--body",
            "## Plan\n\nUse the versioned set route.\n\n## Acceptance\n\n- [ ] Tests pass.\n",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v4: set title, body", "")
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
            "set",
            "k7f3",
            "--version",
            "4",
            "--label",
            "cli",
            "--label",
            "store",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v5: set labels", "")
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
            "set",
            "ship-task-cli",
            "slug",
            "ship-task-writes",
            "--version",
            "5",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "ship-task-cli v6: set slug", "")
    );

    // No field is a usage refusal, not an attempted connection.
    let (out, err, code) =
        run(tmp.path(), &["task", "set", "k7f3", "--version", "3"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("task set needs at least one field"), "{err}");
    assert!(!err.contains("not running"), "{err}");

    let (_, err, code) = run(
        tmp.path(),
        &["task", "set", "k7f3", "--version", "3", "--scope", "src"],
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unexpected argument '--scope'"), "{err}");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    let request = |index: usize| task_request_parts(&requests[index]);
    let (line, body) = request(0);
    assert_eq!(line, "GET /tasks/k7f3 HTTP/1.1");
    assert!(body.is_null());
    let (line, body) = request(1);
    assert_eq!(line, "POST /tasks/k7f3/set HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 3,
            "patch": {
                "title": "Ship stored-task writes",
                "body": "## Plan\n\nUse the versioned set route.\n\n## Acceptance\n\n- [ ] Tests pass.\n",
            },
            "intent": {
                "kind": "edit",
                "sections": [{"name": "Plan", "added": 1, "removed": 1}],
            },
        })
    );
    let (line, body) = request(2);
    assert_eq!(line, "POST /tasks/k7f3/set HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 4,
            "patch": {
                "labels": ["cli", "store"],
            },
        })
    );
    let (line, body) = request(3);
    assert_eq!(line, "POST /tasks/ship-task-cli/set HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({
            "version": 5,
            "patch": {"slug": "ship-task-writes"},
        })
    );
}

#[test]
fn task_pipeline_walks_gates_and_done_writes_the_changelog_after_acceptance() {
    let tmp = TempDir::new().unwrap();
    let body = concat!(
        "## Plan\n\n- [ ] implement\n\n",
        "## Acceptance\n\n- [ ] cargo test\n\n",
        "## Review\n\nThe diff matches Plan and scope.\n\n",
        "## Summary\n\nShipped stored-task commands.\n"
    );
    let plan_done = body.replace("- [ ] implement", "- [x] implement");
    let acceptance_done = plan_done.replace("- [ ] cargo test", "- [x] cargo test");
    // Created without a scope: every position of the task plans no files.
    let unscoped = |status: &str, stage: Option<&str>, version: u64, body: &str| {
        let mut task = task_at(status, stage, version, body);
        task["scope"] = serde_json::json!([]);
        task
    };
    let draft = unscoped("draft", None, 1, body);
    let mut approved = draft.clone();
    approved["approved"] = serde_json::json!(true);
    approved["version"] = serde_json::json!(2);
    let ready = unscoped("ready", None, 3, body);
    let implement = unscoped("in-progress", Some("implement"), 4, body);
    let plan_ticked = unscoped("in-progress", Some("implement"), 5, &plan_done);
    let verify = unscoped("in-progress", Some("verify"), 6, &plan_done);
    let acceptance_ticked =
        unscoped("in-progress", Some("verify"), 7, &acceptance_done);
    let review = unscoped("in-progress", Some("review"), 8, &acceptance_done);
    let approval = unscoped("approval", None, 9, &acceptance_done);
    let done = unscoped("done", None, 10, &acceptance_done);
    let old_changelog = "# Changelog\n\n## 2026-11-27 — Older\n\n- Old.\n";
    fs::write(tmp.path().join("CHANGELOG.md"), old_changelog).unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", draft.to_string()),
            ("200 OK", task_view(draft.clone())),
            ("200 OK", approved.to_string()),
            ("200 OK", task_view(approved.clone())),
            ("200 OK", task_move_reply(ready.clone(), "draft")),
            ("200 OK", task_view(ready.clone())),
            ("200 OK", files_reply("k7f3", &[])),
            ("200 OK", task_move_reply(implement.clone(), "ready")),
            ("200 OK", task_view(implement.clone())),
            ("200 OK", plan_ticked.to_string()),
            ("200 OK", task_view(plan_ticked.clone())),
            (
                "200 OK",
                task_move_reply(verify.clone(), "in-progress/implement"),
            ),
            ("200 OK", task_view(verify.clone())),
            ("200 OK", acceptance_ticked.to_string()),
            ("200 OK", task_view(acceptance_ticked.clone())),
            (
                "200 OK",
                task_move_reply(review.clone(), "in-progress/verify"),
            ),
            (
                "200 OK",
                task_move_reply(approval.clone(), "in-progress/review"),
            ),
            ("200 OK", task_move_reply(done.clone(), "approval")),
        ],
    );
    let run = |args: &[&str]| run_with_socket(tmp.path(), &socket, args, "");

    let (out, err, code) = run(&[
        "task",
        "new",
        "Ship task commands",
        "--slug",
        "ship-task-cli",
        "--kind",
        "feature",
        "--body",
        body,
    ]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 created: Ship task commands", "")
    );
    let (out, err, code) = run(&["task", "approve", "k7f3"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v2: draft approved", "")
    );
    let (out, err, code) = run(&["task", "advance", "k7f3"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v3: draft → ready", "")
    );
    // The start replaces the task's files first (none, for an empty scope),
    // then sends the move with the project's limit.
    let (out, err, code) = run(&["task", "advance", "k7f3"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v4: ready → in-progress/implement", "")
    );
    let (out, err, code) = run(&["task", "tick", "k7f3", "Plan", "1"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v5: set body", "")
    );

    let (out, err, code) = run(&["task", "advance", "k7f3", "--to", "approval"]);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3 v6: in-progress/implement → in-progress/verify"
    );
    assert!(
        err.contains("stopped at `in-progress/verify → in-progress/review`"),
        "{err}"
    );
    assert!(
        err.contains("1 of 1 `## Acceptance` items unticked"),
        "{err}"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("CHANGELOG.md")).unwrap(),
        old_changelog,
        "a refused walk must not write the changelog"
    );

    let (out, err, code) = run(&["task", "tick", "k7f3", "Acceptance", "1"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v7: set body", "")
    );
    let (out, err, code) = run(&["task", "done", "k7f3"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3 v8: in-progress/verify → in-progress/review\n\
         k7f3 v9: in-progress/review → approval\n\
         k7f3 v10: approval → done\n\
         Updated CHANGELOG.md"
    );
    assert_eq!(
        fs::read_to_string(tmp.path().join("CHANGELOG.md")).unwrap(),
        format!(
            "# Changelog\n\n## {} — Ship task commands\n\n- Shipped stored-task commands.\n- Task `k7f3`; source: specs/tracks/task-store.md\n\n{}",
            chrono::Local::now().date_naive(),
            old_changelog.strip_prefix("# Changelog\n\n").unwrap()
        )
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 18, "{requests:#?}");
    let request = |index: usize| task_request_parts(&requests[index]);
    assert_eq!(request(0).0, "POST /tasks HTTP/1.1");
    assert_eq!(request(1).0, "GET /tasks/k7f3 HTTP/1.1");
    assert_eq!(request(2).0, "POST /tasks/k7f3/approve HTTP/1.1");
    assert_eq!(request(2).1, serde_json::json!({"version": 1}));
    assert_eq!(
        request(4).1,
        serde_json::json!({"version": 2, "status": "ready"})
    );
    assert_eq!(
        request(6),
        (
            "POST /tasks/k7f3/files HTTP/1.1".to_string(),
            serde_json::json!({"files": []})
        )
    );
    assert_eq!(
        request(7).1,
        serde_json::json!({
            "version": 3,
            "status": "in-progress",
            "stage": "implement",
            "max_in_progress": 0
        })
    );
    assert_eq!(
        request(11).1,
        serde_json::json!({"version": 5, "status": "in-progress", "stage": "verify"})
    );
    assert_eq!(
        request(15).1,
        serde_json::json!({"version": 7, "status": "in-progress", "stage": "review"})
    );
    assert_eq!(
        request(16).1,
        serde_json::json!({"version": 8, "status": "approval"})
    );
    assert_eq!(
        request(17).1,
        serde_json::json!({"version": 9, "status": "done"})
    );
}

#[test]
fn task_pipeline_decisions_use_the_versioned_approve_scope_block_and_drop_routes() {
    let tmp = TempDir::new().unwrap();
    let body = "## Plan\n\n- [x] work\n\n## Acceptance\n\n- [x] test\n";
    let draft = task_at("draft", None, 3, body);
    let mut approved = draft.clone();
    approved["approved"] = serde_json::json!(true);
    approved["version"] = serde_json::json!(4);
    let mut added = approved.clone();
    added["scope"] = serde_json::json!(["src", "tests"]);
    added["version"] = serde_json::json!(5);
    let mut removed = added.clone();
    removed["scope"] = serde_json::json!(["src"]);
    removed["version"] = serde_json::json!(6);
    let mut blocked = removed.clone();
    blocked["status"] = serde_json::json!("blocked");
    blocked["blocked_reason"] = serde_json::json!("waiting on review");
    blocked["version"] = serde_json::json!(7);
    let mut dropped = blocked.clone();
    dropped["status"] = serde_json::json!("dropped");
    dropped["blocked_reason"] = serde_json::Value::Null;
    dropped["version"] = serde_json::json!(8);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(draft.clone())),
            ("200 OK", approved.to_string()),
            ("200 OK", task_view(approved.clone())),
            ("200 OK", added.to_string()),
            ("200 OK", task_view(added.clone())),
            ("200 OK", removed.to_string()),
            ("200 OK", task_view(removed.clone())),
            ("200 OK", task_move_reply(blocked.clone(), "draft")),
            ("200 OK", task_view(blocked.clone())),
            ("200 OK", task_view(blocked.clone())),
            ("200 OK", task_move_reply(dropped.clone(), "blocked")),
        ],
    );
    let run = |args: &[&str]| run_with_socket(tmp.path(), &socket, args, "");

    let (out, err, code) = run(&["task", "approve", "k7f3"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v4: draft approved", "")
    );
    // A scope change re-syncs the task's files; with no git repository here
    // that is a warning, and the change itself stands.
    let warning = "warning: task files not synced: not inside a git work tree\n";
    let (out, err, code) = run(&[
        "task",
        "scope",
        "k7f3",
        "add",
        "tests",
        "--reason",
        "cover the CLI",
    ]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v5: scope add tests", warning)
    );
    let (out, err, code) = run(&[
        "task",
        "scope",
        "k7f3",
        "rm",
        "tests",
        "--reason",
        "covered elsewhere",
    ]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v6: scope rm tests", warning)
    );
    let (out, err, code) =
        run(&["task", "block", "k7f3", "--reason", "waiting on review"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v7: draft → blocked", "")
    );
    let (out, err, code) = run(&[
        "task",
        "drop",
        "k7f3",
        "--reason",
        "superseded",
        "--dry-run",
    ]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "Dry run: nothing written. Would drop:\nk7f3 — blocked → dropped",
            ""
        )
    );
    let (out, err, code) = run(&["task", "drop", "k7f3", "--reason", "superseded"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v8: blocked → dropped", "")
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 11, "{requests:#?}");
    let request = |index: usize| task_request_parts(&requests[index]);
    assert_eq!(request(0).0, "GET /tasks/k7f3 HTTP/1.1");
    assert_eq!(request(1).0, "POST /tasks/k7f3/approve HTTP/1.1");
    assert_eq!(request(1).1, serde_json::json!({"version": 3}));
    assert_eq!(request(3).0, "POST /tasks/k7f3/scope HTTP/1.1");
    assert_eq!(
        request(3).1,
        serde_json::json!({
            "version": 4,
            "add": ["tests"],
            "remove": [],
            "reason": "cover the CLI"
        })
    );
    assert_eq!(
        request(5).1,
        serde_json::json!({
            "version": 5,
            "add": [],
            "remove": ["tests"],
            "reason": "covered elsewhere"
        })
    );
    assert_eq!(request(7).0, "POST /tasks/k7f3/move HTTP/1.1");
    assert_eq!(
        request(7).1,
        serde_json::json!({
            "version": 6,
            "status": "blocked",
            "reason": "waiting on review"
        })
    );
    assert_eq!(request(8).0, "GET /tasks/k7f3 HTTP/1.1");
    assert_eq!(request(9).0, "GET /tasks/k7f3 HTTP/1.1");
    assert_eq!(request(10).0, "POST /tasks/k7f3/move HTTP/1.1");
    assert_eq!(
        request(10).1,
        serde_json::json!({
            "version": 7,
            "status": "dropped",
            "reason": "superseded"
        })
    );
}

#[test]
fn task_approve_prints_the_server_refusal_for_a_non_draft() {
    let tmp = TempDir::new().unwrap();
    let refusal = r#"{"error":{"code":"invalid","message":"only a draft can be approved; the task is ready"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(task_at("ready", None, 3, ""))),
            ("422 Unprocessable Entity", refusal.into()),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "approve", "k7f3"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        "error: specdev-server: only a draft can be approved; the task is ready (invalid)\n"
    );
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn task_advance_sends_foreign_git_changes_as_the_baseline() {
    let tmp = TempDir::new().unwrap();
    let sockets = TempDir::new().unwrap();
    git(tmp.path(), &["init", "-q"]);
    fs::create_dir(tmp.path().join("src")).unwrap();
    fs::write(tmp.path().join("foreign.txt"), "already changed\n").unwrap();
    fs::write(tmp.path().join("src/owned.txt"), "task scope\n").unwrap();
    let ready = task_at("ready", None, 3, "");
    let implement = task_at("in-progress", Some("implement"), 4, "");
    let (socket, server) = fake_server(
        sockets.path(),
        vec![
            ("200 OK", task_view(ready)),
            (
                "200 OK",
                files_reply("k7f3", &["crates/api", "src/owned.txt"]),
            ),
            ("200 OK", task_move_reply(implement, "ready")),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "advance", "k7f3"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("ready → in-progress/implement"), "{out}");
    assert!(out.contains("baseline: 1 file(s) already changed"), "{out}");
    assert_eq!(err, "", "a git repository resolves the files");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    // The scope `src` covers the untracked file git lists; `crates/api`
    // matches nothing and is kept as a file the task plans to create.
    assert_eq!(
        task_request_parts(&requests[1]),
        (
            "POST /tasks/k7f3/files HTTP/1.1".to_string(),
            serde_json::json!({"files": ["crates/api", "src/owned.txt"]})
        )
    );
    assert_eq!(
        task_request_parts(&requests[2]).0,
        "POST /tasks/k7f3/move HTTP/1.1"
    );
    assert_eq!(
        task_request_json(&requests[2]),
        serde_json::json!({
            "version": 3,
            "status": "in-progress",
            "stage": "implement",
            "baseline": ["foreign.txt"],
            "max_in_progress": 0
        })
    );
}

#[test]
fn task_advance_sends_the_repair_cap_and_reports_an_auto_block() {
    let tmp = TempDir::new().unwrap();
    fs::write(
        tmp.path().join("specdev.toml"),
        "[pipeline]\nmax_attempts = 1\n",
    )
    .unwrap();
    let body = "## Plan\n\n- [x] work\n\n## Acceptance\n\n- [ ] test\n";
    let mut verify = task_at("in-progress", Some("verify"), 3, body);
    verify["attempts"] = serde_json::json!(1);
    let mut blocked = verify.clone();
    blocked["status"] = serde_json::json!("blocked");
    blocked["stage"] = serde_json::Value::Null;
    blocked["attempts"] = serde_json::json!(2);
    blocked["blocked_reason"] =
        serde_json::json!("repair budget exhausted after 2 attempts");
    blocked["version"] = serde_json::json!(4);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(verify)),
            ("200 OK", task_move_reply(blocked, "in-progress/verify")),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "advance", "k7f3", "--to", "fix"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "k7f3 v4: in-progress/verify → blocked\n\
         Note: not moved to fix: repair budget exhausted after 2 attempts. The task is blocked; the human decides what happens next."
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        task_request_json(&requests[1]),
        serde_json::json!({
            "version": 3,
            "status": "in-progress",
            "stage": "fix",
            "max_attempts": 1
        })
    );
}

#[test]
fn task_done_preflights_the_whole_batch_and_dry_run_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let good = "## Plan\n\n- [x] work\n\n## Acceptance\n\n- [x] test\n\n## Summary\n\nDone.\n";
    let unticked = "## Plan\n\n- [ ] work\n\n## Acceptance\n\n- [ ] test\n\n## Summary\n\nDone.\n";
    let approval = task_at("approval", None, 3, good);
    let mut ready = task_at("ready", None, 1, unticked);
    ready["id"] = serde_json::json!("a2b3");
    let changelog = "# Changelog\n\n## 2026-11-27 — Older\n\n- Old.\n";
    fs::write(tmp.path().join("CHANGELOG.md"), changelog).unwrap();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(approval.clone())),
            ("200 OK", task_view(ready)),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "done", "k7f3", "a2b3"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("nothing closed; fix these first:"), "{err}");
    assert!(
        err.contains(
            "a2b3: stopped at `in-progress/implement → in-progress/verify`"
        ),
        "{err}"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "{requests:#?}");
    assert!(requests.iter().all(|request| request.starts_with("GET ")));
    assert_eq!(
        fs::read_to_string(tmp.path().join("CHANGELOG.md")).unwrap(),
        changelog
    );
    fs::remove_file(tmp.path().join("fake.sock")).unwrap();

    let (socket, server) =
        fake_server(tmp.path(), vec![("200 OK", task_view(approval))]);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "done", "k7f3", "--dry-run"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        "Dry run: nothing written. Would close:\n\
         k7f3 — approval → done\n\
         Would update CHANGELOG.md"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("GET "));
    assert_eq!(
        fs::read_to_string(tmp.path().join("CHANGELOG.md")).unwrap(),
        changelog
    );
}

#[test]
fn task_comment_reads_stdin_and_refuses_empty_or_oversized_bodies() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", task.to_string()), ("200 OK", task.to_string())],
    );

    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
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
        &["task", "comment", "k7f3"],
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
    assert_eq!(line, "POST /tasks/k7f3/comment HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"kind": "report", "body": "Ready for review."})
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /tasks/k7f3/comment HTTP/1.1");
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
        &["task", "comment", "k7f3", "--body", ""],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err, "error: comment body must not be empty\n");
    let too_long = "é".repeat(specdev_api::task::MAX_COMMENT + 1);
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &tmp.path().join("no-server.sock"),
        &["task", "comment", "k7f3", "--body", &too_long],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("maximum is 4000"), "{err}");
    assert!(!err.contains("not running"), "{err}");
}

#[test]
fn task_link_adds_and_removes_the_requested_relationship() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", task.to_string()), ("200 OK", task.to_string())],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "link", "k7f3", "blocks", "m2q9", "--version", "3"],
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
            "task",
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
    assert_eq!(line, "POST /tasks/k7f3/link HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"version": 3, "to": "m2q9", "kind": "blocks", "remove": false})
    );
    let (line, body) = request(1);
    assert_eq!(line, "POST /tasks/k7f3/link HTTP/1.1");
    assert_eq!(
        body,
        serde_json::json!({"version": 4, "to": "a2b3", "kind": "relates", "remove": true})
    );
}

fn task_event(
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

/// The fixtures are from 2023, an earlier year, so event times carry the
/// full date.
fn task_clock(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

#[test]
fn task_log_prints_one_compact_line_per_event() {
    let tmp = TempDir::new().unwrap();
    let at = 1_700_000_000_000;
    let long = "x".repeat(81);
    let events = serde_json::json!({
        "events": [
            task_event("e1", at, "orch", "created", ""),
            task_event("e2", at + 60_000, "worker-1", "report", "Implemented the route.\nMore detail."),
            task_event("e3", at + 120_000, "orch", "transition", ""),
            task_event("e4", at + 180_000, "worker-2", "remark", &long),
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
        run_with_socket(tmp.path(), &socket, &["task", "log", "k7f3"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        format!(
            "{} orch created\n{} worker-1 report  Implemented the route.…\n{} orch transition\n{} worker-2 remark  {}…",
            task_clock(at),
            task_clock(at + 60_000),
            task_clock(at + 120_000),
            task_clock(at + 180_000),
            "x".repeat(80),
        )
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "log", "k7f3", "--format", "json"],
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
            request.starts_with("GET /tasks/k7f3/events HTTP/1.1\r\n"),
            "{request}"
        );
    }
}

#[test]
fn task_brief_prints_the_working_fields_and_last_comments() {
    let tmp = TempDir::new().unwrap();
    let task = task_fixture();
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
            task_event("e1", at, "orch", "created", ""),
            task_event("e2", at + 60_000, "worker-1", "report", "Old report."),
            task_event("e3", at + 120_000, "worker-1", "review", "Looks good.\nOne concern."),
            task_event("e4", at + 180_000, "worker-2", "remark", "Use the API types."),
            task_event("e5", at + 240_000, "orch", "comment", "Approved."),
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
        &["task", "brief", "k7f3", "--last", "2"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        format!(
            "# Ship task commands\n\
             k7f3 · ship-task-cli · in-progress/implement · feature · p1 · version 3\n\
             labels: api, task-store\n\
             owner: worker-2\n\
             scope: src, crates/api\n\n\
             ## Plan\n\n- [ ] Call the task routes.\n\n## Acceptance\n\n- [ ] The CLI tests pass.\n\n\
             relates a2b3\nblocks c4d5\n\n\
             ## comments\n{} worker-2 remark\nUse the API types.\n\n{} orch comment\nApproved.",
            task_clock(at + 180_000),
            task_clock(at + 240_000),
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
        &["task", "brief", "k7f3", "--last", "2", "--format", "json"],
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
            "GET /tasks/k7f3 HTTP/1.1\r\n"
        } else {
            "GET /tasks/k7f3/events HTTP/1.1\r\n"
        };
        assert!(request.starts_with(expected), "{request}");
    }
}

#[test]
fn task_version_conflicts_print_one_recovery_line_and_exit_nonzero() {
    for args in [
        vec!["task", "set", "k7f3", "--version", "3", "--title", "new"],
        vec!["task", "link", "k7f3", "blocks", "m2q9", "--version", "3"],
    ] {
        let tmp = TempDir::new().unwrap();
        let conflict = r#"{"error":{"code":"conflict","message":"task k7f3 is at version 5; reload it and retry"}}"#;
        let (socket, server) =
            fake_server(tmp.path(), vec![("409 Conflict", conflict.into())]);
        let (out, err, code) = run_with_socket(tmp.path(), &socket, &args, "");
        assert_eq!((code, out.as_str()), (1, ""), "{args:?}: {err}");
        assert_eq!(
            err, "k7f3: stale version 3, current is 5; re-read with task show\n",
            "{args:?}"
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1, "{args:?}");
    }
}

#[test]
fn task_advance_reports_a_move_conflict_with_the_server_current_version() {
    let tmp = TempDir::new().unwrap();
    let conflict = r#"{"error":{"code":"conflict","message":"task k7f3 is at version 5; reload it and retry"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(task_at("ready", None, 3, ""))),
            ("409 Conflict", conflict.into()),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "advance", "k7f3"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    // The start's file sync found no git repository (a warning on stderr);
    // the move itself was refused, and that refusal is the command's error.
    assert_eq!(
        err,
        "warning: task files not synced: not inside a git work tree\n\
         k7f3: stale version 3, current is 5; re-read with task show\n"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].starts_with("GET "));
    assert!(requests[1].starts_with("POST /tasks/k7f3/move "));
}

#[test]
fn task_no_longer_accepts_the_raw_move_command() {
    let tmp = TempDir::new().unwrap();
    let (_, err, code) = run(
        tmp.path(),
        &["task", "move", "k7f3", "ready", "--version", "3"],
    );
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unrecognized subcommand 'move'"), "{err}");
}

fn task_request_parts(request: &str) -> (String, serde_json::Value) {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let json = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(body).unwrap()
    };
    (head.lines().next().unwrap().to_string(), json)
}

fn task_request_json(request: &str) -> serde_json::Value {
    task_request_parts(request).1
}

#[test]
fn task_tick_posts_the_item_from_each_fetched_version() {
    use serde_json::json;

    let tmp = TempDir::new().unwrap();
    let mut initial = task_fixture();
    initial["body"] = json!(
        "## Plan\n\n- [ ] first\n- [ ] original\n\n## Acceptance\n\n- [ ] verify\n"
    );
    initial["version"] = json!(4);
    let mut latest = initial.clone();
    let latest_body = initial["body"]
        .as_str()
        .unwrap()
        .replace("original", "`revised`");
    latest["body"] = json!(latest_body);
    latest["version"] = json!(5);
    let mut updated = latest.clone();
    updated["body"] =
        json!(latest_body.replace("- [ ] `revised`", "- [x] `revised`"));
    updated["version"] = json!(6);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", json!({"task": initial, "links": []}).to_string()),
            ("409 Conflict", json!({"error": {"code": "conflict", "message": "task k7f3 is at version 5; reload it and retry"}}).to_string()),
            ("200 OK", json!({"task": latest, "links": []}).to_string()),
            ("200 OK", updated.to_string()),
        ],
    );
    let (_, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "tick", "k7f3", "Plan", "2"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    let requests = server.join().unwrap();
    for (index, text) in [(1, "original"), (3, "`revised`")] {
        assert_eq!(
            task_request_json(&requests[index])["intent"],
            json!({"kind": "tick", "section": "Plan", "index": 2, "text": text, "checked": true})
        );
    }
}

#[test]
fn task_body_replacement_posts_edit_intent() {
    use serde_json::json;

    let tmp = TempDir::new().unwrap();
    let mut initial = task_fixture();
    let old = "## Plan\n\n- [ ] ship\n\n## Acceptance\n\n- [ ] verify\n";
    let new = old.replace("- [ ] ship", "- [ ] ship\n- [ ] confirm");
    initial["body"] = json!(old);
    initial["version"] = json!(4);
    let mut updated = initial.clone();
    updated["body"] = json!(new);
    updated["version"] = json!(5);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", json!({"task": initial, "links": []}).to_string()),
            ("200 OK", updated.to_string()),
        ],
    );
    let (_, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "set", "k7f3", "--version", "4", "--body", &new],
        "",
    );
    assert_eq!(code, 0, "{err}");
    let requests = server.join().unwrap();
    assert_eq!(
        task_request_json(&requests[1])["intent"],
        json!({"kind": "edit", "sections": [{"name": "Plan", "added": 1, "removed": 0}]})
    );
}

#[test]
fn task_new_builds_one_validated_markdown_body_from_each_source() {
    let tmp = TempDir::new().unwrap();
    fs::write(
        tmp.path().join("specdev.toml"),
        "[task]\nrequired_sections = [\"Context\", \"Plan\", \"Acceptance\"]\noptional_sections = []\n\n[acceptance]\ndefault = [\"cargo test\"]\n",
    )
    .unwrap();
    let template =
        "## Context\n\n## Plan\n\n## Acceptance\n\n- [ ] `cargo test`\n\n";
    let explicit = "## Context\n\nExplicit.\n\n## Plan\n\n- [ ] ship\n\n## Acceptance\n\n- [ ] verify\n";
    let file = tmp.path().join("body.md");
    fs::write(&file, explicit).unwrap();
    let stdin_body = "## Context\n\nStdin.\n\n## Plan\n\n- [ ] ship\n\n## Acceptance\n\n- [ ] verify\n";
    let mut reply = task_fixture();
    reply["body"] = serde_json::json!(template);
    let (socket, server) =
        fake_server(tmp.path(), vec![("200 OK", reply.to_string()); 4]);

    for (args, stdin) in [
        (
            vec![
                "task",
                "new",
                "Template",
                "--slug",
                "task-template-body",
                "--kind",
                "feature",
            ],
            "",
        ),
        (
            vec![
                "task",
                "new",
                "Explicit",
                "--slug",
                "explicit-task-body",
                "--kind",
                "feature",
                "--body",
                explicit,
            ],
            "",
        ),
        (
            vec![
                "task",
                "new",
                "File",
                "--slug",
                "file-task-body",
                "--kind",
                "feature",
                "--body-file",
                file.to_str().unwrap(),
            ],
            "",
        ),
        (
            vec![
                "task",
                "new",
                "Stdin",
                "--slug",
                "stdin-task-body",
                "--kind",
                "feature",
                "--body-file",
                "-",
            ],
            stdin_body,
        ),
    ] {
        let (out, err, code) = run_with_socket(tmp.path(), &socket, &args, stdin);
        assert_eq!(code, 0, "{args:?}: {err}");
        assert!(out.starts_with("k7f3 created: "), "{out}");
    }

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    for (request, expected) in requests
        .iter()
        .zip([template, explicit, explicit, stdin_body])
    {
        assert!(request.starts_with("POST /tasks HTTP/1.1\r\n"), "{request}");
        let body = task_request_json(request);
        assert_eq!(body["body"], expected);
        assert_eq!(body["goal"], "");
        assert_eq!(body["plan"], "");
        assert_eq!(body["acceptance"], "");
    }

    let invalid = "---\nid: old\n---\n# Task: Old\n## Log\n## Surprise\n";
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &tmp.path().join("no-server.sock"),
        &[
            "task",
            "new",
            "Invalid",
            "--slug",
            "invalid-task-body",
            "--kind",
            "feature",
            "--body",
            invalid,
        ],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    for problem in [
        "missing required section `## Context`",
        "missing required section `## Plan`",
        "missing required section `## Acceptance`",
        "`## Log` is not allowed",
        "unknown `## Surprise` section",
        "starts with YAML frontmatter",
        "`# Task:` title lines are not allowed",
    ] {
        assert!(err.contains(problem), "{err}");
    }
    assert!(!err.contains("not running"), "{err}");
}

#[test]
fn task_show_renders_markdown_and_keeps_the_full_json_reply() {
    let tmp = TempDir::new().unwrap();
    let mut task = task_fixture();
    let body = "## Plan\n\n- [ ] one\n\n## Acceptance\n\n- [ ] tests";
    task["body"] = serde_json::json!(body);
    let view = serde_json::json!({
        "task": task,
        "links": [{"from": "k7f3", "to": "a2b3", "kind": "relates"}],
    });
    let (socket, server) = fake_server(
        tmp.path(),
        vec![("200 OK", view.to_string()), ("200 OK", view.to_string())],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "show", "k7f3"], "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "# Ship task commands\n\
         k7f3 · ship-task-cli · in-progress/implement · feature · p1 · version 3\n\
         labels: api, task-store\n\
         owner: worker-2\n\
         scope: src, crates/api\n\n\
         ## Plan\n\n- [ ] one\n\n## Acceptance\n\n- [ ] tests\n"
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "show", "k7f3", "--format", "json"],
        "",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        view
    );
    assert_eq!(server.join().unwrap().len(), 2);
}

#[test]
fn task_edit_applies_ordered_pairs_and_reapplies_once_after_a_conflict() {
    let tmp = TempDir::new().unwrap();
    let initial_body = "## Plan\n\n- [ ] one\n\n## Acceptance\n\n- [ ] tests\n";
    let latest_body = "## Plan\n\nConcurrent note.\n\n- [ ] one\n\n## Acceptance\n\n- [ ] tests\n";
    let edited_body = latest_body
        .replace("- [ ] one", "- [x] one")
        .replace("- [ ] tests", "- [ ] cargo test");
    let mut initial = task_fixture();
    initial["body"] = serde_json::json!(initial_body);
    let mut latest = initial.clone();
    latest["body"] = serde_json::json!(latest_body);
    latest["version"] = serde_json::json!(5);
    let mut edited = latest.clone();
    edited["body"] = serde_json::json!(edited_body);
    edited["version"] = serde_json::json!(6);
    let conflict = r#"{"error":{"code":"conflict","message":"task k7f3 is at version 5; reload it and retry"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            (
                "200 OK",
                serde_json::json!({"task": initial, "links": []}).to_string(),
            ),
            ("409 Conflict", conflict.into()),
            (
                "200 OK",
                serde_json::json!({"task": latest, "links": []}).to_string(),
            ),
            ("200 OK", edited.to_string()),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
            "edit",
            "k7f3",
            "--version",
            "3",
            "--old",
            "- [ ] one",
            "--new",
            "- [x] one",
            "--old",
            "- [ ] tests",
            "--new",
            "- [ ] cargo test",
        ],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v6: set body", "")
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].starts_with("GET /tasks/k7f3 HTTP/1.1\r\n"));
    assert!(requests[1].starts_with("POST /tasks/k7f3/set HTTP/1.1\r\n"));
    assert!(requests[2].starts_with("GET /tasks/k7f3 HTTP/1.1\r\n"));
    assert!(requests[3].starts_with("POST /tasks/k7f3/set HTTP/1.1\r\n"));
    assert_eq!(task_request_json(&requests[1])["version"], 3);
    let retry = task_request_json(&requests[3]);
    assert_eq!(retry["version"], 5);
    assert_eq!(retry["patch"], serde_json::json!({"body": edited_body}));

    let tmp = TempDir::new().unwrap();
    let mut initial = task_fixture();
    initial["body"] = serde_json::json!(initial_body);
    let mut latest = initial.clone();
    latest["body"] = serde_json::json!(
        "## Plan\n\nConcurrent replacement.\n\n## Acceptance\n\n- [ ] tests\n"
    );
    latest["version"] = serde_json::json!(5);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            (
                "200 OK",
                serde_json::json!({"task": initial, "links": []}).to_string(),
            ),
            ("409 Conflict", conflict.into()),
            (
                "200 OK",
                serde_json::json!({"task": latest, "links": []}).to_string(),
            ),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &[
            "task",
            "edit",
            "k7f3",
            "--version",
            "3",
            "--old",
            "- [ ] one",
            "--new",
            "- [x] one",
        ],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("edit pair 1"), "{err}");
    assert!(err.contains("version 5"), "{err}");
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn task_tick_selects_a_section_checkbox_and_retries_like_edit() {
    let tmp = TempDir::new().unwrap();
    let body = concat!(
        "## Plan\n\n- [ ] first\n- [ ] second\n\n",
        "```\n- [ ] example only\n```\n\n",
        "## Acceptance\n\n- [ ] other\n"
    );
    let ticked = body.replace("- [ ] second", "- [x] second");
    let mut initial = task_fixture();
    initial["body"] = serde_json::json!(body);
    let mut latest = initial.clone();
    latest["body"] =
        serde_json::json!(body.replace("## Plan", "## Plan\n\nConcurrent note."));
    latest["version"] = serde_json::json!(5);
    let mut changed = latest.clone();
    changed["body"] =
        serde_json::json!(ticked.replace("## Plan", "## Plan\n\nConcurrent note."));
    changed["version"] = serde_json::json!(6);
    let conflict = r#"{"error":{"code":"conflict","message":"task k7f3 is at version 5; reload it and retry"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            (
                "200 OK",
                serde_json::json!({"task": initial, "links": []}).to_string(),
            ),
            ("409 Conflict", conflict.into()),
            (
                "200 OK",
                serde_json::json!({"task": latest, "links": []}).to_string(),
            ),
            ("200 OK", changed.to_string()),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "tick", "k7f3", "Plan", "2"],
        "",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "k7f3 v6: set body", "")
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    let retry = task_request_json(&requests[3]);
    assert_eq!(retry["version"], 5);
    assert_eq!(retry["patch"]["body"], changed["body"]);
    assert!(
        retry["patch"]["body"]
            .as_str()
            .unwrap()
            .contains("- [ ] example only")
    );

    let tmp = TempDir::new().unwrap();
    let mut task = task_fixture();
    task["body"] = serde_json::json!(body);
    let (socket, server) = fake_server(
        tmp.path(),
        vec![(
            "200 OK",
            serde_json::json!({"task": task, "links": []}).to_string(),
        )],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "tick", "k7f3", "Plan", "9"],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("no checkbox 9 in `## Plan`"), "{err}");
    assert_eq!(server.join().unwrap().len(), 1);
}

/// A git project holding exactly `files`, committed, so that nothing is
/// dirty and every file is one git lists.
fn git_project(files: &[&str]) -> TempDir {
    let tmp = TempDir::new().unwrap();
    for file in files {
        let path = tmp.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "content\n").unwrap();
    }
    git(tmp.path(), &["init", "-q"]);
    git(tmp.path(), &["add", "-A"]);
    git(tmp.path(), &["commit", "-q", "-m", "baseline"]);
    tmp
}

/// A stored task with an id and a scope, at version 3.
fn scoped_task(id: &str, status: &str, scope: &[&str]) -> serde_json::Value {
    let stage = if status == "in-progress" {
        Some("implement")
    } else {
        None
    };
    let mut task = task_at(status, stage, 3, "");
    task["id"] = serde_json::json!(id);
    task["scope"] = serde_json::json!(scope);
    task
}

/// The same task after a start: in progress, owned by `owner`, version 4.
fn started_task(mut task: serde_json::Value, owner: &str) -> serde_json::Value {
    task["status"] = serde_json::json!("in-progress");
    task["stage"] = serde_json::json!("implement");
    task["assignee"] = serde_json::json!(owner);
    task["version"] = serde_json::json!(4);
    task
}

#[test]
fn parallel_tasks_start_side_by_side_and_an_overlap_needs_a_reason() {
    let tmp = git_project(&[
        "src/search.rs",
        "src/x.rs",
        "src/other.rs",
        "docs/a.md",
        "docs/b.md",
    ]);
    let dir = tmp.path();
    let a101 = scoped_task("a101", "ready", &["src/search.rs", "src/x.rs"]);
    let a104 = scoped_task("a104", "ready", &["docs/"]);
    // A glob over a101's files: it overlaps a101 once a101 is in progress.
    let a103 = scoped_task("a103", "ready", &["src/*.rs"]);
    let a103_files =
        files_reply("a103", &["src/other.rs", "src/search.rs", "src/x.rs"]);
    // The server's `overlap_refusal` (crates/server/src/task/surreal.rs),
    // word for word: each task with the files it shares.
    let refusal = r#"{"error":{"code":"invalid_request","message":"the task's files overlap tasks in progress: a101 (src/search.rs, src/x.rs); start again with --overlap \"<reason>\" to record why"}}"#;
    // The socket lives outside the repository, so nothing is dirty there.
    let sockets = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        sockets.path(),
        vec![
            // a101 starts: its files are synced, then the move goes out.
            ("200 OK", task_view(a101.clone())),
            (
                "200 OK",
                files_reply("a101", &["src/search.rs", "src/x.rs"]),
            ),
            (
                "200 OK",
                task_move_reply(started_task(a101.clone(), "worker-1"), "ready"),
            ),
            // a104 plans other files: it starts while a101 runs.
            ("200 OK", task_view(a104.clone())),
            ("200 OK", files_reply("a104", &["docs/a.md", "docs/b.md"])),
            (
                "200 OK",
                task_move_reply(started_task(a104.clone(), "worker-2"), "ready"),
            ),
            // a103 overlaps a101: refused without a reason.
            ("200 OK", task_view(a103.clone())),
            ("200 OK", a103_files.clone()),
            ("422 Unprocessable Entity", refusal.into()),
            // With a reason, it starts.
            ("200 OK", task_view(a103.clone())),
            ("200 OK", a103_files),
            (
                "200 OK",
                task_move_reply(started_task(a103.clone(), "worker-3"), "ready"),
            ),
        ],
    );
    let run = |args: &[&str], agent: &str| {
        msg_with_env(dir, &socket, args, "", &[("SPECDEV_AGENT", agent)])
    };

    let (out, err, code) = run(&["task", "advance", "a101"], "worker-1");
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "a101 v4: ready → in-progress/implement", "")
    );
    let (out, err, code) = run(&["task", "advance", "a104"], "worker-2");
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "a104 v4: ready → in-progress/implement", "")
    );

    // The server's refusal is the command's error, word for word.
    let (out, err, code) = run(&["task", "advance", "a103"], "worker-3");
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        "error: specdev-server: the task's files overlap tasks in progress: a101 (src/search.rs, src/x.rs); start again with --overlap \"<reason>\" to record why (invalid_request)\n"
    );
    let (out, err, code) = run(
        &[
            "task",
            "advance",
            "a103",
            "--overlap",
            "The edits do not meet",
        ],
        "worker-3",
    );
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "a103 v4: ready → in-progress/implement", "")
    );

    // An empty reason is refused before the server is contacted.
    let (out, err, code) = run_with_socket(
        dir,
        &dir.join("no-server.sock"),
        &["task", "advance", "a103", "--overlap", " "],
        "",
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err, "error: --overlap must not be empty\n");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 12, "{requests:#?}");
    let request = |index: usize| task_request_parts(&requests[index]);
    for (index, agent) in [
        (0, "worker-1"),
        (3, "worker-2"),
        (6, "worker-3"),
        (9, "worker-3"),
    ] {
        assert!(
            requests[index..index + 3]
                .iter()
                .all(|r| r.contains(&format!("\r\nspecdev-agent: {agent}\r\n"))),
            "{agent}"
        );
    }
    for (index, id) in [(0, "a101"), (3, "a104"), (6, "a103"), (9, "a103")] {
        assert_eq!(request(index).0, format!("GET /tasks/{id} HTTP/1.1"));
        assert_eq!(
            request(index + 2).0,
            format!("POST /tasks/{id}/move HTTP/1.1")
        );
    }
    assert_eq!(
        request(1),
        (
            "POST /tasks/a101/files HTTP/1.1".to_string(),
            serde_json::json!({"files": ["src/search.rs", "src/x.rs"]})
        )
    );
    assert_eq!(
        request(4),
        (
            "POST /tasks/a104/files HTTP/1.1".to_string(),
            serde_json::json!({"files": ["docs/a.md", "docs/b.md"]})
        )
    );
    for index in [7, 10] {
        assert_eq!(
            request(index),
            (
                "POST /tasks/a103/files HTTP/1.1".to_string(),
                serde_json::json!({"files": ["src/other.rs", "src/search.rs", "src/x.rs"]})
            )
        );
    }
    // Every start carries the project's limit (0 = unlimited); only the
    // start with a reason carries the reason.
    let start = serde_json::json!({
        "version": 3,
        "status": "in-progress",
        "stage": "implement",
        "max_in_progress": 0
    });
    for index in [2, 5, 8] {
        assert_eq!(request(index).1, start);
    }
    let mut with_reason = start.clone();
    with_reason["overlap_reason"] = serde_json::json!("The edits do not meet");
    assert_eq!(request(11).1, with_reason);
}

#[test]
fn task_start_sends_the_configured_limit_and_passes_a_refusal_through() {
    let tmp = TempDir::new().unwrap();
    fs::write(
        tmp.path().join("specdev.toml"),
        "[pipeline]\nmax_in_progress = 1\n",
    )
    .unwrap();
    // The server's `check_start` wording, once one task holds the only slot.
    let refusal = r#"{"error":{"code":"invalid_request","message":"1 task in progress; [pipeline] max_in_progress is 1 (0 = unlimited)"}}"#;
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            ("200 OK", task_view(scoped_task("k7f3", "ready", &[]))),
            ("200 OK", files_reply("k7f3", &[])),
            ("422 Unprocessable Entity", refusal.into()),
        ],
    );
    let (out, err, code) =
        run_with_socket(tmp.path(), &socket, &["task", "advance", "k7f3"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        "error: specdev-server: 1 task in progress; [pipeline] max_in_progress is 1 (0 = unlimited) (invalid_request)\n"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3, "{requests:#?}");
    assert_eq!(
        task_request_json(&requests[2]),
        serde_json::json!({
            "version": 3,
            "status": "in-progress",
            "stage": "implement",
            "max_in_progress": 1
        })
    );
}

/// A reason only means something with a start. On any other move it is
/// dropped, and said so rather than silently.
#[test]
fn task_overlap_on_a_move_that_is_not_a_start_is_not_sent() {
    let tmp = TempDir::new().unwrap();
    let verify = task_at("in-progress", Some("verify"), 4, "");
    let (socket, server) = fake_server(
        tmp.path(),
        vec![
            (
                "200 OK",
                task_view(task_at("in-progress", Some("implement"), 3, "")),
            ),
            ("200 OK", task_move_reply(verify, "in-progress/implement")),
        ],
    );
    let (out, err, code) = run_with_socket(
        tmp.path(),
        &socket,
        &["task", "advance", "k7f3", "--overlap", "too late"],
        "",
    );
    assert_eq!(
        (code, out.trim()),
        (0, "k7f3 v4: in-progress/implement → in-progress/verify"),
        "{err}"
    );
    assert_eq!(
        err,
        "warning: --overlap goes with a start (ready → in-progress); `k7f3` is `in-progress/implement`, so the reason was not sent\n"
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "{requests:#?}");
    assert_eq!(
        task_request_json(&requests[1]),
        serde_json::json!({"version": 3, "status": "in-progress", "stage": "verify"})
    );
}

#[test]
fn task_conflicts_syncs_open_tasks_then_lists_the_pairs() {
    let tmp = git_project(&["docs/shared.md", "docs/a.md", "src/a.rs"]);
    let dir = tmp.path();
    let running = scoped_task("a100", "in-progress", &["docs/"]);
    // The fixture's slug, `ship-task-cli`, names this task too.
    let ready = scoped_task("a101", "ready", &["docs/shared.md"]);
    let closed = scoped_task("a106", "done", &["src/a.rs"]);
    let list = serde_json::json!({"tasks": [running, ready, closed]}).to_string();
    let pair = serde_json::json!({
        "conflicts": [{"a": "a100", "b": "a101", "paths": ["docs/shared.md"]}]
    })
    .to_string();
    // Every command reads the list, syncs each open task (a done task is
    // skipped), then asks for the pairs.
    let script = |pairs: &str| {
        vec![
            ("200 OK", list.clone()),
            (
                "200 OK",
                files_reply("a100", &["docs/a.md", "docs/shared.md"]),
            ),
            ("200 OK", files_reply("a101", &["docs/shared.md"])),
            ("200 OK", pairs.to_string()),
        ]
    };
    let mut replies = script(&pair);
    replies.extend(script(&pair));
    replies.extend(script(r#"{"conflicts":[]}"#));
    replies.extend(script(&pair));
    // A sync the store refuses is a warning: the stored set is read back and
    // the pairs are still listed.
    let down = r#"{"error":{"code":"store","message":"store is down"}}"#;
    replies.extend([
        ("200 OK", list.clone()),
        (
            "200 OK",
            files_reply("a100", &["docs/a.md", "docs/shared.md"]),
        ),
        ("502 Bad Gateway", down.into()),
        ("200 OK", files_reply("a101", &["docs/shared.md"])),
        ("200 OK", pair.clone()),
    ]);
    let sockets = TempDir::new().unwrap();
    let (socket, server) = fake_server(sockets.path(), replies);
    let run = |args: &[&str]| run_with_socket(dir, &socket, args, "");

    let (out, err, code) = run(&["task", "conflicts"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "a100 ↔ a101: docs/shared.md", "")
    );
    let (out, err, code) = run(&["task", "conflicts", "ship-task-cli"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (0, "a100 ↔ a101: docs/shared.md", "")
    );
    let (out, err, code) = run(&["task", "conflicts", "a100"]);
    assert_eq!((code, out.trim(), err.as_str()), (0, "no conflicts", ""));

    let (out, err, code) = run(&["task", "conflicts", "--format", "json"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(),
        serde_json::from_str::<serde_json::Value>(&pair).unwrap()
    );
    let (out, err, code) = run(&["task", "conflicts"]);
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "a100 ↔ a101: docs/shared.md",
            "warning: files of `a101` not synced: specdev-server: store is down (store)\n"
        )
    );

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 21, "{requests:#?}");
    let head = |index: usize| task_request_parts(&requests[index]).0;
    for base in [0, 4, 8, 12, 16] {
        assert_eq!(head(base), "GET /tasks HTTP/1.1");
        assert_eq!(head(base + 1), "POST /tasks/a100/files HTTP/1.1");
        assert_eq!(head(base + 2), "POST /tasks/a101/files HTTP/1.1");
    }
    assert_eq!(head(3), "GET /tasks/conflicts HTTP/1.1");
    assert_eq!(head(7), "GET /tasks/conflicts?task=ship-task-cli HTTP/1.1");
    assert_eq!(head(11), "GET /tasks/conflicts?task=a100 HTTP/1.1");
    assert_eq!(head(15), "GET /tasks/conflicts HTTP/1.1");
    assert_eq!(head(19), "GET /tasks/a101/files HTTP/1.1");
    assert_eq!(head(20), "GET /tasks/conflicts HTTP/1.1");
    assert_eq!(
        task_request_json(&requests[1]),
        serde_json::json!({"files": ["docs/a.md", "docs/shared.md"]})
    );

    // Without a git repository nothing can be synced: one warning however
    // many tasks there are, and the pairs come from the stored sets.
    let bare = TempDir::new().unwrap();
    let sockets = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        sockets.path(),
        vec![
            ("200 OK", list.clone()),
            ("200 OK", files_reply("a100", &["docs/a.md"])),
            ("200 OK", files_reply("a101", &["docs/shared.md"])),
            ("200 OK", pair.clone()),
        ],
    );
    let (out, err, code) =
        run_with_socket(bare.path(), &socket, &["task", "conflicts"], "");
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "a100 ↔ a101: docs/shared.md",
            "warning: task files not synced: not inside a git work tree\n"
        )
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4, "{requests:#?}");
    let heads: Vec<String> = requests
        .iter()
        .map(|request| task_request_parts(request).0)
        .collect();
    assert_eq!(
        heads,
        [
            "GET /tasks HTTP/1.1",
            "GET /tasks/a100/files HTTP/1.1",
            "GET /tasks/a101/files HTTP/1.1",
            "GET /tasks/conflicts HTTP/1.1",
        ]
    );
}

#[test]
fn task_next_groups_the_ready_tasks_by_shared_files() {
    let tmp = git_project(&[
        "src/a.rs",
        "src/search.rs",
        "src/common.rs",
        "docs/x.md",
        "docs/y.md",
        "docs/z.md",
    ]);
    let dir = tmp.path();
    let mut running = scoped_task("a100", "in-progress", &["src/common.rs"]);
    running["assignee"] = serde_json::json!("worker-1");
    let a101 = scoped_task("a101", "ready", &["src/a.rs", "src/search.rs"]);
    let a102 = scoped_task("a102", "ready", &["docs/x.md"]);
    let a103 = scoped_task("a103", "ready", &["src/search.rs"]);
    let a104 = scoped_task("a104", "ready", &["docs/"]);
    let draft = scoped_task("a105", "draft", &["docs/z.md"]);
    let a106 = scoped_task("a106", "ready", &["src/common.rs"]);
    let closed = scoped_task("a107", "done", &["src/"]);
    let list = serde_json::json!({
        "tasks": [running, a101, a102, a103, a104, draft, a106, closed]
    })
    .to_string();
    let links = |id: &str, to: Option<&str>| {
        serde_json::json!({
            "task": {"id": id},
            "links": to.map_or_else(|| serde_json::json!([]), |to| {
                serde_json::json!([{"from": id, "to": to, "kind": "depends"}])
            }),
        })
        .to_string()
    };
    // One run: the list, each ready task's links (list order), then a sync
    // per open task (list order; the done task is skipped).
    let script = || {
        vec![
            ("200 OK", list.clone()),
            ("200 OK", links("a101", Some("a107"))),
            ("200 OK", links("a102", Some("a105"))),
            ("200 OK", links("a103", None)),
            ("200 OK", links("a104", None)),
            ("200 OK", links("a106", None)),
            ("200 OK", files_reply("a100", &["src/common.rs"])),
            (
                "200 OK",
                files_reply("a101", &["src/a.rs", "src/search.rs"]),
            ),
            ("200 OK", files_reply("a102", &["docs/x.md"])),
            ("200 OK", files_reply("a103", &["src/search.rs"])),
            (
                "200 OK",
                files_reply("a104", &["docs/x.md", "docs/y.md", "docs/z.md"]),
            ),
            ("200 OK", files_reply("a105", &["docs/z.md"])),
            ("200 OK", files_reply("a106", &["src/common.rs"])),
        ]
    };
    let sockets = TempDir::new().unwrap();
    let (socket, server) = fake_server(sockets.path(), script());
    let (out, err, code) = run_with_socket(dir, &socket, &["task", "next"], "");
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "in progress: a100 (worker-1)\n\
             can start together: a101, a104\n\
             after them: a103 (shares src/search.rs with a101)\n\
             a102 waits for a105\n\
             a106 shares src/common.rs with a100 (in progress)",
            ""
        )
    );

    // A limit of one is already used by a100: everything else waits for it.
    fs::write(
        dir.join("specdev.toml"),
        "[pipeline]\nmax_in_progress = 1\n",
    )
    .unwrap();
    let sockets = TempDir::new().unwrap();
    let (socket, limited) = fake_server(sockets.path(), script());
    let (out, err, code) = run_with_socket(dir, &socket, &["task", "next"], "");
    assert_eq!(
        (code, out.trim(), err.as_str()),
        (
            0,
            "in progress: a100 (worker-1)\n\
             after them: a101 (max_in_progress is 1), a103 (max_in_progress is 1), a104 (max_in_progress is 1)\n\
             a102 waits for a105\n\
             a106 shares src/common.rs with a100 (in progress)",
            ""
        )
    );

    // Structured output carries the same plan, each task a short record.
    fs::remove_file(dir.join("specdev.toml")).unwrap();
    let sockets = TempDir::new().unwrap();
    let mut replies = script();
    replies.extend(script());
    let (socket, structured) = fake_server(sockets.path(), replies);
    let (out, err, code) =
        run_with_socket(dir, &socket, &["task", "next", "--format", "json"], "");
    assert_eq!(code, 0, "{err}");
    let json = serde_json::from_str::<serde_json::Value>(out.trim()).unwrap();
    assert_eq!(
        json["in_progress"],
        serde_json::json!([{"id": "a100", "owner": "worker-1"}])
    );
    let ids = |key: &str| -> Vec<serde_json::Value> {
        json[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].clone())
            .collect()
    };
    assert_eq!(
        ids("can_start"),
        [serde_json::json!("a101"), serde_json::json!("a104")]
    );
    assert_eq!(
        json["can_start"][0],
        serde_json::json!({
            "id": "a101",
            "slug": "ship-task-cli",
            "title": "Ship task commands",
            "priority": "p1"
        })
    );
    assert_eq!(json["after"][0]["id"], "a103");
    assert_eq!(
        json["after"][0]["because"],
        "shares src/search.rs with a101"
    );
    assert_eq!(json["waits"][0]["id"], "a102");
    assert_eq!(json["waits"][0]["waits_for"], serde_json::json!(["a105"]));
    assert_eq!(json["overlaps"][0]["id"], "a106");
    assert_eq!(json["overlaps"][0]["shares"], "src/common.rs");
    assert_eq!(json["overlaps"][0]["with"], "a100");
    let (out, err, code) =
        run_with_socket(dir, &socket, &["task", "next", "--format", "toon"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("a101") && out.contains("a104"), "{out}");

    // One run per scripted round; the structured server saw two.
    for (handle, runs) in [(server, 1), (limited, 1), (structured, 2)] {
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 13 * runs, "{requests:#?}");
        let head = |index: usize| task_request_parts(&requests[index]).0;
        assert_eq!(head(0), "GET /tasks HTTP/1.1");
        for (index, id) in [
            (1, "a101"),
            (2, "a102"),
            (3, "a103"),
            (4, "a104"),
            (5, "a106"),
        ] {
            assert_eq!(head(index), format!("GET /tasks/{id}?fields=id HTTP/1.1"));
        }
        for (index, id) in [
            (6, "a100"),
            (7, "a101"),
            (8, "a102"),
            (9, "a103"),
            (10, "a104"),
            (11, "a105"),
            (12, "a106"),
        ] {
            assert_eq!(head(index), format!("POST /tasks/{id}/files HTTP/1.1"));
        }
        assert_eq!(
            task_request_json(&requests[7]),
            serde_json::json!({"files": ["src/a.rs", "src/search.rs"]})
        );
        assert_eq!(
            task_request_json(&requests[10]),
            serde_json::json!({"files": ["docs/x.md", "docs/y.md", "docs/z.md"]})
        );
    }
}

#[test]
fn check_names_every_active_task_and_can_guard_one_task() {
    let tmp = init_tmp();
    let dir = tmp.path();
    fs::create_dir(dir.join("src")).unwrap();
    for file in ["src/owned.rs", "src/other.rs"] {
        fs::write(dir.join(file), "content\n").unwrap();
    }
    git(dir, &["init", "-q"]);
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "baseline"]);
    let first = scoped_task("a100", "in-progress", &["src/owned.rs"]);
    let mut second = scoped_task("b200", "in-progress", &["src/other.rs"]);
    second["slug"] = serde_json::json!("second-task");
    let list = serde_json::json!({"tasks": [first, second]}).to_string();
    // Every `check` reads the task list once. The socket lives outside the
    // repository, so git doesn't report it as a change.
    let sockets = TempDir::new().unwrap();
    let (socket, server) = fake_server(
        sockets.path(),
        vec![
            ("200 OK", list.clone()),
            ("200 OK", list.clone()),
            ("200 OK", list.clone()),
            ("200 OK", list),
        ],
    );

    fs::write(dir.join("src/owned.rs"), "edited\n").unwrap();
    fs::write(dir.join("src/other.rs"), "edited\n").unwrap();
    fs::write(dir.join("src/stray.rs"), "stray\n").unwrap();

    // Both tasks are in progress: a path in either scope is fine, and the
    // stray path is reported against both of them.
    let (out, err, code) = run_with_socket(dir, &socket, &["check"], "");
    assert_eq!(code, 0, "warnings do not fail: {err}");
    assert!(!out.contains("src/owned.rs"), "{out}");
    assert!(!out.contains("src/other.rs"), "{out}");
    assert!(
        out.contains(
            "src/stray.rs: warning[out-of-scope]: changed but not in the scope of any active task (`a100`, `b200`); if one of them needs it: `specdev task scope <id> add src/stray.rs --reason \"...\"`"
        ),
        "{out}"
    );

    // Only b200 guards: a100's file is out of scope for it, and named as
    // a100's, so the change can go where it belongs.
    let (out, err, code) =
        run_with_socket(dir, &socket, &["check", "--task", "b200"], "");
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains(
            "src/owned.rs: warning[out-of-scope]: changed but not in the scope of `b200`; in scope of `a100` (in-progress); if the task needs it: `specdev task scope b200 add src/owned.rs --reason \"...\"`"
        ),
        "{out}"
    );
    assert!(!out.contains("src/other.rs:"), "{out}");
    assert!(out.contains("task scope b200 add src/stray.rs"), "{out}");

    // A task that isn't there is refused, not silently skipped.
    let (out, err, code) =
        run_with_socket(dir, &socket, &["check", "--task", "zz99"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(
        err,
        "error: no task `zz99` in the store; --task takes a task id or slug\n"
    );

    // The slug names the task too.
    let (out, err, code) =
        run_with_socket(dir, &socket, &["check", "--task", "second-task"], "");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("scope of `b200`"), "{out}");

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4, "{requests:#?}");
    assert!(
        requests
            .iter()
            .all(|request| request.starts_with("GET /tasks HTTP/1.1\r\n"))
    );
}

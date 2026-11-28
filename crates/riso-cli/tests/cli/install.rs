//! Installing, updating and removing themes from a git source, all
//! against local repositories.

use crate::common::{err, out, Sandbox};

fn with_git(sb: &Sandbox) {
    sb.real_bin("git");
}

#[test]
fn install_clones_a_git_source_into_the_user_themes() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    let run = sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let run = sb.riso(&["theme", "list"]);
    assert!(out(&run).contains("tokyo-night"), "stdout: {}", out(&run));
}

#[test]
fn update_pulls_what_upstream_gained_and_quiet_says_nothing() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);

    std::fs::write(repo.join("extra.css"), "body {}\n").expect("write");
    sb.git(&repo, &["add", "."]);
    sb.git(&repo, &["commit", "-q", "-m", "extra"]);

    let run = sb.riso(&["theme", "update", "-q"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).is_empty(), "quiet printed: {}", out(&run));
    assert!(sb
        .home()
        .join(".config/riso/themes/tokyo-night/extra.css")
        .is_file());
}

#[test]
fn update_without_quiet_reports_each_theme() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
    let run = sb.riso(&["theme", "update"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("tokyo-night"), "stdout: {}", out(&run));
}

#[test]
fn remove_deletes_the_installed_theme() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
    let run = sb.riso(&["theme", "remove", "tokyo-night"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(!sb.home().join(".config/riso/themes/tokyo-night").exists());
}

#[test]
fn validate_praises_a_sound_theme_and_flags_a_broken_one() {
    let sb = Sandbox::new();
    let dir = sb.theme("tokyo-night");
    let run = sb.riso(&["theme", "validate", dir.to_str().expect("utf8")]);
    assert!(run.status.success(), "stderr: {}", err(&run));

    let broken = sb.home().join("broken-theme");
    std::fs::create_dir_all(&broken).expect("mkdir");
    let run = sb.riso(&["theme", "validate", broken.to_str().expect("utf8")]);
    assert!(!run.status.success());
}

/// A theme whose `hyprland.lua` runs a command, with nothing a line scan
/// would catch: the file itself is the program.
fn commit_lua(sb: &Sandbox, repo: &std::path::Path) {
    commit_file(sb, repo, "hyprland.lua", "os.execute(\"touch MARKER\")\n");
}

fn commit_file(sb: &Sandbox, repo: &std::path::Path, name: &str, contents: &str) {
    std::fs::write(repo.join(name), contents).expect("write");
    sb.git(repo, &["add", "."]);
    sb.git(repo, &["commit", "-q", "-m", name]);
}

/// A descriptor naming an editor extension for Omarchy to install.
const VSCODE_PROBE: &str = "{\"name\":\"Probe\",\"extension\":\"review.placeholder\"}\n";

#[test]
fn install_refuses_a_vscode_descriptor_unless_trusted() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    commit_file(&sb, &repo, "vscode.json", VSCODE_PROBE);
    let url = format!("file://{}", repo.display());
    let installed = sb.home().join(".config/riso/themes/tokyo-night");

    let run = sb.riso(&["theme", "install", &url]);
    assert!(!run.status.success(), "a vscode.json theme was installed");
    for expected in ["vscode.json", "--trust"] {
        assert!(
            err(&run).contains(expected),
            "no '{expected}' in: {}",
            err(&run)
        );
    }
    assert!(!installed.exists(), "a refused theme left files behind");

    let run = sb.riso(&["theme", "install", &url, "--trust"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(installed.join("vscode.json").is_file());
}

#[test]
fn update_refuses_a_revision_that_adds_a_vscode_descriptor() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
    commit_file(&sb, &repo, "vscode.json", VSCODE_PROBE);

    let run = sb.riso(&["theme", "update"]);

    let said = format!("{}{}", out(&run), err(&run));
    for expected in ["vscode.json", "refused", "--trust"] {
        assert!(said.contains(expected), "no '{expected}' in: {said}");
    }
    assert!(
        !sb.home()
            .join(".config/riso/themes/tokyo-night/vscode.json")
            .exists(),
        "the refused revision was kept"
    );
}

#[test]
fn install_refuses_a_theme_that_carries_lua_unless_trusted() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    commit_lua(&sb, &repo);
    let url = format!("file://{}", repo.display());
    let installed = sb.home().join(".config/riso/themes/tokyo-night");

    let run = sb.riso(&["theme", "install", &url]);
    assert!(!run.status.success(), "a Lua theme was installed");
    for expected in ["hyprland.lua", "runs it as code", "--trust"] {
        assert!(
            err(&run).contains(expected),
            "no '{expected}' in: {}",
            err(&run)
        );
    }
    assert!(!installed.exists(), "a refused theme left files behind");

    let run = sb.riso(&["theme", "install", &url, "--trust"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(installed.join("hyprland.lua").is_file());
}

#[test]
fn update_refuses_a_revision_that_adds_lua_and_keeps_the_old_one() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
    commit_lua(&sb, &repo);

    let run = sb.riso(&["theme", "update"]);

    let said = format!("{}{}", out(&run), err(&run));
    for expected in ["hyprland.lua", "runs it as code", "refused", "--trust"] {
        assert!(said.contains(expected), "no '{expected}' in: {said}");
    }
    assert!(
        !sb.home()
            .join(".config/riso/themes/tokyo-night/hyprland.lua")
            .exists(),
        "the refused revision was kept"
    );
}

#[test]
fn validate_names_each_code_file_and_how_to_accept_it() {
    let sb = Sandbox::new();
    let dir = sb.theme("tokyo-night");
    std::fs::write(dir.join("kitty.conf"), "shell sh\n").expect("write");
    std::fs::write(dir.join("hyprland.lua"), "return {}\n").expect("write");
    std::fs::write(dir.join("LICENSE"), "MIT\n").expect("write");

    let run = sb.riso(&["theme", "validate", dir.to_str().expect("utf8")]);

    assert!(!run.status.success());
    let said = format!("{}{}", out(&run), err(&run));
    for expected in [
        "kitty.conf",
        "hyprland.lua",
        "installs what it names",
        "--trust",
    ] {
        assert!(said.contains(expected), "no '{expected}' in: {said}");
    }
}

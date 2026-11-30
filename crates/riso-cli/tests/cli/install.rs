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

    std::fs::create_dir_all(repo.join("backgrounds")).expect("mkdir");
    std::fs::write(repo.join("backgrounds/extra.png"), "png").expect("write");
    sb.git(&repo, &["add", "."]);
    sb.git(&repo, &["commit", "-q", "-m", "extra"]);

    let run = sb.riso(&["theme", "update", "-q"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).is_empty(), "quiet printed: {}", out(&run));
    assert!(sb
        .home()
        .join(".config/riso/themes/tokyo-night/backgrounds/extra.png")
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

fn commit_file(sb: &Sandbox, repo: &std::path::Path, name: &str, contents: &str) {
    let path = repo.join(name);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, contents).expect("write");
    sb.git(repo, &["add", "."]);
    sb.git(repo, &["commit", "-q", "-m", name]);
}

/// Files outside what a theme may carry untrusted, each one a way to make
/// its consumer run something, plus one nobody knows how to read.
const NOT_ALLOWED: &[(&str, &str)] = &[
    (
        "hyprlock.conf",
        "label {\n  text = cmd[update:1000] printf probe\n}\n",
    ),
    ("hyprland.conf", "env = BASH_ENV,/nonexistent/probe\n"),
    ("mako.ini", "on-notify=none\n"),
    ("conf.d/theme.fish", "set -gx PATH /tmp $PATH\n"),
    ("mystery.dat", "?\n"),
    ("hyprland.lua", "os.execute(\"touch MARKER\")\n"),
    (
        "vscode.json",
        "{\"name\":\"Probe\",\"extension\":\"review.placeholder\"}\n",
    ),
];

fn says_all(said: &str, file: &str, words: &[&str]) {
    for expected in std::iter::once(file).chain(words.iter().copied()) {
        assert!(
            said.contains(expected),
            "{file}: no '{expected}' in: {said}"
        );
    }
}

#[test]
fn install_refuses_a_file_outside_the_allowed_ones_unless_trusted() {
    for (file, contents) in NOT_ALLOWED {
        let sb = Sandbox::new();
        with_git(&sb);
        let repo = sb.git_theme_repo("tokyo-night");
        commit_file(&sb, &repo, file, contents);
        let url = format!("file://{}", repo.display());
        let installed = sb.home().join(".config/riso/themes/tokyo-night");

        let run = sb.riso(&["theme", "install", &url]);
        assert!(!run.status.success(), "{file}: the theme was installed");
        says_all(
            &err(&run),
            file,
            &["only --trust admits it", "--trust installs it"],
        );
        assert!(!installed.exists(), "{file}: a refused theme left files");

        let run = sb.riso(&["theme", "install", &url, "--trust"]);
        assert!(run.status.success(), "{file}: {}", err(&run));
        assert!(
            installed.join(file).is_file(),
            "{file}: not kept with --trust"
        );
    }
}

#[test]
fn update_refuses_a_revision_that_adds_one_and_keeps_the_old_one() {
    for (file, contents) in NOT_ALLOWED {
        let sb = Sandbox::new();
        with_git(&sb);
        let repo = sb.git_theme_repo("tokyo-night");
        sb.riso(&["theme", "install", &format!("file://{}", repo.display())]);
        commit_file(&sb, &repo, file, contents);

        let run = sb.riso(&["theme", "update"]);

        says_all(
            &format!("{}{}", out(&run), err(&run)),
            file,
            &["refused", "--trust accepts it"],
        );
        assert!(
            !sb.home()
                .join(".config/riso/themes/tokyo-night")
                .join(file)
                .exists(),
            "{file}: the refused revision was kept"
        );
        let leftovers: Vec<_> = std::fs::read_dir(sb.home().join(".config/riso/themes"))
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(
            leftovers.is_empty(),
            "{file}: staging left behind: {leftovers:?}"
        );
    }
}

#[test]
fn validate_names_each_file_and_how_to_accept_it() {
    let sb = Sandbox::new();
    let dir = sb.theme("tokyo-night");
    std::fs::write(dir.join("LICENSE"), "MIT\n").expect("write");
    for (file, contents) in NOT_ALLOWED {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    let run = sb.riso(&["theme", "validate", dir.to_str().expect("utf8")]);

    assert!(!run.status.success());
    let said = format!("{}{}", out(&run), err(&run));
    for (file, _) in NOT_ALLOWED {
        says_all(&said, file, &["only --trust admits it"]);
    }
    assert!(said.contains("unless given --trust"), "{said}");
}

#[test]
fn update_reports_an_installed_theme_that_needs_trust_and_changes_nothing() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    commit_file(&sb, &repo, "hyprlock.conf", NOT_ALLOWED[0].1);
    let url = format!("file://{}", repo.display());
    let run = sb.riso(&["theme", "install", &url, "--trust"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    // Written by hand, never cloned: held to the same gate.
    let own = sb.home().join(".config/riso/themes/handmade");
    std::fs::create_dir_all(&own).expect("mkdir");
    std::fs::write(own.join("colors.toml"), "background = \"#000000\"\n").expect("write");
    std::fs::write(own.join("kitty.conf"), "shell sh\n").expect("write");

    let run = sb.riso(&["theme", "update"]);

    assert!(
        run.status.success(),
        "a recheck failed the update: {}",
        err(&run)
    );
    let said = format!("{}{}", out(&run), err(&run));
    says_all(&said, "hyprlock.conf", &["tokyo-night", "needs --trust"]);
    says_all(&said, "kitty.conf", &["handmade", "2 need --trust"]);
    let themes = sb.home().join(".config/riso/themes");
    assert!(
        themes.join("tokyo-night/hyprlock.conf").is_file(),
        "removed a file"
    );
    assert!(
        themes.join("handmade/kitty.conf").is_file(),
        "removed a file"
    );

    let run = sb.riso(&["theme", "update", "-o", "json"]);
    let report: serde_json::Value = serde_json::from_str(&out(&run)).expect("json");
    let tokyo = report
        .as_array()
        .expect("array")
        .iter()
        .find(|row| row["theme"] == "tokyo-night")
        .expect("tokyo-night row");
    assert_eq!(
        tokyo["needs_trust"].as_array().map(Vec::len),
        Some(1),
        "{tokyo}"
    );
}

#[test]
fn update_rechecks_an_installed_theme_even_when_its_origin_is_gone() {
    let sb = Sandbox::new();
    with_git(&sb);
    let repo = sb.git_theme_repo("tokyo-night");
    commit_file(&sb, &repo, "hyprlock.conf", NOT_ALLOWED[0].1);
    let run = sb.riso(&[
        "theme",
        "install",
        &format!("file://{}", repo.display()),
        "--trust",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let installed = sb
        .home()
        .join(".config/riso/themes/tokyo-night/hyprlock.conf");
    let before = std::fs::read_to_string(&installed).expect("read");
    std::fs::remove_dir_all(&repo).expect("the origin goes away");

    let run = sb.riso(&["theme", "update", "-o", "json"]);

    assert!(
        !run.status.success(),
        "a failed fetch must still fail the update"
    );
    let report: serde_json::Value = serde_json::from_str(&out(&run)).expect("json");
    let row = &report[0];
    assert_eq!(row["result"], "failed", "{row}");
    let needs = row["needs_trust"].to_string();
    assert!(needs.contains("hyprlock.conf"), "{row}");
    assert_eq!(std::fs::read_to_string(&installed).expect("read"), before);
}

/// A clone in the user themes left the way a pinned install leaves it,
/// with a newer commit waiting at its origin. Returns the clone and the
/// pinned commit.
fn pinned_clone(sb: &Sandbox) -> (std::path::PathBuf, String) {
    let origin = sb.git_theme_repo("pinned");
    let themes = sb.home().join(".config/riso/themes");
    std::fs::create_dir_all(&themes).expect("mkdir");
    let clone = themes.join("pinned");
    let status = std::process::Command::new("git")
        .args(["clone", "--quiet"])
        .arg(&origin)
        .arg(&clone)
        .status()
        .expect("git");
    assert!(status.success());
    let pinned = head(&clone);
    sb.git(&clone, &["checkout", "--quiet", "--detach"]);
    std::fs::write(origin.join("README.md"), "newer\n").expect("write");
    sb.git(&origin, &["add", "."]);
    sb.git(&origin, &["commit", "-q", "-m", "newer"]);
    (clone, pinned)
}

fn head(clone: &std::path::Path) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(clone)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn a_pinned_theme_stays_put_without_a_catalog_entry_for_it() {
    for reachable in [false, true] {
        let sb = Sandbox::new();
        sb.real_bin("git");
        sb.real_bin("curl");
        let (clone, pinned) = pinned_clone(&sb);
        let catalog = if reachable {
            let index = sb.write(
                "mirror/index.json",
                r#"{"themes":[{"name":"other","repo":"https://example.invalid/o.git"}]}"#,
            );
            format!("file://{}", index.display())
        } else {
            "file:///nonexistent/index.json".to_owned()
        };

        let run = sb.riso(&["theme", "update", "pinned", "--catalog", &catalog]);

        assert!(!run.status.success(), "stdout: {}", out(&run));
        assert_eq!(
            head(&clone),
            pinned,
            "reachable={reachable}: the pin was dropped for the origin's tip"
        );
        assert!(
            format!("{}{}", out(&run), err(&run)).contains("pinned"),
            "stdout: {} stderr: {}",
            out(&run),
            err(&run)
        );
    }
}

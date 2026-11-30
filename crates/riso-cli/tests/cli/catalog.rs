//! The catalog index URL: a default every command that reads the catalog
//! lets the command line replace.

use crate::common::{err, out, Sandbox};

const COMMANDS: &[&[&str]] = &[
    &["theme", "install"],
    &["theme", "update"],
    &["config", "check"],
    &["carousel-data", "catalog"],
];

#[test]
fn every_command_that_reads_the_catalog_takes_the_same_option() {
    let sb = Sandbox::new();
    let mut helps = Vec::new();
    for command in COMMANDS {
        let run = sb.riso(&[command, &["--help"][..]].concat());
        assert!(run.status.success(), "stderr: {}", err(&run));
        let help = out(&run);
        // Column padding follows each command's longest flag; the words
        // are what must match.
        let line = help
            .lines()
            .find(|l| l.contains("--catalog <URL>"))
            .unwrap_or_else(|| panic!("{command:?} has no --catalog: {help}"))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        helps.push(line);
    }
    assert!(
        helps.windows(2).all(|pair| pair[0] == pair[1]),
        "the help differs: {helps:#?}"
    );
}

#[test]
fn the_pickers_read_the_catalog_the_option_names() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[{"name":"mirrored","repo":"https://example.invalid/m.git"}]}"#,
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("mirrored"), "stdout: {}", out(&run));
}

#[test]
fn config_check_probes_the_catalog_the_option_names() {
    let sb = Sandbox::new();
    let url = "file:///nonexistent/riso-index.json";

    let run = sb.riso(&["config", "check", "catalog", "--catalog", url, "-o", "json"]);

    assert!(out(&run).contains(url), "stdout: {}", out(&run));
    assert!(
        !out(&run).contains("catalog.riso.re"),
        "stdout: {}",
        out(&run)
    );
}

#[test]
fn a_preview_lands_only_in_the_preview_cache() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let image = sb.write("served/p.png", "png");
    let index = sb.write(
        "mirror/index.json",
        &format!(
            r#"{{"themes":[{{"name":"../outside","repo":"https://example.invalid/m.git","preview":"file://{}"}}]}}"#,
            image.display()
        ),
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    let cache = sb.home().join(".cache/riso");
    assert!(
        !cache.join("outside.png").exists(),
        "a preview was written outside {}",
        cache.join("previews").display()
    );
    assert!(!out(&run).contains("outside"), "stdout: {}", out(&run));
}

#[test]
fn a_catalog_entry_must_point_at_an_https_repository() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    sb.real_bin("git");
    let repo = sb.git_theme_repo("local");
    let index = sb.write(
        "mirror/index.json",
        &format!(
            r#"{{"themes":[{{"name":"local","repo":"file://{}"}}]}}"#,
            repo.display()
        ),
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["theme", "install", "local", "--catalog", &url]);

    assert!(!run.status.success(), "stdout: {}", out(&run));
    assert!(err(&run).contains("https"), "stderr: {}", err(&run));
    assert!(!sb.home().join(".config/riso/themes/local").exists());
}

#[test]
fn the_environment_names_the_catalog_and_the_option_still_wins() {
    let sb = Sandbox::new();
    let from_env = "file:///nonexistent/from-env.json";
    let run = sb.riso_env(
        &["config", "check", "catalog", "-o", "json"],
        "RISO_CATALOG",
        from_env,
    );
    assert!(out(&run).contains(from_env), "stdout: {}", out(&run));

    let from_flag = "file:///nonexistent/from-flag.json";
    let run = sb.riso_env(
        &[
            "config",
            "check",
            "catalog",
            "--catalog",
            from_flag,
            "-o",
            "json",
        ],
        "RISO_CATALOG",
        from_env,
    );
    assert!(out(&run).contains(from_flag), "stdout: {}", out(&run));
}

#[test]
fn the_pickers_offer_only_entries_install_would_take() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[
            {"name":"kept","repo":"https://example.invalid/k.git"},
            {"name":"git@example.invalid:x/y.git","repo":"https://example.invalid/y.git"},
            {"name":"plain","repo":"file:///srv/plain.git"}
        ]}"#,
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    let rows = out(&run);
    assert!(rows.contains("kept"), "stdout: {rows}");
    assert!(!rows.contains("git@"), "stdout: {rows}");
    assert!(!rows.contains("plain"), "stdout: {rows}");
}

#[test]
fn a_pick_installs_only_as_a_catalog_name() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    sb.real_bin("git");
    let repo = sb.git_theme_repo("direct");
    let source = format!("file://{}", repo.display());
    let index = sb.write(
        "mirror/index.json",
        &format!(r#"{{"themes":[{{"name":"{source}","repo":"https://example.invalid/d.git"}}]}}"#),
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&[
        "theme",
        "install",
        "--from-catalog",
        "--catalog",
        &url,
        "--",
        &source,
    ]);

    assert!(!run.status.success(), "stdout: {}", out(&run));
    assert!(
        err(&run).contains("not usable as a directory name"),
        "stderr: {}",
        err(&run)
    );
    assert!(!sb.home().join(".config/riso/themes/direct").exists());
}

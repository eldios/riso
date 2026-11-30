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
fn the_users_curlrc_never_redirects_what_riso_fetches() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    sb.write(".curlrc", "remote-name-all\n");
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[{"name":"mirrored","repo":"https://example.invalid/m.git"}]}"#,
    );
    let url = format!("file://{}", index.display());
    let cwd = sb.home().join("cwd");
    std::fs::create_dir_all(&cwd).expect("mkdir");

    let run = sb.riso_in(&cwd, &["carousel-data", "catalog", "--catalog", &url]);
    let check = sb.riso_in(&cwd, &["config", "check", "catalog", "--catalog", &url]);

    assert!(out(&run).contains("mirrored"), "stdout: {}", out(&run));
    assert!(check.status.success(), "stdout: {}", out(&check));
    let left: Vec<_> = std::fs::read_dir(&cwd).expect("read_dir").collect();
    assert!(
        left.is_empty(),
        "written to the working directory: {left:?}"
    );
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
fn config_check_hands_curl_a_dashed_catalog_as_an_address() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let reachable = sb.write("served/index.json", "{}");
    let config = sb.write(
        "curl-config",
        &format!("url = \"file://{}\"\n", reachable.display()),
    );
    let dashed = format!("-K{}", config.display());

    let option = format!("--catalog={dashed}");
    let run = sb.riso(&["config", "check", "catalog", &option, "-o", "json"]);

    let report: serde_json::Value = serde_json::from_str(&out(&run)).expect("json");
    let check = &report[0];
    assert_eq!(check["detail"], dashed.as_str(), "{report}");
    assert_eq!(
        check["ok"], false,
        "curl read the catalog as an option: {report}"
    );
}

#[test]
fn a_catalog_curl_would_read_as_a_url_list_is_refused() {
    let sb = Sandbox::new();
    sb.real_bin("curl");
    let served = sb.write("served/1.png", "png");
    let list = sb.write("list.txt", &format!("file://{}\n", served.display()));
    let catalog = format!("@{}", list.display());
    let cwd = sb.home().join("cwd");
    std::fs::create_dir_all(&cwd).expect("mkdir");

    let check = sb.riso_in(
        &cwd,
        &[
            "config",
            "check",
            "catalog",
            "--catalog",
            &catalog,
            "-o",
            "json",
        ],
    );
    let data = sb.riso_in(&cwd, &["carousel-data", "catalog", "--catalog", &catalog]);
    let install = sb.riso_in(&cwd, &["theme", "install", "nord", "--catalog", &catalog]);

    let report: serde_json::Value = serde_json::from_str(&out(&check)).expect("json");
    assert_eq!(report[0]["ok"], false, "{report}");
    assert!(out(&data).trim().is_empty(), "stdout: {}", out(&data));
    assert!(!data.status.success());
    assert!(
        err(&data).contains("starts with '@'"),
        "stderr: {}",
        err(&data)
    );
    assert!(
        err(&install).contains("starts with '@'"),
        "stderr: {}",
        err(&install)
    );
    let left: Vec<_> = std::fs::read_dir(&cwd).expect("read_dir").collect();
    assert!(
        left.is_empty(),
        "written to the working directory: {left:?}"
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

/// A curl that serves the index, and for a preview first replaces riso's
/// partial file with what `swap` puts at `$partial`: a link, the way anyone
/// who can write in the cache could, or another download's file.
fn swapping_curl(sb: &Sandbox, swap: &str) {
    use std::os::unix::fs::PermissionsExt;
    for tool in ["cat", "rm", "ln"] {
        sb.real_bin(tool);
    }
    let script = format!(
        r#"#!/bin/sh
for arg; do url=$arg; done
case "$url" in
    file://*) cat "${{url#file://}}"; exit 0 ;;
esac
for partial in "$HOME"/.cache/riso/previews/.*.part-*; do
    rm -f "$partial"
    {swap}
done
output=
previous=
for arg; do
    [ "$previous" = --output ] && output=$arg
    previous=$arg
done
if [ -n "$output" ]; then printf img > "$output"; else printf img; fi
"#
    );
    let curl = sb.write("bin/curl", &script);
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn nord_catalog(sb: &Sandbox) -> String {
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[{"name":"nord","repo":"https://example.invalid/n.git","preview":"https://example.invalid/p.png"}]}"#,
    );
    format!("file://{}", index.display())
}

#[test]
fn a_preview_download_never_writes_through_a_swapped_partial_file() {
    let sb = Sandbox::new();
    swapping_curl(&sb, r#"ln -s "$HOME/outside.png" "$partial""#);
    let outside = sb.write("outside.png", "theirs");
    let url = nord_catalog(&sb);

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    assert_eq!(std::fs::read_to_string(&outside).expect("read"), "theirs");
    let target = sb.home().join(".cache/riso/previews/nord.png");
    assert!(
        std::fs::symlink_metadata(&target).map_or(true, |meta| meta.is_file()),
        "the preview is a link"
    );
    assert!(!out(&run).contains("nord.png"), "stdout: {}", out(&run));
}

#[test]
fn a_preview_another_download_finished_first_is_kept() {
    let sb = Sandbox::new();
    swapping_curl(&sb, r#"printf other > "$partial""#);
    let url = nord_catalog(&sb);

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    let target = sb.home().join(".cache/riso/previews/nord.png");
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "other");
    assert!(out(&run).contains("nord.png"), "stdout: {}", out(&run));
}

#[test]
fn a_downloaded_preview_is_cached_and_shown() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    sb.real_bin("cat");
    let curl = sb.write(
        "bin/curl",
        "#!/bin/sh\nfor arg; do url=$arg; done\n\
         case \"$url\" in file://*) cat \"${url#file://}\"; exit 0 ;; esac\nprintf img\n",
    );
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let index = sb.write(
        "mirror/index.json",
        r#"{"themes":[{"name":"nord","repo":"https://example.invalid/n.git","preview":"https://example.invalid/p.png"}]}"#,
    );
    let url = format!("file://{}", index.display());

    let run = sb.riso(&["carousel-data", "catalog", "--catalog", &url]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    let target = sb.home().join(".cache/riso/previews/nord.png");
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "img");
    assert!(
        out(&run).contains(&target.display().to_string()),
        "stdout: {}",
        out(&run)
    );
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

//! Noctalia as the running shell: the palette link wiring and the IPC
//! pokes every apply sends.

use crate::common::{err, out, Sandbox};

/// What a running Noctalia replies to every command it applies.
const NOCTALIA_OK: &str = "echo ok\n";

#[test]
fn theme_set_tells_noctalia_to_re_read_the_palette() {
    let sb = Sandbox::new();
    sb.logging_bin("noctalia");
    sb.fake_bin("hyprctl");
    sb.theme("tokyo-night");
    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "hyprland"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(
        sb.calls("noctalia")
            .contains("msg color-scheme-set custom riso"),
        "calls: {}",
        sb.calls("noctalia")
    );
}

#[test]
fn backgrounds_set_hands_noctalia_the_wallpaper() {
    let sb = Sandbox::new();
    sb.logging_bin("noctalia");
    sb.fake_bin("hyprctl");
    sb.theme("tokyo-night");
    sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    let image = sb.write("wall.png", "png");
    let run = sb.riso(&["backgrounds", "set", image.to_str().expect("utf8")]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(calls.contains("msg wallpaper-set"), "calls: {calls}");
    assert!(calls.contains("wall.png"), "calls: {calls}");
}

#[test]
fn backgrounds_mode_hands_noctalia_its_fill_mode() {
    let sb = Sandbox::new();
    sb.logging_bin_then("noctalia", NOCTALIA_OK);
    let run = sb.riso(&["backgrounds", "mode", "tile"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(
        calls.contains(r#"msg config-set wallpaper.fill_mode "repeat""#),
        "calls: {calls}"
    );
}

#[test]
fn a_mode_set_without_reload_reaches_noctalia_with_the_next_wallpaper_once() {
    let sb = Sandbox::new();
    sb.logging_bin_then("noctalia", NOCTALIA_OK);
    sb.theme("tokyo-night");
    sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    let image = sb.write("wall.png", "png");
    let image = image.to_str().expect("utf8");

    let run = sb.riso(&["backgrounds", "mode", "tile", "--no-reload"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert_eq!(sb.calls("noctalia"), "");

    let run = sb.riso(&["backgrounds", "set", image]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(
        calls.contains(r#"msg config-set wallpaper.fill_mode "repeat""#),
        "calls: {calls}"
    );

    // Delivered: the next wallpaper leaves Noctalia's own mode alone.
    std::fs::remove_file(sb.home().join("calls-noctalia.log")).expect("rm");
    let run = sb.riso(&["backgrounds", "set", image]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(!calls.contains("config-set"), "calls: {calls}");
}

#[test]
fn theme_set_hands_noctalia_a_mode_still_pending() {
    let sb = Sandbox::new();
    sb.logging_bin_then(
        "noctalia",
        "echo 'error: noctalia is not running' >&2\nexit 1\n",
    );
    sb.theme("tokyo-night");
    sb.write(
        ".local/share/riso/themes/tokyo-night/backgrounds/1.png",
        "png",
    );

    let run = sb.riso(&["backgrounds", "mode", "stretch"]);
    assert!(run.status.success(), "absent is no error: {}", err(&run));

    sb.logging_bin_then("noctalia", NOCTALIA_OK);
    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(
        calls.contains(r#"msg config-set wallpaper.fill_mode "stretch""#),
        "calls: {calls}"
    );
}

#[test]
fn a_mode_noctalia_never_confirmed_is_retried_with_the_next_wallpaper() {
    let sb = Sandbox::new();
    sb.logging_bin("noctalia");
    sb.theme("tokyo-night");
    sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    let image = sb.write("wall.png", "png");
    let image = image.to_str().expect("utf8");

    // Exit 0 with no reply: the instance closed before answering.
    let run = sb.riso(&["backgrounds", "mode", "stretch"]);
    assert!(!run.status.success());
    assert!(err(&run).contains("not confirmed"), "stderr: {}", err(&run));

    sb.logging_bin_then("noctalia", NOCTALIA_OK);
    std::fs::remove_file(sb.home().join("calls-noctalia.log")).expect("rm");
    let run = sb.riso(&["backgrounds", "set", image]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let calls = sb.calls("noctalia");
    assert!(
        calls.contains(r#"msg config-set wallpaper.fill_mode "stretch""#),
        "calls: {calls}"
    );
}

#[test]
fn a_running_noctalia_refusing_the_mode_is_an_error() {
    let sb = Sandbox::new();
    sb.logging_bin_then("noctalia", "echo 'error: unknown key'\nexit 1\n");
    let run = sb.riso(&["backgrounds", "mode", "stretch"]);
    assert!(!run.status.success());
    assert!(
        err(&run).contains("error: unknown key"),
        "stderr: {}",
        err(&run)
    );
    assert_eq!(
        sb.riso(&["backgrounds", "mode"]).stdout,
        b"stretch\n",
        "the mode is recorded all the same"
    );
}

#[test]
fn wire_links_the_palette_and_restore_unlinks_it() {
    let sb = Sandbox::new();
    sb.fake_bin("noctalia");
    let run = sb.riso(&["config", "wire", "noctalia", "--yes"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("1 wired"), "stdout: {}", out(&run));

    let link = sb.home().join(".config/noctalia/palettes/riso.json");
    let target = std::fs::read_link(&link).expect("symlink");
    assert!(
        target.ends_with(".local/state/riso/current/theme/noctalia.json"),
        "target: {}",
        target.display()
    );

    let run = sb.riso(&["config", "check", "noctalia"]);
    assert!(run.status.success(), "stdout: {}", out(&run));

    let run = sb.riso(&["restore"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(
        std::fs::symlink_metadata(&link).is_err(),
        "link survived restore"
    );
}

#[test]
fn an_unwired_palette_check_hands_out_the_ln_line() {
    let sb = Sandbox::new();
    sb.fake_bin("noctalia");
    let run = sb.riso(&["config", "check", "noctalia"]);
    assert!(!run.status.success());
    let text = out(&run);
    assert!(text.contains("ln -sfn"), "stdout: {text}");
    assert!(text.contains("noctalia.json"), "stdout: {text}");
}

#[test]
fn a_declarative_system_shows_the_link_without_creating_it() {
    let sb = Sandbox::new();
    sb.fake_bin("noctalia");
    let run = sb.riso_env(
        &["config", "wire", "noctalia", "--yes"],
        "RISO_DECLARATIVE",
        "1",
    );
    assert!(run.status.success());
    assert!(out(&run).contains("ln -sfn"), "stdout: {}", out(&run));
    assert!(
        std::fs::symlink_metadata(sb.home().join(".config/noctalia/palettes/riso.json")).is_err()
    );
}

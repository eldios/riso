//! Wallpapers through the CLI: set, get, mode, and the rotation link.

use crate::common::{err, out, Sandbox};

fn theme_with_backgrounds(sb: &Sandbox) {
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-first.png"), b"png").expect("write");
    std::fs::write(dir.join("2-second.png"), b"png").expect("write");
    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
}

#[test]
fn set_points_the_current_link_at_the_image() {
    let sb = Sandbox::new();
    theme_with_backgrounds(&sb);
    let image = sb.write("wall.png", "png");
    let run = sb.riso(&[
        "backgrounds",
        "set",
        image.to_str().expect("utf8"),
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let target = std::fs::read_link(sb.state().join("current/background")).expect("link");
    assert_eq!(target, image);
}

#[test]
fn next_advances_through_the_theme_backgrounds() {
    let sb = Sandbox::new();
    theme_with_backgrounds(&sb);
    let first = std::fs::read_link(sb.state().join("current/background")).expect("link");
    let run = sb.riso(&["backgrounds", "next", "--no-reload"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let second = std::fs::read_link(sb.state().join("current/background")).expect("link");
    assert_ne!(first, second, "next should move the link");
}

#[test]
fn mode_roundtrips_and_get_reports_both() {
    let sb = Sandbox::new();
    theme_with_backgrounds(&sb);
    let run = sb.riso(&["backgrounds", "mode", "fit"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let run = sb.riso(&["backgrounds", "get"]);
    assert!(run.status.success());
    assert!(out(&run).contains("fit"), "stdout: {}", out(&run));
}

#[test]
fn the_mode_reaches_the_command_and_a_new_mode_redraws_the_wallpaper() {
    let sb = Sandbox::new();
    sb.real_bin("sh");
    let command = r#"printf '%s %s' "$1" "$2" > "$HOME/painted""#;
    let run = sb.riso(&["config", "set", "background-command", command]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let painted = || std::fs::read_to_string(sb.home().join("painted")).expect("painted");

    theme_with_backgrounds(&sb);
    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1-first.png fill"), "{}", painted());

    let run = sb.riso(&["backgrounds", "mode", "tile"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1-first.png tile"), "{}", painted());

    let run = sb.riso(&["backgrounds", "next"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/2-second.png tile"), "{}", painted());

    let image = sb.state().join("current/theme/backgrounds/1-first.png");
    let run = sb.riso(&["backgrounds", "set", image.to_str().expect("utf8")]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1-first.png tile"), "{}", painted());

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1-first.png tile"), "{}", painted());

    std::fs::remove_file(sb.home().join("painted")).expect("rm");
    let run = sb.riso(&["backgrounds", "mode", "center", "--no-reload"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(!sb.home().join("painted").exists(), "--no-reload redrew");
    let run = sb.riso(&["backgrounds", "get"]);
    assert!(out(&run).contains("mode center"), "stdout: {}", out(&run));
}

#[test]
fn a_mode_riso_never_wrote_fails_loudly() {
    let sb = Sandbox::new();
    theme_with_backgrounds(&sb);
    std::fs::write(sb.state().join("current/background.mode"), "zoom\n").expect("write");
    let run = sb.riso(&["backgrounds", "get"]);
    assert!(!run.status.success());
    assert!(err(&run).contains("'zoom'"), "stderr: {}", err(&run));
}

#[test]
fn a_mode_omarchy_cannot_draw_is_named_on_omarchy() {
    let sb = Sandbox::new();
    let omarchy = sb.home().join("omarchy");
    let omarchy = omarchy.to_str().expect("utf8");
    let run = sb.riso_env(&["backgrounds", "mode", "fit"], "OMARCHY_PATH", omarchy);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(err(&run).contains("fill only"), "stderr: {}", err(&run));
    let run = sb.riso_env(&["backgrounds", "mode", "fill"], "OMARCHY_PATH", omarchy);
    assert!(err(&run).is_empty(), "stderr: {}", err(&run));
}

#[test]
fn the_gui_picker_sets_a_background_with_the_options_it_was_given() {
    let sb = Sandbox::new();
    sb.fake_carousel();
    let run = sb.riso(&["config", "set", "background-command", "exit 1"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-first.png"), b"png").expect("write");
    let state = sb.home().join("elsewhere");
    let state_arg = state.to_str().expect("utf8");
    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--state",
        state_arg,
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    std::fs::remove_file(state.join("current/background")).expect("rm link");

    let run = sb.riso(&["bg", "set", "--gui", "--state", state_arg, "--no-reload"]);

    assert!(
        run.status.success(),
        "the command ran despite --no-reload: {}",
        err(&run)
    );
    let link = std::fs::read_link(state.join("current/background")).expect("link");
    assert!(link.ends_with("1-first.png"), "{}", link.display());
}

#[test]
fn bg_is_an_alias_of_backgrounds() {
    let sb = Sandbox::new();
    theme_with_backgrounds(&sb);
    let run = sb.riso(&["bg", "get"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("1-first.png"), "stdout: {}", out(&run));
}

#[test]
fn next_reaches_a_video_only_on_a_desktop_that_plays_it() {
    let sb = Sandbox::new();
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-still.png"), b"png").expect("write");
    std::fs::write(dir.join("2-loop.mp4"), b"mp4").expect("write");
    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let link = sb.state().join("current/background");
    let state = sb.state();
    let state = state.to_str().expect("utf8");

    let run = sb.riso(&["backgrounds", "next", "--state", state, "--no-reload"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let target = std::fs::read_link(&link).expect("link");
    assert!(target.ends_with("1-still.png"), "{}", target.display());

    let omarchy = sb.home().join("omarchy");
    let run = sb.riso_env(
        &["backgrounds", "next", "--state", state, "--no-reload"],
        "OMARCHY_PATH",
        omarchy.to_str().expect("utf8"),
    );
    assert!(run.status.success(), "stderr: {}", err(&run));
    let target = std::fs::read_link(&link).expect("link");
    assert!(target.ends_with("2-loop.mp4"), "{}", target.display());
}

#[test]
fn a_configured_command_draws_every_change_and_unlocks_videos() {
    let sb = Sandbox::new();
    sb.real_bin("sh");
    for (key, value) in [
        ("background-command", r#"printf %s "$1" > "$HOME/painted""#),
        ("background-command-videos", "true"),
    ] {
        let run = sb.riso(&["config", "set", key, value]);
        assert!(run.status.success(), "stderr: {}", err(&run));
    }
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-still.png"), b"png").expect("write");
    // A name a shell would split, to prove the path is never shell text.
    std::fs::write(dir.join("2-loop; echo x.mp4"), b"mp4").expect("write");
    let painted = || std::fs::read_to_string(sb.home().join("painted")).expect("painted");

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1-still.png"), "{}", painted());

    let run = sb.riso(&["backgrounds", "next"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/2-loop; echo x.mp4"), "{}", painted());
}

#[test]
fn a_command_that_plays_videos_gets_the_loop_while_the_image_stays_chosen() {
    let sb = Sandbox::new();
    sb.real_bin("sh");
    for (key, value) in [
        ("background-command", r#"printf %s "$1" > "$HOME/painted""#),
        ("background-command-videos", "true"),
    ] {
        let run = sb.riso(&["config", "set", key, value]);
        assert!(run.status.success(), "stderr: {}", err(&run));
    }
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(dir.join("loops")).expect("mkdir");
    std::fs::write(dir.join("1.png"), b"png").expect("write");
    std::fs::write(dir.join("loops/1.mp4"), b"mp4").expect("write");
    let painted = || std::fs::read_to_string(sb.home().join("painted")).expect("painted");
    let shown = |sb: &Sandbox| {
        let run = sb.riso(&["backgrounds", "get"]);
        assert!(run.status.success(), "stderr: {}", err(&run));
        out(&run).lines().next().unwrap_or_default().to_owned()
    };

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/loops/1.mp4"), "{}", painted());
    assert!(shown(&sb).ends_with("/1.png"), "{}", shown(&sb));

    std::fs::remove_file(sb.home().join("painted")).expect("rm");
    let image = sb.state().join("current/theme/backgrounds/1.png");
    let run = sb.riso(&["backgrounds", "set", image.to_str().expect("utf8")]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/loops/1.mp4"), "{}", painted());
    assert!(shown(&sb).ends_with("/1.png"), "{}", shown(&sb));
    let remembered =
        std::fs::read_to_string(sb.state().join("backgrounds/tokyo-night")).expect("memory");
    assert!(remembered.trim().ends_with("/1.png"), "{remembered}");

    let run = sb.riso(&["backgrounds", "next"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/loops/1.mp4"), "{}", painted());
    assert!(shown(&sb).ends_with("/1.png"), "{}", shown(&sb));

    let run = sb.riso(&["config", "set", "background-command-videos", "false"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let run = sb.riso(&["backgrounds", "next"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(painted().ends_with("/1.png"), "{}", painted());
}

#[test]
fn a_failing_background_command_is_reported_with_its_status() {
    let sb = Sandbox::new();
    sb.real_bin("sh");
    let run = sb.riso(&["config", "set", "background-command", "exit 42"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-still.png"), b"png").expect("write");

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(!run.status.success(), "theme set hid the failure");
    assert!(
        sb.state().join("current/theme/colors.toml").is_file(),
        "the theme still applies"
    );
    for expected in ["background-command", "42"] {
        assert!(
            err(&run).contains(expected),
            "no '{expected}' in: {}",
            err(&run)
        );
    }

    let run = sb.riso(&["backgrounds", "next"]);
    assert!(!run.status.success(), "backgrounds next hid the failure");
    assert!(err(&run).contains("42"), "stderr: {}", err(&run));
}

#[test]
fn a_desktop_that_cannot_be_told_does_not_stop_the_configured_command() {
    let sb = Sandbox::new();
    sb.real_bin("sh");
    let run = sb.riso(&[
        "config",
        "set",
        "background-command",
        r#"printf %s "$1" > "$HOME/painted""#,
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let image = sb.write("wall.png", "png");
    let state = sb.state();
    // An Omarchy session whose shell wrapper is not installed.
    let omarchy = sb.home().join("omarchy");

    let run = sb.riso_env(
        &[
            "backgrounds",
            "set",
            image.to_str().expect("utf8"),
            "--state",
            state.to_str().expect("utf8"),
        ],
        "OMARCHY_PATH",
        omarchy.to_str().expect("utf8"),
    );

    let painted = std::fs::read_to_string(sb.home().join("painted")).expect("painted");
    assert_eq!(
        painted,
        image.to_str().expect("utf8"),
        "the command did not run"
    );
    assert!(!run.status.success(), "the desktop failure was hidden");
    assert!(err(&run).contains("omarchy-shell"), "stderr: {}", err(&run));
}

#[test]
fn next_advances_when_the_state_dir_is_behind_a_symlink() {
    let sb = Sandbox::new();
    let real = sb.home().join("real-state");
    std::fs::create_dir_all(&real).expect("mkdir");
    let linked = sb.home().join("linked-state");
    std::os::unix::fs::symlink(&real, &linked).expect("symlink");
    let state = linked.to_str().expect("utf8");
    let dir = sb.theme("tokyo-night").join("backgrounds");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("1-first.png"), b"png").expect("write");
    std::fs::write(dir.join("2-second.png"), b"png").expect("write");
    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
        "--state",
        state,
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let showing = || std::fs::read_link(linked.join("current/background")).expect("link");

    let mut seen = Vec::new();
    for _ in 0..3 {
        let run = sb.riso(&["backgrounds", "next", "--no-reload", "--state", state]);
        assert!(run.status.success(), "stderr: {}", err(&run));
        seen.push(showing().file_name().expect("name").to_owned());
    }

    assert_eq!(seen, ["2-second.png", "1-first.png", "2-second.png"]);
}

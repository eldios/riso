//! Themes through the real binary: listing, the plain fallback's
//! visibility, loose name resolution, and what a set leaves in the
//! state tree.

use crate::common::{err, out, Sandbox};

#[test]
fn with_no_themes_installed_only_plain_shows() {
    let sb = Sandbox::new();
    let run = sb.riso(&["theme", "list"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(out(&run).contains("plain"), "stdout: {}", out(&run));
}

#[test]
fn any_installed_theme_hides_the_plain_fallback() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    let run = sb.riso(&["theme", "list"]);
    assert!(run.status.success());
    let text = out(&run);
    assert!(text.contains("tokyo-night"));
    assert!(!text.contains("plain"), "stdout: {text}");
}

#[test]
fn set_resolves_a_loosely_spelled_name() {
    let sb = Sandbox::new();
    sb.theme("cyber-punk-red");
    let run = sb.riso(&[
        "theme",
        "set",
        "CyberPunkRED",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert_eq!(
        std::fs::read_to_string(sb.state().join("current/theme.name"))
            .expect("theme.name")
            .trim(),
        "cyber-punk-red"
    );
}

#[test]
fn set_renders_the_builtin_templates_from_the_palette() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));

    let theme = sb.state().join("current/theme");
    let kitty = std::fs::read_to_string(theme.join("kitty.conf")).expect("kitty.conf");
    assert!(kitty.contains("background       #1a1b26"));

    let hyprland = std::fs::read_to_string(theme.join("hyprland.lua")).expect("hyprland.lua");
    assert!(hyprland.contains("local active = \"#7aa2f7\""));
    assert!(hyprland.contains("hl.config"));
}

#[test]
fn get_names_the_applied_theme() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    let run = sb.riso(&["theme", "get"]);
    assert!(run.status.success());
    assert!(out(&run).contains("tokyo-night"));
}

#[test]
fn an_exactly_named_theme_beats_loose_lookalikes() {
    let sb = Sandbox::new();
    sb.theme("rose-pine");
    sb.theme("rosepine");
    let run = sb.riso(&[
        "theme",
        "set",
        "RosePine",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(run.status.success());
    assert_eq!(
        std::fs::read_to_string(sb.state().join("current/theme.name"))
            .expect("theme.name")
            .trim(),
        "rosepine"
    );
}

#[test]
fn an_ambiguous_loose_name_is_refused() {
    let sb = Sandbox::new();
    sb.theme("rose-pine");
    sb.theme("rose_pine");
    let run = sb.riso(&[
        "theme",
        "set",
        "RosePine",
        "--desktop",
        "none",
        "--no-reload",
    ]);
    assert!(!run.status.success());
}

#[test]
fn theme_set_generates_hyprland_conf_beside_the_theme_and_leaves_the_users_alone() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    let mine = sb.write(
        ".config/hypr/hyprland.conf",
        "general {\n    border_size = 3\n}\n",
    );

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));

    let generated = std::fs::read_to_string(sb.state().join("current/theme/hyprland.conf"))
        .expect("hyprland.conf generated");
    assert!(
        generated.contains("col.active_border = rgb(7aa2f7)"),
        "{generated}"
    );
    assert_eq!(
        std::fs::read_to_string(mine).expect("read"),
        "general {\n    border_size = 3\n}\n"
    );
}

#[test]
fn a_picker_refuses_the_options_it_would_not_honour() {
    let sb = Sandbox::new();
    for args in [
        &["theme", "set", "--gui", "--state", "/tmp/x"][..],
        &["theme", "set", "--tui", "--no-reload"],
        &["theme", "install", "--tui", "--into", "/tmp/x"],
        &["backgrounds", "set", "--gui", "--no-reload"],
    ] {
        let run = sb.riso(args);
        assert!(!run.status.success(), "{args:?} was accepted");
        assert!(
            err(&run).contains("cannot be used with"),
            "{args:?}: {}",
            err(&run)
        );
    }
}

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
fn theme_set_writes_no_hyprland_conf_and_leaves_the_users_alone() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    let mine = sb.write(
        ".config/hypr/hyprland.conf",
        "general {\n    border_size = 3\n}\n",
    );

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));

    assert!(!sb.state().join("current/theme/hyprland.conf").exists());
    assert!(sb.state().join("current/theme/hyprland.lua").is_file());
    assert_eq!(
        std::fs::read_to_string(mine).expect("read"),
        "general {\n    border_size = 3\n}\n"
    );
}

#[test]
fn the_gui_picker_applies_with_the_options_it_was_given() {
    let sb = Sandbox::new();
    sb.fake_carousel();
    sb.logging_bin("hyprctl");
    let mine = sb.home().join("mine");
    std::fs::create_dir_all(mine.join("solar")).expect("mkdir");
    std::fs::copy(
        sb.theme("tokyo-night").join("colors.toml"),
        mine.join("solar/colors.toml"),
    )
    .expect("copy");
    let state = sb.home().join("elsewhere");
    let (mine, state_arg) = (mine.to_str().expect("utf8"), state.to_str().expect("utf8"));

    let run = sb.riso(&[
        "theme",
        "set",
        "--gui",
        "--themes",
        mine,
        "--state",
        state_arg,
        "--desktop",
        "hyprland",
        "--no-reload",
    ]);

    assert!(run.status.success(), "stderr: {}", err(&run));
    let applied = std::fs::read_to_string(state.join("current/theme.name")).expect("applied");
    assert_eq!(applied.trim(), "solar");
    assert!(!sb.state().exists(), "the default state was written");
    assert!(sb.calls("hyprctl").is_empty(), "--no-reload reloaded");

    let run = sb.riso(&[
        "theme", "set", "--gui", "--themes", mine, "--state", state_arg,
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let current = std::fs::read_to_string(sb.home().join("current")).expect("current");
    assert_eq!(current.trim(), "solar", "the marker ignored --state");
}

#[test]
fn a_machine_wrapper_takes_a_bare_pick_and_options_go_to_riso() {
    let sb = Sandbox::new();
    sb.fake_carousel();
    sb.real_bin("true");
    sb.theme("tokyo-night");

    let run = sb.riso_env(&["theme", "set", "--gui"], "RISO_CAROUSEL_APPLY", "true");
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert_eq!(sb.carousel_hooks()[2], "true");

    let run = sb.riso_env(
        &["theme", "set", "--gui", "--no-reload"],
        "RISO_CAROUSEL_APPLY",
        "true",
    );
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(
        sb.carousel_hooks()[2].ends_with(" theme set '--no-reload' --"),
        "{:?}",
        sb.carousel_hooks()
    );
}

#[test]
fn the_gui_catalog_picker_installs_with_the_options_it_was_given() {
    let sb = Sandbox::new();
    sb.fake_carousel();
    let into = sb.home().join("it's mine");
    let into = into.to_str().expect("utf8");

    sb.riso(&[
        "theme",
        "install",
        "--gui",
        "--catalog",
        "file:///nonexistent/index.json",
        "--into",
        into,
        "--name",
        "local",
        "--trust",
    ]);

    let apply = &sb.carousel_hooks()[2];
    assert!(
        apply.ends_with(&format!(
            " theme install --from-catalog --catalog 'file:///nonexistent/index.json' \
             '--into' '{}' '--name' 'local' '--trust' --",
            into.replace('\'', "'\\''")
        )),
        "{apply}"
    );
}

#[test]
fn theme_set_names_a_wired_fragment_it_did_not_produce() {
    let sb = Sandbox::new();
    sb.theme("tokyo-night");
    sb.fake_bin("hyprlock");
    let wire = sb.riso(&["config", "wire", "hyprlock", "--yes"]);
    assert!(wire.status.success(), "stderr: {}", err(&wire));

    let run = sb.riso(&["theme", "set", "tokyo-night", "--desktop", "none"]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    assert!(
        !err(&run).contains("no theme file or template"),
        "{}",
        err(&run)
    );

    let run = sb.riso(&[
        "theme",
        "set",
        "tokyo-night",
        "--desktop",
        "none",
        "--no-builtin",
    ]);
    assert!(run.status.success(), "stderr: {}", err(&run));
    let config = sb.home().join(".config/hypr/hyprlock.conf");
    let fragment = sb.state().join("current/theme/hyprlock.conf");
    let expected = format!(
        "riso: {} includes {}, which no theme file or template produced",
        config.display(),
        fragment.display()
    );
    assert!(err(&run).contains(&expected), "stderr: {}", err(&run));
    assert!(!fragment.exists());
}

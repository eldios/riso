//! Adding the include lines that `config check` only talks about, the
//! cautious way: a plan first, one confirmation per file, every touched
//! file captured in the ownership store so `riso restore` puts back
//! every byte, and a refusal wherever editing is not clearly safe.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::check::{
    config_home, config_kind, includes_riso, missing_config, on_path, ConfigKind, Wiring, WIRINGS,
};

const MARKER: &str = "added by riso config wire; riso restore puts this file back";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub enum Action {
    /// Safe to add at the end of the file.
    Append,
    /// Safe to add at the top of the file.
    Prepend,
    /// The file does not exist and would be created.
    Create,
    /// The config is a symlink to riso's fragment, and would be created.
    Link,
    /// Nothing to do: the config already reads riso's tree.
    AlreadyWired,
    /// The config is a symlink: managed elsewhere, not ours to edit.
    Managed,
    /// Editing is not clearly safe; the line is shown instead.
    Manual,
    /// A declaratively managed system: configs are not riso's to edit.
    Declarative,
    /// The config is missing and is not riso's to create; `text` says why.
    Missing,
    /// The config is not a regular file or a link; nothing is read or written.
    NotAFile,
}

#[derive(Debug, Serialize)]
pub struct Plan {
    pub app: String,
    pub config: PathBuf,
    pub action: Action,
    pub text: String,
    /// What a Link action points the config at.
    pub target: PathBuf,
    /// The contents an Append or Prepend was planned on; an edit applies
    /// only to these, so a file changed at the prompt is never edited.
    #[serde(skip)]
    pub seen: String,
}

fn text_for(wiring: &Wiring, current: &Path) -> String {
    let fragment = current.join(wiring.fragment);
    let line = wiring
        .include
        .replace("{}", &fragment.display().to_string());
    if wiring.link {
        // A symlink carries no marker comment; the ownership store is
        // what makes restore undo it.
        return format!("{line}\n");
    }
    let (open, close) = wiring.comment;
    format!("{open}{MARKER}{close}\n{line}\n")
}

/// Whether this system manages its configuration declaratively: on
/// NixOS every imperative edit is a lie the next rebuild reverts.
/// `RISO_DECLARATIVE=1|0` overrides the probe, for immutable distros
/// the probe does not know and for tests.
pub fn declarative_system() -> bool {
    match std::env::var("RISO_DECLARATIVE").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    Path::new("/etc/NIXOS").exists()
        || std::fs::read_to_string("/etc/os-release")
            .map(|s| s.lines().any(|l| l == "ID=nixos"))
            .unwrap_or(false)
}

fn plan_one(wiring: &'static Wiring, current: &Path, declarative: bool) -> Plan {
    let config = config_home().join(wiring.config);
    let target = current.join(wiring.fragment);
    let plan = |action, text| Plan {
        app: wiring.app.to_owned(),
        config: config.clone(),
        action,
        text,
        target: target.clone(),
        seen: String::new(),
    };
    if wiring.link {
        return plan(
            link_action(&config, &target, declarative),
            text_for(wiring, current),
        );
    }

    let kind = config_kind(&config);
    // Only a regular file, directly or through a link, is ever read.
    let readable = config.is_file();
    let action = match kind {
        ConfigKind::Absent if !wiring.create => {
            return plan(Action::Missing, missing_config(wiring, &config))
        }
        ConfigKind::Other => return plan(Action::NotAFile, String::new()),
        _ if readable && includes_riso(&config, wiring) => Action::AlreadyWired,
        _ if declarative => Action::Declarative,
        ConfigKind::Absent => Action::Create,
        ConfigKind::Symlink => Action::Managed,
        ConfigKind::File => {
            let content = std::fs::read_to_string(&config).unwrap_or_default();
            let action = match wiring.conflict {
                Some(token) if content.contains(token) => Action::Manual,
                _ if wiring.prepend => Action::Prepend,
                _ => Action::Append,
            };
            return Plan {
                seen: content,
                ..plan(action, text_for(wiring, current))
            };
        }
    };
    plan(action, text_for(wiring, current))
}

/// The action for a config that is a symlink to the fragment.
fn link_action(config: &Path, target: &Path, declarative: bool) -> Action {
    match std::fs::read_link(config) {
        Ok(found) if found == target => Action::AlreadyWired,
        _ if declarative => Action::Declarative,
        Ok(_) => Action::Manual,
        Err(_) if std::fs::symlink_metadata(config).is_ok() => Action::Manual,
        Err(_) => Action::Link,
    }
}

/// The plan: what would be written where, and where riso keeps its hands
/// off. Naming apps plans them even when not installed.
pub fn plan(state_dir: &Path, apps: &[String], declarative: bool) -> Result<Vec<Plan>, String> {
    let current = state_dir.join("current/theme");
    let mut plans = Vec::new();

    if apps.is_empty() {
        for wiring in WIRINGS {
            if on_path(wiring.binary).is_none() {
                continue;
            }
            plans.push(plan_one(wiring, &current, declarative));
        }
    } else {
        for app in apps {
            let wiring = WIRINGS.iter().find(|w| w.app == app).ok_or_else(|| {
                let known: Vec<&str> = WIRINGS.iter().map(|w| w.app).collect();
                format!("'{app}' is not wirable; pick one of: {}", known.join(", "))
            })?;
            plans.push(plan_one(wiring, &current, declarative));
        }
    }
    Ok(plans)
}

/// Write one planned change, capturing the file first so restore can
/// undo it. Only Append, Prepend, Create and Link ever reach this.
pub fn apply(plan: &Plan, store: &mut riso_core::snapshot::Store) -> Result<(), String> {
    let publish = if plan.action == Action::Link {
        ready_parent(&plan.config)?;
        Publish::Link
    } else {
        prepare(plan)?
    };

    // Captured only once the write is known to make sense, and forgotten if
    // it fails: a record left by a refused attempt says "nothing was there".
    let recorded = store.owns(&plan.config);
    store.capture(&plan.config).map_err(|e| e.to_string())?;
    let published = match publish {
        // symlink(2) never replaces what is at the path.
        Publish::Link => std::os::unix::fs::symlink(&plan.target, &plan.config)
            .map_err(|e| format!("{}: {e}", plan.config.display())),
        Publish::New(text) => {
            riso_core::atomic::create_new(&plan.config, &text).map_err(|e| e.to_string())
        }
        Publish::Edit { text, read, found } => {
            riso_core::atomic::replace_existing(&plan.config, &text, &read, found.as_bytes())
                .map_err(|e| e.to_string())
        }
    };
    if published.is_err() && !recorded {
        store.forget(&plan.config).map_err(|e| e.to_string())?;
    }
    published
}

/// The directory a new config goes into, created if missing; a file in its
/// place is named as the problem.
fn ready_parent(config: &Path) -> Result<(), String> {
    let Some(parent) = config.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent).map_err(|e| {
        if parent.exists() && !parent.is_dir() {
            format!("{}: not a directory; nothing written", parent.display())
        } else {
            format!("{}: {e}", parent.display())
        }
    })
}

enum Publish {
    Link,
    /// Contents for a path that must still be absent.
    New(String),
    /// Contents replacing the file that was read as `found`.
    Edit {
        text: String,
        read: std::fs::Metadata,
        found: String,
    },
}

/// Look at the file again, since it may have gone, appeared or changed
/// between the plan and the confirmation, and work out what to write. Only a
/// Create publishes a new file, and an edit applies only to what was planned.
fn prepare(plan: &Plan) -> Result<Publish, String> {
    use std::io::Read;

    let at = |e: std::io::Error| format!("{}: {e}", plan.config.display());
    let kind = config_kind(&plan.config);
    let (existing, read) = match (&plan.action, kind) {
        (Action::Create, ConfigKind::Absent) => (String::new(), None),
        (Action::Create, _) => {
            return Err(format!(
                "{}: appeared since the plan; nothing written",
                plan.config.display()
            ))
        }
        (_, ConfigKind::File) => {
            // Read through one descriptor, so the metadata is that of the
            // contents read, not of whatever the path names a moment later.
            let mut file = std::fs::File::open(&plan.config).map_err(at)?;
            let mut existing = String::new();
            file.read_to_string(&mut existing).map_err(at)?;
            if existing != plan.seen {
                return Err(format!(
                    "{}: changed since the plan; nothing written, run config wire again",
                    plan.config.display()
                ));
            }
            (existing, Some(file.metadata().map_err(at)?))
        }
        _ => {
            return Err(format!(
                "{}: no longer a regular file; nothing written",
                plan.config.display()
            ))
        }
    };
    let written = match plan.action {
        Action::Prepend => format!("{}{existing}", plan.text),
        Action::Append if existing.is_empty() || existing.ends_with('\n') => {
            format!("{existing}{}", plan.text)
        }
        Action::Append => format!("{existing}\n{}", plan.text),
        Action::Create => plan.text.clone(),
        _ => return Err(format!("{}: not an applicable action", plan.app)),
    };
    Ok(match read {
        Some(read) => Publish::Edit {
            text: written,
            read,
            found: existing,
        },
        None => Publish::New(written),
    })
}

pub fn describe(plan: &Plan) -> String {
    match plan.action {
        Action::Append => format!("{}: append to {}", plan.app, plan.config.display()),
        Action::Prepend => format!("{}: prepend to {}", plan.app, plan.config.display()),
        Action::Create => format!("{}: create {}", plan.app, plan.config.display()),
        Action::Link => format!(
            "{}: link {} -> {}",
            plan.app,
            plan.config.display(),
            plan.target.display()
        ),
        Action::AlreadyWired => format!("{}: already wired ({})", plan.app, plan.config.display()),
        Action::Managed => format!(
            "{}: {} is a symlink, managed elsewhere; add the line to its source instead",
            plan.app,
            plan.config.display()
        ),
        Action::Manual => format!(
            "{}: {} needs a hand-placed line (automatic editing could clash); add:",
            plan.app,
            plan.config.display()
        ),
        Action::Declarative => format!(
            "{}: declarative system, nothing is edited; carry this into your configuration:",
            plan.app
        ),
        Action::Missing => format!("{}: {}; nothing is created", plan.app, plan.text),
        Action::NotAFile => format!(
            "{}: {} is not a regular file; nothing is written",
            plan.app,
            plan.config.display()
        ),
    }
}

/// Whether this plan is something `apply` can carry out.
pub fn actionable(plan: &Plan) -> bool {
    matches!(
        plan.action,
        Action::Append | Action::Prepend | Action::Create | Action::Link
    )
}

pub fn confirm(prompt: &str) -> bool {
    print!("{prompt} [y/N] ");
    std::io::stdout().flush().ok();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).ok();
    matches!(answer.trim(), "y" | "Y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn with_home<T>(dir: &Path, run: impl FnOnce() -> T) -> T {
        // Env vars are process-global and tests run in parallel.
        let _hold = ENV_LOCK.lock().unwrap();
        let saved = std::env::var_os("XDG_CONFIG_HOME");
        std::env::set_var("XDG_CONFIG_HOME", dir);
        let out = run();
        match saved {
            Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
            None => std::env::remove_var("XDG_CONFIG_HOME"),
        }
        out
    }

    fn wiring(app: &str) -> &'static Wiring {
        WIRINGS.iter().find(|w| w.app == app).expect("known app")
    }

    #[test]
    fn a_config_that_cannot_be_read_as_text_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("kitty.conf");
        std::fs::write(&config, b"font_size 11\n\xff\xfe\n").expect("write");
        let plan = Plan {
            app: "kitty".to_owned(),
            config: config.clone(),
            action: Action::Append,
            text: "include /s/kitty.conf\n".to_owned(),
            target: PathBuf::new(),
            seen: String::new(),
        };
        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");

        assert!(apply(&plan, &mut store).is_err());
        assert_eq!(
            std::fs::read(&config).expect("read"),
            b"font_size 11\n\xff\xfe\n"
        );
    }

    #[test]
    fn a_commented_out_include_is_no_wiring() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(
            dir.path().join("kitty/kitty.conf"),
            "# include /old/riso/current/theme/kitty.conf\n",
        )
        .expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Append);
    }

    #[test]
    fn a_missing_config_plans_a_create() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Create);
        assert!(plan.text.contains("include /s/kitty.conf"));
        assert!(plan.text.contains(MARKER));
    }

    #[test]
    fn an_existing_include_plans_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(
            dir.path().join("kitty/kitty.conf"),
            "include /x/riso/current/theme/kitty.conf\n",
        )
        .expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::AlreadyWired);
    }

    #[test]
    fn a_conflicting_section_falls_back_to_manual() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("alacritty")).expect("mkdir");
        std::fs::write(
            dir.path().join("alacritty/alacritty.toml"),
            "[general]\nlive_config_reload = true\n",
        )
        .expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("alacritty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Manual);
    }

    #[test]
    fn a_symlinked_config_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(dir.path().join("real.conf"), "font_size 12\n").expect("write");
        std::os::unix::fs::symlink(
            dir.path().join("real.conf"),
            dir.path().join("kitty/kitty.conf"),
        )
        .expect("symlink");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Managed);
    }

    #[test]
    fn a_lua_hyprland_config_gets_the_dofile_wiring() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("hypr")).expect("mkdir");
        std::fs::write(dir.path().join("hypr/hyprland.lua"), "-- mine\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Append);
        assert!(plan.config.ends_with("hypr/hyprland.lua"));
        assert!(plan
            .text
            .contains("pcall(dofile, \"/s/hyprland.lua\")\nif err then print(err) end"));
        assert!(plan.text.starts_with("-- "));
    }

    #[test]
    fn a_hyprlang_hyprland_config_is_not_wired() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("hypr")).expect("mkdir");
        std::fs::write(dir.path().join("hypr/hyprland.conf"), "# mine\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Missing);
        assert!(!actionable(&plan));
        assert!(plan.text.contains("is hyprlang"), "{}", plan.text);
        assert!(!plan.text.contains("source"), "{}", plan.text);
        let declarative = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), true)
        });
        assert_eq!(declarative.action, Action::Missing);
    }

    #[test]
    fn an_edit_whose_file_went_away_creates_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("hypr")).expect("mkdir");
        let lua = dir.path().join("hypr/hyprland.lua");
        std::fs::write(&lua, "-- mine\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Append);
        std::fs::remove_file(&lua).expect("rm");

        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        let error = apply(&plan, &mut store).expect_err("file gone");
        assert!(error.contains("no longer a regular file"), "{error}");
        assert!(std::fs::symlink_metadata(&lua).is_err());
    }

    #[test]
    fn an_edit_whose_file_changed_at_the_prompt_writes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("alacritty")).expect("mkdir");
        let toml = dir.path().join("alacritty/alacritty.toml");
        std::fs::write(&toml, "[font]\nsize = 11\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("alacritty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Append);
        // The table the plan would add appears before the confirmation.
        let edited = "[font]\nsize = 11\n[general]\nlive_config_reload = true\n";
        std::fs::write(&toml, edited).expect("edit");

        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        let error = apply(&plan, &mut store).expect_err("changed");
        assert!(error.contains("changed since the plan"), "{error}");
        assert_eq!(std::fs::read_to_string(&toml).expect("read"), edited);
        assert!(!store.owns(&toml));
    }

    #[test]
    fn a_refused_edit_leaves_nothing_for_restore_to_remove() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("hypr")).expect("mkdir");
        let lua = dir.path().join("hypr/hyprland.lua");
        std::fs::write(&lua, "-- mine\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), false)
        });
        std::fs::rename(&lua, dir.path().join("moved.lua")).expect("mv");

        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        apply(&plan, &mut store).expect_err("file gone");
        std::fs::rename(dir.path().join("moved.lua"), &lua).expect("mv back");

        assert!(!store.owns(&lua));
        let mut reopened =
            riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        assert_eq!(reopened.restore(&lua).expect("restore"), None);
        assert_eq!(std::fs::read_to_string(&lua).expect("read"), "-- mine\n");
    }

    #[test]
    fn a_refused_attempt_keeps_an_earlier_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        store.capture(&plan.config).expect("earlier capture");
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(&plan.config, "font_size 11\n").expect("write");

        apply(&plan, &mut store).expect_err("file appeared");
        assert!(store.owns(&plan.config));
    }

    #[test]
    fn a_create_whose_file_appeared_overwrites_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Create);
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(&plan.config, "font_size 11\n").expect("write");

        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        let error = apply(&plan, &mut store).expect_err("file appeared");
        assert!(error.contains("appeared since the plan"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&plan.config).expect("read"),
            "font_size 11\n"
        );
        assert!(!store.owns(&plan.config));
    }

    #[test]
    fn a_dangling_link_is_managed_and_a_directory_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("hypr")).expect("mkdir");
        std::os::unix::fs::symlink(
            dir.path().join("gone.lua"),
            dir.path().join("hypr/hyprland.lua"),
        )
        .expect("symlink");
        std::fs::create_dir_all(dir.path().join("kitty/kitty.conf")).expect("mkdir");
        let (lua, kitty) = with_home(dir.path(), || {
            (
                plan_one(wiring("hyprland"), Path::new("/s"), false),
                plan_one(wiring("kitty"), Path::new("/s"), false),
            )
        });
        assert_eq!(lua.action, Action::Managed);
        assert_eq!(kitty.action, Action::NotAFile);
        assert!(!actionable(&kitty));
    }

    #[test]
    fn no_hyprland_config_at_all_is_not_created() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("hyprland"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Missing);
        assert!(
            plan.text.ends_with("hyprland.lua does not exist"),
            "{}",
            plan.text
        );
    }

    #[test]
    fn a_missing_palette_plans_a_link_and_apply_creates_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("noctalia"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Link);
        assert_eq!(plan.target, Path::new("/s/noctalia.json"));

        let store_dir = dir.path().join("ownership");
        let mut store = riso_core::snapshot::Store::open(&store_dir).expect("store");
        apply(&plan, &mut store).expect("apply");
        assert_eq!(
            std::fs::read_link(&plan.config).expect("link"),
            Path::new("/s/noctalia.json")
        );

        store.restore(&plan.config).expect("restore");
        assert!(std::fs::symlink_metadata(&plan.config).is_err());
    }

    #[test]
    fn a_link_whose_directory_became_a_file_leaves_no_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("noctalia"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Link);
        let palettes = plan.config.parent().expect("parent").to_path_buf();
        std::fs::create_dir_all(palettes.parent().expect("noctalia")).expect("mkdir");
        std::fs::write(&palettes, "not a directory").expect("write");

        let mut store = riso_core::snapshot::Store::open(&dir.path().join("state")).expect("store");
        let error = apply(&plan, &mut store).expect_err("parent is a file");
        assert!(
            error.starts_with(&format!("{}: not a directory", palettes.display())),
            "{error}"
        );
        assert!(!store.owns(&plan.config));
    }

    #[test]
    fn a_palette_linked_at_the_fragment_is_already_wired() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("noctalia/palettes")).expect("mkdir");
        std::os::unix::fs::symlink(
            "/s/noctalia.json",
            dir.path().join("noctalia/palettes/riso.json"),
        )
        .expect("symlink");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("noctalia"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::AlreadyWired);
        // Declarative systems report it the same way.
        let plan = with_home(dir.path(), || {
            plan_one(wiring("noctalia"), Path::new("/s"), true)
        });
        assert_eq!(plan.action, Action::AlreadyWired);
    }

    #[test]
    fn a_palette_pointing_elsewhere_is_manual() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("noctalia/palettes")).expect("mkdir");
        std::os::unix::fs::symlink(
            "/elsewhere.json",
            dir.path().join("noctalia/palettes/riso.json"),
        )
        .expect("symlink");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("noctalia"), Path::new("/s"), false)
        });
        assert_eq!(plan.action, Action::Manual);
    }

    #[test]
    fn a_declarative_system_refuses_every_edit() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("kitty")).expect("mkdir");
        std::fs::write(dir.path().join("kitty/kitty.conf"), "font_size 12\n").expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), true)
        });
        assert_eq!(plan.action, Action::Declarative);
        // A config already wired stays reported as such even there.
        std::fs::write(
            dir.path().join("kitty/kitty.conf"),
            "include /x/riso/current/theme/kitty.conf\n",
        )
        .expect("write");
        let plan = with_home(dir.path(), || {
            plan_one(wiring("kitty"), Path::new("/s"), true)
        });
        assert_eq!(plan.action, Action::AlreadyWired);
    }

    #[test]
    fn apply_appends_prepends_and_restores() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store_dir = dir.path().join("ownership");
        let mut store = riso_core::snapshot::Store::open(&store_dir).expect("store");

        let config = dir.path().join("waybar/style.css");
        std::fs::create_dir_all(config.parent().unwrap()).expect("mkdir");
        std::fs::write(&config, "window { color: red; }\n").expect("write");

        let plan = Plan {
            app: "waybar".to_owned(),
            config: config.clone(),
            action: Action::Prepend,
            text: "/* marker */\n@import \"x\";\n".to_owned(),
            target: PathBuf::new(),
            seen: "window { color: red; }\n".to_owned(),
        };
        apply(&plan, &mut store).expect("apply");
        let written = std::fs::read_to_string(&config).expect("read");
        assert!(written.starts_with("/* marker */"));
        assert!(written.ends_with("red; }\n"));

        store.restore(&config).expect("restore");
        assert_eq!(
            std::fs::read_to_string(&config).expect("read"),
            "window { color: red; }\n"
        );
    }
}

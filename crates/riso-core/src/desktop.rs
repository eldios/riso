//! Telling a desktop that the theme changed.
//!
//! Every desktop has its own way of being told, and some have none. Keeping
//! that knowledge in one enum is what stops the rest of riso from assuming a
//! particular desktop is running.

use crate::background::{Media, Mode};
use crate::reload::{base64, Executor, ReloadError};

/// The desktops riso knows how to notify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Desktop {
    /// Omarchy 4: one Quickshell process, retints itself from a palette.
    Omarchy,
    /// Hyprland on its own: rereads its config.
    Hyprland,
    Sway,
    Niri,
    /// Write the files and stop. Correct for a desktop that watches them, and
    /// the only honest answer when nothing is recognized.
    #[default]
    None,
}

/// What a desktop may need to be handed along with the news.
#[derive(Debug, Clone, Default)]
pub struct Payload {
    /// Contents of the theme's `colors.toml`.
    pub colors: Option<Vec<u8>>,
    /// Contents of the theme's `shell.toml`.
    pub shell: Option<Vec<u8>>,
    /// Quickshell configuration directory of the running shell, when there is
    /// one. Given it, riso talks to Quickshell directly instead of going
    /// through a desktop's own wrapper script.
    pub shell_config: Option<std::path::PathBuf>,
}

impl Desktop {
    /// The name used on the command line and in configuration.
    pub fn name(self) -> &'static str {
        match self {
            Self::Omarchy => "omarchy",
            Self::Hyprland => "hyprland",
            Self::Sway => "sway",
            Self::Niri => "niri",
            Self::None => "none",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "omarchy" => Some(Self::Omarchy),
            "hyprland" => Some(Self::Hyprland),
            "sway" => Some(Self::Sway),
            "niri" => Some(Self::Niri),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    /// What this desktop can show as a wallpaper.
    ///
    /// Omarchy plays videos in its own background daemon; elsewhere riso
    /// knows of nothing that would.
    pub fn media(self) -> Media {
        match self {
            Self::Omarchy => Media::ImagesAndVideos,
            Self::Hyprland | Self::Sway | Self::Niri | Self::None => Media::Images,
        }
    }

    /// Recognize the running desktop from the session's environment.
    pub fn detect() -> Self {
        Self::detect_with(|key| std::env::var(key).ok())
    }

    /// Order matters: Omarchy runs on Hyprland, so it has to be checked first
    /// or it would be seen as plain Hyprland and told the wrong thing.
    pub fn detect_with(var: impl Fn(&str) -> Option<String>) -> Self {
        let set = |key: &str| var(key).is_some_and(|value| !value.is_empty());

        if set("OMARCHY_PATH") {
            Self::Omarchy
        } else if set("NIRI_SOCKET") {
            Self::Niri
        } else if set("SWAYSOCK") {
            Self::Sway
        } else if set("HYPRLAND_INSTANCE_SIGNATURE") {
            Self::Hyprland
        } else {
            Self::None
        }
    }

    /// Tell the desktop to pick up the new theme.
    pub fn reload(self, exec: &dyn Executor, payload: &Payload) -> Result<(), ReloadError> {
        let owned = |args: &[&str]| args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();

        match self {
            // Handing over the palette is what lets the shell retint without
            // restarting; base64 keeps it to a single argument.
            //
            // Omarchy's own `omarchy-shell` is a wrapper over this same
            // Quickshell call, so knowing the config directory lets riso skip
            // it and talk to Quickshell, which is nobody's in particular.
            Self::Omarchy => {
                let colors = payload.colors.as_deref().map(base64).unwrap_or_default();
                let shell = payload.shell.as_deref().map(base64).unwrap_or_default();

                match &payload.shell_config {
                    Some(dir) => exec.run(
                        "qs",
                        &[
                            "ipc".to_owned(),
                            "-n".to_owned(),
                            "-p".to_owned(),
                            dir.to_string_lossy().into_owned(),
                            "call".to_owned(),
                            "--".to_owned(),
                            "shell".to_owned(),
                            "applyTheme".to_owned(),
                            colors,
                            shell,
                        ],
                    ),
                    None => exec.run(
                        "omarchy-shell",
                        &["shell".to_owned(), "applyTheme".to_owned(), colors, shell],
                    ),
                }
            }
            Self::Hyprland => exec.run("hyprctl", &owned(&["reload"])),
            Self::Sway => exec.run("swaymsg", &owned(&["reload"])),
            Self::Niri => exec.run("niri", &owned(&["msg", "action", "do-screen-transition"])),
            Self::None => Ok(()),
        }
    }

    /// Run the desktop's own after-theme hooks, when it has any.
    ///
    /// Omarchy retints applications through named helper commands, and its
    /// own theme pipeline runs this same list after a switch, then the
    /// user's `theme-set` hooks with the theme's name. Each is best effort: a
    /// helper this installation does not carry is not an error, and one that
    /// fails does not stop the rest.
    pub fn post_apply(self, exec: &dyn Executor, theme: &str) {
        // Noctalia runs on any wlroots compositor and follows the theme
        // over IPC: setting the custom scheme rewrites its config and
        // re-reads the palette riso rendered, unconditionally. Best
        // effort, like every hook here: no Noctalia, no harm.
        let _ = exec.run(
            "noctalia",
            &noctalia_args(&["msg", "color-scheme-set", "custom", "riso"]),
        );
        if self != Self::Omarchy {
            return;
        }
        // The order `omarchy-theme-set` uses: what is on screen first, then
        // configs other programs read on their next launch.
        const OMARCHY_POST_APPLY: &[&str] = &[
            "omarchy-theme-set-icons",
            "omarchy-restart-terminal",
            "omarchy-theme-set-foot",
            "omarchy-theme-set-tmux",
            "omarchy-restart-btop",
            "omarchy-restart-opencode",
            "omarchy-restart-helix",
            "omarchy-theme-set-hunk",
            "omarchy-restart-hyprctl",
            "omarchy-theme-set-gnome",
            "omarchy-theme-set-qt",
            "omarchy-theme-set-pi",
            "omarchy-theme-set-claude",
            "omarchy-theme-set-hermes",
            "omarchy-theme-set-t3code",
            "omarchy-theme-set-herdr-app",
            "omarchy-theme-set-browser",
            "omarchy-theme-set-login",
            "omarchy-theme-set-vscode",
            "omarchy-theme-set-obsidian",
            "omarchy-theme-set-keyboard",
            "omarchy-theme-set-fcitx5",
        ];
        for hook in OMARCHY_POST_APPLY {
            let _ = exec.run(hook, &[]);
        }
        let _ = exec.run("omarchy-hook", &["theme-set".to_owned(), theme.to_owned()]);
    }

    /// Hand the desktop's own wallpaper drawing a new scaling mode.
    ///
    /// Noctalia keeps one mode for every output and reloads when it is set;
    /// its `config-set` takes a TOML value, hence the quotes. No Noctalia
    /// running is the normal case. Anything but its `ok` reply is an error:
    /// its client also exits 0 when the instance closes without answering.
    /// Omarchy always fills and has no mode to set.
    pub fn set_background_mode(
        self,
        exec: &dyn Executor,
        mode: Mode,
    ) -> Result<ModeDelivery, ReloadError> {
        let args = noctalia_args(&[
            "msg",
            "config-set",
            "wallpaper.fill_mode",
            &format!("\"{}\"", noctalia_fill_mode(mode)),
        ]);
        match exec.capture("noctalia", &args) {
            Ok(reply) if reply.trim() == NOCTALIA_OK => Ok(ModeDelivery::Delivered),
            Ok(reply) => Err(ReloadError::Failed(
                "noctalia".to_owned(),
                format!(
                    "config-set wallpaper.fill_mode was not confirmed (reply: '{}')",
                    reply.trim()
                ),
            )),
            Err(ReloadError::Spawn(_, e)) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(ModeDelivery::NoInstance)
            }
            Err(ReloadError::Failed(_, message)) if message.contains(NOCTALIA_NOT_RUNNING) => {
                Ok(ModeDelivery::NoInstance)
            }
            Err(e) => Err(e),
        }
    }

    /// Whether the wallpaper this desktop draws itself can take `mode`.
    /// A desktop that draws none has nothing to disagree with.
    pub fn draws_in(self, mode: Mode) -> bool {
        self != Self::Omarchy || mode == Mode::Fill
    }

    /// Hand the desktop a new wallpaper.
    ///
    /// Only Omarchy draws its own: a bare compositor leaves wallpapers to
    /// whatever daemon the user runs, which is not riso's to guess.
    pub fn set_background(
        self,
        exec: &dyn Executor,
        image: &std::path::Path,
        shell_config: Option<&std::path::Path>,
    ) -> Result<(), ReloadError> {
        // Noctalia is its own wallpaper daemon wherever it runs; telling
        // it is not guessing. Best effort, before the desktop's own path.
        let _ = exec.run(
            "noctalia",
            &[
                "msg".to_owned(),
                "wallpaper-set".to_owned(),
                image.to_string_lossy().into_owned(),
            ],
        );
        if self != Self::Omarchy {
            return Ok(());
        }
        let image = image.to_string_lossy().into_owned();
        match shell_config {
            Some(dir) => exec.run(
                "qs",
                &[
                    "ipc".to_owned(),
                    "-n".to_owned(),
                    "-p".to_owned(),
                    dir.to_string_lossy().into_owned(),
                    "call".to_owned(),
                    "--".to_owned(),
                    "background".to_owned(),
                    "set".to_owned(),
                    image,
                ],
            ),
            None => exec.run(
                "omarchy-shell",
                &[
                    "-q".to_owned(),
                    "background".to_owned(),
                    "set".to_owned(),
                    image,
                ],
            ),
        }
    }
}

/// Whether a scaling mode reached a running Noctalia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeDelivery {
    Delivered,
    NoInstance,
}

/// What `noctalia msg` prints when no instance owns its socket; a refused
/// command prints its own `error:` line instead (src/ipc/ipc_client.cpp,
/// v5.6.0).
const NOCTALIA_NOT_RUNNING: &str = "noctalia is not running";

/// Noctalia's reply to a `config-set` it applied (tests/config_set_ipc_test.cpp,
/// v5.6.0).
const NOCTALIA_OK: &str = "ok";

/// Noctalia's name for a mode: `fill` is its `crop`, `tile` its `repeat`.
fn noctalia_fill_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Fill => "crop",
        Mode::Fit => "fit",
        Mode::Center => "center",
        Mode::Stretch => "stretch",
        Mode::Tile => "repeat",
    }
}

fn noctalia_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reload::RecordingExecutor;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn recognizes_each_desktop_from_its_own_marker() {
        assert_eq!(
            Desktop::detect_with(env(&[("SWAYSOCK", "/run/sway.sock")])),
            Desktop::Sway
        );
        assert_eq!(
            Desktop::detect_with(env(&[("NIRI_SOCKET", "/run/niri.sock")])),
            Desktop::Niri
        );
        assert_eq!(
            Desktop::detect_with(env(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")])),
            Desktop::Hyprland
        );
    }

    #[test]
    fn omarchy_wins_over_the_compositor_it_runs_on() {
        let both = env(&[
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc"),
            ("OMARCHY_PATH", "/usr/share/omarchy"),
        ]);
        assert_eq!(Desktop::detect_with(both), Desktop::Omarchy);
    }

    #[test]
    fn an_unknown_session_notifies_nothing() {
        assert_eq!(Desktop::detect_with(env(&[])), Desktop::None);
        assert_eq!(
            Desktop::detect_with(env(&[("SWAYSOCK", "")])),
            Desktop::None,
            "an empty marker is not a running desktop"
        );
    }

    #[test]
    fn names_round_trip() {
        for desktop in [
            Desktop::Omarchy,
            Desktop::Hyprland,
            Desktop::Sway,
            Desktop::Niri,
            Desktop::None,
        ] {
            assert_eq!(Desktop::from_name(desktop.name()), Some(desktop));
        }
        assert_eq!(Desktop::from_name("OMARCHY"), Some(Desktop::Omarchy));
        assert_eq!(Desktop::from_name("gnome"), None);
    }

    #[test]
    fn talks_to_quickshell_directly_when_it_knows_where_it_lives() {
        let recorder = RecordingExecutor::default();
        let payload = Payload {
            colors: Some(b"foo".to_vec()),
            shell: Some(b"bar".to_vec()),
            shell_config: Some(std::path::PathBuf::from("/usr/share/omarchy/shell")),
        };

        Desktop::Omarchy
            .reload(&recorder, &payload)
            .expect("reload");

        assert_eq!(
            recorder.calls(),
            ["qs ipc -n -p /usr/share/omarchy/shell call -- shell applyTheme Zm9v YmFy"]
        );
    }

    #[test]
    fn hands_omarchy_the_palette_encoded() {
        let recorder = RecordingExecutor::default();
        let payload = Payload {
            colors: Some(b"foo".to_vec()),
            shell: Some(b"bar".to_vec()),
            shell_config: None,
        };

        Desktop::Omarchy
            .reload(&recorder, &payload)
            .expect("reload");

        assert_eq!(
            recorder.calls(),
            ["omarchy-shell shell applyTheme Zm9v YmFy"]
        );
    }

    #[test]
    fn tells_each_compositor_in_its_own_words() {
        let cases = [
            (Desktop::Hyprland, "hyprctl reload"),
            (Desktop::Sway, "swaymsg reload"),
            (Desktop::Niri, "niri msg action do-screen-transition"),
        ];
        for (desktop, expected) in cases {
            let recorder = RecordingExecutor::default();
            desktop
                .reload(&recorder, &Payload::default())
                .expect("reload");
            assert_eq!(recorder.calls(), [expected]);
        }
    }

    #[test]
    fn hands_the_wallpaper_to_noctalia_everywhere_and_to_omarchy_on_omarchy() {
        let recorder = RecordingExecutor::default();
        Desktop::Omarchy
            .set_background(&recorder, std::path::Path::new("/b/img.png"), None)
            .expect("set");
        assert_eq!(
            recorder.calls(),
            [
                "noctalia msg wallpaper-set /b/img.png",
                "omarchy-shell -q background set /b/img.png"
            ]
        );

        let recorder = RecordingExecutor::default();
        Desktop::Hyprland
            .set_background(&recorder, std::path::Path::new("/b/img.png"), None)
            .expect("set");
        assert_eq!(recorder.calls(), ["noctalia msg wallpaper-set /b/img.png"]);
    }

    #[test]
    fn hands_noctalia_the_mode_in_its_own_words() {
        let cases = [
            (Mode::Fill, "\"crop\""),
            (Mode::Fit, "\"fit\""),
            (Mode::Center, "\"center\""),
            (Mode::Stretch, "\"stretch\""),
            (Mode::Tile, "\"repeat\""),
        ];
        for (mode, value) in cases {
            let recorder = RecordingExecutor::default();
            recorder.will_output(&["ok\n"]);
            let delivered = Desktop::Omarchy.set_background_mode(&recorder, mode);
            assert_eq!(delivered.expect("delivered"), ModeDelivery::Delivered);
            assert_eq!(
                recorder.calls(),
                [format!(
                    "noctalia msg config-set wallpaper.fill_mode {value}"
                )]
            );
        }
    }

    #[test]
    fn a_reply_other_than_ok_is_not_a_delivery() {
        for reply in ["", "error: closed\n"] {
            let recorder = RecordingExecutor::default();
            recorder.will_output(&[reply]);
            let error = Desktop::Hyprland
                .set_background_mode(&recorder, Mode::Tile)
                .expect_err("unconfirmed");
            assert!(error.to_string().contains("not confirmed"), "{error}");
        }
    }

    /// Fails every `capture` the way it is built to.
    struct Failing(fn() -> ReloadError);

    impl Executor for Failing {
        fn run(&self, _: &str, _: &[String]) -> Result<(), ReloadError> {
            Ok(())
        }
        fn capture(&self, _: &str, _: &[String]) -> Result<String, ReloadError> {
            Err((self.0)())
        }
    }

    #[test]
    fn no_noctalia_is_no_delivery_and_a_refusal_is_an_error() {
        let missing =
            Failing(|| ReloadError::Spawn("noctalia".into(), std::io::ErrorKind::NotFound.into()));
        let stopped = Failing(|| {
            ReloadError::Failed("noctalia".into(), "error: noctalia is not running".into())
        });
        let refused = Failing(|| ReloadError::Failed("noctalia".into(), "error: no".into()));
        for absent in [missing, stopped] {
            let delivered = Desktop::Hyprland.set_background_mode(&absent, Mode::Tile);
            assert_eq!(delivered.expect("absent"), ModeDelivery::NoInstance);
        }
        assert!(Desktop::Hyprland
            .set_background_mode(&refused, Mode::Tile)
            .is_err());
    }

    #[test]
    fn omarchy_draws_its_wallpaper_in_fill_alone() {
        assert!(Desktop::Omarchy.draws_in(Mode::Fill));
        assert!(!Desktop::Omarchy.draws_in(Mode::Tile));
        assert!(Desktop::Hyprland.draws_in(Mode::Tile));
    }

    #[test]
    fn noctalia_re_reads_the_palette_everywhere_and_omarchy_keeps_its_hooks() {
        let recorder = RecordingExecutor::default();
        Desktop::Omarchy.post_apply(&recorder, "tokyo-night");
        let calls = recorder.calls();
        let ran = |name: &str| calls.iter().any(|c| c.trim_end() == name);
        assert!(ran("noctalia msg color-scheme-set custom riso"));
        for hook in [
            "omarchy-theme-set-icons",
            "omarchy-restart-terminal",
            "omarchy-theme-set-hunk",
            "omarchy-theme-set-qt",
            "omarchy-theme-set-hermes",
            "omarchy-theme-set-t3code",
            "omarchy-theme-set-herdr-app",
            "omarchy-theme-set-login",
            "omarchy-theme-set-vscode",
            "omarchy-theme-set-fcitx5",
        ] {
            assert!(ran(hook), "{hook} did not run");
        }
        assert_eq!(
            calls.last().map(String::as_str),
            Some("omarchy-hook theme-set tokyo-night"),
            "the user's hooks run last, after every retint"
        );

        let recorder = RecordingExecutor::default();
        Desktop::Hyprland.post_apply(&recorder, "tokyo-night");
        assert_eq!(
            recorder.calls(),
            ["noctalia msg color-scheme-set custom riso"]
        );
    }

    #[test]
    fn none_runs_nothing_at_all() {
        let recorder = RecordingExecutor::default();
        Desktop::None
            .reload(&recorder, &Payload::default())
            .expect("reload");
        assert!(recorder.calls().is_empty());
    }
}

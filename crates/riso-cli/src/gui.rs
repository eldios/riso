//! The GUI picker: the carousel, a Quickshell strip of previews.
//!
//! The QML ships inside the binary and is written out where the session can
//! read it; every hook points back at this same executable. The apply hooks
//! can be overridden through the environment, which is how a machine's own
//! wrapper takes over the handoff to whatever shells it runs.

use std::path::PathBuf;

use crate::data::{Forward, Purpose, What};

const CAROUSEL_QML: &str = include_str!("../../../carousel/shell.qml");

/// Where the carousel's QML is written: the session's runtime directory, or
/// riso's cache. Never the shared temporary directory, where another user
/// could have planted the path first and the session would run their QML.
fn carousel_dir(runtime: Option<std::ffi::OsString>, cache: PathBuf) -> PathBuf {
    match runtime.filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("riso-carousel"),
        None => cache.join("carousel"),
    }
}

pub fn run(what: What, purpose: Purpose, forward: &Forward) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .into_owned();

    let base = carousel_dir(
        std::env::var_os("XDG_RUNTIME_DIR"),
        crate::paths::cache_dir()?,
    );
    riso_core::atomic::write_atomic(&base.join("shell.qml"), CAROUSEL_QML)
        .map_err(|e| e.to_string())?;

    let hooks = hooks(&shell_quote(&exe), &what, forward)?;
    let apply = match purpose {
        // Looking must not run anything: the pick lands on a no-op.
        Purpose::Browse => "true".to_owned(),
        Purpose::Apply | Purpose::Install => hooks.apply,
    };

    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new("quickshell")
        .arg("-n")
        .arg("-p")
        .arg(&base)
        .env("RISO_CAROUSEL_LIST", hooks.list)
        .env("RISO_CAROUSEL_APPLY", apply)
        .env("RISO_CAROUSEL_CURRENT", hooks.current)
        .exec();
    Err(if error.kind() == std::io::ErrorKind::NotFound {
        "quickshell is not installed: the --gui carousel runs on it. \
         Install quickshell, or use --tui for the terminal picker."
            .to_owned()
    } else {
        format!("could not run quickshell: {error}")
    })
}

/// The three shell commands the carousel runs: what to list, what is
/// current, and what a pick runs, with the pick appended as `"$1"`.
struct Hooks {
    list: String,
    current: String,
    apply: String,
}

/// The carousel's commands, carrying the options the picker was given.
///
/// A machine's apply wrapper, named in the environment, takes the pick
/// alone; options given on the command line need riso's own command, so
/// they take precedence over it.
fn hooks(exe: &str, what: &What, forward: &Forward) -> Result<Hooks, String> {
    let list_options = shell_words(&forward.list_options())?;
    let options = shell_words(&forward.options)?;
    let (data, wrapper, command) = match what {
        What::Backgrounds => (
            "backgrounds".to_owned(),
            Some("RISO_CAROUSEL_APPLY_BG"),
            "backgrounds set".to_owned(),
        ),
        What::Themes => (
            "themes".to_owned(),
            Some("RISO_CAROUSEL_APPLY"),
            "theme set".to_owned(),
        ),
        // Installing goes through this binary always: the machine's apply
        // wrapper carries themes to shells, which is not what a catalog
        // pick means.
        What::Catalog(url) => {
            let url = shell_quote(url);
            (
                format!("catalog --catalog {url}"),
                None,
                format!("theme install --from-catalog --catalog {url}"),
            )
        }
    };
    let wrapper = wrapper
        .filter(|_| forward.options.is_empty())
        .and_then(|env| std::env::var(env).ok())
        .filter(|command| !command.trim().is_empty());
    let current = match what {
        What::Catalog(_) => "true".to_owned(),
        _ => format!("{exe} carousel-data {data} --current{list_options}"),
    };
    Ok(Hooks {
        list: format!("{exe} carousel-data {data}{list_options}"),
        current,
        apply: wrapper.unwrap_or_else(|| format!("{exe} {command}{options} --")),
    })
}

/// Each value as a single-quoted shell word, each preceded by a space.
fn shell_words(values: &[std::ffi::OsString]) -> Result<String, String> {
    values.iter().try_fold(String::new(), |mut words, value| {
        let value = value
            .to_str()
            .ok_or_else(|| format!("--gui needs UTF-8 options: {}", value.to_string_lossy()))?;
        words.push(' ');
        words.push_str(&shell_quote(value));
        Ok(words)
    })
}

/// `value` as one single-quoted shell word, whatever it contains.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::{carousel_dir, shell_quote};
    use std::path::PathBuf;

    #[test]
    fn quotes_a_value_into_one_inert_shell_word() {
        let hostile = "https://x.test/i.json?a=1&b=$(id);'q'";
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("printf %s {}", shell_quote(hostile)))
            .output()
            .expect("sh");
        assert_eq!(String::from_utf8_lossy(&output.stdout), hostile);
    }

    #[test]
    fn the_carousel_never_lands_in_the_shared_temporary_directory() {
        let cache = PathBuf::from("/home/u/.cache/riso");
        assert_eq!(
            carousel_dir(Some("/run/user/1000".into()), cache.clone()),
            PathBuf::from("/run/user/1000/riso-carousel")
        );
        for runtime in [None, Some("".into())] {
            assert_eq!(carousel_dir(runtime, cache.clone()), cache.join("carousel"));
        }
    }
}

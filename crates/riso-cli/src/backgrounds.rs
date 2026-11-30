//! `riso backgrounds`: the current-background link, its mode, and the
//! desktop that draws it.

use std::path::{Path, PathBuf};

use riso_core::background::{self, Mode, ModeError};
use riso_core::desktop::Desktop;
use riso_core::reload::ProcessExecutor;

use crate::cli::BgAction;
use crate::data;
use crate::output::{emit, OutputFormat};
use crate::paths::{omarchy_shell_config, painter, state_or_default};

pub(crate) fn run(action: BgAction, output: OutputFormat) -> Result<(), String> {
    match action {
        BgAction::Set {
            image,
            gui,
            tui,
            state,
            no_reload,
        } => set(image, gui, tui, state, no_reload, output),
        BgAction::Next { state, no_reload } => next(state, no_reload, output),
        BgAction::Mode {
            mode,
            state,
            no_reload,
        } => set_mode(mode, state, no_reload, output),
        BgAction::Get { state } => get(state, output),
    }
}

fn set(
    image: Option<PathBuf>,
    gui: bool,
    tui: bool,
    state: Option<PathBuf>,
    no_reload: bool,
    output: OutputFormat,
) -> Result<(), String> {
    if gui || tui {
        let mut options = Vec::new();
        data::push_option(&mut options, "--state", state.clone());
        if no_reload {
            options.push("--no-reload".into());
        }
        let forward = data::Forward {
            state,
            options,
            ..data::Forward::default()
        };
        return data::pick(gui, data::What::Backgrounds, data::Purpose::Apply, &forward);
    }
    let Some(image) = image else {
        return Err("an image is needed, or --gui/--tui to pick one".to_owned());
    };
    let state = state_or_default(state)?;
    set_background(&image, &state, no_reload, output)
}

fn next(state: Option<PathBuf>, no_reload: bool, output: OutputFormat) -> Result<(), String> {
    let state = state_or_default(state)?;
    // set_background links the canonical path, and theme set links one
    // through whatever the state dir is reached by: compare both sides
    // canonically, or a state dir behind a symlink never advances.
    let images: Vec<PathBuf> = background::candidates(
        &[state.join("current/theme/backgrounds")],
        Desktop::detect().media().with(painter().as_ref()),
    )
    .into_iter()
    .map(canonical)
    .collect();
    let showing = background::current(&state.join("current/background")).map(canonical);
    let Some(chosen) = background::next(&images, showing.as_deref()) else {
        return Err("the current theme ships no backgrounds".to_owned());
    };
    set_background(&chosen, &state, no_reload, output)
}

/// The path with every symlink resolved, or as given when it cannot be.
fn canonical(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

fn set_mode(
    mode: Option<String>,
    state: Option<PathBuf>,
    no_reload: bool,
    output: OutputFormat,
) -> Result<(), String> {
    let state = state_or_default(state)?;
    let Some(name) = mode else {
        let mode = background::mode(&state).map_err(|e| e.to_string())?;
        if !emit(output, &serde_json::json!({ "mode": mode.name() }))? {
            println!("{}", mode.name());
        }
        return Ok(());
    };
    let mode = Mode::from_name(&name).ok_or_else(|| format!("unknown mode '{name}'"))?;
    if no_reload {
        background::change_mode(&state, mode, None).map_err(|e| e.to_string())?;
        return report_mode(mode, output);
    }
    let desktop = Desktop::detect();
    if !desktop.draws_in(mode) {
        eprintln!(
            "riso: {} draws its wallpaper in fill only; {} reaches background-command and Noctalia",
            desktop.name(),
            mode.name()
        );
    }
    // Only a failure to record stops here; one to deliver is reported with
    // the repaint's below.
    let delivered = match background::change_mode(&state, mode, Some((desktop, &ProcessExecutor))) {
        Err(ModeError::Io(e)) => return Err(e.to_string()),
        other => other,
    };
    report_mode(mode, output)?;
    // The wallpaper on show is drawn again, so the new mode is seen now
    // rather than at the next change.
    let painted = match (
        background::current(&state.join("current/background")),
        painter(),
    ) {
        (Some(image), Some(painter)) => painter.paint(&ProcessExecutor, &image, mode),
        _ => Ok(()),
    };
    let failures: Vec<String> = [
        delivered.err().map(|e| e.to_string()),
        painted.err().map(|e| e.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    match failures.as_slice() {
        [] => Ok(()),
        errors => Err(errors.join("; ")),
    }
}

fn report_mode(mode: Mode, output: OutputFormat) -> Result<(), String> {
    if !emit(output, &serde_json::json!({ "mode": mode.name() }))? {
        println!("mode {}", mode.name());
    }
    Ok(())
}

fn get(state: Option<PathBuf>, output: OutputFormat) -> Result<(), String> {
    let state = state_or_default(state)?;
    let image = background::current(&state.join("current/background"));
    let mode = background::mode(&state).map_err(|e| e.to_string())?;
    if !emit(
        output,
        &serde_json::json!({ "image": image, "mode": mode.name() }),
    )? {
        match &image {
            Some(path) => println!("{}", path.display()),
            None => println!("none"),
        }
        println!("mode {}", mode.name());
    }
    Ok(())
}

/// Point the current-background link at `image` and tell whatever draws
/// it: the desktop, and the configured command.
pub(crate) fn set_background(
    image: &Path,
    state: &Path,
    no_reload: bool,
    output: OutputFormat,
) -> Result<(), String> {
    let image = std::fs::canonicalize(image).map_err(|e| format!("{}: {e}", image.display()))?;
    if !image.is_file() {
        return Err(format!("{}: not a file", image.display()));
    }
    background::link(&state.join("current/background"), &image).map_err(|e| e.to_string())?;

    // Record the pick against the theme showing it, so returning to that
    // theme returns to this image instead of starting its list over.
    if let Some(theme) = data::current_theme(state) {
        let _ = background::remember(state, &theme, &image);
    }

    // Both are told even when one fails, as theme set does; then every
    // failure is reported.
    let mut failures = Vec::new();
    if !no_reload {
        let desktop = Desktop::detect();
        let shown =
            desktop.set_background(&ProcessExecutor, &image, omarchy_shell_config().as_deref());
        failures.extend(shown.err().map(|e| e.to_string()));
        match background::mode(state) {
            Ok(mode) => {
                let delivered = background::deliver_pending_mode(desktop, &ProcessExecutor, state);
                failures.extend(delivered.err().map(|e| e.to_string()));
                let painted =
                    painter().map(|painter| painter.paint(&ProcessExecutor, &image, mode));
                failures.extend(painted.and_then(Result::err).map(|e| e.to_string()));
            }
            Err(e) => failures.push(e.to_string()),
        }
    }
    if !emit(output, &serde_json::json!({ "background": image }))? {
        println!("background {}", image.display());
    }
    match failures.as_slice() {
        [] => Ok(()),
        errors => Err(errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")),
    }
}

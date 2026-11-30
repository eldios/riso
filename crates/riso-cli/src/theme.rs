//! `riso theme`: apply, list, install, update, validate, remove.

use std::path::{Path, PathBuf};

use riso_core::apply::{apply, Parts, Request};
use riso_core::catalog;
use riso_core::desktop::Desktop;
use riso_core::reload::ProcessExecutor;
use riso_core::validate;

use crate::check;
use crate::cli::ThemeAction;
use crate::data;
use crate::output::{emit, report_warnings, OutputFormat};
use crate::paths::{
    home_dir, omarchy_path, omarchy_shell_config, painter, state_or_default, user_plugin_dir,
    user_theme_dir,
};

pub(crate) fn run(action: ThemeAction, output: OutputFormat) -> Result<(), String> {
    match action {
        ThemeAction::Set {
            name,
            gui,
            tui,
            theme_dirs,
            template_dirs,
            state,
            no_reload,
            no_builtin,
            desktop,
            plugin_dirs,
        } => {
            let options = SetOptions {
                theme_dirs,
                template_dirs,
                state,
                no_reload,
                no_builtin,
                desktop,
                plugin_dirs,
            };
            if gui || tui {
                let forward = options.forward();
                return data::pick(gui, data::What::Themes, data::Purpose::Apply, &forward);
            }
            let Some(name) = name else {
                return Err("a theme name is needed, or --gui/--tui to pick one".to_owned());
            };
            set(&build_request(name, options)?, output)
        }
        ThemeAction::Get { state } => get(state, output),
        ThemeAction::List {
            theme_dirs,
            gui,
            tui,
        } => {
            if gui || tui {
                let forward = data::Forward {
                    theme_dirs,
                    ..data::Forward::default()
                };
                return data::pick(gui, data::What::Themes, data::Purpose::Browse, &forward);
            }
            list(theme_dirs, output)
        }
        ThemeAction::Install {
            source,
            gui,
            tui,
            into,
            catalog,
            name,
            trust,
            from_catalog,
        } => {
            if gui || tui {
                let mut options = Vec::new();
                data::push_option(&mut options, "--into", into);
                data::push_option(&mut options, "--name", name);
                if trust {
                    options.push("--trust".into());
                }
                let forward = data::Forward {
                    options,
                    ..data::Forward::default()
                };
                let what = data::What::Catalog(catalog.url);
                return data::pick(gui, what, data::Purpose::Install, &forward);
            }
            let Some(source) = source else {
                return Err(
                    "a theme name or git URL is needed, or --gui/--tui to browse".to_owned(),
                );
            };
            let source = if from_catalog {
                Source::Catalog(&source)
            } else {
                Source::parse(&source)
            };
            install(source, into, &catalog.url, name, trust, output)
        }
        ThemeAction::Update {
            name,
            into,
            catalog,
            trust,
            quiet,
        } => update(name, into, &catalog.url, trust, quiet, output),
        ThemeAction::Validate { path, warn_only } => run_validate(&path, warn_only, output),
        ThemeAction::Remove { name, into } => remove(&name, into, output),
    }
}

/// Restore the built-in theme, reporting rather than failing: it is a
/// way out of having nothing, so refusing to continue would defeat it.
fn seed_fallback(dir: &Path) {
    match catalog::seed_fallback(dir) {
        Ok(path) => eprintln!(
            "riso: no themes found, wrote the built-in one to {}",
            path.display()
        ),
        Err(e) => eprintln!("riso: could not write the built-in theme: {e}"),
    }
}

fn resolve_desktop(named: Option<String>) -> Result<Desktop, String> {
    match named {
        Some(name) => Desktop::from_name(&name).ok_or_else(|| format!("unknown desktop '{name}'")),
        None => Ok(Desktop::detect()),
    }
}

/// The search path for a set, seeding the built-in theme when the
/// machine has none at all: it is written out as an ordinary theme
/// rather than special-cased.
fn theme_dirs_for_set(theme_dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut dirs = if theme_dirs.is_empty() {
        catalog::default_theme_dirs()
    } else {
        theme_dirs
    };
    if catalog::installed(&dirs, None).is_empty() {
        if let Some(user) = catalog::user_theme_dir() {
            seed_fallback(&user);
            if !dirs.contains(&user) {
                dirs.push(user);
            }
        }
    }
    dirs
}

/// On an Omarchy system its template layers apply by default: the
/// user's own, then the desktop's. Explicit flags replace them entirely.
fn template_dirs_for_set(template_dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    if !template_dirs.is_empty() {
        return template_dirs;
    }
    let Some(omarchy) = omarchy_path() else {
        return template_dirs;
    };
    let mut dirs = Vec::new();
    if let Ok(home) = home_dir() {
        dirs.push(home.join(".config/omarchy/themed"));
    }
    dirs.push(omarchy.join("default/themed"));
    dirs
}

/// The flags of `theme set`, as the command line hands them over.
struct SetOptions {
    theme_dirs: Vec<PathBuf>,
    template_dirs: Vec<PathBuf>,
    state: Option<PathBuf>,
    no_reload: bool,
    no_builtin: bool,
    desktop: Option<String>,
    plugin_dirs: Vec<PathBuf>,
}

impl SetOptions {
    /// The same flags for the `theme set` a picker runs on its pick.
    fn forward(self) -> data::Forward {
        let mut options = Vec::new();
        data::push_option(&mut options, "--themes", self.theme_dirs.clone());
        data::push_option(&mut options, "--templates", self.template_dirs);
        data::push_option(&mut options, "--state", self.state.clone());
        data::push_option(&mut options, "--desktop", self.desktop);
        data::push_option(&mut options, "--plugins", self.plugin_dirs);
        for (flag, set) in [
            ("--no-reload", self.no_reload),
            ("--no-builtin", self.no_builtin),
        ] {
            if set {
                options.push(flag.into());
            }
        }
        data::Forward {
            state: self.state,
            theme_dirs: self.theme_dirs,
            options,
        }
    }
}

fn build_request(name: String, options: SetOptions) -> Result<Request, String> {
    let state_dir = state_or_default(options.state)?;
    Ok(Request {
        name,
        theme_dirs: theme_dirs_for_set(options.theme_dirs),
        template_dirs: template_dirs_for_set(options.template_dirs),
        state_dir,
        background_dirs: Vec::new(),
        hooks: Vec::new(),
        parts: Parts::default(),
        builtin_templates: !options.no_builtin,
        plugin_dirs: if options.plugin_dirs.is_empty() {
            vec![user_plugin_dir()?]
        } else {
            options.plugin_dirs
        },
        home: home_dir()?,
        desktop: resolve_desktop(options.desktop)?,
        shell_config: omarchy_shell_config(),
        skip_reload: options.no_reload,
        painter: painter(),
    })
}

fn set(request: &Request, output: OutputFormat) -> Result<(), String> {
    let applied = apply(request, &ProcessExecutor).map_err(|e| e.to_string())?;
    report_warnings(&applied.warnings);
    for (config, fragment) in check::unproduced_fragments(&check::config_home(), &applied.target) {
        eprintln!(
            "riso: {} includes {}, which no theme file or template produced",
            config.display(),
            fragment.display()
        );
    }
    let desktop = request.desktop.name();
    let plugins: Vec<_> = applied
        .plugins
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "written": p.written,
                "skipped": p.skipped,
                "failed": p.failed,
            })
        })
        .collect();
    let summary = serde_json::json!({
        "theme": applied.name,
        "target": applied.target,
        "rendered": applied.report.rendered().count(),
        "kept": applied.report.kept().count(),
        "desktop": desktop,
        "background": applied.background,
        "plugins": plugins,
    });
    if !emit(output, &summary)? {
        println!(
            "applied {} to {} ({} rendered, {} from the theme, desktop: {desktop})",
            applied.name,
            applied.target.display(),
            applied.report.rendered().count(),
            applied.report.kept().count(),
        );
        if let Some(background) = &applied.background {
            println!("background {}", background.display());
        }
        for plugin in applied.plugins.iter().filter(|p| p.skipped.is_none()) {
            println!(
                "plugin {} wrote {} file(s)",
                plugin.id,
                plugin.written.len()
            );
        }
    }
    for plugin in &applied.plugins {
        if let Some(reason) = &plugin.skipped {
            eprintln!("riso: skipped plugin {}: {reason}", plugin.id);
        }
        if let Some(reason) = &plugin.failed {
            eprintln!(
                "riso: plugin {} stopped after writing {} file(s): {reason}",
                plugin.id,
                plugin.written.len()
            );
        }
    }
    // The theme is in place; the desktop or the configured command failing
    // is still a failure the exit status has to carry.
    let failures: Vec<String> = [
        applied.reload_error.map(|e| e.to_string()),
        applied.painter_error.map(|e| e.to_string()),
        applied.mode_error.map(|e| e.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    match failures.as_slice() {
        [] => Ok(()),
        errors => Err(errors.join("; ")),
    }
}

fn get(state: Option<PathBuf>, output: OutputFormat) -> Result<(), String> {
    let state = state_or_default(state)?;
    let Some(name) = data::current_theme(&state) else {
        return Err("no theme is applied".to_owned());
    };
    if !emit(output, &serde_json::json!({ "name": name }))? {
        println!("{name}");
    }
    Ok(())
}

fn list(theme_dirs: Vec<PathBuf>, output: OutputFormat) -> Result<(), String> {
    let user = user_theme_dir()?;
    let mut dirs = if theme_dirs.is_empty() {
        // installed() lets the first occurrence win, the reverse of the
        // overlay order the search path is written in.
        let mut defaults = catalog::default_theme_dirs();
        defaults.reverse();
        defaults
    } else {
        theme_dirs
    };
    if !dirs.contains(&user) {
        dirs.insert(0, user.clone());
    }
    let mut found = catalog::installed(&dirs, Some(&user));
    if found.is_empty() {
        seed_fallback(&user);
        found = catalog::installed(&dirs, Some(&user));
    }
    let rows: Vec<_> = found
        .into_iter()
        .map(|theme| {
            serde_json::json!({
                "name": theme.name,
                "path": theme.path,
                "read_only": !theme.removable,
            })
        })
        .collect();
    if !emit(output, &rows)? {
        for row in &rows {
            let tag = if row["read_only"] == true {
                "\t(read-only)"
            } else {
                ""
            };
            println!(
                "{}\t{}{tag}",
                row["name"].as_str().unwrap_or_default(),
                row["path"].as_str().unwrap_or_default(),
            );
        }
    }
    Ok(())
}

/// What `theme install` was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source<'a> {
    /// A git URL, cloned as is.
    Git(&'a str),
    /// A name looked up in the catalog.
    Catalog(&'a str),
}

impl<'a> Source<'a> {
    /// A git URL is taken as is; anything else is a catalog name.
    fn parse(source: &'a str) -> Self {
        if source.contains("://") || source.contains('@') {
            Source::Git(source)
        } else {
            Source::Catalog(source)
        }
    }
}

/// The repository and pinned revision a source stands for.
fn resolve_source(source: Source, index_url: &str) -> Result<(String, Option<String>), String> {
    let name = match source {
        Source::Git(url) => return Ok((url.to_owned(), None)),
        Source::Catalog(name) => name,
    };
    let index = catalog::fetch_index(&ProcessExecutor, index_url).map_err(|e| e.to_string())?;
    let entry = index
        .find(name)
        .ok_or_else(|| format!("no theme named '{name}' in the catalog"))?;
    if let Some(reason) = &entry.yanked {
        return Err(format!("'{name}' was withdrawn from the catalog: {reason}"));
    }
    entry.check().map_err(|e| e.to_string())?;
    Ok((entry.repo.clone(), entry.rev.clone()))
}

/// Fatal findings, each reported, in a theme that just arrived.
fn fatal_findings(path: &Path, name: &str, quiet: bool) -> Result<usize, String> {
    let findings = validate::validate(path).map_err(|e| e.to_string())?;
    let fatal: Vec<_> = findings.iter().filter(|f| f.is_fatal()).collect();
    if !quiet {
        for finding in &fatal {
            eprintln!("riso: REFUSE {name}: {}", finding.describe());
        }
    }
    Ok(fatal.len())
}

fn install(
    source: Source,
    into: Option<PathBuf>,
    index_url: &str,
    name: Option<String>,
    trust: bool,
    output: OutputFormat,
) -> Result<(), String> {
    let into = match into {
        Some(dir) => dir,
        None => user_theme_dir()?,
    };
    let (repo, rev) = resolve_source(source, index_url)?;
    let name = name.unwrap_or_else(|| catalog::name_from_repo(&repo));
    if !catalog::is_safe_name(&name) {
        return Err(format!("'{name}' is not usable as a directory name"));
    }
    let path = into.join(&name);
    if path.exists() {
        return Err(catalog::CatalogError::Installed(name).to_string());
    }
    // Cloned and judged under a hidden name, which no listing and no
    // theme set sees, and moved into place only once it passed.
    let staging = format!(".{name}.riso-install-{}", std::process::id());
    let staged = catalog::install_from_git(
        &ProcessExecutor,
        &repo,
        rev.as_deref(),
        &staging,
        &into,
        catalog::THEME_FILES,
    )
    .map_err(|e| e.to_string())?;
    let discard = |error: String| {
        let _ = std::fs::remove_dir_all(&staged);
        error
    };

    // The same gate the catalog runs, because this theme may never have
    // passed through one: a clone straight from a git URL is exactly the
    // case the client-side check exists for. Only the findings that make
    // a theme unsafe matter here; catalog policy (the licence) belongs
    // to `theme validate` and the CI that runs it.
    let fatal = fatal_findings(&staged, &name, false).map_err(discard)?;
    if fatal > 0 && !trust {
        return Err(discard(format!(
            "'{name}' is not just data: {fatal} finding(s) make it unsafe, nothing was installed; --trust installs it anyway"
        )));
    }
    std::fs::rename(&staged, &path).map_err(|e| discard(format!("{}: {e}", path.display())))?;
    if fatal > 0 {
        eprintln!("riso: kept on your say-so: --trust accepted {fatal} finding(s)");
    }
    if !emit(
        output,
        &serde_json::json!({ "installed": name, "path": path }),
    )? {
        println!("installed {name} to {}", path.display());
    }
    Ok(())
}

/// How one `update` run talks: -q says nothing and lets the exit code
/// speak, -o json/yaml keeps the machine report, plain human mode
/// narrates each theme as it happens.
struct Voice {
    quiet: bool,
    verbose: bool,
}

impl Voice {
    fn say(&self, text: &str) {
        if self.verbose {
            println!("{text}");
        }
    }

    fn progress(&self, text: &str) {
        if self.verbose {
            print!("{text}");
            use std::io::Write;
            std::io::stdout().flush().ok();
        }
    }

    /// A problem, on the narrated line when narrating, on stderr otherwise.
    fn problem(&self, theme: &str, narrated: &str, plain: &str) {
        if self.verbose {
            println!("{narrated}");
        } else if !self.quiet {
            eprintln!("riso: {theme}: {plain}");
        }
    }
}

struct Tally {
    updated: usize,
    current: usize,
    skipped: usize,
    failed: usize,
    /// Themes left as installed that only --trust would admit today.
    untrusted: usize,
    report: Vec<serde_json::Value>,
}

fn short(rev: &str) -> &str {
    &rev[..rev.len().min(7)]
}

/// The themes an update covers: one by name, or every clone installed.
fn update_targets(name: Option<&str>, into: &Path) -> Result<Vec<PathBuf>, String> {
    match name {
        Some(name) => {
            let path = into.join(name);
            if !path.is_dir() {
                return Err(format!("nothing named '{name}' is installed"));
            }
            Ok(vec![path])
        }
        None => Ok(catalog::installed(&[into.to_path_buf()], Some(into))
            .into_iter()
            .map(|theme| theme.path)
            .collect()),
    }
}

/// Fetch one theme and, when it moved, hold it to the same gate an
/// install passes: an update that turns a theme into a program is never
/// checked out.
fn update_one(
    path: &Path,
    theme: &str,
    rev: Option<&str>,
    trust: bool,
    voice: &Voice,
    tally: &mut Tally,
) -> Result<(), String> {
    let outcome = match catalog::update_from_git(&ProcessExecutor, path, rev) {
        Ok(outcome) => outcome,
        Err(error) => {
            tally.failed += 1;
            voice.problem(theme, &format!("failed: {error}"), &error.to_string());
            // The fetch failing leaves the installed theme where it was, and
            // theme set keeps applying it: it is held to the gate all the same.
            let row = recheck(path, theme, "failed", voice, tally)?;
            tally.report.push(row);
            return Ok(());
        }
    };
    let result = match outcome {
        catalog::Updated::NotAClone => {
            tally.skipped += 1;
            voice.say("not a git clone, skipped");
            recheck(path, theme, "no git history", voice, tally)?
        }
        catalog::Updated::Current => {
            tally.current += 1;
            voice.say("already up to date");
            recheck(path, theme, "up to date", voice, tally)?
        }
        catalog::Updated::Staged(candidate) => judge(candidate, theme, trust, voice, tally)?,
    };
    tally.report.push(result);
    Ok(())
}

/// Hold a staged revision to the gate an install passes, and move the
/// theme to it only once it passed: until then `theme set` keeps reading
/// the revision that was trusted.
fn judge(
    candidate: catalog::Candidate,
    theme: &str,
    trust: bool,
    voice: &Voice,
    tally: &mut Tally,
) -> Result<serde_json::Value, String> {
    let (from, to) = (candidate.from.clone(), candidate.to.clone());
    voice.progress(&format!("validating {}... ", short(&to)));
    // A theme the gate could not read is not one it passed.
    let fatal = match fatal_findings(&candidate.staged, theme, voice.quiet) {
        Ok(fatal) => fatal,
        Err(error) => {
            candidate.discard(&ProcessExecutor);
            return Err(error);
        }
    };
    if fatal > 0 && !trust {
        candidate.discard(&ProcessExecutor);
        tally.failed += 1;
        voice.problem(
            theme,
            &format!(
                "refused ({fatal} finding(s)), kept {}; --trust accepts it",
                short(&from)
            ),
            &format!(
                "update refused ({fatal} finding(s)), kept {}; --trust accepts it",
                short(&from)
            ),
        );
        return Ok(serde_json::json!({ "theme": theme, "result": "refused" }));
    }
    if let Err(error) = candidate.publish(&ProcessExecutor) {
        tally.failed += 1;
        voice.problem(theme, &format!("failed: {error}"), &error.to_string());
        return Ok(serde_json::json!({ "theme": theme, "result": "failed" }));
    }
    tally.updated += 1;
    voice.say(&format!("updated {} -> {}", short(&from), short(&to)));
    Ok(serde_json::json!({ "theme": theme, "result": "updated", "from": from, "to": to }))
}

/// Hold a theme that did not move to today's gate, and report what only
/// --trust would admit. It was installed under an older gate, or trusted
/// then; nothing is removed or changed, and theme set keeps applying it.
fn recheck(
    path: &Path,
    theme: &str,
    result: &str,
    voice: &Voice,
    tally: &mut Tally,
) -> Result<serde_json::Value, String> {
    let findings = validate::validate(path).map_err(|e| e.to_string())?;
    let fatal: Vec<String> = findings
        .iter()
        .filter(|f| f.is_fatal())
        .map(validate::Finding::describe)
        .collect();
    if !fatal.is_empty() {
        tally.untrusted += 1;
        for finding in &fatal {
            voice.problem(
                theme,
                &format!("  needs --trust: {finding}"),
                &format!("needs --trust: {finding}"),
            );
        }
    }
    Ok(serde_json::json!({ "theme": theme, "result": result, "needs_trust": fatal }))
}

fn update(
    name: Option<String>,
    into: Option<PathBuf>,
    index_url: &str,
    trust: bool,
    quiet: bool,
    output: OutputFormat,
) -> Result<(), String> {
    let into = match into {
        Some(dir) => dir,
        None => user_theme_dir()?,
    };
    // The catalog is a hint, not a gate: a theme it does not carry updates
    // from its own origin. Failing to fetch it only means no revisions are
    // pinned.
    let index = catalog::fetch_index(&ProcessExecutor, index_url).ok();
    let targets = update_targets(name.as_deref(), &into)?;
    let voice = Voice {
        quiet,
        verbose: !quiet && output == OutputFormat::Human,
    };
    let total = targets.len();
    voice.say(&format!(
        "updating {total} theme{} in {}",
        if total == 1 { "" } else { "s" },
        into.display()
    ));

    let mut tally = Tally {
        updated: 0,
        current: 0,
        skipped: 0,
        failed: 0,
        untrusted: 0,
        report: Vec::new(),
    };
    for (i, path) in targets.iter().enumerate() {
        let theme = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        voice.progress(&format!("[{}/{total}] {theme}: fetching... ", i + 1));
        // A pinned install sits on a commit; without a catalog entry there
        // is no telling whether that pin still holds, and the origin's tip
        // is not an answer.
        let entry = index.as_ref().and_then(|i| i.find(&theme));
        if entry.is_none()
            && path.join(".git").exists()
            && catalog::is_detached(&ProcessExecutor, path)
        {
            tally.failed += 1;
            let why = if index.is_none() {
                "pinned by the catalog, which could not be reached; kept as is"
            } else {
                "pinned, and the catalog has no entry by this name; kept as is"
            };
            voice.problem(theme.as_str(), why, why);
            tally
                .report
                .push(serde_json::json!({ "theme": theme, "result": "failed" }));
            continue;
        }
        match entry.map(catalog::Entry::pin).transpose() {
            Ok(rev) => update_one(path, &theme, rev.flatten(), trust, &voice, &mut tally)?,
            Err(error) => {
                tally.failed += 1;
                voice.problem(
                    theme.as_str(),
                    &format!("failed: {error}"),
                    &error.to_string(),
                );
                tally
                    .report
                    .push(serde_json::json!({ "theme": theme, "result": "failed" }));
            }
        }
    }

    voice.say(&format!(
        "{} updated, {} already current, {} skipped, {} failed, {} need --trust",
        tally.updated, tally.current, tally.skipped, tally.failed, tally.untrusted
    ));
    if !quiet && output != OutputFormat::Human {
        emit(output, &tally.report)?;
    }
    if tally.failed > 0 {
        if quiet {
            std::process::exit(1);
        }
        return Err(format!(
            "{} theme update(s) did not go through",
            tally.failed
        ));
    }
    Ok(())
}

fn run_validate(path: &Path, warn_only: bool, output: OutputFormat) -> Result<(), String> {
    let findings = validate::validate(path).map_err(|e| e.to_string())?;
    let fatal = findings.iter().filter(|f| f.is_fatal()).count();
    let report = serde_json::json!({
        "path": path,
        "fatal": fatal,
        "findings": findings
            .iter()
            .map(|f| serde_json::json!({
                "severity": if f.is_fatal() { "refuse" } else { "warn" },
                "message": f.describe(),
            }))
            .collect::<Vec<_>>(),
    });
    if !emit(output, &report)? {
        if findings.is_empty() {
            println!("{}: clean", path.display());
        }
        for finding in &findings {
            let tag = if finding.is_fatal() {
                "REFUSE"
            } else {
                "warn  "
            };
            println!("{tag} {}", finding.describe());
        }
    }
    if fatal > 0 && !warn_only {
        return Err(format!(
            "{fatal} finding(s) make this theme unsafe: theme install and theme update refuse it unless given --trust"
        ));
    }
    Ok(())
}

fn remove(name: &str, into: Option<PathBuf>, output: OutputFormat) -> Result<(), String> {
    let into = match into {
        Some(dir) => dir,
        None => user_theme_dir()?,
    };
    let path =
        catalog::remove(name, std::slice::from_ref(&into), &into).map_err(|e| e.to_string())?;
    if !emit(output, &serde_json::json!({ "removed": path }))? {
        println!("removed {}", path.display());
    }
    Ok(())
}

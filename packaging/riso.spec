# Builds from an already-compiled binary, so the same artifact ships in every
# package. Run `cargo build --release` first.
Name:           riso
Version:        0.8.1
Release:        1%{?dist}
Summary:        Ricing framework for Linux desktops

License:        MIT
URL:            https://github.com/eldios/riso

# Fetched at run time to install themes and plugins.
Requires:       git
Requires:       curl

%description
riso renders a theme into the configuration files a desktop reads. A theme is
data: a palette, some typography, optionally a wallpaper. Everything else is
generated, so adding support for an application does not make existing themes
incomplete.

%install
install -Dm755 %{_sourcedir}/riso %{buildroot}%{_bindir}/riso
install -Dm644 %{_sourcedir}/riso.1 %{buildroot}%{_mandir}/man1/riso.1
install -Dm644 %{_sourcedir}/LICENSE %{buildroot}%{_datadir}/licenses/%{name}/LICENSE
install -Dm644 %{_sourcedir}/NOTICE %{buildroot}%{_datadir}/doc/%{name}/NOTICE
install -Dm644 %{_sourcedir}/README.md %{buildroot}%{_datadir}/doc/%{name}/README.md

%files
%{_bindir}/riso
%{_mandir}/man1/riso.1*
%license %{_datadir}/licenses/%{name}/LICENSE
%doc %{_datadir}/doc/%{name}/NOTICE
%doc %{_datadir}/doc/%{name}/README.md

%changelog
* Sat Nov 28 2026 Emanuele Calo <me@lele.rip> - 0.8.1-1
- validate no longer warns about a missing licence when the theme has one under another accepted name
- the Nix package builds again: its tests get the curl they call
- a background command that plays videos gets an image's loop from backgrounds/loops/ in its place
- validate no longer warns about file or theme size
- catalog entries are checked before they reach git, curl or the disk, and validation no longer reads videos into memory
- restore and uninstall never lose an original: an unreadable registry stops them, and copies no longer collide
- theme install validates a clone before it appears; theme update validates a new revision before checking it out, keeps local edits and untracked files, and keeps a pinned theme the catalog cannot vouch for
- the pickers offer only catalog entries install accepts, and hand the pick over as a catalog name
- a catalog preview is downloaded into the file riso created, and a link put in its place is never shown
- curl runs without the user's curlrc, so an option there can no longer send the catalog index or a preview elsewhere, and a catalog address starting with @ is refused before curl reads it as a list of URLs
- a theme whose palette is alacritty.toml alone installs with --trust and hands the shell a colors.toml
- theme set finishes the background command, hooks and plugins when the desktop cannot be told, and -o json prints one document
- backgrounds mode is applied: background-command gets it as $2, Noctalia takes it (until it confirms, the mode goes again with the next wallpaper), and a new mode redraws the wallpaper
- --gui and --tui pass the command's options on to the pick, and backgrounds also answers to riso bg
- config check hands curl the catalog address with --url; a plugin that fails part way names the files it wrote
- config check and config wire ignore commented-out include lines; dev render re-renders what an earlier run left
- config check and config wire wire Hyprland only through hyprland.lua and never create it; remove by hand a source line for current/theme/hyprland.conf that riso 0.8.0 added to hyprland.conf
- config wire writes nothing when a config was created, changed or removed between its plan and the confirmation, and leaves no record for riso restore after such a refusal
- theme set names each wired config whose fragment it did not produce, as happens with --no-builtin
- carousel-data catalog fails with an error on a catalog address starting with @ instead of listing nothing
- writes keep a replaced file's permissions and never follow a planted temporary link; the carousel no longer uses the shared temporary directory
- plugin remove only removes installed plugins; RISO_CATALOG sets the catalog index

* Sat Nov 28 2026 Emanuele Calo <me@lele.rip> - 0.8.0-1
- Track Omarchy 4.6: accent fallback, packaged backgrounds, new retint steps and the theme-set hook
- Video wallpapers: played by Omarchy, or by a configured background-command (mpvpaper is an optional requirement)
- Shades of a missing base color render as upstream, with a warning
- Conformance tests run on riso's own vectors
- Themes that ship anything beyond palette, media, licence and docs need --trust to install or update; theme update rechecks installed themes

* Fri Sep 04 2026 Emanuele Calo <me@lele.rip> - 0.7.1-1
- The contact address in packaging, workflow and code of conduct is me@lele.rip.

* Fri Sep 04 2026 Emanuele Calo <me@lele.rip> - 0.7.0-1
- The command line is one module per command family; every source file is under 800 lines.
- Image decoding is limited to png, jpeg and webp, dropping the unused avif and exr encoders.
- Contributing guide, code of conduct, security policy, issue and pull request templates, dependabot.
- The manual documents plugin and dev in full, with a PLUGINS section on the manifest.

* Sat Aug 22 2026 Emanuele Calo <me@lele.rip> - 0.6.3-1
- Noctalia follows the theme on any desktop: config wire links its palette at the fragment, and every apply re-reads it and hands over the wallpaper.
- The ownership store restores dangling symlinks correctly.

* Sat Aug 22 2026 Emanuele Calo <me@lele.rip> - 0.6.2-1
- The guarded dofile wiring line reads as two short lines in check hints.
- plugin remove accepts the id plugin list prints.
- RISO_DECLARATIVE overrides the declarative-system probe on immutable distros.

* Sat Aug 22 2026 Emanuele Calo <me@lele.rip> - 0.6.1-1
- Hyprland lua configs get themed: riso renders a hyprland.lua fragment from the palette and config wire adds a guarded dofile line for it. config apps lists both hyprland spellings honestly, and the wire summary counts untouched plans.

* Fri Aug 21 2026 Emanuele Calo <me@lele.rip> - 0.6.0-1
- config wire adds the missing include lines, cautiously: plan, confirm, riso restore undoes
- declarative systems are never edited: wire shows the lines to carry into the configuration
- config check reports the distro and tells lua hyprland setups the truth

* Fri Aug 21 2026 Emanuele Calo <me@lele.rip> - 0.5.0-1
- config check answers by name for tools, sections and applications, with sections and the skipped list in the output
- on Omarchy the wiring rows collapse into one: the desktop's own configs read the theme
- config apps lists everything the current configuration can theme, resolved like a render
- no more orphaned -debug packages from the PKGBUILDs
- theme names match loosely and config check takes --desktop

* Fri Aug 21 2026 Emanuele Calo <me@lele.rip> - 0.4.1-1
- theme names match loosely: CyberPunkRED finds cyberpunk-red
- riso config check reports missing tools and the include lines to add
- a friendlier error when --gui runs without quickshell

* Thu Aug 20 2026 Emanuele Calo <me@lele.rip> - 0.4.0-1
- the default catalog moves to catalog.riso.re, decoupled from the hosting
- the theme gallery lives at catalog.riso.re, the project at riso.re

* Thu Aug 20 2026 Emanuele Calo <me@lele.rip> - 0.3.4-1
- themes without colors.toml derive their palette from alacritty.toml
- riso-bin joins riso on the AUR, both published by the release CI
- cava's source = auto no longer needs --trust

* Thu Aug 20 2026 Emanuele Calo <me@lele.rip> - 0.3.3-1
- theme update narrates progress per theme and overall, -q for scripts
- nonzero exit when an update fails or is refused
- flake reads its version from Cargo.toml and can run tests sandboxed

* Thu Aug 20 2026 Emanuele Calo <me@lele.rip> - 0.3.2-1
- riso config: config.toml with the default output format and an
  omarchy-themes switch to drop Omarchy's directories from the search path
- The built-in fallback theme slims to one small wallpaper

* Wed Aug 19 2026 Emanuele Calo <me@lele.rip> - 0.3.1-1
- Component-first CLI: theme, backgrounds, plugin, dev, with -o json/yaml
- Picking is a mode: theme set --gui (carousel) and --tui (terminal picker)
- A boot keeps the wallpaper it finds instead of advancing past it

* Tue Aug 18 2026 Emanuele Calo <me@lele.rip> - 0.3.0-1
- A theme returns to the wallpaper it was last set to

* Tue Aug 18 2026 Emanuele Calo <me@lele.rip> - 0.2.1-1
- Theme switches on Omarchy repaint the wallpaper and run the retint hooks

* Tue Aug 18 2026 Emanuele Calo <me@lele.rip> - 0.2.0-1
- Noctalia palette joins the builtin templates
- Theme validation only flags directives in statement position
- The rpm package is named riso

* Sun Aug 16 2026 Emanuele Calo <me@lele.rip> - 0.1.0-1
- First packaged release

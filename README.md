<div align="center">
  <img src="assets/riso-logo.png" alt="riso" width="260" />

### One palette, your whole desktop

A ricing framework for Linux: themes are data, riso renders them into
the files your desktop reads.

[![CI](https://img.shields.io/github/actions/workflow/status/eldios/riso/ci.yml?branch=main&style=for-the-badge&label=ci&labelColor=101418&color=8ac79a)](https://github.com/eldios/riso/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/eldios/riso?style=for-the-badge&labelColor=101418&color=7ad4d8)](https://github.com/eldios/riso/releases/latest)
[![AUR](https://img.shields.io/aur/version/riso?style=for-the-badge&labelColor=101418&color=b195e8)](https://aur.archlinux.org/packages/riso)
[![License](https://img.shields.io/github/license/eldios/riso?style=for-the-badge&labelColor=101418&color=d8bd78)](LICENSE)

<img src="assets/screenshot.png" alt="one desktop, two themes: caio on the left, tuscany-sunset on the right" width="920" />

<br><br>

<a href="#install"><img src="assets/pills/install.svg" alt="Install" /></a>&nbsp;
<a href="#quick-start"><img src="assets/pills/quickstart.svg" alt="Quick start" /></a>&nbsp;
<a href="#commands"><img src="assets/pills/commands.svg" alt="Commands" /></a>&nbsp;
<a href="#how-a-theme-is-put-together"><img src="assets/pills/how.svg" alt="How it works" /></a>&nbsp;
<a href="#themes"><img src="assets/pills/themes.svg" alt="Themes" /></a>&nbsp;
<a href="#cleanup"><img src="assets/pills/cleanup.svg" alt="Cleanup" /></a>

</div>

## Features

- One palette renders seventeen applications out of the box: terminals,
  bars, notifiers, lockers, editors
- Full-screen carousel (`--gui`) and terminal picker with image
  previews (`--tui`) for themes, wallpapers and the catalog
- Themes are data, never code: a theme installs untrusted only with
  its palette, images, videos, licence and docs; anything else needs
  `--trust`
- Your configs stay yours: riso renders fragments your configs include,
  and `riso restore` puts back every byte it ever wrote over
- Hyprland, Sway, niri and Omarchy recognized from the session; reads
  Omarchy themes byte-for-byte compatibly
- Wallpapers per theme, remembered per theme
- `riso config check` says what a fresh system is missing and the exact
  include line each application needs; `riso config apps` says what the
  current configuration can theme
- One binary, a manpage, `git` and `curl` for fetching things

## Install

### Prerequisites

- A desktop riso can tell about the change: the Hyprland, Sway or niri
  compositors, or Omarchy, where riso is a drop-in. Anywhere else the
  files are still written, but nothing reloads and nothing reads them
  until you wire it.
- `git` and `curl` on the PATH: themes install and update through them.
- `quickshell`, only for the `--gui` carousel; `--tui` works in any
  terminal.
- `mpvpaper`, optional: only for [video wallpapers](#video-wallpapers)
  outside Omarchy. riso works without it.
- Each application reads its theme through one include line in its own
  config. Run `riso config check` after installing: it lists what is
  missing and the exact line each application needs; `riso config wire`
  adds those lines for you, one confirmation per file, and
  `riso restore` puts every touched file back. Hyprland is wired only
  through `~/.config/hypr/hyprland.lua` (Hyprland 0.55+), which riso
  never creates; a hyprlang `hyprland.conf` is not wired.

<details>
<summary><strong>Arch and the Arch family</strong></summary>

One AUR package serves the whole family:
[`riso`](https://aur.archlinux.org/packages/riso) builds from source
and verifies the PGP-signed release tag,
[`riso-bin`](https://aur.archlinux.org/packages/riso-bin) ships the
prebuilt binary. Each member has its own front door:

| Distro | Install | Worth knowing |
| --- | --- | --- |
| Arch and derivatives (EndeavourOS, CachyOS, Garuda, ...) | `paru -S riso` | [*] |
| Omarchy | `omarchy pkg aur add riso` | `riso-bin` for the prebuilt binary; or the menu, Install > AUR; updates go through `omarchy update` |
| Manjaro | `pamac build riso` | enable AUR in pamac's preferences first; Manjaro's repos lag Arch and its team does not support the AUR |

[*] any AUR helper works the same, `yay` included.

Without a helper, clone and build:

```bash
git clone https://aur.archlinux.org/riso.git
cd riso && makepkg -si
```

> [!NOTE]
> The source package verifies the release tag against the maintainer
> key: `gpg --recv-keys AA6BC7743F8F9AD84BBA15C72CCBF4B71EFFDD46` once
> before the first build.

</details>

<details>
<summary><strong>NixOS</strong></summary>

Try it without installing anything:

```bash
nix run github:eldios/riso -- theme list
```

To keep it, add `github:eldios/riso` as a flake input and pull
`overlays.default` (or `packages.<system>.default`) into your NixOS or
home-manager configuration.

</details>

<details>
<summary><strong>Debian, Ubuntu, Mint</strong></summary>

Grab the `.deb` from the [latest release](https://github.com/eldios/riso/releases/latest)
and `sudo dpkg -i` it.

</details>

<details>
<summary><strong>Fedora, RHEL, openSUSE</strong></summary>

Grab the `.rpm` from the [latest release](https://github.com/eldios/riso/releases/latest)
and `sudo rpm -i` it.

</details>

<details>
<summary><strong>From source, if you must</strong></summary>

```bash
git clone https://github.com/eldios/riso.git
cd riso && cargo build --release
```

The binary lands in `target/release/riso`; the manpage is
`docs/riso.1`. On Arch, `cd packaging && makepkg -si` does the same
through the package manager.

</details>

## Quick start

```bash
riso theme install caio
riso theme set caio
riso backgrounds next
```

Themes come from anywhere, not only the catalog, and previews come
before choices:

```bash
riso theme install <git-url>
riso theme install --gui
riso theme set --tui
```

<div align="center">
  <img src="assets/screenshot-carousel.png" alt="riso theme set --gui: the carousel of theme previews" width="920" />
</div>

## Commands

| Command | What it does |
| --- | --- |
| `riso theme install <name>\|<git-url>\|--gui` | from the catalog, from anywhere, or from previews |
| `riso theme set <name>` | apply a theme and tell the desktop |
| `riso theme set --gui\|--tui` | pick from previews: carousel or terminal |
| `riso theme get\|list` | what is applied, what is installed |
| `riso theme update` | bring installed themes up to date |
| `riso theme validate <path>` | is this safe to install |
| `riso theme remove <name>` | remove a theme riso installed |
| `riso backgrounds set\|next` | the wallpaper: which image... |
| `riso backgrounds mode\|get` | ...and how it is scaled: fill, fit, center, stretch, tile |
| `riso plugin list\|install\|remove` | what teaches riso about more applications |
| `riso dev palette\|render` | theme-author tools |
| `riso config` | the few persistent options |
| `riso config check [name]` | can this system carry riso, whole or one check by name |
| `riso config apps` | what the current configuration can theme, and from where |
| `riso config wire [app...]` | add the missing include lines, cautiously; `riso restore` undoes |
| `riso restore` | put back what riso wrote over |
| `riso uninstall --yes` | put everything back and forget the state |

Every component has a single-letter alias (`riso t s` is `riso theme
set`, `backgrounds` also answers to `b` and `bg`) and every command takes
`-o human|json|yaml`, so scripts read structure instead of parsing
prose. `riso(1)` has the options; the handful worth keeping live in
`~/.config/riso/config.toml`, managed by `riso config`.

## Video wallpapers

riso keeps `current/background` pointing at the wallpaper and tells
whatever draws it. Omarchy plays videos itself. Anywhere else, video
wallpapers need [mpvpaper](https://github.com/GhostNaN/mpvpaper) on a
wlroots compositor (Hyprland, Sway, niri). It is an optional
requirement: riso works without it, and images need nothing extra.
riso does not ship it; it is `mpvpaper` in the AUR and in nixpkgs,
elsewhere build it from source. riso runs a command on every change,
with the file as `$1` and the scaling mode as `$2`:

```bash
riso config set background-command "pkill -f '^[^ ]*mpvpaper '; mpvpaper -f -o 'no-audio loop' ALL \"\$1\""
riso config set background-command-videos true
```

`pkill -f` stops the previous player by its command line: the process
name does not work where `mpvpaper` is a wrapper script, as on NixOS,
and the pattern only matches a command that starts with `mpvpaper`, so
the shell running the recipe is spared. The second line declares that
the command plays videos, which makes `mp4`, `m4v`, `mov`, `webm`,
`mkv` and `avi` files wallpapers on that desktop too.

The modes are those of `swaybg`, so a still-image command can hand
`$2` straight over, and `riso backgrounds mode` redraws the wallpaper
with the new one:

```bash
riso config set background-command "pkill -x swaybg; swaybg -i \"\$1\" -m \"\$2\" &"
```

Noctalia takes the mode too, when it changes or with the next wallpaper
if it was not running; Omarchy always draws in `fill`.

A theme can pair an image with a loop under the same name:
`backgrounds/1-road.png` and `backgrounds/loops/1-road.mp4`. When the
command plays videos, it gets the loop in the image's place. The
current background, `riso backgrounds get` and the choice remembered
for the theme keep naming the image.

## How a theme is put together

Four layers decide any given file, strongest first:

1. a file the theme ships by hand
2. a user template directory
3. a template directory the desktop provides
4. the templates compiled into `riso`

Layer 4 is what makes a theme impossible to leave incomplete; layer 1
is what lets an author overrule the generator on the file they care
about. Fonts are tokens like colours, so a theme carries its own
typography instead of leaving it to a setting somewhere else.

`--no-builtin` drops layer 4, so an application with no file from the
theme and no user template gets no fragment. Its include then points at
nothing, and `riso theme set` names each config and missing fragment.

### Your configuration stays yours

`riso` renders fragments into its own tree and never rewrites an
application's config file. Your config, which belongs to you, includes
the fragment: mako's `include=`, waybar's `@import`, hyprlock's
`source`, a terminal's import directive. A theme change rewrites the
fragment; every rule you wrote around the include survives it, and
your own overrides can be included after the fragment so they win.

The one exception is a plugin, whose whole point is reaching a path the
application dictates. What was there first is copied aside for
`riso restore`, byte for byte, and the file opens with a comment saying
it is generated and where edits belong, in whatever comment syntax the
format speaks. A format with no comments, JSON above all, gets none.

### Safety

A theme is data and `riso` enforces it, on the client as well as in
the catalog. Without `--trust` a theme may carry only:

- `colors.toml` and the `light.mode` marker, at its root
- `preview.*` images at its root, and images and videos under
  `backgrounds/`
- a licence (`LICENSE`, `COPYING` and the like) and documentation
  (`.md`, `.txt`, `.rst`, `.adoc`), with images under `docs/` and
  `screenshots/`

Any other file is refused by name: application configs and templates
can make the program that reads them run something (a `hyprlock.conf`
label, a Lua config, a terminal's `shell`), and the list of programs
reading a theme's files keeps growing. riso renders those configs from
its own templates; `--trust` installs a theme that ships its own
anyway. Executable files, symlinks and paths that leave the theme are
refused too, and repository metadata such as `.git` is never part of
an applied theme. `theme update` checks every installed theme again and
names the files that would need `--trust` today, without changing
them. A theme that arrives from a git URL never passed through a
catalog at all, which is exactly why the check runs twice.

## Themes

These two are the official themes. The catalog grows with community
submissions: browse it at [catalog.riso.re](https://catalog.riso.re).
It is a [static index](https://github.com/eldios/riso-themes) pointing
at ordinary git repositories, so publishing a theme needs no account
anywhere and installing one is a git clone, checked out at the commit
the catalog pins when it pins one. Every command that reads the
catalog, the pickers included, takes `--catalog <URL>` to read another
index instead, and `RISO_CATALOG` sets that index for a whole session.

| | |
| :---: | :---: |
| [![caio](https://raw.githubusercontent.com/eldios/riso-theme-caio/main/preview.png)](https://github.com/eldios/riso-theme-caio) | [![tuscany-sunset](https://raw.githubusercontent.com/eldios/riso-theme-tuscany-sunset/main/preview.png)](https://github.com/eldios/riso-theme-tuscany-sunset) |
| [`caio`](https://github.com/eldios/riso-theme-caio) | [`tuscany-sunset`](https://github.com/eldios/riso-theme-tuscany-sunset) |

## Extending

A plugin teaches `riso` to theme an application it does not know about:
a directory with a manifest and its templates, installed from git.

```toml
id = "eldios.zed"
api = 1
reload = ["zed", "--reload"]

[[render]]
template = "zed.json.tpl"
target = "~/.config/zed/themes/riso.json"
```

`riso` also reads themes written for
[Omarchy](https://github.com/basecamp/omarchy) and renders them
identically: `just conformance` renders every theme that project ships
with both pipelines and compares the output byte for byte. A theme
written for either works on both. See [NOTICE](NOTICE).

## Develop

```bash
nix develop        # toolchain plus every tool the gates need
just ci            # format, lint, tests, Nix package build
just conformance   # the interoperability check
```

## Cleanup

Leaving is as safe as arriving. Put back every file `riso` wrote over,
or put everything back and forget the generated state too:

```bash
riso restore
riso uninstall --yes
```

Then remove the package with whatever installed it: `paru -Rns riso`,
`apt remove riso`, `dnf remove riso`, or drop the flake input.

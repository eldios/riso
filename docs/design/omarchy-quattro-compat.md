# Omarchy 4 compatibility

What `riso` must reproduce to stand in for Omarchy's theming pipeline, and
where it deliberately does not. The target is Omarchy 4.6.

## The contract

Omarchy 4 runs its desktop as a single Quickshell process. That shell reads
generated files rather than being configured directly, which is what makes it
themeable from outside:

| File | Holds |
|---|---|
| `colors.toml` | the palette, as flat semantic keys |
| `shell.toml` | surface roles, control states, spacing, typography, bar sizing |
| `shell.<section>.toml` | a replacement for one section of `shell.toml` |
| `hyprland.lua` | window borders and gaps |
| one file per app | terminals, editors, browsers |

Producing those files is the whole job. Nothing here drives the shell, patches
QML, or talks to a running process.

## The template dialect

Templates are plain files ending in `.tpl` where `{{ ... }}` tokens are
replaced. It resembles Jinja and is not Jinja: arguments are positional and
space-separated, there is no control flow, and an unrecognized token is copied
through unchanged instead of raising.

### Keys

| Token | Renders |
|---|---|
| `{{ accent }}` | `#7aa2f7` |
| `{{ accent_strip }}` | `7aa2f7` |
| `{{ accent_rgb }}` | `122,162,247` |

`_rgb` only applies to a plain `#rrggbb` value; anything else leaves the token
in place. `_strip` removes a single leading `#` and works on any value.

A plain key must be written with exactly one space per side. `{{key}}` and
`{{  key  }}` are not substituted, because upstream matches these as fixed
strings. Function tokens are whitespace-tolerant, because those are matched by
pattern.

### Blending

```
{{ mix background foreground 15% }}
{{ mix_strip background accent 0.35 }}
{{ mix_rgb color0 color7 50 }}
```

The amount is a fraction or a percentage; a bare number above 1 is read as a
percentage. Values are clamped to `0..1`. Channels round half-up, as upstream
does.

### Gradients

A gradient is space-separated colors plus an optional `<n>deg` angle, and may
appear anywhere a color may. Each consumer needs a different spelling:

| Token | Renders |
|---|---|
| `{{ hypr_gradient border accent }}` | `{ colors = { "rgba(33ccffee)", "rgba(00ff99ee)" }, angle = 45 }` |
| `{{ hyprlang_gradient border accent }}` | `rgba(33ccffee) rgba(00ff99ee) 45deg` |
| `{{ shell_gradient border accent }}` | `rgba(33ccffee) rgba(00ff99ee) 45deg` |
| `{{ gradient_start border accent }}` | `#33ccff` |

The second argument is a fallback, tried first as another palette key and then
taken literally. For a single color, `hypr_gradient` emits a quoted string
rather than a table, because Hyprland's Lua config expects a string there.
`hyprlang_gradient` is riso's own, for the built-in `hyprland.conf`: hyprlang
has no `#` spelling, so `#rrggbb` becomes `rgb(rrggbb)` and `#rrggbbaa`
becomes `rgba(rrggbbaa)`. The fragment is for Hyprland before 0.57, the last
releases that read hyprlang; from 0.57 Hyprland reads Lua configs only
([0.57 release notes](https://hypr.land/news/update57/)).

## Palette resolution

A theme states around 26 keys; consumers see around 56. The rest come from a
cascade that must run in this order, because each step may consume what an
earlier one produced:

1. canonical names absorb their legacy short forms (`bg` becomes `background`)
2. `background` and `foreground` fall back to `color0` and `color7`
3. semantic color names fall back to their ANSI slots
4. `magenta` absorbs `purple`
5. foregrounds, `muted`, and `selection` fill from their nearest neighbour
6. `orange` falls back to `yellow`
7. missing shades are derived by blending: `dark_background` is `background`
   25% towards black, each `bright_*` is its base 20% towards white
8. ANSI slots are filled back in from the semantic names
9. `accent` falls back to `color4`, so a theme that names only `blue` or
   `color4` still has one
10. legacy short names are republished from the canonical values
11. the mode is taken from `mode`, then `theme_type`, then a `light.mode`
    marker file, then background luminance, then `dark`

Step 11's luminance test sums the three channels and calls anything above 382
light.

## Deliberate divergences

None changes the output: each one reports what upstream passes over
silently, so a theme gets the same files from both and its author hears about
the mistakes.

**A shade derived from black is reported.** When the color a shade derives
from is missing or not six hex digits, upstream blends from black: a theme
without `red` gets `#333333` as `bright_red` and one without a usable
`orange` gets `#000000` as `brown`. riso writes the same values and names
the shade and its source.

**Malformed keys and values are reported per line.** Upstream reports them too,
but without a line number.

**Keys that resolve to nothing are reported.** They still render as an empty
string, matching upstream, but the run says which ones.

Warnings go to stderr so piped output stays clean.

## Known gaps

`colors.toml` is read line by line, not as TOML, because that is what upstream
does and themes rely on the tolerance. A section header inside one is reported
and skipped rather than parsed.

Every theme Omarchy ships states its mode explicitly, so `just conformance`
never exercises the luminance threshold in step 11. The `paper` test vector
does.

## Applying a theme

On an Omarchy session `riso theme set` does what `omarchy-theme-set` does
after rendering, each step best effort:

- the theme's backgrounds come from its own `backgrounds/` and, from 4.6,
  from the packaged tree in `OMARCHY_PACKAGED_THEMES_PATH`
  (`/usr/share/omarchy/themes` by default), which matters when
  `OMARCHY_PATH` is a checkout; the theme's own files win
- `mp4`, `m4v`, `mov`, `webm`, `mkv` and `avi` backgrounds are candidates,
  because Omarchy plays them; on any other desktop only images are, unless
  the configured `background-command` declares it plays videos
- the shell is handed the palette and the background over IPC
- the `omarchy-theme-set-*` and `omarchy-restart-*` retint steps run in
  upstream's order, then `omarchy-hook theme-set <theme>`

Loops in `backgrounds/loops/` arrive with the theme and are left to the shell,
which plays them in their image's place. Elsewhere a `background-command` that
plays videos gets an image's loop instead of the image; the background link
and the remembered choice keep naming the image, as on Omarchy.

The shell draws every background cropped to cover the screen, which is
riso's `fill`, and takes no other scaling mode: `riso backgrounds mode`
reaches Noctalia and a `background-command` there, and says so when another
mode is chosen on Omarchy.

Intro videos, the icon sets rendered from `.svg.tpl` templates, generated
backgrounds and the glass mode are not reproduced.

Themes installed through riso pass a stricter gate than Omarchy's. For a
theme installed from git, Omarchy stages everything except Lua files, the
terminal configs and `vscode.json`. riso accepts only the palette, the
`light.mode` marker, media, a licence and documentation unless the user
passes `--trust`, because every other file is configuration some program
reads, and that set grows with each release. The official themes in
Omarchy's own tree are not installed this way and apply as they are.

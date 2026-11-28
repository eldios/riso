# Test vectors

Themes and templates written for riso's own tests, each chosen to exercise a
part of the format:

- `themes/harbor.toml` - semantic names only, with a stated accent and a
  gradient border
- `themes/terminal.toml` - the sixteen ANSI slots and nothing else, so every
  semantic name and the accent come from fallbacks
- `themes/paper.toml` - legacy short names, `purple`, single quotes, a
  trailing comment and a light background with no stated mode
- `themes/broken.toml` - mistakes a theme can make: no red, an orange that
  is not a color, a yellow without its `#`
- `templates/dialect.conf.tpl` - every token kind the dialect resolves
- `templates/passthrough.conf.tpl` - tokens that must be copied through as
  they are

`palette/` holds what each theme resolves to and `rendered/` what each
template renders to. The values match Omarchy 4.6's own pipeline on the same
input; `just conformance` checks the themes Omarchy ships against upstream at
test time.

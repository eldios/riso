set positional-arguments

# Run `just` with no arguments to see this list.
default:
    @just --list

# Every gate, in the order CI runs them.
ci: fmt-check lint test readme-check nix-build

# The flake's package, built and tested in the Nix sandbox: it has none of
# the dev shell's tools beyond what packaging/package.nix declares.
nix-build:
    nice -n 19 nix build .#default --no-link

# The README's command table must parse in the real CLI.
readme-check:
    nice -n 19 cargo build -q
    ./scripts/check-readme-commands.sh

build:
    nice -n 19 cargo build

fmt:
    nice -n 19 cargo fmt

fmt-check:
    nice -n 19 cargo fmt --check

# Test code is linted too: a warning there fails CI just the same.
lint:
    nice -n 19 cargo clippy --all-targets --all-features -- -D warnings

test:
    nice -n 19 cargo test

# Line-coverage report; --open for the HTML view
coverage *args:
    nice -n 19 cargo llvm-cov --workspace --all-features {{args}}

# Render a theme, for a quick look. Templates live upstream for now, so point
# at a checkout: `just render <theme-dir> <out-dir> target/omarchy-v4.6.0-rc1/default/themed`
render theme out templates:
    nice -n 19 cargo run -q -p riso-cli -- dev render --theme {{theme}} --out {{out}} --templates {{templates}}

# Compare riso against the real Omarchy pipeline on every shipped theme.
# Needs git and a network fetch of the upstream repo; see the script header.
conformance omarchy_ref="v4.6.0-rc1":
    ./scripts/check-against-omarchy.sh {{omarchy_ref}}

# Move every version literal to a new release, then run the same gates as CI.
# Usage: just release 0.4.0 "changelog line" ["another line"...]
release version +notes: && ci
    ./scripts/release.sh "$@"

# Sync the AUR package to the released version; run after the tag is pushed.
aur:
    ./scripts/aur-publish.sh

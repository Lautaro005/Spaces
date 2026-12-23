#!/bin/sh
# Opens the app and the landing in the browser from this checkout. It doesn't install anything
# on the system and doesn't touch an installed Spaces: its data and sample spaces go to ~/.spaces-redesign.
# Needs Node and Rust. On Windows, run the same three commands.
set -e
cd "$(dirname "$0")"
(cd apps/desktop && { [ -d node_modules/@fontsource-variable/archivo ] || npm ci; } && npm run build)
cargo run -p spaces-core --example preview

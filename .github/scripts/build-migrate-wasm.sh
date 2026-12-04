#!/usr/bin/env bash
# Reylo Migrate's deploy as WebAssembly (engine/migrate-wasm), which `migrate(client)` runs in an app
# and scripts/build.ts puts in the reylo package, built by the `wasm` profile (Cargo.toml) and
# written to <out>. The same module whichever platform builds it. No path of the machine that built
# it is written into it: the registry's and the checkout's are written as /cargo and /reylo.
set -euo pipefail
out="${1:?usage: build-migrate-wasm.sh <out file>}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rustup target add wasm32-unknown-unknown >/dev/null
# The native build's own flags (`+crt-static` on Windows) are no flags of this target's.
(cd "$root" && RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$root=/reylo" cargo build --profile wasm --locked -p reylo-migrate-wasm --target wasm32-unknown-unknown)
built="${CARGO_TARGET_DIR:-$root/target}/wasm32-unknown-unknown/wasm/reylo_migrate_wasm.wasm"
mkdir -p "$(dirname "$out")"
[ "$built" -ef "$out" ] || cp "$built" "$out"
ls -l "$out"

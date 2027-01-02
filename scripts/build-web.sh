#!/bin/sh
# Builds the decoder for the viewer in docs/. Needs: rustup target add wasm32-unknown-unknown
set -e
cd "$(dirname "$0")/.."
export RUSTFLAGS="-C target-feature=+simd128 --remap-path-prefix=$PWD=. $RUSTFLAGS"
cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/halfbit.wasm docs/

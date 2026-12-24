#!/bin/bash
# Builds the web version into target/site. Needs the wasm32-unknown-unknown target and the
# wasm-bindgen program in the version that Cargo.lock names.
set -e
cd "$(dirname "$0")/.."
cargo build --locked --profile web --target wasm32-unknown-unknown --target-dir target/web --bin hexaslides
out=target/site
rm -rf $out
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir $out target/web/wasm32-unknown-unknown/web/hexaslides.wasm
# Makes the program smaller, if the tool is there.
if command -v wasm-opt > /dev/null; then
  wasm-opt -Os --all-features -o $out/small.wasm $out/hexaslides_bg.wasm && mv $out/small.wasm $out/hexaslides_bg.wasm
fi
cp packaging/web/{index.html,_headers} assets/{icon.png,Phosphor-LICENSE.txt} $out/
ls -l $out

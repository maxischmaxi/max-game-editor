#!/bin/sh
# bakes impostors of test models and compares them with the models,
# pictures and report.txt land in target/impostor-check
cd "$(dirname "$0")/.." || exit 1
out=target/impostor-check
rm -rf "$out"
cargo run -p mge_editor -- --check-impostors "$out"

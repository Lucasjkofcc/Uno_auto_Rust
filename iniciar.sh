#!/bin/sh
# Compila (só na primeira vez demora) e abre o bot.
cd "$(dirname "$0")" || exit 1
cargo build --release --quiet && exec ./target/release/uno

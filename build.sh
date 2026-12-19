#!/usr/bin/env bash
# Build sendME and embed the Explorer icon into the exe.
set -e
cargo build --release
( cd icontool && cargo run --release -- ../target/release/sendME.exe ../assets/icon.ico )
echo "Built: target/release/sendME.exe"

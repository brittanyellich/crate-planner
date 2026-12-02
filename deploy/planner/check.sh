#!/bin/sh
set -eu
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo build --locked --workspace
cargo test --locked --workspace
cargo run --locked -- validate templates/planner
sh -n deploy/planner/stage.sh
sh -n deploy/planner/check-image.sh
sh -n deploy/planner/planner-entrypoint.sh
sh -n deploy/planner/smoke.sh
node --input-type=module --check < deploy/planner/planner-worker.js
node --test deploy/planner/check-grant-store.mjs

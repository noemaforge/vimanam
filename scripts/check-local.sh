#!/bin/sh
# Fast feedback on macOS and Linux. Release CI also runs the adapter matrix.
set -eu
# Developer logging can alter stderr asserted by CLI integration tests.
unset RUST_LOG
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --no-default-features
python3 -m unittest discover -s scripts -p 'test_*.py'

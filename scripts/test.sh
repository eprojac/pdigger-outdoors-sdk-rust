#!/bin/sh
# All tests, as `make test` runs them in Docker without a network.
set -eu
cd "$(dirname "$0")/.."

step() { echo; echo "== $*"; }

step "each crate carries the repository's licence, notice and changelog"
for crate in crates/*/; do
  for file in LICENSE NOTICE CHANGELOG.md; do cmp "$file" "$crate$file"; done
done

step "format"
cargo fmt --all -- --check

step "lint"
cargo clippy --workspace --all-targets --all-features --locked --offline -q -- -D warnings
cargo clippy --workspace --lib --no-default-features --locked --offline -q -- -D warnings

step "tests, with every line and function covered (but the viewer's window: see TESTING.md)"
cargo llvm-cov --workspace --all-targets --all-features --locked --offline \
  --ignore-filename-regex 'crates/pdigger-outdoors-viz/src/(bin/|native\.rs)' \
  --show-missing-lines --fail-under-lines 100 --fail-under-functions 100

step "the code in the comments"
cargo test --doc --workspace --all-features --locked --offline -q

step "the reference"
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked --offline -q

step "parity.rs says what the golden files say"
work=$(mktemp -d)
parity() { cargo run -q --locked --offline --all-features --example parity -- describe "$1"; }
for recording in fixtures/recordings/*; do
  name=$(basename "$recording" .gz)
  for part in yard messages versions reports follow events now counts alignment summary; do
    echo "== $part.txt"
    cat "fixtures/golden/${name%.ndjson}/$part.txt"
  done > "$work/wanted.txt"
  parity "$recording" > "$work/said.txt"
  cmp "$work/wanted.txt" "$work/said.txt"
  echo "$recording: the same"
done
if parity fixtures/damaged/text.txt > "$work/said.txt"; then exit 1; fi
test "$(cat "$work/said.txt")" = "error decode"

echo
echo "make test: format, lint, all tests, coverage 100 % (lines, functions), the code in comments, the reference"

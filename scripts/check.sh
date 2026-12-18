#!/bin/sh
# The checks a change passes before it leaves the machine.
#
#   scripts/check.sh        format, Clippy and the test suite
#   scripts/check.sh fmt    format only
set -eu

mode=${1:-all}
case "$mode" in
  all|fmt) ;;
  *) echo "usage: scripts/check.sh [fmt]" >&2; exit 2 ;;
esac

cd "$(dirname "$0")/.."

echo "==> cargo fmt --all --check"
cargo fmt --all --check || {
  echo "check: the format check failed. Run: cargo fmt --all" >&2
  exit 1
}
[ "$mode" = fmt ] && exit 0

echo "==> cargo clippy --locked --workspace --all-targets -- -D warnings"
cargo clippy --locked --workspace --all-targets -- -D warnings

echo "==> cargo test --locked --workspace"
cargo test --locked --workspace

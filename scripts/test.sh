#!/usr/bin/env bash
set -e

CWD="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"

cd "$CWD/../"

PACKAGE="$1"
TEST="$2"

source scripts/start_dev_db.sh

# tests are executed in working directory crates/api (or similar),
# so to load the config we need to traverse to the repo root
export LEMMY_CONFIG_LOCATION=$(pwd)/config/config.hjson
export RUST_BACKTRACE=1
export LEMMY_TEST_FAST_FEDERATION=1 # by default, the persistent federation queue has delays in the scale of 30s-5min

if [ -n "$PACKAGE" ]; then
  FEATURES=()
  if cargo metadata --no-deps --format-version 1 | \
    jq -e --arg package "$PACKAGE" \
      '.packages[] | select(.name == $package) | .features | has("full")' \
      >/dev/null; then
    FEATURES+=(--features full)
  fi
  cargo test -p "$PACKAGE" "${FEATURES[@]}" $TEST -- --test-threads=1
else
  cargo test --jobs 1 --workspace --features full -- --test-threads=1
fi

# Add this to do printlns: -- --nocapture

pg_ctl stop --silent
rm -rf $PGDATA

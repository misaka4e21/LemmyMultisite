#!/usr/bin/env bash
set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

docker compose down

mkdir -p volumes/pictrs
mkdir -p volumes/multisite-pictrs
mkdir -p volumes/multisite-postgres
for instance in alpha beta gamma delta epsilon; do
  mkdir -p "volumes/postgres_${instance}"
done

docker compose up --force-recreate

#!/usr/bin/env bash
# Build and (re)start the app inside Docker, using the Ollama running on the host.
# Usage: bash scripts/dev.sh            build + run on http://localhost:8080
#        bash scripts/dev.sh test       run the unit tests
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -W 2>/dev/null || pwd)"
RUN=(docker run --rm -v "$ROOT:/app" -v fo-cargo:/usr/local/cargo/registry -v fo-target:/app/target -w /app rust:1-bookworm)
export MSYS_NO_PATHCONV=1
if [ "${1:-}" = "test" ]; then
  "${RUN[@]}" cargo test 2>&1 | grep -E "^(test |error|warning: unused)|test result|panicked" || true
  exit 0
fi
OUT=$("${RUN[@]}" cargo build 2>&1) || { echo "$OUT" | grep -E -A8 "^error" | head -60; echo "build failed, app not restarted"; exit 1; }
echo "$OUT" | grep -E "Finished" || true
docker rm -f fo-dev >/dev/null 2>&1 || true
ENVF="target/.dev.env"; grep -E '^(SMTP_|DEMO_)' .env > "$ENVF" 2>/dev/null || : > "$ENVF"
docker run -d --name fo-dev -p 8080:8080 \
  -e OLLAMA_URL=http://host.docker.internal:11434 -e DB_PATH=/tmp/dev.db \
  --env-file "$ENVF" \
  -v "$ROOT:/app" -v fo-target:/app/target -w /app rust:1-bookworm ./target/debug/founder-outreach >/dev/null
sleep 2
docker logs fo-dev

#!/usr/bin/env bash
# Build and (re)start the app inside Docker, using the Ollama running on the host.
# Usage: bash scripts/dev.sh            build + run on http://localhost:8080
#        bash scripts/dev.sh test       run the unit tests
# Parallel lanes: FO_NAME=fo-a FO_PORT=8091 FO_TARGET=fo-target-a bash scripts/dev.sh
# (own container, port and build cache, so lanes never stop each other's app).
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -W 2>/dev/null || pwd)"
NAME="${FO_NAME:-fo-dev}"
PORT="${FO_PORT:-8080}"
TVOL="${FO_TARGET:-fo-target}"
RUN=(docker run --rm -v "$ROOT:/app" -v fo-cargo:/usr/local/cargo/registry -v "$TVOL:/app/target" -w /app rust:1-bookworm)
export MSYS_NO_PATHCONV=1
if [ "${1:-}" = "test" ]; then
  "${RUN[@]}" cargo test 2>&1 | grep -E "^(test |error|warning: unused)|test result|panicked" || true
  exit 0
fi
OUT=$("${RUN[@]}" cargo build 2>&1) || { echo "$OUT" | grep -E -A8 "^error" | head -60; echo "build failed, app not restarted"; exit 1; }
echo "$OUT" | grep -E "Finished" || true
docker rm -f "$NAME" >/dev/null 2>&1 || true
ENVF=".dev-$NAME.env"; grep -E '^(SMTP_|DEMO_|GOOGLE_)' .env > "$ENVF" 2>/dev/null || : > "$ENVF"
docker run -d --name "$NAME" -p "127.0.0.1:$PORT:8080" \
  -e OLLAMA_URL=http://host.docker.internal:11434 -e DB_PATH=/tmp/dev.db \
  --env-file "$ENVF" \
  -v "$ROOT:/app" -v "$TVOL:/app/target" -w /app rust:1-bookworm ./target/debug/founder-outreach >/dev/null
rm -f "$ENVF"
sleep 2
docker logs "$NAME"

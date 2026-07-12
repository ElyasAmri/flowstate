#!/usr/bin/env bash
# One-command Flowstate demo: server + web surfaces + seeded Arabic services
# + a terminal notification gateway. Usage:
#
#   bash demo/run.sh            # start (reuses existing demo state)
#   bash demo/run.sh --fresh    # wipe demo state and start clean
#
# Requires: node/npm (web build), cargo (server build), python3 (seeding +
# the notification gateway). Ctrl-C stops everything.
set -euo pipefail
cd "$(dirname "$0")/.."   # repo root

PORT="${PORT:-8080}"
GW_PORT="${GW_PORT:-8091}"
ADMIN_PASSWORD="${ADMIN_PASSWORD:-flowstate-demo}"
STATE="demo/.state"

say() { printf '\n\033[1m== %s\033[0m\n' "$1"; }

if [[ "${1:-}" == "--fresh" ]]; then
  say "Fresh start: wiping $STATE"
  rm -rf "$STATE"
fi
mkdir -p "$STATE"

# The server binary: prefer an existing build, else build (release for demos).
BIN="server/target/release/flowstate-server"
if [[ ! -x "$BIN" ]]; then
  if [[ -x "server/target/debug/flowstate-server" ]]; then
    BIN="server/target/debug/flowstate-server"
  else
    say "Building the runtime (first run only)"
    cargo build --release --manifest-path server/Cargo.toml
  fi
fi

if [[ ! -f "web/dist/index.html" ]]; then
  say "Building the web surfaces (first run only)"
  npm run build -w web
fi

say "Starting the notification gateway (this terminal shows the citizen's messages)"
python3 demo/notify_gateway.py "$GW_PORT" &
GW_PID=$!

say "Starting the Flowstate runtime on :$PORT"
FLOWSTATE_DB="$STATE/demo.db" \
FLOWSTATE_UPLOADS="$STATE/uploads" \
FLOWSTATE_BACKENDS="demo/backends.json" \
FLOWSTATE_ADMIN_PASSWORD="$ADMIN_PASSWORD" \
FLOWSTATE_NOTIFY_WEBHOOK="http://127.0.0.1:$GW_PORT/" \
FLOWSTATE_WEB_DIR="web/dist" \
FLOWSTATE_LISTEN="127.0.0.1:$PORT" \
"$BIN" &
SERVER_PID=$!
trap 'kill "$SERVER_PID" "$GW_PID" 2>/dev/null || true' EXIT INT TERM

for _ in $(seq 1 40); do
  curl -s --max-time 1 "localhost:$PORT/healthz" >/dev/null 2>&1 && break
  sleep 0.5
done
curl -s --max-time 1 "localhost:$PORT/healthz" >/dev/null || {
  echo "server did not come up; see output above" >&2; exit 1;
}

say "Seeding services and accounts"
python3 demo/seed.py "http://localhost:$PORT" "$ADMIN_PASSWORD"

cat <<CARD

┌─────────────────────────────────────────────────────────────────┐
│  Flowstate demo is up                                           │
│                                                                 │
│  Citizen portal (Arabic):   http://localhost:$PORT/              │
│  Bureaucrat inbox:          http://localhost:$PORT/inbox         │
│      sign in:  rana / clerk-pass-1                              │
│  Studio deploys (Tauri):    sign in as  sami / policy-pass-1    │
│  Admin (API):               admin / $ADMIN_PASSWORD             │
│                                                                 │
│  Services published:                                            │
│   • شهادة سكن — document upload, AI verdict, human gate         │
│   • شهادة عدم ممانعة — auto-issues after a 30s statutory wait   │
│                                                                 │
│  Add a contact email on submission and watch THIS terminal       │
│  print the citizen's notification when the case resolves.       │
│                                                                 │
│  Walkthrough: demo/README.md — Ctrl-C stops everything.         │
└─────────────────────────────────────────────────────────────────┘
CARD

wait "$SERVER_PID"

#!/usr/bin/env bash
# Opens the demo page on this computer. Stop it with Ctrl+C.
#
#   ./try.sh [region] [port]      region: portugal (default) or east-kalimantan
set -euo pipefail
cd "$(dirname "$0")"
region="${1:-portugal}"
port="${2:-8080}"
[ -f "web/data/$region.road" ] || { echo "web/data/$region.road is missing; build it first"; exit 1; }
cargo build --release --quiet -p roadfile-cli
"${CARGO_TARGET_DIR:-target}/release/roadfile" serve web --port "$port" &
server=$!
trap 'kill $server 2>/dev/null' EXIT
sleep 0.5
echo "Open http://127.0.0.1:$port/?region=$region   (Ctrl+C stops the server)"
xdg-open "http://127.0.0.1:$port/?region=$region" >/dev/null 2>&1 || true
wait $server

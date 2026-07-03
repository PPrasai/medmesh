#!/usr/bin/env bash
# The verify gate for MedMesh (Rust). Deterministic done/not-done for any code change.
# Run from the repo ROOT via ./verify.sh [--fast]. A task is not done until this exits 0.
# Order is cheap -> expensive so it fails fast. Keep it ONE blind command.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

FAST=0
if [ "${1:-}" = "--fast" ]; then
  FAST=1
fi

APP="$ROOT/app"
HAVE_CARGO_WS=0
if [ -f "$APP/Cargo.toml" ] && command -v cargo >/dev/null 2>&1; then
  HAVE_CARGO_WS=1
fi

# 1) + 2) Static checks and unit tests (once the Cargo workspace exists, Milestone 1).
if [ "$HAVE_CARGO_WS" = "1" ]; then
  echo "==> fmt"
  ( cd "$APP" && cargo fmt --all -- --check )
  echo "==> clippy (warnings are errors)"
  ( cd "$APP" && cargo clippy --workspace --all-targets --all-features -- -D warnings )
  echo "==> dependency graph (04_architecture.md §3 forbidden edges)"
  "$ROOT/.claude/scripts/check_dependency_graph.sh"
  echo "==> unit tests (lib + contract vectors)"
  ( cd "$APP" && cargo test --workspace --lib )
else
  echo "==> no Cargo workspace under app/ yet; skipping cargo steps (Milestone 1 adds them)"
fi

if [ "$FAST" = "1" ]; then
  echo "verify (--fast): OK  -- full gate (integration + placeholder scan) still required before done"
  exit 0
fi

# 3) Integration / smoke: exercise each critical flow end-to-end through real wiring.
if [ "$HAVE_CARGO_WS" = "1" ]; then
  echo "==> integration / smoke (critical flows end-to-end)"
  ( cd "$APP" && cargo test --workspace --test '*' )
  # Milestone 8 also runs a Docker build + boot + health probe. Build success != running app:
  #   ( cd "$APP" && docker compose -f docker-compose.yml build --no-cache -q \
  #       && docker compose -f docker-compose.yml up -d \
  #       && sleep 5 \
  #       && curl -fsS localhost:8080/health | grep -q READY \
  #       ; docker compose -f docker-compose.yml down )
  # That block catches what unit tests never can:
  #   a) the build completes (missing .dockerignore, stale dep cache, a crate that won't build)
  #   b) the container actually starts (bad config, unresolved env, a port that won't bind)
  #   c) the health endpoint responds (migration failure, Orthanc/ledger unreachable at boot)
fi

# 4) Placeholder scan: fail if any leftover template marker (U+00AB) survives in shipped files.
echo "==> placeholder scan (no leftover template markers in shipped files)"
MARKER=$(printf '\xc2\xab')
HITS=""
for p in app README.md .claude/specs .claude/contracts; do
  if [ -e "$p" ]; then
    FOUND=$(grep -RIl "$MARKER" --exclude-dir=target --exclude-dir=.git "$p" 2>/dev/null || true)
    if [ -n "$FOUND" ]; then
      HITS="$HITS$FOUND"$'\n'
    fi
  fi
done
if [ -n "$HITS" ]; then
  echo "FAIL: leftover template placeholders found in:"
  printf '%s' "$HITS"
  echo "Replace these with real project content before claiming done. See CLAUDE.md section 5b."
  exit 1
fi

echo "verify: OK"

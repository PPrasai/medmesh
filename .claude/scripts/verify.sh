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

  # M8 T3: Docker build + boot + health probe. Build success != running app -- this catches
  # what unit tests never can: (a) the build completes (missing .dockerignore, stale dep cache,
  # a crate that won't build), (b) the containers actually start (bad config, unresolved env, a
  # port that won't bind), (c) /health responds READY with a real peer (migration failure,
  # Orthanc/ledger unreachable at boot, the two nodes never finding each other).
  # `--env-file .env.example`: deterministic dummy values, independent of whether a developer's
  # own `.env` exists -- this step never reads or writes a real `.env`.
  # NOTE: uses host ports 9933/9944/8042/8043/4001/4002/9090/9091 -- if a manually-started dev
  # ledger container (e.g. `medmesh-ledger-test-t1g`, used by the live-ledger-gated `cargo test`
  # runs above) already holds 9933/9944, this step fails on a port conflict; stop that container
  # first, matching the tx-pool-contention class of pre-existing environmental interactions this
  # project already documents rather than solves structurally.
  if command -v docker >/dev/null 2>&1; then
    echo "==> docker compose build + boot + health smoke (03_runtime.md)"
    ( cd "$APP" \
      && docker compose -f docker-compose.yml --env-file .env.example up --build -d \
      && trap 'docker compose -f docker-compose.yml down -v' EXIT \
      && for svc in node-a node-b; do \
           for _ in $(seq 1 30); do \
             docker compose -f docker-compose.yml ps "$svc" --format '{{.Health}}' | grep -q healthy && break; \
             sleep 2; \
           done; \
         done \
      && docker compose -f docker-compose.yml exec -T node-a curl -fsS http://127.0.0.1:8080/health | grep -q READY \
      && docker compose -f docker-compose.yml exec -T node-b curl -fsS http://127.0.0.1:8081/health | grep -q READY )
  else
    echo "==> docker not available; skipping the M8 T3 compose smoke check"
  fi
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

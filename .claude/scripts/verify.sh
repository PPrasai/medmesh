#!/usr/bin/env bash
# The verify gate for MedMesh (Rust). Deterministic done/not-done for any code change.
# Run from the repo ROOT via ./verify.sh [--fast]. A task is not done until this exits 0.
# Order is cheap -> expensive so it fails fast. Keep it ONE blind command.
set -euo pipefail

# On Git-Bash-for-Windows, MSYS auto-converts an absolute-looking argument (e.g. a container
# path like `/certs/ca.crt` passed to `docker run`) into a Windows host path before the process
# ever sees it, silently breaking any `docker run ... /container/path` invocation below. This is
# a no-op everywhere else (plain Linux/Mac bash never reads it), so it's set unconditionally.
export MSYS_NO_PATHCONV=1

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
  # NOTE: this block's teardown deliberately omits `-v` -- the prod mTLS smoke section below
  # reuses the same-named `certs` volume this run's `gen-certs` service just populated (prod
  # compose has no gen-certs step of its own; real prod certs are operator-provisioned). The
  # prod section's own teardown does the final `-v` cleanup for both stacks' volumes.
  if command -v docker >/dev/null 2>&1; then
    echo "==> docker compose build + boot + health smoke (03_runtime.md)"
    ( cd "$APP" \
      && docker compose -f docker-compose.yml --env-file .env.example up --build -d \
      && trap 'docker compose -f docker-compose.yml down' EXIT \
      && for svc in node-a node-b; do \
           for _ in $(seq 1 30); do \
             docker compose -f docker-compose.yml ps "$svc" --format '{{.Health}}' | grep -q healthy && break; \
             sleep 2; \
           done; \
         done \
      && docker compose -f docker-compose.yml exec -T node-a curl -fsS http://127.0.0.1:8080/health | grep -q READY \
      && docker compose -f docker-compose.yml exec -T node-b curl -fsS http://127.0.0.1:8081/health | grep -q READY \
      && docker run --rm --network container:app-node-a-1 -v app_certs:/certs curlimages/curl \
           -fsS --cacert /certs/ca.crt https://127.0.0.1:443/health | grep -q READY )
  else
    echo "==> docker not available; skipping the M8 T3/T3a compose smoke check"
  fi

  # M8 T3a: prod compose's mTLS enforcement -- /health is reachable with no client cert, a
  # mutating path is rejected (403) by the proxy without one. Dummy env vars only (no real
  # deployment secrets); reuses the certs volume dev's `gen-certs` step just populated.
  if command -v docker >/dev/null 2>&1; then
    echo "==> docker compose prod mTLS smoke (ADR-0038/T3a)"
    ( cd "$APP" \
      && export MEDMESH_NODE_ID_A=00000000-0000-0000-0000-0000000a0001 \
             MEDMESH_ORGANIZATION_ID_A=00000000-0000-0000-0000-0000000000a1 \
             MEDMESH_NODE_PRIVATE_KEY_A=1111111111111111111111111111111111111111111111111111111111111111 \
             MEDMESH_ADMIN_API_TOKEN_A=verify-gate-token-a \
             MEDMESH_PACS_BASE_URL_A=http://orthanc-unreachable:8042 \
             MEDMESH_PACS_AUTH_TOKEN_A=orthanc:orthanc \
             MEDMESH_LEDGER_RPC_URL_A=http://ledger-unreachable:9933 \
             MEDMESH_LEDGER_WS_URL_A=ws://ledger-unreachable:9944 \
             MEDMESH_NODE_ID_B=00000000-0000-0000-0000-0000000b0001 \
             MEDMESH_ORGANIZATION_ID_B=00000000-0000-0000-0000-0000000000b1 \
             MEDMESH_NODE_PRIVATE_KEY_B=4242424242424242424242424242424242424242424242424242424242424242 \
             MEDMESH_ADMIN_API_TOKEN_B=verify-gate-token-b \
             MEDMESH_PACS_BASE_URL_B=http://orthanc-unreachable:8042 \
             MEDMESH_PACS_AUTH_TOKEN_B=orthanc:orthanc \
             MEDMESH_LEDGER_RPC_URL_B=http://ledger-unreachable:9933 \
             MEDMESH_LEDGER_WS_URL_B=ws://ledger-unreachable:9944 \
      && docker compose -f docker-compose.prod.yml up -d --build \
      && trap 'docker compose -f docker-compose.prod.yml down -v' EXIT \
      && for _ in $(seq 1 30); do \
           docker compose -f docker-compose.prod.yml ps node-a --format '{{.Health}}' | grep -q healthy && break; \
           sleep 2; \
         done \
      && [ "$(docker run --rm --network container:app-node-a-1 -v app_certs:/certs curlimages/curl \
             -s -o /dev/null -w '%{http_code}' --cacert /certs/ca.crt https://127.0.0.1:443/health)" = "200" ] \
      && [ "$(docker run --rm --network container:app-node-a-1 -v app_certs:/certs curlimages/curl \
             -s -o /dev/null -w '%{http_code}' --cacert /certs/ca.crt -X POST https://127.0.0.1:443/studies)" = "403" ] )
  else
    echo "==> docker not available; skipping the M8 T3a prod mTLS smoke check"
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

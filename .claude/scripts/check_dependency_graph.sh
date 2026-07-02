#!/usr/bin/env bash
# Machine-check of the dependency-direction invariant (04_architecture.md §3, invariant #7).
# A `cargo metadata` walk (04_architecture.md §5a) over the real workspace graph, implemented
# as a Rust test in medmesh-node/tests/dependency_graph.rs so it needs no extra tooling
# (jq/python) beyond the Cargo toolchain already required by the gate.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT/app"

cargo test -p medmesh-node --test dependency_graph

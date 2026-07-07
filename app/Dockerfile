# syntax=docker/dockerfile:1
# M8 T3: builds the medmesh-node binary. Two-stage: a full Rust toolchain to compile, a slim
# runtime image to actually run. Pinned base images (CLAUDE.md §5c: no `latest`/floating tags).
#
# `medmesh-storage::migrate` embeds the schema via
# `include_str!("../../../../.claude/contracts/schemas/db_schema.sql")` -- the contracts
# directory is the single source of truth (CLAUDE.md §1) and deliberately lives outside `app/`
# (the build context), so it's supplied as a second named build context (`contracts`, wired in
# docker-compose.yml's `build.additional_contexts`) rather than widening the primary context to
# the whole repo root or duplicating the schema file into `app/`.
FROM rust:1.96.1-slim AS builder

WORKDIR /build
COPY . .
COPY --from=contracts . /.claude/contracts
RUN cargo build --release -p medmesh-node -p medmesh-ledger --bin medmesh-node --bin seed_members

# rust:1.96.1-slim is Debian 13 (trixie) -- matching runtime base keeps glibc versions aligned.
FROM debian:trixie-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd -m -u 1001 -U -s /usr/sbin/nologin medmesh \
    && mkdir -p /data/spool \
    && chown -R medmesh:medmesh /data

COPY --from=builder /build/target/release/medmesh-node /usr/local/bin/medmesh-node
COPY --from=builder /build/target/release/seed_members /usr/local/bin/seed_members
# Baked-in prod baseline (no secrets -- ADR-0011/ADR-0012 secrets are env_var indirections).
# Dev overrides this via a bind-mounted config + MEDMESH_CONFIG_PATH instead (docker-compose.yml).
COPY config/node.prod.toml /etc/medmesh/config.toml

USER medmesh
WORKDIR /data
VOLUME ["/data"]
EXPOSE 8080 4001 9090

ENV MEDMESH_CONFIG_PATH=/etc/medmesh/config.toml
ENTRYPOINT ["/usr/local/bin/medmesh-node"]

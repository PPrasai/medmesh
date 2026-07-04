# 03 — Runtime & deployment

> How the app **runs** — decided up front, not bolted on. Source of truth for the compose
> files and `.env.example` under `app/`.

A "deployment" is a **single MedMesh node** plus the local services it owns (its SQLite store
and spool dir). It connects outward to (a) the org's Orthanc, (b) a Substrate node for the
consortium ledger, and (c) peer MedMesh nodes over libp2p. For local dev and CI we bring up a
**two-node federation** (`node-a`, `node-b`) with a mock or containerized Orthanc each and a
single local Substrate dev node, so the ★ end-to-end flows in `01_use_cases.md` can run.

## How it runs locally

- **One command from a clean clone:**
  `docker compose -f app/docker-compose.yml up --build`
- **Services and ports (dev):**
  - `node-a` MedMesh — admin API `:8080` (loopback), libp2p `:4001`, metrics `:9090`
  - `node-b` MedMesh — admin API `:8081` (loopback), libp2p `:4002`, metrics `:9091`
  - `orthanc-a` / `orthanc-b` — DICOM/REST `:8042` / `:8043` (dev only; mockable in CI)
  - `substrate-dev` — ledger RPC `:9933`, WS `:9944` (single dev node, `--dev`)
- **Where state lives:** named volumes per node — `node-a-data` (SQLite at `/data/medmesh.sqlite`)
  and `node-a-spool` (`/data/spool`); likewise for `node-b`. Nothing stateful on the host.

## How it runs in production

- **Command:** `docker compose -f app/docker-compose.prod.yml up -d`
- **What's different from local (and why):**
  - Admin API behind TLS via a reverse proxy; **no** exposed debug/metrics ports publicly;
    metrics scraped on an internal network only.
  - `admin_api_token`, node/org private keys, and Orthanc/ledger credentials come from the
    environment / a secrets manager — never a committed file (ADR-0011, ADR-0012).
  - Each org runs **one** node against its **own** Orthanc and a **real** Substrate validator,
    not the single dev chain; peers are real remote nodes.
  - Restart policies `unless-stopped`; WAL mode on; log format `json`.
- **Local⇄prod parity rule:** every service in one compose file exists in the other; a change
  to one is mirrored. Differences are limited to ports, secrets, TLS/proxy, and dev-chain vs
  real validator.

## Admin API TLS/mTLS termination model (ADR-0038)

`medmesh-node` never terminates TLS in-process — `security.tls_enabled=true` is a hard startup
failure (`medmesh-config`'s validator) precisely to prevent silently serving plaintext under a
TLS claim. The node's admin API always listens plain-HTTP on loopback (or an overlay network in
prod). TLS — and, for the future Console reaching the admin API from a different server, **mTLS
/ client-cert auth** — is terminated by a **reverse-proxy sidecar co-located with the node**:

- **Local dev:** proxy service optional; loopback + bearer token is the dev security boundary,
  matching today's default.
- **Prod:** a reverse proxy (nginx/caddy/envoy) is a required service in
  `docker-compose.prod.yml`, self-signed/dev certs replaced with real certs, terminating TLS and
  verifying client certificates before forwarding plain-HTTP to the node's loopback admin
  listener. This is an M8 build task (`plans/08_federation-workflow-and-hardening.md`); until it
  lands, exposing the admin API beyond loopback has no supported secure path.

## Peer reachability across servers (ADR-0039)

Peer transport (libp2p Noise) is mutually authenticated and encrypted, but v1 requires
`bootstrap_peers` entries to be **directly dialable** — a public IP+open port, or a private
link/VPN/WireGuard overlay between the participating orgs' networks. There is no relay,
hole-punching (DCUtR), or rendezvous/discovery in v1: two nodes behind NAT on unrelated networks
will not find each other without operator-provided routability. Circuit-relay-v2 + DCUtR is the
named future upgrade path if arbitrary NAT traversal is later required — not built now.

## Configuration (environment)

All config comes from environment variables (or a mounted `config.toml`); resolution order is
CLI > env > TOML (ADR-0013). Nothing secret is committed. Full field list + validation is in
`contracts/schemas/config.schema.json`. Key variables:

| Variable | Required | Example / dummy | Purpose |
|----------|----------|-----------------|---------|
| `MEDMESH_NODE_ID` | yes | `00000000-0000-0000-0000-000000000001` | node UUID |
| `MEDMESH_ORGANIZATION_ID` | yes | `00000000-0000-0000-0000-0000000000a1` | owning org UUID |
| `MEDMESH_NODE_PRIVATE_KEY` | yes | `env:ED25519_HEX` or file path | node identity key (ADR-0011) |
| `MEDMESH_ADMIN_API_TOKEN` | yes | `dev-only-change-me` | bearer token for admin API (ADR-0012) |
| `MEDMESH_ADMIN_BIND_ADDR` | yes | `127.0.0.1:8080` | admin API bind (loopback by default) |
| `MEDMESH_LISTEN_ADDRS` | yes | `/ip4/0.0.0.0/tcp/4001` | libp2p listen multiaddrs |
| `MEDMESH_BOOTSTRAP_PEERS` | no | `/ip4/10.0.0.2/tcp/4002/p2p/…` | optional; local-only if empty |
| `MEDMESH_PACS_BASE_URL` | yes | `http://orthanc-a:8042` | Orthanc REST base |
| `MEDMESH_PACS_AUTH_TOKEN` | no | `dev-token` | Orthanc auth (externalized) |
| `MEDMESH_LEDGER_RPC_URL` | yes | `http://substrate-dev:9933` | ledger RPC |
| `MEDMESH_LEDGER_WS_URL` | yes | `ws://substrate-dev:9944` | ledger subscriptions |
| `MEDMESH_SQLITE_PATH` | yes | `/data/medmesh.sqlite` | local store |
| `MEDMESH_SPOOL_DIR` | yes | `/data/spool` | transfer staging (persistent, writable) |
| `MEDMESH_LOG_LEVEL` | yes | `INFO` | DEBUG\|INFO\|WARN\|ERROR |
| `MEDMESH_TLS_CERT_PATH` | prod only | `/certs/admin.crt` | admin API / RPC TLS (not peer transport) |

Every variable above appears in `app/.env.example` with a safe dummy value.

## Runtime acceptance (wire into the verify gate)

- The images **build** AND the containers **boot** (build success ≠ running app).
- A smoke check hits `GET /health` on each node's admin API on the running stack and gets
  `200` with body reporting `READY` (or `LOCAL_ONLY` when federation deps are intentionally
  down). e.g. `curl -fsS localhost:8080/health`.
- The single documented start command works from a clean checkout and the two nodes discover
  each other (a smoke assertion that `node-a` lists `node-b` as a connected peer).

> Containerization is a Milestone-8 deliverable but the compose topology and env contract are
> fixed here up front so adapters are built against the real runtime shape, not retrofitted.

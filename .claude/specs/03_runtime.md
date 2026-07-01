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
  to
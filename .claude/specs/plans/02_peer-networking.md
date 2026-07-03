# 02 — Peer networking

Linked intent: `.claude/specs/04_architecture.md` (`medmesh-transport`), `05_protocol_and_ledger.md`
§2, `07_security.md` §2
Linked contracts: `contracts/test_vectors/envelope_validation.vectors.json` (handshake cases)
Milestone order: ADR-0006 (M2 of 8). Authenticated libp2p connectivity between nodes; the
control/transfer protocol separation is reserved now even though transfer lands in M6.

## Tasks

### T1 — libp2p transport with node identity
- **Precondition:** M1 complete.
- **Change:** in `medmesh-transport`, build a libp2p swarm using the node identity keypair
  (Ed25519) as `PeerId`, Noise for transport security, listen on configured multiaddrs. Reserve
  two protocols: `/medmesh/protocol/1.0.0` (control) and `/medmesh/transfer/1.0.0` (declared,
  unused until M6). Expose a `TransportPort` impl skeleton.
- **Acceptance:** `cargo test -p medmesh-transport` starts two in-process swarms that dial and
  establish a Noise-secured connection; peer ids match the configured keys.
- **Risk / notes:** register both protocol ids now so M6 doesn't restructure the swarm.

### T2 — Authenticated handshake
- **Precondition:** T1.
- **Change:** implement the handshake exchanging org id, node id, public key, protocol version,
  network id, timestamp, signature; verify the signature; check protocol-version compatibility
  and network id. Membership check is stubbed here (real ledger-derived check arrives with M7's
  `MembershipPort`) but the seam is present.
- **Acceptance:** handshake integration test: a valid peer reaches `READY`; a bad signature or
  mismatched network id is terminated before `READY`. Handshake-rejection cases from
  `envelope_validation.vectors.json` pass against the pure checks.
- **Risk / notes:** don't inline membership logic in transport — call the (stub) port.

### T3 — Connection lifecycle + reconnection
- **Precondition:** T2.
- **Change:** implement the `DISCONNECTED→CONNECTING→HANDSHAKE→AUTHENTICATED→READY→DISCONNECTED`
  state machine, heartbeat/timeout from config, and automatic reconnection after interruption.
  Emit peer lifecycle events on the port; persist peer cache rows via storage.
- **Acceptance:** integration test: kill a connection mid-session and assert automatic
  reconnection returns both peers to `READY`; `peers.connection_state` reflects transitions
  (state-transition assertion, exact values).
- **Risk / notes:** derived `connection_state` is exactly the kind of value to pin with a
  transition test, not eyeball.

### T4 — Peer discovery
- **Precondition:** T3.
- **Change:** bootstrap from configured `bootstrap_peers`; maintain awareness of trusted peers;
  no-bootstrap starts cleanly in local-only (degraded) mode.
- **Acceptance:** integration test: node A with B as bootstrap discovers B and lists it as a
  connected peer via `GET /health` (`peers >= 1`); a node with empty bootstrap starts in
  `LOCAL_ONLY`.
- **Risk / notes:** proves the M1 health seam now reports real peer counts.

## Out of scope for this plan
Protocol message envelope/serde (M3), bulk transfer (M6), real ledger-derived membership (M7).
Transport must not interpret protocol semantics or DICOM.

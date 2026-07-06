//! Access/lifecycle state enums, matching the `CHECK (... IN (...))` constraints in
//! `contracts/schemas/db_schema.sql` and the `Health.mode` enum in `openapi/admin_api.yaml`
//! exactly — see `medmesh-core/src/lib.rs` tests.

use crate::macros::string_enum;

string_enum!(
    /// `organizations.trust_status` — a read-through cache of ledger-derived membership
    /// (ADR-0007); the ledger itself is authoritative.
    TrustStatus {
        Pending => "PENDING",
        Trusted => "TRUSTED",
        Suspended => "SUSPENDED",
    }
);

string_enum!(
    /// `peers.connection_state`.
    ConnectionState {
        Disconnected => "DISCONNECTED",
        Connecting => "CONNECTING",
        Handshake => "HANDSHAKE",
        Authenticated => "AUTHENTICATED",
        Ready => "READY",
    }
);

string_enum!(
    /// `access_grants.status`.
    GrantStatus {
        Active => "ACTIVE",
        Revoked => "REVOKED",
        Expired => "EXPIRED",
    }
);

string_enum!(
    /// `transfer_sessions.status`.
    TransferStatus {
        Pending => "PENDING",
        InProgress => "IN_PROGRESS",
        Completed => "COMPLETED",
        Failed => "FAILED",
    }
);

string_enum!(
    /// `transfer_sessions.direction`.
    TransferDirection {
        Outbound => "OUTBOUND",
        Inbound => "INBOUND",
    }
);

string_enum!(
    /// `pending_operations.status` (the outbox).
    PendingOperationStatus {
        Pending => "PENDING",
        Confirmed => "CONFIRMED",
        Failed => "FAILED",
    }
);

string_enum!(
    /// `workflow_instances.status` (saga orchestration).
    WorkflowStatus {
        Running => "RUNNING",
        Completed => "COMPLETED",
        Failed => "FAILED",
    }
);

string_enum!(
    /// Node operating mode (`openapi/admin_api.yaml` `Health.mode`).
    NodeMode {
        Starting => "STARTING",
        LocalOnly => "LOCAL_ONLY",
        Ready => "READY",
    }
);

string_enum!(
    /// `inbound_shares.status` (push accept-gate, ADR-0025, M6 T5).
    InboundShareStatus {
        PendingAccept => "PENDING_ACCEPT",
        Accepted => "ACCEPTED",
        Rejected => "REJECTED",
        Expired => "EXPIRED",
    }
);

string_enum!(
    /// `access_requests.status` (UC-2 request-first visibility, M8 T1).
    AccessRequestStatus {
        Pending => "PENDING",
        Approved => "APPROVED",
        Denied => "DENIED",
        Expired => "EXPIRED",
    }
);

string_enum!(
    /// `access_requests.match_type` (UC-15, ADR-0023/ADR-0048): how an identified pull's FPID
    /// was resolved. `Deterministic` (national ID present) is resolved automatically, no human
    /// involved; `NonDeterministic` (demographics only) requires an operator's manual
    /// confirmation and triggers ADR-0048's two-person-review gate at grant time.
    MatchType {
        Deterministic => "DETERMINISTIC",
        NonDeterministic => "NON_DETERMINISTIC",
    }
);

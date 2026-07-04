//! UUID newtypes for the domain's identity boundaries. Each wraps `uuid::Uuid` and derives
//! both JSON (serde, transparent) and SCALE (parity-scale-codec, as raw 16 bytes) encodings
//! per ADR-0016.

use std::fmt;

use uuid::Uuid;

macro_rules! uuid_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Mints a fresh random identifier.
            pub fn new_v4() -> Self {
                Self(Uuid::new_v4())
            }

            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl From<Uuid> for $name {
            fn from(id: Uuid) -> Self {
                Self(id)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl parity_scale_codec::Encode for $name {
            fn encode(&self) -> Vec<u8> {
                self.0.as_bytes().to_vec()
            }
        }

        impl parity_scale_codec::Decode for $name {
            fn decode<I: parity_scale_codec::Input>(
                input: &mut I,
            ) -> Result<Self, parity_scale_codec::Error> {
                let mut bytes = [0u8; 16];
                input.read(&mut bytes)?;
                Ok(Self(Uuid::from_bytes(bytes)))
            }
        }
    };
}

uuid_newtype!(
    /// Global identity for a study across the federation; the ledger + protocol identity.
    /// Distinct from `local_pacs_reference`, which stays local (`db_schema.sql`).
    FederationStudyId
);
uuid_newtype!(
    /// Identity of a consortium member organization.
    OrganizationId
);
uuid_newtype!(
    /// Identity of a MedMesh node; doubles as its libp2p `PeerId` (ADR-0011).
    NodeId
);
uuid_newtype!(
    /// Idempotency key for a command/on-ledger event (ADR-0004).
    OperationId
);
uuid_newtype!(
    /// Globally unique per protocol message; a duplicate is rejected (replay protection,
    /// `05_protocol_and_ledger.md` §3).
    MessageId
);
uuid_newtype!(
    /// Identity of a saga/orchestration instance (`workflow_instances`, `db_schema.sql`).
    WorkflowId
);
uuid_newtype!(
    /// Opaque Federation Patient ID (ADR-0023, protocol v2). Minted by the custodian on first
    /// federation of a patient; carries no PHI itself. Distinct from `local_patient_id`, which
    /// stays local (`db_schema.sql` `patients` table).
    FederationPatientId
);
uuid_newtype!(
    /// Identity of one transfer session (`transfer_sessions` table, M6).
    TransferId
);

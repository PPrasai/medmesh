//! # MedMesh consortium ledger pallet
//!
//! Implements the seven on-ledger events from `contracts/schemas/events.schema.json`
//! (`StudyRegistered`, `TransferRequested`, `AccessGranted`, `TransferCompleted`,
//! `AccessRevoked`, `DeletionAcknowledged`, `PatientMerged`), their per-event writer-role
//! ownership, and the validation invariants in `contracts/test_vectors/ledger_invariants.vectors.json`
//! (spec `05_protocol_and_ledger.md` §9/§21). Membership (ADR-0007) is genesis/root-seeded only —
//! per ADR-0031 there is no admit/suspend/remove call reachable from the MedMesh node itself; the
//! `set_member`/`set_member_status` extrinsics here exist for direct chain governance access
//! (sudo/root), never called by `medmesh-ledger`'s client adapter.
//!
//! Every event carries its own embedded Ed25519 signature (`writer_signature`, and for
//! dual-signed events an additional counterparty/consumer signature), verified against the
//! claimed org's registered public key (`Members`) -- this is independent of whichever account
//! actually submits the extrinsic (any funded account may relay a correctly-signed event; the
//! embedded signature is what actually authorizes it, matching ADR-0011's org-key model).

#![cfg_attr(not(feature = "std"), no_std)]

pub use pallet::*;

#[cfg(test)]
mod mock;

#[cfg(test)]
mod tests;

pub mod weights;
pub use weights::*;

/// A UUID, carried as raw bytes on-chain (matches `contracts/schemas/events.schema.json`'s
/// `Uuid` `$def`; no on-chain semantics beyond byte-equality).
pub type MedMeshId = [u8; 16];
/// Ed25519 public key, 32 bytes (ADR-0011 org keypair).
pub type OrgPublicKey = [u8; 32];
/// Ed25519 signature, 64 bytes.
pub type SignatureBytes = [u8; 64];
/// SHA-256 hex digest carried as raw bytes (`transfer_integrity_hash`, ADR-0008).
pub type Sha256Bytes = [u8; 32];

#[frame_support::pallet]
pub mod pallet {
    use super::*;
    use codec::{Decode, Encode};
    use frame_support::pallet_prelude::*;
    use frame_system::pallet_prelude::*;
    use scale_info::TypeInfo;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config {
        type RuntimeEvent: From<Event<Self>> + IsType<<Self as frame_system::Config>::RuntimeEvent>;
        type WeightInfo: WeightInfo;
    }

    /// Membership trust status (ADR-0007). Only `Active` members' signatures are accepted.
    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub enum MemberStatus {
        Active,
        Suspended,
        Removed,
    }

    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub struct MemberInfo {
        pub public_key: OrgPublicKey,
        pub status: MemberStatus,
    }

    /// Consortium membership (ADR-0007). Genesis/root-seeded only -- per ADR-0031 no
    /// admit/suspend/remove/rotate call is ever invoked by the MedMesh node itself.
    #[pallet::storage]
    pub type Members<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, MemberInfo>;

    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub struct StudyRecord {
        pub custodian_org_id: MedMeshId,
        pub federation_patient_id: MedMeshId,
    }

    #[pallet::storage]
    pub type Studies<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, StudyRecord>;

    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub struct RequestRecord {
        pub federation_study_id: MedMeshId,
        pub consumer_org_id: MedMeshId,
    }

    /// Keyed by the `TransferRequested` `operation_id`.
    #[pallet::storage]
    pub type Requests<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, RequestRecord>;

    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub struct GrantRecord {
        pub federation_study_id: MedMeshId,
        pub custodian_org_id: MedMeshId,
        pub consumer_org_id: MedMeshId,
        pub active: bool,
    }

    /// Keyed by the `AccessGranted` `operation_id` (== "grant_operation_id" everywhere else).
    #[pallet::storage]
    pub type Grants<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, GrantRecord>;

    #[derive(Clone, Encode, Decode, DecodeWithMemTracking, Eq, PartialEq, TypeInfo, MaxEncodedLen, Debug)]
    pub struct RevocationRecord {
        pub federation_study_id: MedMeshId,
        pub consumer_org_id: MedMeshId,
        pub grant_operation_id: MedMeshId,
    }

    /// Keyed by the `AccessRevoked` `operation_id`.
    #[pallet::storage]
    pub type Revocations<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, RevocationRecord>;

    /// Global idempotency set: every `operation_id` ever accepted, across all event types
    /// (ADR-0004). A second submission of the same `operation_id` is rejected, not re-applied.
    #[pallet::storage]
    pub type SeenOperationIds<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, ()>;

    /// Every FPID that has appeared in a `StudyRegistered.federation_patient_id` (ADR-0023).
    /// `PatientMerged` requires both `alias_patient_id` and `canonical_patient_id` to already be
    /// known here.
    #[pallet::storage]
    pub type KnownPatients<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, ()>;

    /// alias FPID -> canonical FPID (ADR-0027). Basic mechanics only -- read-time resolution
    /// scope, simultaneous-cross-merge tie-break, and evidence retention are ADR-0045
    /// (proposed, awaiting sign-off) and are deliberately NOT implemented here.
    #[pallet::storage]
    pub type PatientAliases<T: Config> = StorageMap<_, Blake2_128Concat, MedMeshId, MedMeshId>;

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        StudyRegistered {
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            custodian_org_id: MedMeshId,
            federation_patient_id: MedMeshId,
        },
        TransferRequested {
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            consumer_org_id: MedMeshId,
        },
        AccessGranted {
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            custodian_org_id: MedMeshId,
            consumer_org_id: MedMeshId,
            in_response_to: Option<MedMeshId>,
            /// Break-glass grant (ADR-0028); on-ledger so an emergency release is always visible
            /// in history.
            emergency: bool,
            /// Optional hash of the local reason-for-access record (ADR-0029).
            reason_for_access_hash: Option<Sha256Bytes>,
        },
        TransferCompleted {
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            grant_operation_id: MedMeshId,
        },
        AccessRevoked {
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            grant_operation_id: MedMeshId,
        },
        DeletionAcknowledged {
            operation_id: MedMeshId,
            revocation_operation_id: MedMeshId,
        },
        PatientMerged {
            operation_id: MedMeshId,
            alias_patient_id: MedMeshId,
            canonical_patient_id: MedMeshId,
        },
        MemberSet {
            org_id: MedMeshId,
        },
        MemberStatusChanged {
            org_id: MedMeshId,
        },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The claimed writer org has no registered public key.
        UnknownMember,
        /// The claimed writer org is not `Active` (suspended/removed, ADR-0007).
        MemberNotActive,
        /// The embedded Ed25519 signature does not verify against the claimed org's public key.
        InvalidSignature,
        /// This `operation_id` was already accepted once (ADR-0004 idempotency).
        DuplicateOperationId,
        /// `federation_study_id` has no `StudyRegistered` on record.
        StudyNotRegistered,
        /// A `StudyRegistered` for this `federation_study_id` already exists.
        StudyAlreadyRegistered,
        /// `AccessGranted.in_response_to` names a `TransferRequested` that doesn't exist.
        ReferencedRequestAbsent,
        /// `TransferCompleted`/`AccessRevoked` names a grant that doesn't exist.
        NoActiveGrant,
        /// The named grant exists but is not currently active (already revoked).
        GrantNotActive,
        /// `TransferCompleted`'s consumer receipt signature does not verify (not truly
        /// dual-signed).
        MissingDualSignature,
        /// `DeletionAcknowledged.revocation_operation_id` names a revocation that doesn't exist.
        RevocationAbsent,
        /// The submitting org is not the role `events.schema.json`'s `ledgerOwnership` requires
        /// for this event (e.g. the custodian trying to submit its own `TransferRequested`).
        WrongWriterRole,
        /// `PatientMerged` named an FPID with no prior `StudyRegistered`.
        PatientNotKnown,
        /// `PatientMerged`'s two FPIDs must be distinct.
        CannotMergePatientWithItself,
    }

    impl<T: Config> Pallet<T> {
        /// Verifies `signature` is a valid Ed25519 signature by `org_id` (must be a registered,
        /// `Active` member) over `message`. The heart of "signature verification by an active
        /// member" (M7 T1 acceptance).
        fn verify_org_signature(
            org_id: MedMeshId,
            message: &[u8],
            signature: &SignatureBytes,
        ) -> DispatchResult {
            let member = Members::<T>::get(org_id).ok_or(Error::<T>::UnknownMember)?;
            ensure!(member.status == MemberStatus::Active, Error::<T>::MemberNotActive);
            let sig = sp_core::ed25519::Signature::from_raw(*signature);
            let public = sp_core::ed25519::Public::from_raw(member.public_key);
            ensure!(
                sp_io::crypto::ed25519_verify(&sig, message, &public),
                Error::<T>::InvalidSignature
            );
            Ok(())
        }

        /// Marks `operation_id` as seen, rejecting a duplicate (ADR-0004). Must be called AFTER
        /// every other check for a given extrinsic so a rejected event never consumes the id.
        fn mark_operation_seen(operation_id: MedMeshId) -> DispatchResult {
            ensure!(
                !SeenOperationIds::<T>::contains_key(operation_id),
                Error::<T>::DuplicateOperationId
            );
            SeenOperationIds::<T>::insert(operation_id, ());
            Ok(())
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Direct chain governance only (ADR-0031) -- never called by the MedMesh node.
        #[pallet::call_index(0)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        pub fn set_member(
            origin: OriginFor<T>,
            org_id: MedMeshId,
            public_key: OrgPublicKey,
        ) -> DispatchResult {
            ensure_root(origin)?;
            Members::<T>::insert(
                org_id,
                MemberInfo { public_key, status: MemberStatus::Active },
            );
            Self::deposit_event(Event::MemberSet { org_id });
            Ok(())
        }

        /// Direct chain governance only (ADR-0031) -- never called by the MedMesh node.
        #[pallet::call_index(1)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        pub fn set_member_status(
            origin: OriginFor<T>,
            org_id: MedMeshId,
            status: MemberStatus,
        ) -> DispatchResult {
            ensure_root(origin)?;
            Members::<T>::try_mutate(org_id, |maybe_member| -> DispatchResult {
                let member = maybe_member.as_mut().ok_or(Error::<T>::UnknownMember)?;
                member.status = status;
                Ok(())
            })?;
            Self::deposit_event(Event::MemberStatusChanged { org_id });
            Ok(())
        }

        /// `StudyRegistered` (Custodian-writer). ADR-0002/ADR-0023.
        #[pallet::call_index(2)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        #[allow(clippy::too_many_arguments)]
        pub fn register_study(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            custodian_org_id: MedMeshId,
            federation_patient_id: MedMeshId,
            writer_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            ensure!(
                !Studies::<T>::contains_key(federation_study_id),
                Error::<T>::StudyAlreadyRegistered
            );

            let message = (
                b"StudyRegistered",
                operation_id,
                federation_study_id,
                custodian_org_id,
                federation_patient_id,
            )
                .encode();
            Self::verify_org_signature(custodian_org_id, &message, &writer_signature)?;
            Self::mark_operation_seen(operation_id)?;

            Studies::<T>::insert(
                federation_study_id,
                StudyRecord { custodian_org_id, federation_patient_id },
            );
            KnownPatients::<T>::insert(federation_patient_id, ());

            Self::deposit_event(Event::StudyRegistered {
                operation_id,
                federation_study_id,
                custodian_org_id,
                federation_patient_id,
            });
            Ok(())
        }

        /// `TransferRequested` (Consumer-writer). The submitting org must NOT be the study's
        /// custodian (a custodian cannot request its own study from itself).
        #[pallet::call_index(3)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        pub fn request_transfer(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            consumer_org_id: MedMeshId,
            writer_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let study =
                Studies::<T>::get(federation_study_id).ok_or(Error::<T>::StudyNotRegistered)?;
            ensure!(consumer_org_id != study.custodian_org_id, Error::<T>::WrongWriterRole);

            let message =
                (b"TransferRequested", operation_id, federation_study_id, consumer_org_id)
                    .encode();
            Self::verify_org_signature(consumer_org_id, &message, &writer_signature)?;
            Self::mark_operation_seen(operation_id)?;

            Requests::<T>::insert(
                operation_id,
                RequestRecord { federation_study_id, consumer_org_id },
            );

            Self::deposit_event(Event::TransferRequested {
                operation_id,
                federation_study_id,
                consumer_org_id,
            });
            Ok(())
        }

        /// `AccessGranted` (Custodian-writer). `in_response_to = Some(op)` (request-first) must
        /// reference an existing `TransferRequested`; `None` is grant-first (ADR-0002).
        #[pallet::call_index(4)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        #[allow(clippy::too_many_arguments)]
        pub fn grant_access(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            consumer_org_id: MedMeshId,
            in_response_to: Option<MedMeshId>,
            emergency: bool,
            reason_for_access_hash: Option<Sha256Bytes>,
            writer_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let study =
                Studies::<T>::get(federation_study_id).ok_or(Error::<T>::StudyNotRegistered)?;
            let custodian_org_id = study.custodian_org_id;
            if let Some(req_id) = in_response_to {
                ensure!(Requests::<T>::contains_key(req_id), Error::<T>::ReferencedRequestAbsent);
            }

            let message = (
                b"AccessGranted",
                operation_id,
                federation_study_id,
                consumer_org_id,
                in_response_to,
                emergency,
                reason_for_access_hash,
            )
                .encode();
            Self::verify_org_signature(custodian_org_id, &message, &writer_signature)?;
            Self::mark_operation_seen(operation_id)?;

            Grants::<T>::insert(
                operation_id,
                GrantRecord {
                    federation_study_id,
                    custodian_org_id,
                    consumer_org_id,
                    active: true,
                },
            );

            Self::deposit_event(Event::AccessGranted {
                operation_id,
                federation_study_id,
                custodian_org_id,
                consumer_org_id,
                in_response_to,
                emergency,
                reason_for_access_hash,
            });
            Ok(())
        }

        /// `TransferCompleted` (Custodian-writer, dual-signed with the consumer's receipt,
        /// ADR-0011). Gating invariant: `grant_operation_id` must reference an ACTIVE grant.
        #[pallet::call_index(5)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        #[allow(clippy::too_many_arguments)]
        pub fn complete_transfer(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            grant_operation_id: MedMeshId,
            transfer_integrity_hash: Sha256Bytes,
            writer_signature: SignatureBytes,
            consumer_receipt_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let grant = Grants::<T>::get(grant_operation_id).ok_or(Error::<T>::NoActiveGrant)?;
            ensure!(grant.active, Error::<T>::GrantNotActive);
            ensure!(
                grant.federation_study_id == federation_study_id,
                Error::<T>::NoActiveGrant
            );

            let message = (
                b"TransferCompleted",
                operation_id,
                federation_study_id,
                grant_operation_id,
                transfer_integrity_hash,
            )
                .encode();
            Self::verify_org_signature(grant.custodian_org_id, &message, &writer_signature)?;
            // Dual-sign: the consumer's own receipt signature over the same message must also
            // verify against the CONSUMER's registered key -- this is what "dual_signed: true"
            // in the contract vectors actually means at the ledger layer (ADR-0011).
            Self::verify_org_signature(grant.consumer_org_id, &message, &consumer_receipt_signature)
                .map_err(|_| Error::<T>::MissingDualSignature)?;
            Self::mark_operation_seen(operation_id)?;

            Self::deposit_event(Event::TransferCompleted {
                operation_id,
                federation_study_id,
                grant_operation_id,
            });
            Ok(())
        }

        /// `AccessRevoked` (Custodian-writer).
        #[pallet::call_index(6)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        pub fn revoke_access(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            federation_study_id: MedMeshId,
            grant_operation_id: MedMeshId,
            writer_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let grant = Grants::<T>::get(grant_operation_id).ok_or(Error::<T>::NoActiveGrant)?;
            ensure!(grant.active, Error::<T>::GrantNotActive);
            ensure!(
                grant.federation_study_id == federation_study_id,
                Error::<T>::NoActiveGrant
            );

            let message =
                (b"AccessRevoked", operation_id, federation_study_id, grant_operation_id).encode();
            Self::verify_org_signature(grant.custodian_org_id, &message, &writer_signature)?;
            Self::mark_operation_seen(operation_id)?;

            Grants::<T>::mutate(grant_operation_id, |maybe_grant| {
                if let Some(g) = maybe_grant {
                    g.active = false;
                }
            });
            Revocations::<T>::insert(
                operation_id,
                RevocationRecord {
                    federation_study_id,
                    consumer_org_id: grant.consumer_org_id,
                    grant_operation_id,
                },
            );

            Self::deposit_event(Event::AccessRevoked {
                operation_id,
                federation_study_id,
                grant_operation_id,
            });
            Ok(())
        }

        /// `DeletionAcknowledged` (Consumer-writer). Must be the SAME consumer org the revoked
        /// grant named, not just any non-custodian org.
        #[pallet::call_index(7)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        pub fn acknowledge_deletion(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            revocation_operation_id: MedMeshId,
            writer_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let revocation = Revocations::<T>::get(revocation_operation_id)
                .ok_or(Error::<T>::RevocationAbsent)?;

            let message =
                (b"DeletionAcknowledged", operation_id, revocation_operation_id).encode();
            Self::verify_org_signature(revocation.consumer_org_id, &message, &writer_signature)?;
            Self::mark_operation_seen(operation_id)?;

            Self::deposit_event(Event::DeletionAcknowledged { operation_id, revocation_operation_id });
            Ok(())
        }

        /// `PatientMerged` (initiator-writer, counterparty dual-signs, ADR-0027). Only the basic
        /// mechanics ADR-0027 already accepted are enforced here: both FPIDs must pre-exist, be
        /// distinct, and both signatures must verify. ADR-0045's refinements (read-time alias
        /// resolution scope, simultaneous-cross-merge tie-break, evidence retention) are
        /// PROPOSED, not signed off, and are deliberately not implemented.
        #[pallet::call_index(8)]
        #[pallet::weight(Weight::from_parts(10_000, 0))]
        #[allow(clippy::too_many_arguments)]
        pub fn merge_patients(
            origin: OriginFor<T>,
            operation_id: MedMeshId,
            writer_org_id: MedMeshId,
            counterparty_org_id: MedMeshId,
            alias_patient_id: MedMeshId,
            canonical_patient_id: MedMeshId,
            writer_signature: SignatureBytes,
            counterparty_signature: SignatureBytes,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            ensure!(alias_patient_id != canonical_patient_id, Error::<T>::CannotMergePatientWithItself);
            ensure!(KnownPatients::<T>::contains_key(alias_patient_id), Error::<T>::PatientNotKnown);
            ensure!(
                KnownPatients::<T>::contains_key(canonical_patient_id),
                Error::<T>::PatientNotKnown
            );

            let message = (
                b"PatientMerged",
                operation_id,
                alias_patient_id,
                canonical_patient_id,
            )
                .encode();
            Self::verify_org_signature(writer_org_id, &message, &writer_signature)?;
            Self::verify_org_signature(counterparty_org_id, &message, &counterparty_signature)
                .map_err(|_| Error::<T>::MissingDualSignature)?;
            Self::mark_operation_seen(operation_id)?;

            PatientAliases::<T>::insert(alias_patient_id, canonical_patient_id);

            Self::deposit_event(Event::PatientMerged {
                operation_id,
                alias_patient_id,
                canonical_patient_id,
            });
            Ok(())
        }
    }
}

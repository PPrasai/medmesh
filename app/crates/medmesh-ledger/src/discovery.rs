//! UC-16 chain discovery (ADR-0026/ADR-0057): "follow the chain" -- every custodian that has
//! registered a study under a known FPID. The pallet's `Studies` map is keyed by
//! `federation_study_id`, not patient, so this is a full client-side scan via `subxt`'s dynamic
//! storage iteration rather than a new pallet-indexed storage map (no pallet change, no Docker
//! rebuild -- see the ADR for why).

use medmesh_core::{FederationPatientId, FederationStudyId, OrganizationId};
use medmesh_ports::LedgerError;
use subxt::dynamic::Value;
use subxt::ext::scale_value::{Composite, Primitive, ValueDef};

use crate::SubstrateLedger;

/// Decodes a `[u8; 16]` (`MedMeshId`) from its dynamic `scale_value::Value` shape -- an unnamed
/// 16-element composite of byte primitives, matching every other raw-byte-array field this
/// adapter decodes dynamically (`medmesh-ledger/tests/*.rs`'s `decode_id_field` precedent).
fn decode_medmesh_id<T>(value: &subxt::ext::scale_value::Value<T>) -> Option<[u8; 16]> {
    let ValueDef::Composite(Composite::Unnamed(items)) = &value.value else {
        return None;
    };
    if items.len() != 16 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, item) in items.iter().enumerate() {
        let ValueDef::Primitive(Primitive::U128(b)) = &item.value else {
            return None;
        };
        out[i] = *b as u8;
    }
    Some(out)
}

fn decode_named_field(
    fields: &Composite<u32>,
    name: &str,
) -> Option<subxt::ext::scale_value::Value<u32>> {
    let Composite::Named(pairs) = fields else {
        return None;
    };
    pairs
        .iter()
        .find(|(field_name, _)| field_name == name)
        .map(|(_, v)| v.clone())
}

impl SubstrateLedger {
    pub async fn find_studies_by_patient_impl(
        &self,
        federation_patient_id: FederationPatientId,
    ) -> Result<Vec<(FederationStudyId, OrganizationId)>, LedgerError> {
        let target = *federation_patient_id.as_uuid().as_bytes();
        let client = self.client_handle().await?;
        let storage_at = client.storage().at_latest().await.map_err(|e| {
            tracing::error!(error = %e, "failed to reach latest storage for chain discovery");
            LedgerError::Unavailable
        })?;

        let query = subxt::dynamic::storage("MedMeshLedger", "Studies", Vec::<Value>::new());
        let mut results = storage_at.iter(query).await.map_err(|e| {
            tracing::error!(error = %e, "failed to iterate the Studies storage map");
            LedgerError::Unavailable
        })?;

        let mut found = Vec::new();
        while let Some(kv) = results.next().await {
            let kv = kv.map_err(|e| {
                tracing::error!(error = %e, "failed to decode a Studies storage entry");
                LedgerError::Rejected(e.to_string())
            })?;
            let Some(key_value) = kv.keys.first() else {
                continue;
            };
            let Some(study_id_bytes) = decode_medmesh_id(key_value) else {
                continue;
            };
            let decoded = kv.value.to_value().map_err(|e| {
                LedgerError::Rejected(format!("failed to decode a StudyRecord value: {e}"))
            })?;
            let ValueDef::Composite(fields) = decoded.value else {
                continue;
            };
            let Some(patient_value) = decode_named_field(&fields, "federation_patient_id") else {
                continue;
            };
            let Some(patient_bytes) = decode_medmesh_id(&patient_value) else {
                continue;
            };
            if patient_bytes != target {
                continue;
            }
            let Some(custodian_value) = decode_named_field(&fields, "custodian_org_id") else {
                continue;
            };
            let Some(custodian_bytes) = decode_medmesh_id(&custodian_value) else {
                continue;
            };

            found.push((
                FederationStudyId::from(uuid::Uuid::from_bytes(study_id_bytes)),
                OrganizationId::from(uuid::Uuid::from_bytes(custodian_bytes)),
            ));
        }
        Ok(found)
    }
}

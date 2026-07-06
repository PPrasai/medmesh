//! UC-15 identified-pull matching payload (`patient_matching_payload.schema.json`, ADR-0023/
//! ADR-0041): demographics carried peer-to-peer alongside a `RequestTransfer`, never on-ledger
//! (ADR-0024). Lives in `medmesh-core` (not `medmesh-protocol`) so `medmesh-api` -- which may
//! depend on `core` but not `protocol` (`04_architecture.md` §3) -- can construct it directly at
//! the admin API boundary without a raw-fields workaround (unlike the merge payloads, ADR-0055).

use serde::{Deserialize, Serialize};

use parity_scale_codec::{Decode, Encode};

/// `(assigning_authority, value)` pair (ADR-0041); both required together -- a bare value
/// collides across schemes/jurisdictions.
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct NationalId {
    pub assigning_authority: String,
    pub value: String,
}

/// Minimal demographic set for matching an incoming identified pull to a local patient record.
/// Deterministic when `national_id` is present; otherwise the custodian operator manually
/// confirms from `name`/`date_of_birth`/`sex` (ADR-0023) -- never silent or automatic. `sex` is
/// an untyped string (`"M"|"F"|"O"|"U"`, matching the schema's enum) rather than a Rust enum,
/// same treatment as `date_of_birth` -- validated at the admin API boundary via the JSON schema,
/// never interpreted by node logic beyond pass-through display to the operator.
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode, Serialize, Deserialize)]
pub struct PatientMatchingPayload {
    pub name: String,
    pub date_of_birth: String,
    pub sex: String,
    pub national_id: Option<NationalId>,
}

impl PatientMatchingPayload {
    /// Mirrors `patient_matching_payload.schema.json`'s constraints that a plain Rust type
    /// can't express structurally (`sex`'s enum, non-empty strings) -- called at the admin API
    /// boundary (`POST /transfers`) so a malformed payload is rejected before any P2P
    /// notification or local persistence, not silently passed through.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("name must not be empty".to_string());
        }
        if self.date_of_birth.trim().is_empty() {
            return Err("date_of_birth must not be empty".to_string());
        }
        if !matches!(self.sex.as_str(), "M" | "F" | "O" | "U") {
            return Err(format!("sex must be one of M, F, O, U; got {:?}", self.sex));
        }
        if let Some(national_id) = &self.national_id {
            if national_id.assigning_authority.trim().is_empty()
                || national_id.value.trim().is_empty()
            {
                return Err(
                    "national_id.assigning_authority and value must not be empty".to_string(),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_payload() -> PatientMatchingPayload {
        PatientMatchingPayload {
            name: "Jane Doe".to_string(),
            date_of_birth: "1980-01-01".to_string(),
            sex: "F".to_string(),
            national_id: Some(NationalId {
                assigning_authority: "US-SSN".to_string(),
                value: "123-45-6789".to_string(),
            }),
        }
    }

    #[test]
    fn valid_payload_with_national_id_passes() {
        assert!(valid_payload().validate().is_ok());
    }

    #[test]
    fn valid_payload_without_national_id_passes() {
        let mut payload = valid_payload();
        payload.national_id = None;
        assert!(payload.validate().is_ok());
    }

    #[test]
    fn empty_name_is_rejected() {
        let mut payload = valid_payload();
        payload.name = "".to_string();
        assert!(payload.validate().is_err());
    }

    #[test]
    fn invalid_sex_code_is_rejected() {
        let mut payload = valid_payload();
        payload.sex = "X".to_string();
        assert!(payload.validate().is_err());
    }

    #[test]
    fn empty_national_id_value_is_rejected() {
        let mut payload = valid_payload();
        payload.national_id = Some(NationalId {
            assigning_authority: "US-SSN".to_string(),
            value: "".to_string(),
        });
        assert!(payload.validate().is_err());
    }
}

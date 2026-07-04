//! Weight info for `pallet_medmesh_ledger`. This reference implementation uses flat, unbenchmarked
//! weights (`Weight::from_parts` inline in `lib.rs`); this trait exists only so `Config` has a
//! `WeightInfo` associated type to plug in a real benchmark later without an API break.

use frame_support::weights::Weight;

pub trait WeightInfo {
    fn set_member() -> Weight;
    fn set_member_status() -> Weight;
    fn register_study() -> Weight;
    fn request_transfer() -> Weight;
    fn grant_access() -> Weight;
    fn complete_transfer() -> Weight;
    fn revoke_access() -> Weight;
    fn acknowledge_deletion() -> Weight;
    fn merge_patients() -> Weight;
}

impl WeightInfo for () {
    fn set_member() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn set_member_status() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn register_study() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn request_transfer() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn grant_access() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn complete_transfer() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn revoke_access() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn acknowledge_deletion() -> Weight {
        Weight::from_parts(10_000, 0)
    }
    fn merge_patients() -> Weight {
        Weight::from_parts(10_000, 0)
    }
}

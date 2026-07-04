//! Orthanc adapter (+ mock) implementing `PacsPort`. Milestone 5.

mod canonical;
mod mock;
mod orthanc;

pub use canonical::{build_canonical_archive, sha256_hex_of_file, sop_instance_uid};
pub use mock::MockPacs;
pub use orthanc::OrthancPacs;

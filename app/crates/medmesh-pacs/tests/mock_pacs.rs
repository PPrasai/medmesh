//! M5 T1 acceptance: "cargo test -p medmesh-pacs runs the full port surface against the mock."
//! Exercises discover/metadata/export/import/delete end to end against fixture DICOM files.

use std::path::{Path, PathBuf};

use medmesh_pacs::MockPacs;
use medmesh_ports::{PacsError, PacsPort};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

const STUDY1_REF: &str = "1.2.826.0.1.3680043.8.498.1000.1";
const STUDY2_REF: &str = "1.2.826.0.1.3680043.8.498.1000.2";

fn seeded_mock(spool_dir: &Path) -> MockPacs {
    let mock = MockPacs::new(spool_dir.to_path_buf());
    mock.register_study(
        STUDY1_REF,
        vec![
            fixture("study1_instance_a.dcm"),
            fixture("study1_instance_b.dcm"),
        ],
        Some("CT".to_string()),
    );
    mock.register_study(
        STUDY2_REF,
        vec![fixture("study2_instance_a.dcm")],
        Some("MR".to_string()),
    );
    mock
}

#[tokio::test]
async fn discover_lists_every_registered_study() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mock = seeded_mock(dir.path());

    let mut studies = mock.discover().await.expect("discover succeeds");
    studies.sort_by(|a, b| a.local_pacs_reference.cmp(&b.local_pacs_reference));

    assert_eq!(studies.len(), 2);
    assert_eq!(studies[0].local_pacs_reference, STUDY1_REF);
    assert_eq!(studies[0].modality.as_deref(), Some("CT"));
    assert_eq!(studies[0].instance_count, 2);
    assert_eq!(studies[1].local_pacs_reference, STUDY2_REF);
    assert_eq!(studies[1].modality.as_deref(), Some("MR"));
    assert_eq!(studies[1].instance_count, 1);
}

#[tokio::test]
async fn metadata_returns_not_found_for_an_unknown_reference() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mock = seeded_mock(dir.path());

    let result = mock.metadata("does-not-exist").await;
    assert!(matches!(result, Err(PacsError::NotFound(_))));

    let known = mock.metadata(STUDY1_REF).await.expect("known study");
    assert_eq!(known.instance_count, 2);
}

#[tokio::test]
async fn export_produces_a_canonical_archive_the_hash_test_already_proves_deterministic() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mock = seeded_mock(dir.path());

    let archive_path = mock.export(STUDY1_REF).await.expect("export succeeds");
    assert!(archive_path.exists(), "exported archive must exist on disk");

    let hash = medmesh_pacs::sha256_hex_of_file(&archive_path).expect("hashes");
    assert_eq!(hash.len(), 64, "sha256 hex digest is 64 chars");

    let missing = mock.export("does-not-exist").await;
    assert!(matches!(missing, Err(PacsError::NotFound(_))));
}

#[tokio::test]
async fn export_then_import_round_trips_both_instances_and_delete_removes_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mock = seeded_mock(dir.path());

    let archive_path = mock.export(STUDY1_REF).await.expect("export succeeds");

    let imported_reference = mock.import(&archive_path).await.expect("import succeeds");
    assert_ne!(
        imported_reference, STUDY1_REF,
        "import mints a fresh reference"
    );

    let imported_metadata = mock
        .metadata(&imported_reference)
        .await
        .expect("imported study is registered");
    assert_eq!(
        imported_metadata.instance_count, 2,
        "both instances from study1 round-trip through export -> import"
    );

    // The re-exported archive of the imported study must hash identically to the original --
    // proving the round trip preserved every instance byte-for-byte (ADR-0008).
    let reexported = mock
        .export(&imported_reference)
        .await
        .expect("re-export succeeds");
    let original_hash = medmesh_pacs::sha256_hex_of_file(&archive_path).expect("hash original");
    let reexported_hash = medmesh_pacs::sha256_hex_of_file(&reexported).expect("hash re-exported");
    assert_eq!(
        original_hash, reexported_hash,
        "export(import(export(study))) must hash-match the original export"
    );

    mock.delete(&imported_reference)
        .await
        .expect("delete succeeds");
    let after_delete = mock.metadata(&imported_reference).await;
    assert!(matches!(after_delete, Err(PacsError::NotFound(_))));

    // Deleting an already-deleted (or never-existing) study is a clean NotFound, not a panic.
    let double_delete = mock.delete(&imported_reference).await;
    assert!(matches!(double_delete, Err(PacsError::NotFound(_))));

    // The original study is untouched by deleting its imported copy.
    assert!(mock.metadata(STUDY1_REF).await.is_ok());
}

#[tokio::test]
async fn import_rejects_a_non_dicom_staged_archive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mock = seeded_mock(dir.path());

    let bogus_dir = dir.path().join("bogus_src");
    std::fs::create_dir_all(&bogus_dir).unwrap();
    let bogus_file = bogus_dir.join("not_dicom.txt");
    std::fs::write(&bogus_file, b"not a dicom file").unwrap();

    let bogus_archive = dir.path().join("bogus.tar");
    let mut builder = tar::Builder::new(std::fs::File::create(&bogus_archive).unwrap());
    builder
        .append_path_with_name(&bogus_file, "not_dicom.txt")
        .unwrap();
    builder.into_inner().unwrap();

    let result = mock.import(&bogus_archive).await;
    assert!(
        matches!(result, Err(PacsError::Failed(_))),
        "a staged archive whose entries aren't valid DICOM must be rejected, not silently registered"
    );
}

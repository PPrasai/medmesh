//! M5 T2/T4 acceptance: gated/opt-in integration test against a containerized Orthanc. Skips
//! (rather than fails) if `MEDMESH_TEST_ORTHANC_URL` isn't set, so CI/default `cargo test` runs
//! never require a live Orthanc (CLAUDE.md §4: "no network or real Orthanc in unit tests").
//!
//! Run against a real Orthanc:
//!   docker run -d -p 8042:8042 orthancteam/orthanc:latest
//!   MEDMESH_TEST_ORTHANC_URL=http://localhost:8042 MEDMESH_TEST_ORTHANC_AUTH=orthanc:orthanc \
//!     cargo test -p medmesh-pacs --test orthanc_integration -- --test-threads=1

use std::path::{Path, PathBuf};

use medmesh_pacs::OrthancPacs;
use medmesh_ports::{PacsError, PacsPort};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// `None` (test skips) unless `MEDMESH_TEST_ORTHANC_URL` is set.
fn live_orthanc(spool_dir: &Path) -> Option<OrthancPacs> {
    let base_url = std::env::var("MEDMESH_TEST_ORTHANC_URL").ok()?;
    let auth = std::env::var("MEDMESH_TEST_ORTHANC_AUTH").ok();
    Some(OrthancPacs::new(base_url, auth, spool_dir.to_path_buf()))
}

#[tokio::test]
async fn discover_register_export_import_delete_round_trip_against_a_real_orthanc() {
    let dir = tempfile::tempdir().expect("tempdir");
    let Some(orthanc) = live_orthanc(dir.path()) else {
        eprintln!("skipping: MEDMESH_TEST_ORTHANC_URL not set (gated/opt-in, M5 T2)");
        return;
    };

    // Start from a known-empty state so this test is self-contained and repeatable.
    for study in orthanc.discover().await.expect("discover succeeds") {
        orthanc
            .delete(&study.local_pacs_reference)
            .await
            .expect("cleanup delete succeeds");
    }
    assert!(orthanc
        .discover()
        .await
        .expect("discover succeeds")
        .is_empty());

    // Register (upload) a two-instance study directly via Orthanc's own upload path, the way
    // T2's "discovery + identity mapping" flow would find it already present.
    let client = reqwest::Client::new();
    let (user, pass) = std::env::var("MEDMESH_TEST_ORTHANC_AUTH")
        .ok()
        .and_then(|a| {
            a.split_once(':')
                .map(|(u, p)| (u.to_string(), p.to_string()))
        })
        .expect("MEDMESH_TEST_ORTHANC_AUTH must be set alongside MEDMESH_TEST_ORTHANC_URL");
    let base_url = std::env::var("MEDMESH_TEST_ORTHANC_URL").unwrap();

    let mut study_id: Option<String> = None;
    for fixture_name in ["study1_instance_a.dcm", "study1_instance_b.dcm"] {
        let bytes = std::fs::read(fixture(fixture_name)).expect("read fixture");
        let resp = client
            .post(format!("{base_url}/instances"))
            .basic_auth(&user, Some(&pass))
            .body(bytes)
            .send()
            .await
            .expect("upload succeeds");
        assert_eq!(resp.status(), 200);
        let json: serde_json::Value = resp.json().await.expect("JSON body");
        let parent_study = json["ParentStudy"].as_str().unwrap().to_string();
        match &study_id {
            None => study_id = Some(parent_study),
            Some(existing) => assert_eq!(*existing, parent_study, "both instances share a study"),
        }
    }
    let study_id = study_id.expect("at least one instance uploaded");

    // discover() finds it.
    let discovered = orthanc.discover().await.expect("discover succeeds");
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].local_pacs_reference, study_id);
    assert_eq!(discovered[0].modality.as_deref(), Some("CT"));
    assert_eq!(discovered[0].instance_count, 2);

    // metadata() agrees, and 404s on an unknown reference.
    let meta = orthanc
        .metadata(&study_id)
        .await
        .expect("metadata succeeds");
    assert_eq!(meta.instance_count, 2);
    assert!(matches!(
        orthanc
            .metadata("00000000-00000000-00000000-00000000-00000000")
            .await,
        Err(PacsError::NotFound(_))
    ));

    // export() produces a canonical archive that hashes deterministically (already proven by
    // canonical_export.rs against local files; here we just prove Orthanc's downloaded bytes
    // feed the same builder without corruption).
    let archive_path = orthanc.export(&study_id).await.expect("export succeeds");
    let hash_1 = medmesh_pacs::sha256_hex_of_file(&archive_path).expect("hash");
    let archive_path_2 = orthanc
        .export(&study_id)
        .await
        .expect("export succeeds again");
    let hash_2 = medmesh_pacs::sha256_hex_of_file(&archive_path_2).expect("hash");
    assert_eq!(
        hash_1, hash_2,
        "exporting the same study twice must hash-match"
    );

    // import() re-uploads it (T4). Real discovery from this spike: Orthanc derives its internal
    // study id deterministically from DICOM content (PatientID/StudyInstanceUID), so importing
    // byte-identical instances back into the SAME Orthanc returns the SAME id, not a fresh one
    // -- content-addressed idempotent upload, not "always a new row." PacsPort::import's
    // contract only promises "the new study's local_pacs_reference," not that it differs from
    // any prior reference, so this is correct behavior, not a bug (MockPacs's own "always a
    // fresh UUID" is a property of that specific mock, not a port-wide guarantee).
    let imported_id = orthanc
        .import(&archive_path)
        .await
        .expect("import succeeds");
    let imported_meta = orthanc
        .metadata(&imported_id)
        .await
        .expect("imported study registered");
    assert_eq!(imported_meta.instance_count, 2);

    // Re-exporting the imported study hash-matches the original export (round-trip fidelity).
    let reexported = orthanc
        .export(&imported_id)
        .await
        .expect("re-export succeeds");
    let reexported_hash = medmesh_pacs::sha256_hex_of_file(&reexported).expect("hash");
    assert_eq!(
        hash_1, reexported_hash,
        "import -> export must round-trip byte-for-byte"
    );

    // delete() (managed deletion, T4) actually removes it -- present, then absent. (Not
    // asserting study_id is "untouched" here: since Orthanc's ids are content-derived and the
    // imported instances are byte-identical to the original, imported_id may legitimately equal
    // study_id -- deleting "the imported copy" and "the original" can be the same operation.)
    orthanc.delete(&imported_id).await.expect("delete succeeds");
    assert!(matches!(
        orthanc.metadata(&imported_id).await,
        Err(PacsError::NotFound(_))
    ));
    // Double-delete is a clean NotFound, not a panic.
    assert!(matches!(
        orthanc.delete(&imported_id).await,
        Err(PacsError::NotFound(_))
    ));

    // Best-effort final cleanup in case import minted a distinct id after all (e.g. against an
    // Orthanc version/config where ids aren't purely content-derived) -- tolerate NotFound.
    if imported_id != study_id {
        let _ = orthanc.delete(&study_id).await;
    }
    assert!(orthanc
        .discover()
        .await
        .expect("discover succeeds")
        .is_empty());
}

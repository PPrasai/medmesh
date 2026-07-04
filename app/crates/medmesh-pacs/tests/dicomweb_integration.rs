//! M5 T5 acceptance: gated/opt-in integration test against a real DICOMweb-capable Orthanc.
//! Skips (rather than fails) if `MEDMESH_TEST_DICOMWEB_URL` isn't set.
//!
//! Run against a real Orthanc with DICOMweb enabled:
//!   docker run -d -p 8042:8042 -e DICOM_WEB_PLUGIN_ENABLED=true orthancteam/orthanc:latest
//!   MEDMESH_TEST_DICOMWEB_URL=http://localhost:8042 MEDMESH_TEST_DICOMWEB_AUTH=orthanc:orthanc \
//!     cargo test -p medmesh-pacs --test dicomweb_integration -- --test-threads=1

use std::path::{Path, PathBuf};

use medmesh_pacs::DicomWebPacs;
use medmesh_ports::{PacsError, PacsPort};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn live_dicomweb(spool_dir: &Path) -> Option<DicomWebPacs> {
    let base_url = std::env::var("MEDMESH_TEST_DICOMWEB_URL").ok()?;
    let auth = std::env::var("MEDMESH_TEST_DICOMWEB_AUTH").ok();
    Some(DicomWebPacs::new(base_url, auth, spool_dir.to_path_buf()))
}

fn stow_upload_body(dicom_bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "medmesh-test-boundary".to_string();
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Type: application/dicom\r\n\r\n");
    body.extend_from_slice(dicom_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

#[tokio::test]
async fn discover_metadata_export_import_delete_round_trip_against_real_dicomweb() {
    let dir = tempfile::tempdir().expect("tempdir");
    let Some(dicomweb) = live_dicomweb(dir.path()) else {
        eprintln!("skipping: MEDMESH_TEST_DICOMWEB_URL not set (gated/opt-in, M5 T5)");
        return;
    };

    let base_url = std::env::var("MEDMESH_TEST_DICOMWEB_URL").unwrap();
    let (user, pass) = std::env::var("MEDMESH_TEST_DICOMWEB_AUTH")
        .ok()
        .and_then(|a| {
            a.split_once(':')
                .map(|(u, p)| (u.to_string(), p.to_string()))
        })
        .expect("MEDMESH_TEST_DICOMWEB_AUTH must be set alongside MEDMESH_TEST_DICOMWEB_URL");
    let client = reqwest::Client::new();

    const STUDY_UID: &str = "1.2.826.0.1.3680043.8.498.1000.1";

    // Start from a known-empty state.
    for study in dicomweb.discover().await.expect("discover succeeds") {
        let _ = dicomweb.delete(&study.local_pacs_reference).await;
    }

    // Upload study1's two instances via STOW-RS directly (the way T5's "discover what's
    // already there" flow would find it already present).
    for fixture_name in ["study1_instance_a.dcm", "study1_instance_b.dcm"] {
        let bytes = std::fs::read(fixture(fixture_name)).expect("read fixture");
        let (boundary, body) = stow_upload_body(&bytes);
        let resp = client
            .post(format!("{base_url}/dicom-web/studies"))
            .basic_auth(&user, Some(&pass))
            .header(
                "Content-Type",
                format!("multipart/related; type=\"application/dicom\"; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .expect("STOW-RS upload succeeds");
        assert_eq!(resp.status(), 200);
    }

    // discover() finds it, keyed by StudyInstanceUID.
    let discovered = dicomweb.discover().await.expect("discover succeeds");
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].local_pacs_reference, STUDY_UID);
    assert_eq!(discovered[0].modality.as_deref(), Some("CT"));
    assert_eq!(discovered[0].instance_count, 2);

    // metadata() agrees, and NotFound on an unknown UID (QIDO returns 200+[] for no match, not
    // 404 -- confirmed against the live spike; this is the case that proves the adapter
    // translates that correctly).
    let meta = dicomweb
        .metadata(STUDY_UID)
        .await
        .expect("metadata succeeds");
    assert_eq!(meta.instance_count, 2);
    assert!(matches!(
        dicomweb.metadata("1.2.3.4.5.6.7.8.9.9.9").await,
        Err(PacsError::NotFound(_))
    ));

    // export() downloads both instances via WADO-RS and builds a canonical archive that hashes
    // deterministically.
    let archive_path = dicomweb.export(STUDY_UID).await.expect("export succeeds");
    let hash_1 = medmesh_pacs::sha256_hex_of_file(&archive_path).expect("hash");
    let archive_path_2 = dicomweb
        .export(STUDY_UID)
        .await
        .expect("export succeeds again");
    let hash_2 = medmesh_pacs::sha256_hex_of_file(&archive_path_2).expect("hash");
    assert_eq!(
        hash_1, hash_2,
        "exporting the same study twice must hash-match"
    );

    // import() re-uploads it via STOW-RS (T5) and returns its StudyInstanceUID.
    let imported_uid = dicomweb
        .import(&archive_path)
        .await
        .expect("import succeeds");
    assert_eq!(
        imported_uid, STUDY_UID,
        "DICOMweb's reference IS the StudyInstanceUID, so re-importing identical content \
         resolves to the same study -- same content-addressing property observed for the \
         proprietary Orthanc adapter (ADR-0036)"
    );
    let imported_meta = dicomweb
        .metadata(&imported_uid)
        .await
        .expect("imported study registered");
    assert_eq!(imported_meta.instance_count, 2);

    // delete() (falls back to Orthanc's proprietary delete via /tools/lookup, since DICOMweb
    // itself has no delete operation) actually removes it.
    dicomweb
        .delete(&imported_uid)
        .await
        .expect("delete succeeds");
    assert!(matches!(
        dicomweb.metadata(&imported_uid).await,
        Err(PacsError::NotFound(_))
    ));
    // Double-delete is a clean NotFound, not a panic.
    assert!(matches!(
        dicomweb.delete(&imported_uid).await,
        Err(PacsError::NotFound(_))
    ));

    assert!(dicomweb
        .discover()
        .await
        .expect("discover succeeds")
        .is_empty());
}

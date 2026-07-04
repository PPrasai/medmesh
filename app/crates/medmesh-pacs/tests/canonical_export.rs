//! M5 T3 acceptance: proves the canonical export against `integrity_hash.vectors.json` cases
//! 1-3 (order/mtime/permission-independent, byte-diff sensitive). Cases 4-5 (consumer accept/
//! abort on hash match/mismatch) are `medmesh-transfer`'s job (M6 T4), per that file's
//! `proven_by` split.

use std::path::{Path, PathBuf};

use medmesh_pacs::{build_canonical_archive, sha256_hex_of_file, sop_instance_uid};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn build_and_hash(paths: &[PathBuf], out_dir: &Path, out_name: &str) -> String {
    let archive_path = out_dir.join(out_name);
    build_canonical_archive(paths, &archive_path).expect("archive builds");
    sha256_hex_of_file(&archive_path).expect("archive hashes")
}

#[test]
fn hash_is_deterministic_regardless_of_input_file_order() {
    let a = fixture("study1_instance_a.dcm");
    let b = fixture("study1_instance_b.dcm");
    let dir = tempfile::tempdir().expect("tempdir");

    let hash_ab = build_and_hash(&[a.clone(), b.clone()], dir.path(), "order_ab.tar");
    let hash_ba = build_and_hash(&[b, a], dir.path(), "order_ba.tar");

    assert_eq!(
        hash_ab, hash_ba,
        "canonical sort by SOPInstanceUID must make input order irrelevant"
    );
}

#[test]
fn archive_entries_are_ordered_ascending_by_sop_instance_uid() {
    let a = fixture("study1_instance_a.dcm");
    let b = fixture("study1_instance_b.dcm");
    let uid_a = sop_instance_uid(&a).expect("reads SOPInstanceUID");
    let uid_b = sop_instance_uid(&b).expect("reads SOPInstanceUID");
    assert_ne!(uid_a, uid_b);

    let dir = tempfile::tempdir().expect("tempdir");
    let archive_path = dir.path().join("ordered.tar");
    // Deliberately fed in descending-UID order; the archive must still come out ascending.
    let (first_path, second_path) = if uid_a < uid_b { (b, a) } else { (a, b) };
    build_canonical_archive(&[first_path, second_path], &archive_path).expect("archive builds");

    let mut ar = tar::Archive::new(std::fs::File::open(&archive_path).expect("open archive"));
    let entry_names: Vec<String> = ar
        .entries()
        .expect("read entries")
        .map(|e| {
            e.expect("entry")
                .path()
                .expect("path")
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    let mut expected = vec![format!("{uid_a}.dcm"), format!("{uid_b}.dcm")];
    expected.sort();
    assert_eq!(
        entry_names, expected,
        "entries must be ascending by SOPInstanceUID"
    );
}

// variant_1 is deliberately made read-only below to exercise the vector's "different
// permissions" case, then cleared again so `tempdir` teardown can remove it. Clippy's
// `set_readonly(false)` warning is about accidentally making a file world-writable on Unix in
// production code; here it's a throwaway temp file being restored for test cleanup.
#[test]
#[allow(clippy::permissions_set_readonly_false)]
fn hash_is_deterministic_regardless_of_source_file_mtime_and_permissions() {
    let source = fixture("study1_instance_a.dcm");
    let bytes = std::fs::read(&source).expect("read fixture");
    let dir = tempfile::tempdir().expect("tempdir");

    let variant_1 = dir.path().join("variant_1.dcm");
    let variant_2 = dir.path().join("variant_2.dcm");
    std::fs::write(&variant_1, &bytes).expect("write variant_1");
    std::fs::write(&variant_2, &bytes).expect("write variant_2");

    // Different mtimes (integrity_hash.vectors.json: 1700000000 vs 0).
    filetime::set_file_mtime(
        &variant_1,
        filetime::FileTime::from_unix_time(1_700_000_000, 0),
    )
    .expect("set mtime variant_1");
    filetime::set_file_mtime(&variant_2, filetime::FileTime::from_unix_time(0, 0))
        .expect("set mtime variant_2");

    // Different permissions (Windows' analogue of the vector's 0600 vs 0755: the readonly bit).
    // variant_2 is left at its default (non-readonly) permissions.
    let mut perms_1 = std::fs::metadata(&variant_1).unwrap().permissions();
    perms_1.set_readonly(true);
    std::fs::set_permissions(&variant_1, perms_1).expect("set perms variant_1");

    let hash_1 = build_and_hash(
        std::slice::from_ref(&variant_1),
        dir.path(),
        "archive_1.tar",
    );
    let hash_2 = build_and_hash(&[variant_2], dir.path(), "archive_2.tar");

    assert_eq!(
        hash_1, hash_2,
        "normalized headers must make source mtime/permissions irrelevant to the hash"
    );

    // Clean up the readonly file so tempdir teardown can remove it.
    let mut perms_1 = std::fs::metadata(&variant_1).unwrap().permissions();
    perms_1.set_readonly(false);
    std::fs::set_permissions(&variant_1, perms_1).expect("clear readonly");
}

#[test]
fn different_instance_bytes_with_the_same_sop_instance_uid_produce_a_different_hash() {
    let source = fixture("study1_instance_a.dcm");
    let mut bytes = std::fs::read(&source).expect("read fixture");
    // Flip the last byte (pixel data, per the fixture generator) without touching any DICOM
    // element -- same SOPInstanceUID (same archive entry name), different content.
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;

    let dir = tempfile::tempdir().expect("tempdir");
    let mutated = dir.path().join("mutated.dcm");
    std::fs::write(&mutated, &bytes).expect("write mutated");

    assert_eq!(
        sop_instance_uid(&source).unwrap(),
        sop_instance_uid(&mutated).unwrap(),
        "the mutation must not have touched the SOPInstanceUID element"
    );

    let hash_original = build_and_hash(&[source], dir.path(), "original.tar");
    let hash_mutated = build_and_hash(&[mutated], dir.path(), "mutated.tar");

    assert_ne!(
        hash_original, hash_mutated,
        "identical instance identity but different bytes must hash differently"
    );
}

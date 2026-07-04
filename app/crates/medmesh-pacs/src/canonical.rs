//! Canonical transfer payload (ADR-0008): a deterministic POSIX `ustar` archive of a study's
//! DICOM Part-10 instances, sorted ascending by `SOPInstanceUID`, uncompressed, with normalized
//! headers (mtime=0, uid=gid=0, mode=0644, empty owner/group). The Transfer Integrity Hash is
//! `SHA-256` over that byte stream.
//!
//! Hashing lives here — not a "medmesh-transfer hash util" — because `medmesh-transfer` doesn't
//! exist yet (M6) and `medmesh-pacs`/`medmesh-transfer` are sibling adapter crates that cannot
//! depend on each other (`04_architecture.md` §3, `05_pacs-integration.md` T3).

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use dicom_dictionary_std::tags;
use medmesh_ports::PacsError;
use sha2::{Digest, Sha256};
use tar::{Builder, Header};

/// Builds the canonical `ustar` archive of `instance_paths` at `output_path`, with entries
/// sorted ascending by each instance's `SOPInstanceUID` (never by input order or file name).
pub fn build_canonical_archive(
    instance_paths: &[PathBuf],
    output_path: &Path,
) -> Result<(), PacsError> {
    let mut sorted: Vec<(String, &PathBuf)> = instance_paths
        .iter()
        .map(|path| Ok::<_, PacsError>((sop_instance_uid(path)?, path)))
        .collect::<Result<_, _>>()?;
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let output = File::create(output_path)
        .map_err(|e| PacsError::Failed(format!("create archive file: {e}")))?;
    let mut builder = Builder::new(output);
    for (sop_uid, path) in &sorted {
        append_entry(&mut builder, sop_uid, path)?;
    }
    builder
        .into_inner()
        .map_err(|e| PacsError::Failed(format!("finish archive: {e}")))?;
    Ok(())
}

/// Reads the `SOPInstanceUID` of one DICOM Part-10 file (trimmed of the trailing NUL/space
/// padding DICOM UI values use to keep even length).
pub fn sop_instance_uid(path: &Path) -> Result<String, PacsError> {
    let obj = dicom_object::open_file(path)
        .map_err(|e| PacsError::Failed(format!("open DICOM file {}: {e}", path.display())))?;
    let element = obj.element(tags::SOP_INSTANCE_UID).map_err(|e| {
        PacsError::Failed(format!("missing SOPInstanceUID in {}: {e}", path.display()))
    })?;
    let value = element.to_str().map_err(|e| {
        PacsError::Failed(format!(
            "SOPInstanceUID not a string in {}: {e}",
            path.display()
        ))
    })?;
    Ok(value.trim_end_matches(['\0', ' ']).to_string())
}

/// Reads the `StudyInstanceUID` of one DICOM Part-10 file (same NUL/space trimming as
/// [`sop_instance_uid`]). Used by the DICOMweb backend, whose natural study identifier *is* the
/// `StudyInstanceUID` (QIDO/WADO/STOW all address studies by it) rather than an opaque id.
pub fn study_instance_uid(path: &Path) -> Result<String, PacsError> {
    let obj = dicom_object::open_file(path)
        .map_err(|e| PacsError::Failed(format!("open DICOM file {}: {e}", path.display())))?;
    let element = obj.element(tags::STUDY_INSTANCE_UID).map_err(|e| {
        PacsError::Failed(format!(
            "missing StudyInstanceUID in {}: {e}",
            path.display()
        ))
    })?;
    let value = element.to_str().map_err(|e| {
        PacsError::Failed(format!(
            "StudyInstanceUID not a string in {}: {e}",
            path.display()
        ))
    })?;
    Ok(value.trim_end_matches(['\0', ' ']).to_string())
}

fn append_entry<W: std::io::Write>(
    builder: &mut Builder<W>,
    sop_uid: &str,
    path: &Path,
) -> Result<(), PacsError> {
    let mut file =
        File::open(path).map_err(|e| PacsError::Failed(format!("open {}: {e}", path.display())))?;
    let size = file
        .metadata()
        .map_err(|e| PacsError::Failed(format!("stat {}: {e}", path.display())))?
        .len();

    let mut header = Header::new_ustar();
    header.set_size(size);
    header.set_mtime(0);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mode(0o644);
    header
        .set_username("")
        .map_err(|e| PacsError::Failed(format!("set_username: {e}")))?;
    header
        .set_groupname("")
        .map_err(|e| PacsError::Failed(format!("set_groupname: {e}")))?;
    header
        .set_path(format!("{sop_uid}.dcm"))
        .map_err(|e| PacsError::Failed(format!("set_path: {e}")))?;
    header.set_cksum();

    builder
        .append(&header, &mut file)
        .map_err(|e| PacsError::Failed(format!("append entry {sop_uid}: {e}")))?;
    Ok(())
}

/// `SHA-256` over a file's bytes, lowercase hex (the Transfer Integrity Hash, ADR-0008).
/// Streams in bounded chunks — never loads the whole file into memory (`CLAUDE.md` §4).
pub fn sha256_hex_of_file(path: &Path) -> Result<String, PacsError> {
    let file =
        File::open(path).map_err(|e| PacsError::Failed(format!("open {}: {e}", path.display())))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| PacsError::Failed(format!("read {}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

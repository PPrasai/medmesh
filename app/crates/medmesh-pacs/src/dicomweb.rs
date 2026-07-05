//! DICOMweb (QIDO-RS/WADO-RS/STOW-RS) adapter implementing `PacsPort` (M5 T5, ADR-0033).
//! Response shapes confirmed against a real Orthanc with its DICOMweb plugin enabled
//! (`docker run -e DICOM_WEB_PLUGIN_ENABLED=true orthancteam/orthanc:latest`) rather than
//! guessed from the standard's docs (CLAUDE.md §5). `local_pacs_reference` is the
//! `StudyInstanceUID` itself (not an opaque id) because QIDO/WADO/STOW all address studies by
//! it -- unlike Orthanc's proprietary REST, DICOMweb has no separate internal id concept.
//!
//! Simplification (documented, not a guess): each instance is fetched via its own per-instance
//! WADO-RS GET rather than one whole-study multipart GET, so only a single-part multipart
//! response ever needs parsing. A real deployment fetching large studies would want the
//! whole-study form to cut round trips; this reference implementation trades that efficiency
//! for a much smaller multipart parser.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use medmesh_ports::{PacsError, PacsPort, PacsStudyMetadata};
use reqwest::{Client, Method, StatusCode};
use serde_json::Value;

use crate::canonical::{build_canonical_archive, study_instance_uid};

const TAG_STUDY_INSTANCE_UID: &str = "0020000D";
const TAG_SOP_INSTANCE_UID: &str = "00080018";
const TAG_MODALITIES_IN_STUDY: &str = "00080061";
const TAG_NUMBER_OF_STUDY_RELATED_INSTANCES: &str = "00201208";
const TAG_RETRIEVE_URL: &str = "00081190";

pub struct DicomWebPacs {
    client: Client,
    base_url: String,
    /// `(username, password)` for HTTP Basic auth (same convention as `OrthancPacs`, ADR-0036).
    auth: Option<(String, String)>,
    spool_dir: PathBuf,
}

fn tag_str(obj: &Value, tag: &str) -> Option<String> {
    obj.get(tag)?
        .get("Value")?
        .as_array()?
        .first()?
        .as_str()
        .map(str::to_string)
}

fn tag_u32(obj: &Value, tag: &str) -> Option<u32> {
    obj.get(tag)?
        .get("Value")?
        .as_array()?
        .first()?
        .as_u64()
        .map(|n| n as u32)
}

fn study_metadata_from_json(obj: &Value) -> Option<PacsStudyMetadata> {
    let study_instance_uid = tag_str(obj, TAG_STUDY_INSTANCE_UID)?;
    Some(PacsStudyMetadata {
        local_pacs_reference: study_instance_uid,
        modality: tag_str(obj, TAG_MODALITIES_IN_STUDY),
        instance_count: tag_u32(obj, TAG_NUMBER_OF_STUDY_RELATED_INSTANCES).unwrap_or(0),
    })
}

/// Extracts the first (and, for this adapter's usage, only) body part out of a
/// `multipart/related` response. Not a general-purpose multipart parser -- see the module doc
/// for why only single-part responses are ever produced here.
fn extract_first_multipart_part(content_type: &str, body: &[u8]) -> Result<Vec<u8>, PacsError> {
    let boundary = content_type
        .split(';')
        .find_map(|segment| segment.trim().strip_prefix("boundary="))
        .map(|b| b.trim_matches('"'))
        .ok_or_else(|| {
            PacsError::Failed(format!(
                "WADO-RS response missing multipart boundary in Content-Type: {content_type}"
            ))
        })?;
    let delimiter = format!("--{boundary}").into_bytes();

    let first = find_subslice(body, &delimiter)
        .ok_or_else(|| PacsError::Failed("multipart response missing opening boundary".into()))?;
    let after_boundary = &body[first + delimiter.len()..];

    let header_end = find_subslice(after_boundary, b"\r\n\r\n").ok_or_else(|| {
        PacsError::Failed("multipart part missing header/body separator".to_string())
    })?;
    let part_body = &after_boundary[header_end + 4..];

    let mut end = find_subslice(part_body, &delimiter)
        .ok_or_else(|| PacsError::Failed("multipart part missing closing boundary".into()))?;
    if end >= 2 && &part_body[end - 2..end] == b"\r\n" {
        end -= 2;
    }
    Ok(part_body[..end].to_vec())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

impl DicomWebPacs {
    /// `auth_token` is a `"username:password"` string (ADR-0036); `None` for no auth.
    pub fn new(base_url: String, auth_token: Option<String>, spool_dir: PathBuf) -> Self {
        let auth = auth_token.and_then(|token| {
            token
                .split_once(':')
                .map(|(user, pass)| (user.to_string(), pass.to_string()))
        });
        Self {
            client: Client::new(),
            base_url,
            auth,
            spool_dir,
        }
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", self.base_url.trim_end_matches('/'));
        let mut req = self.client.request(method, url);
        if let Some((user, pass)) = &self.auth {
            req = req.basic_auth(user, Some(pass));
        }
        req
    }

    async fn qido(&self, path: &str) -> Result<Vec<Value>, PacsError> {
        let response = self
            .request(Method::GET, path)
            .send()
            .await
            .map_err(log_unavailable)?;
        if response.status() != StatusCode::OK {
            return Err(PacsError::Failed(format!(
                "QIDO-RS {path} returned unexpected status {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|e| PacsError::Failed(format!("parse QIDO-RS response for {path}: {e}")))
    }

    async fn download_instance(
        &self,
        study_uid: &str,
        series_uid: &str,
        sop_uid: &str,
        dest: &Path,
    ) -> Result<(), PacsError> {
        let path =
            format!("/dicom-web/studies/{study_uid}/series/{series_uid}/instances/{sop_uid}");
        let response = self
            .request(Method::GET, &path)
            .header("Accept", "multipart/related; type=\"application/dicom\"")
            .send()
            .await
            .map_err(log_unavailable)?;
        if response.status() != StatusCode::OK {
            return Err(PacsError::Failed(format!(
                "WADO-RS {path} returned unexpected status {}",
                response.status()
            )));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let body = response
            .bytes()
            .await
            .map_err(|e| PacsError::Failed(format!("read WADO-RS body: {e}")))?;
        let dicom_bytes = extract_first_multipart_part(&content_type, &body)?;
        tokio::fs::write(dest, dicom_bytes)
            .await
            .map_err(|e| PacsError::Failed(format!("write {}: {e}", dest.display())))
    }
}

fn log_unavailable(source: reqwest::Error) -> PacsError {
    tracing::error!(error = %source, "DICOMweb request failed");
    PacsError::Unavailable
}

#[async_trait]
impl PacsPort for DicomWebPacs {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    async fn discover(&self) -> Result<Vec<PacsStudyMetadata>, PacsError> {
        let studies = self.qido("/dicom-web/studies").await?;
        Ok(studies
            .iter()
            .filter_map(study_metadata_from_json)
            .collect())
    }

    async fn metadata(&self, local_pacs_reference: &str) -> Result<PacsStudyMetadata, PacsError> {
        let studies = self
            .qido(&format!(
                "/dicom-web/studies?{TAG_STUDY_INSTANCE_UID}={local_pacs_reference}"
            ))
            .await?;
        studies
            .first()
            .and_then(study_metadata_from_json)
            .ok_or_else(|| PacsError::NotFound(local_pacs_reference.to_string()))
    }

    async fn export(&self, local_pacs_reference: &str) -> Result<PathBuf, PacsError> {
        let series_list = self
            .qido(&format!("/dicom-web/studies/{local_pacs_reference}/series"))
            .await?;
        if series_list.is_empty() {
            return Err(PacsError::NotFound(local_pacs_reference.to_string()));
        }

        let instances = self
            .qido(&format!(
                "/dicom-web/studies/{local_pacs_reference}/instances"
            ))
            .await?;

        let staging_dir = self
            .spool_dir
            .join("export_staging")
            .join(local_pacs_reference);
        std::fs::create_dir_all(&staging_dir)
            .map_err(|e| PacsError::Failed(format!("create staging dir: {e}")))?;

        let mut instance_paths = Vec::with_capacity(instances.len());
        for instance in &instances {
            let sop_uid = tag_str(instance, TAG_SOP_INSTANCE_UID).ok_or_else(|| {
                PacsError::Failed("QIDO instance result missing SOPInstanceUID".to_string())
            })?;
            let retrieve_url = tag_str(instance, TAG_RETRIEVE_URL).ok_or_else(|| {
                PacsError::Failed("QIDO instance result missing RetrieveURL".to_string())
            })?;
            let series_uid = series_uid_from_retrieve_url(&retrieve_url).ok_or_else(|| {
                PacsError::Failed(format!(
                    "could not parse series uid from RetrieveURL: {retrieve_url}"
                ))
            })?;

            let dest = staging_dir.join(format!("{sop_uid}.dcm"));
            self.download_instance(local_pacs_reference, &series_uid, &sop_uid, &dest)
                .await?;
            instance_paths.push(dest);
        }

        std::fs::create_dir_all(&self.spool_dir)
            .map_err(|e| PacsError::Failed(format!("create spool dir: {e}")))?;
        let archive_path = self.spool_dir.join(format!("{local_pacs_reference}.tar"));
        build_canonical_archive(&instance_paths, &archive_path)?;
        Ok(archive_path)
    }

    async fn import(&self, staged_path: &Path) -> Result<String, PacsError> {
        let staging_dir = self.spool_dir.join("import_staging").join(
            staged_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("import"),
        );
        std::fs::create_dir_all(&staging_dir)
            .map_err(|e| PacsError::Failed(format!("create staging dir: {e}")))?;

        // Extract every entry to disk synchronously first (dicom-object needs a Path, and
        // tar::Archive/Entries aren't Send, so none of it may live across an .await).
        let instance_files: Vec<PathBuf> = {
            let file = std::fs::File::open(staged_path)
                .map_err(|e| PacsError::Failed(format!("open staged archive: {e}")))?;
            let mut archive = tar::Archive::new(file);
            let mut paths = Vec::new();
            for (index, entry) in archive
                .entries()
                .map_err(|e| PacsError::Failed(format!("read archive entries: {e}")))?
                .enumerate()
            {
                let mut entry = entry.map_err(|e| PacsError::Failed(format!("read entry: {e}")))?;
                let dest = staging_dir.join(format!("{index}.dcm"));
                entry
                    .unpack(&dest)
                    .map_err(|e| PacsError::Failed(format!("unpack entry: {e}")))?;
                paths.push(dest);
            }
            paths
        };

        let study_uid = instance_files
            .first()
            .ok_or_else(|| PacsError::Failed("staged archive contained no instances".to_string()))
            .and_then(|p| study_instance_uid(p))?;

        for path in &instance_files {
            let bytes = std::fs::read(path)
                .map_err(|e| PacsError::Failed(format!("read {}: {e}", path.display())))?;
            let boundary = "medmesh-stow-boundary";
            let mut body = Vec::new();
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(b"Content-Type: application/dicom\r\n\r\n");
            body.extend_from_slice(&bytes);
            body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

            let response = self
                .request(Method::POST, "/dicom-web/studies")
                .header(
                    "Content-Type",
                    format!("multipart/related; type=\"application/dicom\"; boundary={boundary}"),
                )
                .body(body)
                .send()
                .await
                .map_err(log_unavailable)?;
            if response.status() != StatusCode::OK {
                return Err(PacsError::Failed(format!(
                    "STOW-RS upload returned unexpected status {}",
                    response.status()
                )));
            }
        }

        Ok(study_uid)
    }

    async fn delete(&self, local_pacs_reference: &str) -> Result<(), PacsError> {
        // DICOMweb (QIDO/WADO/STOW) has no standard delete operation; Orthanc's DICOMweb plugin
        // does not add one either. Managed deletion for this backend falls back to Orthanc's
        // proprietary REST delete, which needs Orthanc's OPAQUE study id -- not the
        // StudyInstanceUID this backend uses as local_pacs_reference -- so resolve it first via
        // POST /tools/lookup (confirmed against the live spike: takes a raw UID as the body,
        // returns [] for no match rather than 404).
        let lookup: Vec<Value> = self
            .request(Method::POST, "/tools/lookup")
            .body(local_pacs_reference.to_string())
            .send()
            .await
            .map_err(log_unavailable)?
            .json()
            .await
            .map_err(|e| PacsError::Failed(format!("parse /tools/lookup response: {e}")))?;
        let opaque_id = lookup
            .first()
            .and_then(|entry| entry.get("ID"))
            .and_then(|id| id.as_str())
            .ok_or_else(|| PacsError::NotFound(local_pacs_reference.to_string()))?;

        let response = self
            .request(Method::DELETE, &format!("/studies/{opaque_id}"))
            .send()
            .await
            .map_err(log_unavailable)?;
        match response.status() {
            StatusCode::OK => Ok(()),
            StatusCode::NOT_FOUND => Err(PacsError::NotFound(local_pacs_reference.to_string())),
            other => Err(PacsError::Failed(format!(
                "delete study {local_pacs_reference}: unexpected status {other}"
            ))),
        }
    }
}

/// Pulls the series UID out of a WADO-RS `RetrieveURL` of the form
/// `.../studies/{study}/series/{series}/instances/{sop}`.
fn series_uid_from_retrieve_url(url: &str) -> Option<String> {
    let mut segments = url.split('/').rev();
    let _sop = segments.next()?;
    let instances_literal = segments.next()?;
    if instances_literal != "instances" {
        return None;
    }
    let series = segments.next()?;
    Some(series.to_string())
}

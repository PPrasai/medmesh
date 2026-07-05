//! Orthanc REST adapter implementing `PacsPort` (M5 T2 discovery/metadata, T4 import/delete).
//! Response shapes confirmed against a real `orthancteam/orthanc:latest` container (Orthanc
//! core 1.12.11, API version 30) rather than guessed from docs (`decisions.md` ADR-0036,
//! CLAUDE.md §5). `local_pacs_reference` is Orthanc's own opaque study id (not
//! `StudyInstanceUID`) because every subsequent call (series/instances/file/delete) needs that
//! id, and `db_schema.sql` explicitly allows either convention.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use medmesh_ports::{PacsError, PacsPort, PacsStudyMetadata};
use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;

use crate::canonical::build_canonical_archive;

pub struct OrthancPacs {
    client: Client,
    base_url: String,
    /// `(username, password)` for HTTP Basic auth (ADR-0036); `None` for an Orthanc configured
    /// with `AuthenticationEnabled: false`.
    auth: Option<(String, String)>,
    /// Where `export` stages canonical archives and `import` stages downloaded instances before
    /// upload. Never the process's working directory.
    spool_dir: PathBuf,
}

#[derive(Deserialize)]
struct StudyTags {
    #[serde(rename = "StudyInstanceUID")]
    #[allow(dead_code)]
    // not surfaced by PacsStudyMetadata; kept for future identity-mapping use
    study_instance_uid: Option<String>,
}

#[derive(Deserialize)]
struct OrthancStudy {
    #[serde(rename = "MainDicomTags")]
    #[allow(dead_code)]
    main_dicom_tags: StudyTags,
}

#[derive(Deserialize)]
struct SeriesTags {
    #[serde(rename = "Modality")]
    modality: Option<String>,
}

#[derive(Deserialize)]
struct OrthancSeries {
    #[serde(rename = "MainDicomTags")]
    main_dicom_tags: SeriesTags,
}

#[derive(Deserialize)]
struct OrthancInstanceSummary {
    #[serde(rename = "ID")]
    id: String,
}

#[derive(Deserialize)]
struct OrthancUploadResult {
    #[serde(rename = "ParentStudy")]
    parent_study: String,
}

impl OrthancPacs {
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

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        not_found_reference: &str,
    ) -> Result<T, PacsError> {
        let response = self
            .request(Method::GET, path)
            .send()
            .await
            .map_err(|e| PacsError::Unavailable.log_and_return(e))?;
        match response.status() {
            StatusCode::OK => response
                .json::<T>()
                .await
                .map_err(|e| PacsError::Failed(format!("parse Orthanc response for {path}: {e}"))),
            StatusCode::NOT_FOUND => Err(PacsError::NotFound(not_found_reference.to_string())),
            other => Err(PacsError::Failed(format!(
                "Orthanc {path} returned unexpected status {other}"
            ))),
        }
    }

    async fn series_and_instances(
        &self,
        local_pacs_reference: &str,
    ) -> Result<(Option<String>, Vec<String>), PacsError> {
        let series: Vec<OrthancSeries> = self
            .get_json(
                &format!("/studies/{local_pacs_reference}/series"),
                local_pacs_reference,
            )
            .await?;
        let modality = series
            .first()
            .and_then(|s| s.main_dicom_tags.modality.clone());

        let instances: Vec<OrthancInstanceSummary> = self
            .get_json(
                &format!("/studies/{local_pacs_reference}/instances"),
                local_pacs_reference,
            )
            .await?;
        let instance_ids = instances.into_iter().map(|i| i.id).collect();

        Ok((modality, instance_ids))
    }

    async fn download_instance(&self, instance_id: &str, dest: &Path) -> Result<(), PacsError> {
        let mut response = self
            .request(Method::GET, &format!("/instances/{instance_id}/file"))
            .send()
            .await
            .map_err(|e| PacsError::Unavailable.log_and_return(e))?;
        if response.status() != StatusCode::OK {
            return Err(PacsError::Failed(format!(
                "download instance {instance_id}: unexpected status {}",
                response.status()
            )));
        }

        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| PacsError::Failed(format!("create {}: {e}", dest.display())))?;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| PacsError::Failed(format!("stream instance {instance_id}: {e}")))?
        {
            file.write_all(&chunk)
                .await
                .map_err(|e| PacsError::Failed(format!("write {}: {e}", dest.display())))?;
        }
        Ok(())
    }
}

// Tiny helper so every fallible reqwest call logs at the error site (CLAUDE.md §5: "a silent
// Orthanc/ledger/peer failure is indistinguishable from a broken wire").
trait LogUnavailable {
    fn log_and_return(self, source: reqwest::Error) -> PacsError;
}
impl LogUnavailable for PacsError {
    fn log_and_return(self, source: reqwest::Error) -> PacsError {
        tracing::error!(error = %source, "Orthanc request failed");
        self
    }
}

#[async_trait]
impl PacsPort for OrthancPacs {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    async fn discover(&self) -> Result<Vec<PacsStudyMetadata>, PacsError> {
        let ids: Vec<String> = self
            .request(Method::GET, "/studies")
            .send()
            .await
            .map_err(|e| PacsError::Unavailable.log_and_return(e))?
            .json()
            .await
            .map_err(|e| PacsError::Failed(format!("parse /studies: {e}")))?;

        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.metadata(&id).await?);
        }
        Ok(out)
    }

    async fn metadata(&self, local_pacs_reference: &str) -> Result<PacsStudyMetadata, PacsError> {
        let _study: OrthancStudy = self
            .get_json(
                &format!("/studies/{local_pacs_reference}"),
                local_pacs_reference,
            )
            .await?;
        let (modality, instance_ids) = self.series_and_instances(local_pacs_reference).await?;

        Ok(PacsStudyMetadata {
            local_pacs_reference: local_pacs_reference.to_string(),
            modality,
            instance_count: instance_ids.len() as u32,
        })
    }

    async fn export(&self, local_pacs_reference: &str) -> Result<PathBuf, PacsError> {
        let (_modality, instance_ids) = self.series_and_instances(local_pacs_reference).await?;
        if instance_ids.is_empty() {
            return Err(PacsError::NotFound(local_pacs_reference.to_string()));
        }

        let staging_dir = self
            .spool_dir
            .join("export_staging")
            .join(local_pacs_reference);
        std::fs::create_dir_all(&staging_dir)
            .map_err(|e| PacsError::Failed(format!("create staging dir: {e}")))?;

        let mut instance_paths = Vec::with_capacity(instance_ids.len());
        for instance_id in &instance_ids {
            let dest = staging_dir.join(format!("{instance_id}.dcm"));
            self.download_instance(instance_id, &dest).await?;
            instance_paths.push(dest);
        }

        std::fs::create_dir_all(&self.spool_dir)
            .map_err(|e| PacsError::Failed(format!("create spool dir: {e}")))?;
        let archive_path = self.spool_dir.join(format!("{local_pacs_reference}.tar"));
        build_canonical_archive(&instance_paths, &archive_path)?;
        Ok(archive_path)
    }

    async fn import(&self, staged_path: &Path) -> Result<String, PacsError> {
        // Extract every entry's bytes synchronously first: `tar::Archive`/`Entries` hold
        // internal `RefCell`s and aren't `Send`, so none of it may live across an `.await`.
        let instance_bytes = {
            let file = std::fs::File::open(staged_path)
                .map_err(|e| PacsError::Failed(format!("open staged archive: {e}")))?;
            let mut archive = tar::Archive::new(file);
            let mut out = Vec::new();
            for entry in archive
                .entries()
                .map_err(|e| PacsError::Failed(format!("read archive entries: {e}")))?
            {
                let mut entry = entry.map_err(|e| PacsError::Failed(format!("read entry: {e}")))?;
                let mut bytes = Vec::with_capacity(entry.size() as usize);
                std::io::Read::read_to_end(&mut entry, &mut bytes)
                    .map_err(|e| PacsError::Failed(format!("read entry bytes: {e}")))?;
                out.push(bytes);
            }
            out
        };

        let mut parent_study: Option<String> = None;
        for bytes in instance_bytes {
            let response = self
                .request(Method::POST, "/instances")
                .body(bytes)
                .send()
                .await
                .map_err(|e| PacsError::Unavailable.log_and_return(e))?;
            if response.status() != StatusCode::OK {
                return Err(PacsError::Failed(format!(
                    "upload instance: unexpected status {}",
                    response.status()
                )));
            }
            let result: OrthancUploadResult = response
                .json()
                .await
                .map_err(|e| PacsError::Failed(format!("parse upload response: {e}")))?;

            match &parent_study {
                None => parent_study = Some(result.parent_study),
                Some(existing) if *existing == result.parent_study => {}
                Some(existing) => {
                    return Err(PacsError::Failed(format!(
                        "staged archive spans multiple studies ({existing} vs {}); a canonical payload must be one study",
                        result.parent_study
                    )));
                }
            }
        }

        parent_study
            .ok_or_else(|| PacsError::Failed("staged archive contained no instances".to_string()))
    }

    async fn delete(&self, local_pacs_reference: &str) -> Result<(), PacsError> {
        let response = self
            .request(Method::DELETE, &format!("/studies/{local_pacs_reference}"))
            .send()
            .await
            .map_err(|e| PacsError::Unavailable.log_and_return(e))?;
        match response.status() {
            StatusCode::OK => Ok(()),
            StatusCode::NOT_FOUND => Err(PacsError::NotFound(local_pacs_reference.to_string())),
            other => Err(PacsError::Failed(format!(
                "delete study {local_pacs_reference}: unexpected status {other}"
            ))),
        }
    }
}

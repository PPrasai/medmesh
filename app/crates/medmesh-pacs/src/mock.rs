//! `MockPacs` (M5 T1): an in-memory `PacsPort` backed by fixture DICOM files, so PACS-dependent
//! tests run without a live Orthanc (`pacs.backend_type = "mock"`). Studies are seeded via
//! [`MockPacs::register_study`] (not part of `PacsPort` itself -- test-support only, the same
//! pattern `MockLedger`/`MockOutbox` use for their own seed/inspection methods).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use medmesh_ports::{PacsError, PacsPort, PacsStudyMetadata};

use crate::canonical::{build_canonical_archive, sop_instance_uid};

struct StudyEntry {
    instance_paths: Vec<PathBuf>,
    modality: Option<String>,
}

/// An in-memory `PacsPort`. `spool_dir` is where `export`/`import` stage files -- never the
/// process's working directory, matching the real adapter's staging-artifact contract.
pub struct MockPacs {
    studies: Mutex<HashMap<String, StudyEntry>>,
    spool_dir: PathBuf,
}

impl MockPacs {
    pub fn new(spool_dir: PathBuf) -> Self {
        Self {
            studies: Mutex::new(HashMap::new()),
            spool_dir,
        }
    }

    /// Seeds a study the mock will serve. Not part of `PacsPort` -- test setup only.
    pub fn register_study(
        &self,
        local_pacs_reference: impl Into<String>,
        instance_paths: Vec<PathBuf>,
        modality: Option<String>,
    ) {
        self.studies.lock().unwrap().insert(
            local_pacs_reference.into(),
            StudyEntry {
                instance_paths,
                modality,
            },
        );
    }
}

#[async_trait]
impl PacsPort for MockPacs {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    async fn discover(&self) -> Result<Vec<PacsStudyMetadata>, PacsError> {
        Ok(self
            .studies
            .lock()
            .unwrap()
            .iter()
            .map(|(reference, entry)| PacsStudyMetadata {
                local_pacs_reference: reference.clone(),
                modality: entry.modality.clone(),
                instance_count: entry.instance_paths.len() as u32,
            })
            .collect())
    }

    async fn metadata(&self, local_pacs_reference: &str) -> Result<PacsStudyMetadata, PacsError> {
        let studies = self.studies.lock().unwrap();
        let entry = studies
            .get(local_pacs_reference)
            .ok_or_else(|| PacsError::NotFound(local_pacs_reference.to_string()))?;
        Ok(PacsStudyMetadata {
            local_pacs_reference: local_pacs_reference.to_string(),
            modality: entry.modality.clone(),
            instance_count: entry.instance_paths.len() as u32,
        })
    }

    async fn export(&self, local_pacs_reference: &str) -> Result<PathBuf, PacsError> {
        let instance_paths = {
            let studies = self.studies.lock().unwrap();
            let entry = studies
                .get(local_pacs_reference)
                .ok_or_else(|| PacsError::NotFound(local_pacs_reference.to_string()))?;
            entry.instance_paths.clone()
        };

        std::fs::create_dir_all(&self.spool_dir)
            .map_err(|e| PacsError::Failed(format!("create spool dir: {e}")))?;
        let archive_path = self.spool_dir.join(format!("{local_pacs_reference}.tar"));
        build_canonical_archive(&instance_paths, &archive_path)?;
        Ok(archive_path)
    }

    async fn import(&self, staged_path: &Path) -> Result<String, PacsError> {
        let new_reference = uuid::Uuid::new_v4().to_string();
        let dest_dir = self.spool_dir.join("imported").join(&new_reference);
        std::fs::create_dir_all(&dest_dir)
            .map_err(|e| PacsError::Failed(format!("create import dir: {e}")))?;

        let file = std::fs::File::open(staged_path)
            .map_err(|e| PacsError::Failed(format!("open staged archive: {e}")))?;
        let mut archive = tar::Archive::new(file);
        let mut instance_paths = Vec::new();
        for entry in archive
            .entries()
            .map_err(|e| PacsError::Failed(format!("read archive entries: {e}")))?
        {
            let mut entry = entry.map_err(|e| PacsError::Failed(format!("read entry: {e}")))?;
            let entry_path = entry
                .path()
                .map_err(|e| PacsError::Failed(format!("entry path: {e}")))?
                .into_owned();
            let dest = dest_dir.join(&entry_path);
            entry
                .unpack(&dest)
                .map_err(|e| PacsError::Failed(format!("unpack entry: {e}")))?;
            instance_paths.push(dest);
        }

        // Confirm every unpacked instance is readable DICOM with a SOPInstanceUID -- catches a
        // corrupted/non-canonical staged archive rather than silently registering garbage.
        for path in &instance_paths {
            sop_instance_uid(path)?;
        }

        self.register_study(new_reference.clone(), instance_paths, None);
        Ok(new_reference)
    }

    async fn delete(&self, local_pacs_reference: &str) -> Result<(), PacsError> {
        self.studies
            .lock()
            .unwrap()
            .remove(local_pacs_reference)
            .ok_or_else(|| PacsError::NotFound(local_pacs_reference.to_string()))?;
        Ok(())
    }
}

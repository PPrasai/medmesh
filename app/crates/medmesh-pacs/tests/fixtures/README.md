Small, fully-synthetic DICOM Part-10 files (no real patient data) used by the mock PACS and
canonical-export tests (M5). Generated once via a throwaway spike
(`.claude/spikes/gen_dicom_fixtures/`, gitignored) using `dicom-object`'s writer, rather than
fetched from `dicom-test-files` — that crate downloads over the network at test time, which
both fails in this environment (TLS trust issue) and would violate the "no network in unit
tests" rule (CLAUDE.md §4) if it worked.

- `study1_instance_a.dcm` / `study1_instance_b.dcm` — same `StudyInstanceUID`/`SeriesInstanceUID`
  (one study, two instances). File names are deliberately out of `SOPInstanceUID` order
  (`..._a` sorts after `..._b`) so a canonical-export test proves it sorts by UID, not by
  filename or file order.
- `study2_instance_a.dcm` — a second, single-instance study with a different modality (MR).

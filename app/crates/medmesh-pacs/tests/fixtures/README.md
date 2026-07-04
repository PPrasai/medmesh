Small, fully-synthetic DICOM Part-10 files (no real patient data) used by the mock PACS and
canonical-export tests (M5). Generated once via a throwaway spike
(`.claude/spikes/gen_dicom_fixtures/`, gitignored) using `dicom-object`'s writer, rather than
fetched from `dicom-test-files` — that crate downloads over the network at test time, which
both fails in this environment (TLS trust issue) and would violate the "no network in unit
tests" rule (CLAUDE.md §4) if it worked.

- `study1_instance_a.dcm` / `study1_instance_b.dcm` — same `StudyInstanceUID`/`SeriesInstanceUID`
  (one study, two instances). Correction (M5 T3): their `SOPInstanceUID`s happen to sort in the
  same order as their file names (`..._a`'s UID `...1000.1.1.1` < `..._b`'s UID
  `...1000.1.1.2`), so filename order can't be used to prove sort-by-UID here — the
  canonical-export test instead builds the archive from both `[a, b]` and `[b, a]` path orders
  and asserts identical output, which is order-independent regardless of what the filenames
  happen to spell.
- `study2_instance_a.dcm` — a second, single-instance study with a different modality (MR).

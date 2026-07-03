# specs/plans/ — one file per feature

Each feature gets its own plan file here, copied from `.claude/templates/02_plan.template.md`
and filled in by the `spec-first-feature` skill (reviewed by the human before implementation
starts).

**Naming convention:** `<NN>_<feature-slug>.md` — a zero-padded two-digit sequence number,
an underscore, then a short kebab-case feature slug. Example: `01_user-invites.md`,
`02_export-csv.md`.

**Never overwrite a previous feature's plan file.** Unlike `00_overview.md` /
`01_use_cases.md` (living documents you update in place), each plan file is a permanent
record of what was planned and shipped for that feature — useful history when a later
session asks "why does this endpoint work this way." When scope grows *within* an
in-flight feature, fold it back into that feature's existing plan file rather than starting
a new one; a genuinely new feature gets the next sequence number.

This directory is empty in a fresh copy of the template — that's expected.

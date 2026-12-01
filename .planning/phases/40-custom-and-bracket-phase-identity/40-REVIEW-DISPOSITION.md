---
phase: 40
review: 40-REVIEW.md
titles: json
findings:
  - id: WR-01
    severity: warning
    disposition: fixed
    title: "`IdentityContext::cmp` is not a total order under the bracket convention"
  - id: WR-02
    severity: warning
    disposition: fixed
    title: "Roadmap id column truncates every bracket display id to the same prefix"
  - id: IN-01
    severity: info
    disposition: skipped
    title: "The `inbox` CLI text spells a bracket phase by its canonical key"
  - id: IN-02
    severity: info
    disposition: fixed
    title: "The dashboard agents cell names a bracket phase by its canonical key"
open: 0
total: 4
recorded: 2026-12-01T18:55:43.515Z
---

# Phase 40: Code Review Disposition

| Finding | Severity | Disposition | Source |
|---------|----------|-------------|--------|
| WR-01 | warning | fixed | 40-REVIEW-FIX.md |
| WR-02 | warning | fixed | 40-REVIEW-FIX.md |
| IN-01 | info | skipped | 40-REVIEW-FIX.md |
| IN-02 | info | fixed | 40-REVIEW-FIX.md |

Dispositions: `open` (recorded, not yet triaged), `fixed`, `skipped`, `deferred`.
Set `deferred` by hand and put the reason in the Source cell; both are preserved. A `|` in the reason is kept as prose and escaped on the next run.
Re-running the gate keeps every row it can. A row the current review no longer reports is kept and its Source cell flagged, so a finding does not leave this record silently. ONE exception: when a finding id is REUSED by a different finding, the earlier decision cannot keep a row — the id is taken — and it is dropped. A RECORDED decision (anything but `open`) is named on the console when that happens; a row still at `open` is replaced silently, because `open` records no decision to lose.

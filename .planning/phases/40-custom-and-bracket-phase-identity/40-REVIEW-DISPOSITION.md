---
phase: 40
review: 40-REVIEW.md
titles: json
findings:
  - id: WR-01
    severity: warning
    disposition: fixed
    title: "the 16-cell id cap re-creates the shared-prefix truncation for longer project codes and custom ids"
  - id: IN-01
    severity: info
    disposition: fixed
    title: "stale and unresolvable rustdoc on `IdentityContext::cmp` after the WR-01 rewrite"
  - id: IN-02
    severity: info
    disposition: skipped
    title: "the Start-now line prefixes a display id with `P`, giving `P[GSD.02] 05`"
  - id: IN-03
    severity: info
    disposition: fixed
    title: "`display_gate` clones the gate it then overwrites, and a new phase-list field would silently stay canonical"
  - id: WR-02
    severity: warning
    disposition: fixed
    title: "Roadmap id column truncates every bracket display id to the same prefix"
open: 0
total: 5
recorded: 2026-12-01T19:37:13.580Z
---

# Phase 40: Code Review Disposition

| Finding | Severity | Disposition | Source |
|---------|----------|-------------|--------|
| WR-01 | warning | fixed | commit 52f170a1 (UAT session) |
| IN-01 | info | fixed | commit 626b99e8 (UAT session) |
| IN-02 | info | skipped | D-17 locks the `P{id}` label layout; legibility is open as human UAT test 14 |
| IN-03 | info | fixed | commit 626b99e8 (UAT session) |
| WR-02 | warning | fixed | 40-REVIEW-FIX.md (not in the current review) |

Dispositions: `open` (recorded, not yet triaged), `fixed`, `skipped`, `deferred`.
Set `deferred` by hand and put the reason in the Source cell; both are preserved. A `|` in the reason is kept as prose and escaped on the next run.
Re-running the gate keeps every row it can. A row the current review no longer reports is kept and its Source cell flagged, so a finding does not leave this record silently. ONE exception: when a finding id is REUSED by a different finding, the earlier decision cannot keep a row — the id is taken — and it is dropped. A RECORDED decision (anything but `open`) is named on the console when that happens; a row still at `open` is replaced silently, because `open` records no decision to lose.

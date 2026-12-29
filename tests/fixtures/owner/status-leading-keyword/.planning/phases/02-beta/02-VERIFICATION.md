---
status: gaps_found
updated: 2026-01-10T12:00:00Z
gaps:
  - truth: "Export writes the header"
    status: "resolved (2026-11-27)"
  - truth: "Import reads the header"
    status: resolved-pending
  - truth: "Import skips blank rows"
    status: not resolved
---

# Verification

## Human Verification

| # | Check | Result | Notes |
|---|-------|--------|-------|
| 1 | closed with a date | pass (2026-11-02) | fine |
| 2 | open in spite of its note | failed | Pass rate drops |
| 3 | closed by its last cell | | resolved |
| 4 | open with near words | passed | resolved. |

| 5 | no header names a column here | pass (2026-11-02) |

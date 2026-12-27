---
status: diagnosed
updated: 2026-01-10T12:00:00Z
---

# UAT

## Tests

### 1. Closed with its provenance
expected: one
result: issue
reported: broken

### 2. Not closed
expected: two
result: issue
reported: still broken

### 3. Closed after a colon
expected: three
result: issue
reported: broken

## Gaps

- truth: "Gap one is closed with a date"
  status: resolved 2026-11-27 — abc1234 (the parser delegates now)
  test: 1
- truth: "Gap two is only pending"
  status: resolved-pending
  test: 2
- truth: "Gap three is closed upstream"
  status: "Resolved: fixed upstream"
  test: 3
- truth: "Gap four was not resolved"
  status: not resolved
- truth: "Gap five has bold text"
  status: **resolved**
- truth: "Gap six ends with a full stop"
  status: resolved.

| Gap | **Status** | Test | Notes |
|-----|--------|------|-------|
| Table gap closed | resolved, see 03-02 | 1 | done |
| Table gap open | unresolved | 2 | resolved |
| Table gap pending | resolved/x | 2 | later |

| Finding | Notes |
|---------|-------|
| Resolved paths are wrong | resolved later |
| Closed by its cell | resolved |

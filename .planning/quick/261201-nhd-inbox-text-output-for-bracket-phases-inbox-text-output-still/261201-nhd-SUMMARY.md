---
quick_id: 261201-nhd
status: complete
base: 7c156b2f7014b907a8752959b934a8929561428a
commits: [6a89d93d, de66985c]
---

# Quick 261201-nhd: inbox text names bracket phases by their display form

`gsd-meta-manager inbox` text output now draws a bracket phase as the TUI does (`ph [GSD.02] 05`)
in all four text views (digest NEXT rows, `--lane`, `inbox ALIAS`, `--all`), in the `closes after`
lists, and in the TUI `y` copy. `--json`, commands, sort keys and numeric/custom text are unchanged.

## Base

BASE = 7c156b2f (master). 261201-nhc's commits (3772a4d1, cb5a1a02) were in history. Its
`phase_label` helper draws labels without the `ph ` word, so it did not fit the inbox text, which
keeps `ph ` (I-nhd-1). I reused `phase_identity::display_for` directly.

## Decisions (all inferred)

- I-nhd-1: text form is the Owner cell's: `ph ` stays, display id replaces the key (`ph [GSD.02] 05`,
  `ph market/[GSD.02] 05`, `ph [GSD.01] 05 (v1.0)`). Custom and numeric ids unchanged.
- I-nhd-2: `closes after` lists use the display form; `display_gate` moved from owner_block.rs to
  `OwnerDigest::display_gate` so the CLI and the TUI header share one mapping.
- I-nhd-3: display only; command column, sort keys and JSON stay canonical.
- I-nhd-4: the TUI `y` copy follows (it is the printed text by contract).
- I-nhd-5: the convention is an explicit `PhaseIdConvention` argument (not stored on `OwnerGroup`).
- I-nhd-6: one paragraph added to docs/SCRIPTING.md.
- I-nhd-7 (further): the digest NEXT row resolves its project's convention by `std::ptr::eq` on the
  alias `&str` that `next_actions` returns unchanged, falling back to the default convention.
- I-nhd-8 (further): the end-to-end test compares lines with whitespace collapsed, because the
  collapsed views pad columns to a shared grid (`ph [GSD.01] 05   Old work` in `--lane test`).

## Spot check (debug binary, fresh copy of `bracket-ids` as `brk`)

Before (plan groundwork): `brk  ph GSD.02-05  Real work  1 check  0 d  /gsd-verify-work 05`,
`closes after: not built ph GSD.02-03 GSD.02-05`.

After:
- digest: `brk  test  ph [GSD.02] 05  Real work   2 checks  0 d  /gsd-verify-work 05  2 files`; project line `brk · v2.0 closes after: not built 2 · elsewhere: test 5` (counts rung, 83 cells with display forms)
- `--lane test`: `brk  ph [GSD.01] 05   Old work    1 check   0 d  /gsd-verify-work GSD.01-05`
- `brk`: `brk · v2.0 closes after: not built ph [GSD.02] 03 [GSD.02] 05`
- `--all`: `brk  ph [GSD.02] 05  Real work  1 check  0 d  /gsd-verify-work 05`, and `brk  ph GSD.2-07-bad  1 check  0 d` stays as it reads.

## Reversal of a skip

This reverses 40-REVIEW-FIX.md's skipped IN-01 (CLI text kept canonical keys) at the user's request.
D-18's JSON contract is unchanged: the src/inbox.rs region from `pub fn closes_after_json` to the
`Plain checklist` banner is byte-identical to BASE (234 lines, diff empty); tests/fixtures,
Cargo.toml and Cargo.lock are untouched.

## Commits

- 6a89d93d fix(quick-261201-nhd): name bracket phases by their display form in inbox group lines and the y copy
- de66985c fix(quick-261201-nhd): name bracket phases by their display form in the inbox lane, digest and closes-after text

## Deviations from plan

None in approach. Line numbers were adapted to the current code. The golden-fixture test
(`entry_checklist_equals_group_checklist_on_the_golden_fixtures`) now also reads `bracket-ids` as
the plan asked.

## Gates

`cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings` and `cargo test --locked`
green in the worktree.

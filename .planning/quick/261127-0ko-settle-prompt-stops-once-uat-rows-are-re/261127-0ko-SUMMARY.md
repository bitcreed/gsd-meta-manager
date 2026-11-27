---
phase: quick-261127-0ko
plan: 01
subsystem: owner-inbox-settle
tags: [settle, verify-work, prompt, popup, confirm-button]
status: complete
requirements-completed: [QUICK-261127-0KO]
key-files:
  modified:
    - src/ui/screens/owner_settle.rs
    - src/ui/screens/settle_popup.rs
    - src/ui/screens/confirm_popup.rs
    - docs/OWNER-INBOX.md
actuals:
  tokens: 8100   # chars/4 over the realized diff (32389 chars)
  tasks: 4
  commits: 3
plan_head_before: d10a06db5de331ffa68d05faca4cf79305db0ce7
plan_head_after: d803a71486919ee14d9b20a895413dde0d83f2b4
commits_list:
  - 443957fe fix(quick-261127-0ko): settle prompt stops once the UAT rows are recorded
  - 180f579c docs(owner-inbox): a settle stops once the UAT rows are recorded
  - d803a714 feat(quick-261127-0ko): settle confirm button reads Launch prompt session
completed: 2026-11-27
---

# Phase quick-261127-0ko Plan 01: Settle prompt stops once the UAT rows are recorded Summary

Every Owner Inbox settle prompt now ends with one shared stop sentence naming the settled phase, so the launched `/gsd-verify-work` session records the rows and stops; the settle confirm button reads `[ Launch prompt session ]` instead of `[ Yes ]`.

## The new stop sentence (verbatim)

Appended to won't do, deferred permanently and Move prompts, with `{n}` the settled (source) phase, also for a Move to 02, 7 or 999.1:

> Stop after uat.complete-session once the UAT file and any todo are committed. Do not dispatch the verify:post hooks such as /gsd-secure-phase or /gsd-ui-review, do not regenerate or edit the verification report, and do not run the phase transition or mark phase {n} complete.

Every earlier sentence, including the "do not promote ... to the 999.x backlog" answer to verify-work's [K] prompt, is byte-identical.

## What changed

- `owner_settle.rs`: private `stop_clause(n)` (a function because the sentence carries the phase number); `instruction()` and `move_instruction()` append it after `999.x backlog.`. Exact-prompt pins re-pinned as literals; new test `every_settle_prompt_stops_once_the_rows_are_recorded` covers won't do and deferred permanently (phase and check scope), and Move to 02, 7 and 999.1 (phase and check): ends with the sentence, `uat.complete-session` once, never `mark phase {target} complete`.
- `settle_popup.rs`: `TRACER_PROMPT` and `MOVE_PROMPT` carry the sentence; full-view fit tests moved to 80x30 (summary assertions at 80x24 unchanged).
- `confirm_popup.rs`: new `render_confirm_popup_labeled(.., yes_label)`; `render_confirm_popup_hinted` delegates with `[ Yes ]`, so every other popup draws exactly what it drew; `button_rects` uses the label's display width.
- `docs/OWNER-INBOX.md`: the settle paragraph says the instruction asks GSD to stop (no verify:post hooks, no regenerated report, phase not marked complete; closing stays a separate step), that the full command needs about 30 rows, and names the **Launch prompt session** button.

## Final UI text

- Button: `[ Launch prompt session ]   [ No ]`
- Footer (no live session): `Starts a new session · GSD records it · this app writes nothing` (63 cells)
- Footer (live session): `Starts a new session beside the live one · this app writes nothing` (66 cells)

## Inferred decisions

- I-01: Wording is the orchestrator's, used exactly, `{n}` the phase in scope.
- I-02: `stop_clause(n)` is a function, not a const, because the sentence carries the phase number; both templates call it.
- I-03: The `d` full-command view clips at 80x24 for every outcome and scope after this change (measured full-view rows at inner width 70: deferred permanently no reason 21, move known check 22, move known phase 22, won't do with a reason 23, live session 23, move unknown check 24, move phase with a reason 25, against 19 rows at 80x24 and 25 at 80x30). Follows the 261125-khh precedent: `d` returns to the summary, which still fits and confirms at 80x24 (10-12 of 19 rows). Full-view fit assertions are now at 80x30. Test expectations only; reversible.
- I-04: `docs/OWNER-INBOX.md` is the only living doc that paraphrases the instruction and was updated; historical records quoting the old template (phase 39 plans, 261118-tro and 261125-khh summaries) stay unedited.
- I-05: `render_confirm_popup_labeled` is the one new entry point; the settle confirm passes `[ Launch prompt session ]`; button rects follow the label width so mouse hit-testing lands on the wider button. Ack, driver, delete and the settle "stop waiting" popups keep `[ Yes ]`.
- I-06: Key bindings unchanged: `y` launches, Enter activates the focused button (No stays the default focus), `n`/Esc cancel; the shared key hint stays. `help.rs` does not name "Yes" for settle, so it is untouched.
- I-07: Footers reworded to drop "Yes". The first wording ("This starts ...") measured 71 cells for the live-session footer, over the 70-cell inner width, so both footers now begin "Starts a new session" (63 and 66 cells, no extra wrapped row).

## Deviations from Plan

None beyond the footer wording note in I-07 (fixed before the final commit, amended into the feat commit).

One unrelated flake seen once in a full run: `driver_run::tests::the_status_tokens_are_dropped_whole_benign_first_and_never_split` (uses `SystemTime::now()`) failed once and passed on three isolated reruns and in both later full runs. Not touched by this change; not fixed (out of scope).

## Verification

- `rtk proxy cargo test --no-fail-fast`: 69 suites, 4744 passed, 0 failed, 19 ignored (lib 3877).
- `rtk proxy cargo clippy --all-targets -- -D warnings`: clean.
- `cargo fmt --check`: clean.

## Known Stubs

None.

## Self-Check: PASSED

Commits 443957fe, 180f579c, d803a714 present on master; SUMMARY not committed (orchestrator handles the docs commit).

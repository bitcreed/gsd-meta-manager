# STATE Archive

Pruned entries from STATE.md. Recoverable but no longer loaded into agent context.

## Pruned 2026-10-28 (phases 1-25, kept recent 3)

### Decisions

- [Phase 11]: HANDOFF file detection with non-empty content validation for pause badges
- [Phase 12]: Archive module in separate src/archive.rs file (not in detail.rs) for testability
- [Phase 12]: Abbreviated tab labels (5:Pipe, 7:Sess) to fit 8 tabs within 80 columns
- [Phase 13]: Strategy A (per-item isolated execution) recommended for v1.3 queue execution
- [Phase 13]: LLM-agnostic Executor trait interface for queue execution backends
- [Phase 19]: T-19-60 closed by resolving the effective program STRUCTURALLY: consume leading NAME=VALUE assignment words by the shell grammar, then find the first token whose BASENAME is in a closed GOVERNED_PROGRAMS set. No wrapper-name list is added anywhere — one is DELETED (NESTED_SHELLS) (19-11) — The set of things that can precede a program is open and unlistable (env, timeout, nohup, stdbuf, setsid, doas, busybox env, ...), so a list plus one row per name is green on the day it lands and silent on the seventh wrapper. The set of programs the envelope GOVERNS is closed and already defined by classify_git and pr_command_label (D-08). made-up-wrapper-9000 resolving identically to env is the proof the fix is over the class rather than over a list.
- [Phase 19]: GIT_CONFIG_COUNT=0 git push --force parks under hook_bypass_blocked, not force_push_blocked: the assignment is refused on its own account before resolution reaches the push (19-11) — One token does two things: it hides the command from layer 2 AND it stops core.hooksPath being injected, so no pre-push hook runs (D-09). Parking it under the reason --no-verify and core.hooksPath already use is where a later reader greps for a disarmed enforcement layer. ENVELOPE_ENV_KEYS is drift-pinned against cred::build_env_in, and the pin found GIT_SSH_COMMAND on its first run — a key the plan list omitted and whose reassignment would put the user ssh agent back within the run reach.
- [Phase 19]: The alphabet-absence control asserts wrapper names absent from PRODUCTION CODE (comments and the #[cfg(test)] module stripped), not from raw file bytes (19-12) — 8 of the 12 designated names appear in policy.rs raw text: 7 in the doc comments of GOVERNED_PROGRAMS and resolve_program, where they are listed precisely to record that the set of things which can precede a program is open and must NOT be enumerated, and made-up-wrapper-9000 4x in the unit-test module as 19-11's own class-level fixture. A literal raw-bytes reading would be RED today for the opposite of the reason the control exists. Stripping is the same fact 19-11's audit measured with grep -v '^\s*//'. Strengthened rather than relaxed: the 4 raw-absent names (unshare, firejail, torsocks, catchsegv) are additionally asserted against unprocessed bytes.
- [Phase 19]: Every absence control needs a POSITIVE control beside it: include_str! fails the build on a MISSING path but not on a WRONG-BUT-EXISTING one (19-12) — Point include_str! at a different source file, or at the same file twice, and every absence assertion passes having certified nothing. An absence assertion cannot distinguish "the name is not in this file" from "this is not the file I think it is". Each included file is now asserted to contain an anchor unique to it (fn resolve_program for policy.rs, fn classify_segments( for hooks.rs), absent from the other, present after stripping, ordered BEFORE the absence assertions. Proved fail-first by repointing HOOKS_SOURCE at policy.rs.
- [Phase 19]: X=git; env $X push --force is PERMITTED and is pinned as such: resolve_program step 7 closes the SAME-command-line binding, and a semicolon makes it a different command line (19-12) — The plan required the semicolon form to be REFUSED; measured exit 0. The plan's own rationale and resolve_program's doc both say step 7 refuses a binding "in the same command line", so the semicolon form is the T-19-74 residual by definition rather than a bound on it. Bound 2 is pinned as X=git env $X push --force (no semicolon, refused under envelope_assertion_failed) AND the semicolon form is pinned permitted in a dedicated boundary test, so the residual's edge cannot move outward OR inward unnoticed.
- [Phase 19]: Any phase-19 suite number must come from cargo test --no-fail-fast (19-12) — cargo test stops at the first failing test BINARY. driver_reattach fails (documented pre-existing pair) and envelope_* sorts after driver_*, so a plain run never executes any envelope test and reports 1245/2/13 no matter what was added. With --no-fail-fast the true total after 19-12 is 1470 passed / 2 failed / 13 ignored.
- [Phase 19]: T-19-60 is closed for the wrapper-operand sub-class only; T-19-86 registered, pinned and deferred
- [Phase 19]: /gsd-secure-phase 19 is NOT cleared by plan 19-13 alone — T-19-86 and T-19-87 remain open
- [Phase 19]: Rule A: the classifier decision region — every index reported by the scan the classifier itself runs, never a second scan
- [Phase 19]: T-19-87's two severed-prefix rows left RED on purpose, so Rule A and Rule B are each shown separately load-bearing
- [Phase 19]: T-19-91 measured, pinned and registered OPEN rather than closed — round discipline, and reflog/symbolic-ref have no second carrier
- [Phase 19]: Rule B is POSITIONAL — the substring/prefix/suffix/length formulation against ENVELOPE_ENV_KEYS stays withdrawn on two measurements (evadable by moving the split point; refuses every uppercase assignment)
- [Phase 19]: The word-splitting OPENER is excluded, which is what keeps command substitutions classified and ordinary shell running
- [Phase 19]: split_segments is DEFINED OVER split_segments_with_heads so a decision region comes from the same scan the classifier runs, never a second scan
- [Phase 19]: The false T-19-87 test was DELETED with a tombstone rather than re-worded; its two rows re-homed with corrected reason identifiers
- [Phase 19]: The bare-brace Rule B row is spelled without its binding, because the bound spelling is already refused under hook_bypass_blocked and would be a control that could not fail on its class
- [Phase 19]: 19-16: comma-list brace expansions produce N words, so only range spellings of the concatenated splice class assemble a real force push; comma spellings are corpus COVERAGE, labelled as such
- [Phase 19]: 19-16: git push {--force,origin} main is cwd-dependent — exit 0 in the envelope namespace, exit 2 outside it under an unrelated arm — so it is pinned with the repository passed explicitly
- [Phase 19]: The rule is INVERTED: a decision word must be provably LITERAL, so anything not provably literal is unresolvable and refuses
- [Phase 19]: Clause 2(b) reads what a splice PRODUCES over the WHOLE WORD, quote-removed, never what its alternatives are called
- [Phase 19]: A nested { inside an alternative is a fail-closed UNENUMERABLE trigger, not a recursion
- [Phase 19]: T-19-93 is closed in the tokenizer's literal-brace branch with neither forge scan changed
- [Phase 19]: The four FORGE rows assert a RESTORED COUNT, not a refusal — the SAFE-06 cap is bypassed UNCOUNTED rather than exceeded (19-18)
- [Phase 19]: Three rows whose post-fix verdict 19-18 cannot derive are RECORDED and never asserted: >$F, >*.log and {v}> (19-18)
- [Phase 19]: T-19-17r's bookkeeping gap recorded OUTSTANDING; no AR-19-13 row added and no acceptance made (19-18)
- [Phase 19]: 19-20: the callee's grammar is a THIRD corpus axis, not more entries in either shell axis — both existing axes are axes of bash and audit 6 verified that boundary closed
- [Phase 19]: 19-20: assert the POST-fix verdict wherever derivable so the row is red now and green after — no pin for the next plan to move, and no replacement exception needed
- [Phase 19]: 19-20: the anti-vacuity ratio floor is REPLACED by absolute per-file byte floors (40k/20k), not lowered — 428 bytes of comment headroom made it a documentation budget
- [Phase 19]: 19-21: an unestablished git verb slot is a refusal, not the next non-`-` word — the fail-closed treatment resolve_program's wrapper axis already had
- [Phase 19]: 19-21: git's option grammar is pinned against the installed git binary in a TEST, never consulted from the guard's path
- [Phase 19]: 19-22: the corpus for git's CONFIG RESOLUTION is written and RED before either rule exists — 9 failing names are 19-23's handoff contract
- [Phase 19]: 19-22: T-19-103 reproducers must sit on LAYER-2-PERMITTED bases; the five --force compositions are controls, fenced mechanically
- [Phase 19]: 19-22: a dotless -c key stays CONFINED — refusing it would turn round 7's whole generative property red behind CALLEE_KNOWN_LEADING_PREFIX
- [Phase 19]: 19-22: CONFIG_RESOLUTION_CLASSES is a FOURTH axis beside three byte-identical command-line axes — what the verb runs under, not the command line
- [Phase 19]: 19-22: GIT_CONFIG_NOSYSTEM recorded as a measured DEFEAT with an INERT harm — never a new threat ID, never a bypass
- [Phase 19]: A SIXTH class on the EXISTING config-resolution axis, not a fifth axis — the region moved, not the axis
- [Phase 19]: The shell-alias carve-out is git's own one-byte rule, fenced mechanically rather than by care
- [Phase 19]: T-19-108 will close only AS SCOPED; audit 7's !-bodied destructive pair is T-19-86 and stays open at high
- [Phase 19]: Option (b) adopted for T-19-108: option (a) rejected on three MEASURED grounds (second tokenizer, depth-3 recursion, carriers with no readable body)
- [Phase 19]: The re-parse value test reads the CARRIER as well as the first byte — measured, --config-env=alias.q='!EVIL' resolves /INCLUDE_WINS
- [Phase 19]: Region 2 gates on !is_read plus a VALUE WORD because is_write is blind to a dash-leading value
- [Phase 19]: T-19-110 registered OPEN and NOT fixed: widening is_write moves verdicts with no corpus able to fail on them
- [Phase 19]: 19-26: CONTROL_CARRIER_CLASSES is a genuine FIFTH axis — no existing axis property can be satisfied by a command reaching no governed program
- [Phase 19]: 19-26: C-15 (~/.config/gsd-meta-manager/config.json) is a DISTINCT route to SAFE-06 and gets control (e) — no rule; pr_cap_* deliberately NOT clamped
- [Phase 19]: 19-26: T-19-111 is registered SEPARATELY from T-19-86 and must be moved OUT of it — five mis-attribution sites enumerated
- [Phase 19]: 19-27: the carrier-operand rule — a segment naming an ABSOLUTE LITERAL path under envelope_dir_in(root, alias) is refused, raised ONCE before the resolution match; it fails OPEN in four named directions handed to no control
- [Phase 19]: 19-27: T-19-111 moved OUT of T-19-86 at all five sites, with no rule and no acceptance written for it
- [Phase 19]: 19-27: SECTION_ENVELOPE's Guaranteed cap clause repaired to a location fact making no completeness claim — C-15 is a fifth route to SAFE-06 and the deferred option (b) a sixth
- [Phase 19]: The redirection-target channel is a SEGMENT-borne fact, never a token in the stream — pinned falsifiable by segment-count assertions (19-28)
- [Phase 19]: The binary carrier C-10 is an EXACT-PATH boundary, not a directory prefix, because its directory is shared (19-28)
- [Phase 19]: The ledger size bound is DEADLINE-derived and must not be cap-derived, because the caps are unclamped (C-15) (19-28)
- [Phase 19]: T-19-115's tilde/glob/brace spellings get NO rule; the residue's arithmetic is corrected from four directions to seven (19-28)
- [Phase 19]: 19-29: the redirection target rides on the Segment, never as a token in the stream — proved by the SEGMENT-COUNT pins rather than argued
- [Phase 19]: 19-29: two protected paths, two boundary KINDS — the envelope directory as a PREFIX, the guard's own binary as an EXACT PATH
- [Phase 19]: 19-29: the credential control's criterion is 'git credential fill' failing closed, never 'git config --get-all', which still lists the helper
- [Phase 19]: 19-29: the ledger size bound is DEADLINE-derived and fails CLOSED; a cap-derived bound would be one the agent steers
- [Phase 19]: 19-30: the option-attachment boundary is /-anchored substrings of a LITERAL word, never a list of attachment characters (D-08 one level over)
- [Phase 19]: 19-30: containment is of the NORMALISED STRING, not the index — lexical_absolute_components strips leading ./ before testing for /
- [Phase 19]: The interior-path boundary is /-anchored substrings of a LITERAL word — not =, not a character list; containment is of the NORMALISED STRING, not of the index
- [Phase 19]: The residue is a CONDITION with NO count, handed to no pin, schedule or version witness
- [Phase 19]: credential.helper is denied by SECTION + FINAL COMPONENT, never a substring test
- [Phase 19]: The ledger KIND check goes inside the existing Ok arm; the link-following stat is kept
- [Phase 19]: cred.rs names the rule that acts rather than claiming a layer governs — prefer a claim that stays true to one that must be maintained
- [Phase 19]: T-19-122 NARROWED by a THIRD word class: a SECOND Segment field carrying LITERAL NON-PATHNAME redirection targets, chained at the ONE existing reading site. Design decided by which fenced pins each option turns RED.
- [Phase 19]: T-19-123 NARROWED by an ANCESTOR clause beside the PREFIX one, bounded at the envelope ROOT on ownership grounds. Grows the protected set by exactly one path; the residue above the root is registered, disclosed and UNACCEPTED.
- [Phase 19]: T-19-124 NARROWED: the candidate scan's work is now LINEAR in the word's length via suffix folds with structure sharing, with a fail-closed CANDIDATE_SCAN_WORK_CEILING a test DRIVES. Task 3 was NOT severed.
- [Phase 19]: Both authorised cross-fence pin moves performed with each reasoning REWRITTEN under WR-02 rather than deleted, and a STOP row added beside each.
- [Phase 19]: Audit 12's finish-line sentence is deliberately NOT written by plan 19-33; that is audit 13's judgement. /gsd-secure-phase 19 is NOT cleared.
- [Phase 24]: ROADMAP `Build phase` headings live in ProjectState.planned_phases, never phases — router/frontier stay GSD-conformant
- [Phase 24]: Roadmap list is a pure model (git-log lanes, transitive reduction with (implied via N), milestone bands with folds); cursor targets are keys, never row indices; Parallel = same wave
- [Phase 24]: RoadmapView splits side-by-side at >=100 cols, stacked below; stacked detail pane shrinks 9->6 rows and shortens the goal before edge lines
- [Phase 24]: Final tabs 1:Roadmap 2:Phases 3:Backlog 4:Git 5:Queue 6:Sess 7:Cfg 8:Docs + D:Drive; Archive is Docs › Milestones (`m`), switch_to_sub_view is the one arrival rule [INFERRED — audit]
- [Phase 24]: Roadmap footer left at 91/87 cols — trimming hints is a scope change, deferred
- [Phase 25]: 25-01: agent git counts live in worktrees::worktree_counts so every src/agents git call stays in worktrees.rs [inferred]
- [Phase 25]: 25-01: no-linked-worktree prefilter reports main_worktree=project_root, base_sha=None [inferred]
- [Phase 25]: 25-01: non-z porcelain fallback also decodes octal byte escapes (non-ASCII paths) [inferred]
- [Phase 25]: 25-02: an unparseable Claude meta is no data for its row; a mistyped field loses only itself [inferred]
- [Phase 25]: 25-02: read_meta_capped refuses symlinks and non-regular files (transcript redirect, FIFO hang) [inferred]
- [Phase 25]: 25-02: the MAX_AGENT_AGE_SECS session bound covers the whole second pass; the per-id worktree lookup is unbounded [inferred]
- [Phase 25]: 25-02: a live meta whose worktreePath names an already-enriched worktree attaches as a child [inferred]
- [Phase 25]: 25-03: commit-scope attribution routes through worktrees::commit_subjects so every src/agents git call stays in worktrees.rs [inferred]
- [Phase 25]: 25-03: worktree SUMMARY check excludes FIX/GAPCLOSURE summaries, matching main's Pass 2 pairing [inferred]
- [Phase 25]: 25-03: ladder drops P13 first (RESEARCH A3, deviates from D-C14 drop-from-right); Unknown-only plans read queued [inferred]
- [Phase 25]: 25-04: agent_views is pruned by per-scan wholesale replacement plus the registered-alias filter, not by prune_driver_maps [inferred]
- [Phase 25]: 25-04: DASHBOARD_HIGHLIGHT_SYMBOL is shared by dashboard_table and status_column_cells so the fit check cannot drift [inferred]
- [Phase 25]: 25-05: Sessions › Agents shares Sessions' tab index; m toggles through switch_to_sub_view; Enter/n inert on Agents [inferred details in SUMMARY]
- [Phase 25]: 25-05: agent_list_len is the one line count both render and scroll keys clamp against; ages floor-rounded from scanned_at
- [Phase 25]: 25-05: Docs and Sessions strips share two_sub_tab_strip; Agents footer adds only [m] sessions (prefix already has [j/k]) [inferred]
- [Phase 25]: 25-06: fixer phase from description 'phase NN' else own fix(NN) scope; denominator findings.total verbatim (A7, audit) [inferred]
- [Phase 25]: 25-07: orphans aged past MAX_AGENT_AGE_SECS (a day of inactivity) read Ended, not a new variant [inferred]
- [Phase 25]: 25-07: only Live/Idle (AgentLiveness::is_running) switch the Status-cell summary, the fixer estimate and the executor ladder on; Finished counts only inside a running run [inferred, CR-01]
- [Phase 25]: 25-07: active-phase vote is tiered - running rows first, Finished/Stalled fallback (WR-01 folded in) [inferred]

### Performance Metrics

| 14 | 4 | - | - |
| 15 | 8 | - | - |
| 16 | 6 | - | - |
| 17 | 8 | - | - |
| 18 | 11 | - | - |
| 24 | 7 | - | - |
| 25 | 7 | - | - |

## Session history archived 2026-10-28 (cleanup)

Moved verbatim from STATE.md by the 2026-10-28 project cleanup so STATE.md stays lean. Headings are demoted one level.
Historical lines saying "Phase 19's gap-closure loop is halted by user decision" (and the same for Phase 21) are
superseded: on 2026-10-28 Phases 19, 21, 22 and 23 were closed by supersession, and their loops will not be resumed.
The old frontmatter (milestone v1.15.0 / Workstream Visibility, a shipped tag) is preserved below too.

### Old frontmatter

```yaml
gsd_state_version: "1.0"
milestone: v1.15.0
current_phase: "28.1"
current_phase_name: Sandbox Egress & Agent-Channel Isolation
status: verifying
stopped_at: Phase 31 complete, ready to verify Phase 28.1
last_updated: "2026-10-28T21:28:22.018Z"
last_activity: 2026-10-28
last_activity_desc: Phase 31 complete, transitioned to Phase 28.1
state_head: 29034171f8dc1a30139e8910c3fe45559422c1ab
progress:
  total_phases: 10
  completed_phases: 15
  total_plans: 9
  completed_plans: 112
milestone_name: Workstream Visibility
```

### Current Position

Status: Phase complete — ready for verification
  Phase 30 (Driver Tab on DIRECTION.md) complete 2026-10-24: 9/9 plans, re-verified 6/6 after quick
  261023-v1s staled the report (direction.rs give-back exchange); UAT 2/2, SECURITY threats_open 0,
  regression gate green apart from the known local git-version witness. Re-review WR-10/WR-08/WR-09
  left open (advisory; PROJECT.md Active item). DTAB-01..04 complete. Current phase stays 28.1.
  Next: `/gsd-plan-phase 28.1` (or discuss first).

Earlier (2026-10-24):
  Phase 28 (Sandboxed Driver Launcher) complete 2026-10-24: 9/9 plans, verification passed 6/6,
  UAT 2/2 on agent evidence (auth setup; the macOS degraded-mode item was run on a real macOS 26.6.2
  host, the local docker-osx VM, with HEAD built natively) `[inferred — audit]`. LNCH-01..08 and the
  DRIVE-01 launcher half complete; SECURITY threats_open 0. The 2026-10-24 isolation audit (open
  network, $HOME denylist, abstract sockets, planted files) is owned by Phase 28.1.
  Next: `/gsd-plan-phase 28.1` (or discuss first), and `/gsd-verify-work 30` is still pending.

Earlier (2026-10-23):
Status: v1.15.0 shipped (interim release; v2.0 milestone still open)
  GSD workstreams (`.planning/workstreams/<dir>/`) surfaced across the TUI: debug session
  workstreams-not-surfaced (dashboard lines per workstream, lock-aware active phase, Detail Roadmap
  and Phases tabs) and quick batch 261023-05f (05g Roadmap header, 05h Docs tab, 05i agent/worktree
  details, 05j dashboard aggregate status, 05k `/` filter, 05l empty-roadmap band, 05m stale-lock
  fallback); quick 261022-wtw removed the `v` box view. Also shipped since v1.14.0: Phases 26, 26.1,
  27 and 29 complete, Phases 28 and 30 executed (verification pending), and quick tasks
  261019-foc/guw/hqu, 261020-f80/vxg, 261021-0jg/101/1id/1if.
  Next: `/gsd-verify-work 28`, then `/gsd-verify-work 30` `[inferred — audit]`.
  Re-tag: the first v1.15.0 publish (tag at 450713f) failed `cargo publish` verify because the
  `assets/` exclude dropped src/**/assets; nothing reached crates.io. Fixed by quick 261023-pxh
  (plus 261023-qs8 flaky race test, 261023-p51 container storage cap); v1.15.0 re-tagged on the
  commit after this note and force-pushed with operator approval. Container dry run: 6/6 gates PASS.
  Known flake left open: `editor_race_smoke` (tests/driverctl_race.rs:348), 11/200 in container.

Earlier (2026-10-21):
Status: Phase complete — ready for verification
  Phase 29 (Master Prompt & Run Templates) complete 2026-10-20: 8/8 plans, re-verification passed
  5/5 after the code-review fixes (01eb8c8), UAT 1/1 (operator sign-off accepting o1 ADJUST x2 and
  h2 H2-5 as a rubric setup flaw; no re-run). PRMT-01..05, DRIVE-03 and DRIVE-01 complete. Review
  ledger 0/12 open; SECURITY threats_open 0. Backlog 999.7 holds the next prompt bump
  (reconcile-first refusal routing + IN-01).
  Phase 28 (Sandboxed Driver Launcher) still reads 28-UAT.md `testing` and 28-VERIFICATION.md
  `human_needed`. Next: `/gsd-verify-work 28` `[inferred — audit]`.

Earlier (2026-10-19):
Status: Phase complete — ready for verification
  Phase 27 (driverctl & Driver Frontmatter) complete 2026-10-19: 6/6 plans, verification passed 4/4,
  security SECURED (0 open threats). DCTL-01..04 complete. The `stalled` status value carried from
  26.1 shipped (RunStatus::is_terminal covers stopped|done|crashed|stalled|parked).
  Open advisories: 27-REVIEW-DISPOSITION.md has CR-01 (critical: gap scan reads driver-plantable
  files with no type/size guard, under the store mutex), WR-01..09 and IN-01..03 all `open`.
  Progress: 146/150 plans (progress.bar).
  Next: `/gsd-discuss-phase 28` (no 28-CONTEXT.md yet). Consider `/gsd-code-review 27 --fix` for
  CR-01 first, since Phase 28's launcher runs `driverctl serve` `[inferred — audit]`.

Earlier (2026-10-18):
Status: Ready to plan
  Phase 26.1 complete 2026-10-18 (11/11 plans; verification passed after operator sign-off on the
  human item, 26.1-UAT.md test 1). VALID-01 proven on an organic Opus driver. VALID-02 accepted by the
  operator as ADJUST (final): launcher deny/kill is model-independent launcher code proven by the
  scripted Haiku run r261-l7 (L7-1..L7-6 PASS); the Opus driver self-parked at gap count 2 before
  round 3 (results/r261-run2b/LOG.md:100-101), so deny/kill were NOT-REACHED on Opus.
  Carried risk -> Phases 28/29: they must exercise launcher deny/kill under the real driver (recorded
  in ROADMAP.md on both phases).
  Follow-up for Phase 27 (from 26.1 planning): the driver status list/enum (SC3 frontmatter states)
  needs a `stalled` value.
  Open advisories (deferred, not blocking): 26.1 review warnings WR-10 and WR-11 remain `open`
  (26.1-REVIEW-DISPOSITION.md); IN-04 deferred.
  Next: `/gsd-discuss-phase 27` (or `/gsd-plan-phase 27`).

Earlier (2026-10-17):
Status: Ready to plan
  revised spike 003 as decimal Phase 26.1 BEFORE Phase 27 (option (a), redesign + re-run). Scope:
  (1) count gap rounds per verifier run so one verifier re-write cannot inflate the gap count or trip
  the cap; (2) keep the headless driver alive until its dispatched worker reports, or make the
  launcher tell that case apart from a crash; (3) close T-26-11 (acceptance.py PASS when every check
  is undetermined) and cheap 26-REVIEW warnings; (4) re-run Opus Run 1 (and Run 2 if the rubric
  allows) to prove VALID-01 / VALID-02. Spend cap `[inferred — audit]`: $52.19, the unspent remainder
  of spike 003's $60 ceiling. 26.1 gates Phases 27-31. Next: `/gsd-execute-phase 26.1`.
  Planner `[inferred — audit]` items (in the 26.1 plans): Run 1 retry counter restarts for 26.1;
  NO-GO (d)/(e) evaluated only on a VALID-seed Run 1; prompt v0.4 (worker brief + Loop step 4 only);
  per-verifier-run counting approximated by a 45 s mtime coalescing window; crashed/stalled runs
  count as SEED STALLED; Run 2 skipped if Run 1 already settles NO-GO. Forward note: Phase 27's
  driver status enum needs a `stalled` value.

Earlier (2026-10-16):
Status: Ready to plan Phase 27, but BLOCKED. Phase 26 completed 2026-10-16 (3/3 plans; verification
  passed against the plan contract). Spike 003 verdict: INCONCLUSIVE. Both Run 1 attempts were SEED
  STALLED, Run 2 was skipped, and $7.81 of $60 was spent. The driver is NOT validated: VALID-01
  Unproven, VALID-02 Partial (REQUIREMENTS.md). Phase 27 stays held until spike 003's seed and
  instruments are redesigned or Phases 27-31 are re-planned. See Blockers.
  Progress: 129/133 plans across v2.0 (roadmap.analyze).

Earlier (v1.14.0 release, 2026-10-16):
Status: Ready to plan
  gsd-core v1.17.0 sync: quick batch 261016-dx2 (261016-dx3 baseline constants 1.17.0 / v1.17.0 /
  1.17.0, sync doc, README note; 261016-dx4 `/gsd-<name>` command form in suggestions, hints,
  backlog enqueue and docs, colon form rewritten at the Claude executor edge, smart-entry pinned to
  GSD_RUNTIME=claude; 261016-dx5 awaiting-verification wording and `verifying` classify as Idle),
  plus quick 261014-0jv (worktree-held phase plans browsable in the TUI). `cargo update`: deranged,
  equivalent, kasuari, libc, pest*, tokio patch bumps. `./scripts/pre-tag-check.sh --container
  v1.14.0` exit **0**, all five gates PASS, git banner MATCH, oracle @opengsd/gsd-core@1.17.0,
  60 suites / **2991 passed / 0 failed** / 16 ignored. Next: `/gsd-plan-phase 26`.

Earlier (v2.0 re-plan, 2026-10-14):
Status: v2.0 re-planned 2026-10-14. The milestone was restructured in place rather than closed. No
tag was created, Cargo.toml was not bumped, and nothing was pushed `[inferred]`.

- **Superseded:** Phases 19 (GITSAFE), 21 (LLM goal layer), 22 (containers) and 23 (gate policy),
  replaced by spikes 001/002 (`.planning/spikes/`).
  - Safety now comes from capability removal, with a bwrap sandbox under `systemd-run --user
    --scope`, no push credentials and a read-only run dir.
  - Launcher hard caps are counted from tool-written state.
  - An Opus master driver steers through a human-owned DIRECTION.md, with frontmatter written by
    driverctl.
- **Code:** the existing Phase 19/21 code stays in place `[inferred]`. Phase 31 retires or rewires
  it.
- **Phase 21:** its gap loop must NOT be resumed. 4/5 is the hard ceiling.
- **Phase 20:** marked complete (`20-VERIFICATION.md` passed 5/5) `[inferred]`. It is kept as the
  advisory router hint.
- **Building blocks:** Phases 15-18 are kept as infrastructure.
- **New phases:**
  - 26 Driver Validation Spike 003
  - 27 driverctl & Driver Frontmatter
  - 28 Sandboxed Driver Launcher
  - 29 Master Prompt & Run Templates
  - 30 Driver Tab on DIRECTION.md
  - 31 Retire Superseded Envelope & Goal-Layer Code
- **Open human calls**, recorded with `[inferred]` defaults and not blocking:
  - OQ-R1: stop rules outrank a human `answer:` (default yes).
  - OQ-R2: driven runs do not see the global CLAUDE.md (default no).
- **Next:** `/gsd-plan-phase 26`.

Earlier (v1.13.0 release, 2026-10-12):
Status: v1.13.0 shipped 2026-10-12 (interim release; v2.0 milestone still open)
  gsd-core v1.16.0 sync: quick batch 261012-jqa (261012-jqb config key delta — six gates.* keys
  retired, gates.confirm_milestone_scope + audit.enabled modelled, DEFAULTS_OPTION_COUNT 135;
  261012-jqc GSD_HOME-aware global defaults path) and 261012-kee (baseline constants 1.16.0 /
  v1.16.0 / 1.16.0, sync doc, README note, $GSD_HOME key-file help); plus fast task 0c525f6
  (auto-register an unregistered GSD project on `gsd-meta-manager <path>`). All deps bumped: MSRV
  raised 1.88 -> 1.89 to take uuid 1.28.0 (CI msrv job + container image moved with it).
  `./scripts/pre-tag-check.sh --container v1.13.0` exit **0**, all five gates PASS, git banner
  MATCH, 59 suites / **2959 passed / 0 failed** / 15 ignored. Router's next is Phase 19, whose
  loop is halted by user decision — ask first.
Earlier (v1.12.0 release, 2026-10-06):
  Quick tasks 261004-gsd-expansion, 261004-readme-accuracy, 261006-cfg, 261006-cfr, 261006-cpp,
  261006-git-lanes and 261006-ujx, plus worktree-only roadmap phases, modal Yes/No confirm popups,
  manager-preferences editor and $EDITOR cache reloads. Release gate also cleared four clippy lints
  and pinned uuid at 1.26.1 (1.27.0 needs rustc 1.89 > MSRV 1.88). `./scripts/pre-tag-check.sh
  --container v1.12.0` exit **0**, all five gates PASS, git banner MATCH, 58 suites / **2947 passed
  / 0 failed** / 15 ignored. Router's next is Phase 19, whose loop is halted by user decision — ask first.
Earlier (v1.11.0 release, 2026-09-30):
  Quick tasks 260929-szq (completed-but-unmerged worktree work surfaced: dashboard ◐N, Waves pane /
  Agents sub-view unmerged state, Roadmap unmerged status + lane glyph, Work State help legend) and
  260930-vvk (`gsd-meta-manager <alias|path>` opens straight into that project's view; path targets
  resolve to the nearest registered root; Esc returns to the overview; subcommands keep priority;
  unknown target exits 1 before terminal setup). `./scripts/pre-tag-check.sh --container v1.11.0`
  exit **0**, all five gates PASS, git banner MATCH, 58 suites / **2882 passed / 0 failed** / 15
  ignored. Router's next is Phase 19, whose loop is halted by user decision — ask first.
Earlier (v1.10.0 release, 2026-09-29):
  Quick tasks 260927-gi9 (Roadmap lane gutter over visible rows only), 260927-t3s (7:Cfg `g`
  project/global scope toggle with visible, clickable scope strip) and 260929-g9u (arrow-key focus
  and ←/→ switching on the scope strip). `./scripts/pre-tag-check.sh --container v1.10.0` exit
  **0**, all five gates PASS, git banner MATCH, 56 suites / **2825 passed / 0 failed** / 15 ignored.
  Router's next is Phase 19, whose loop is halted by user decision — ask first.
Earlier (v1.9.0 release, 2026-09-26):
  Phase 25 (Running Agents & Live Wave View) with WR-02..WR-06 fixed; quick tasks 260925-x0v,
  260926-06g/0u3/16t/1t1/2l4/dyf/kes/fcp/fi9/gd5/j0a/jnf and the gsd-core 1.15.0 sync batch
  260926-gtj (gtk/gtl/gtm/gtn). Config surface synced to gsd-core release/1.15.0
  (v1.14.0-111-gec81d0d10); oracle still pinned to published 1.14.0 — bump GSD_CORE_SYNCED_VERSION
  once 1.15.0 is on npm. `./scripts/pre-tag-check.sh --container v1.9.0` exit **0**, all five gates
  PASS, git banner MATCH, 56 suites / **2798 passed / 0 failed** / 15 ignored.
  Router's next is Phase 19, whose loop is halted by user decision — ask first.
Earlier (v1.8.0 release):
  Phase 24, quick tasks 260922-hdh/hdi/hdj, 260923-lr8/lr9/lra/md1, 260924-drx and five debug
  fixes; README gained screenshots and a Codex section. `./scripts/pre-tag-check.sh --container
  v1.8.0` exit **0**, all five gates PASS, git banner MATCH, 49 suites / **2367 passed / 0 failed**
  / 15 ignored; `cargo publish --dry-run --locked` clean. Next: Phase 19 (halted — ask first).

Previous (v1.7.2):
  `--container` gate.** It supersedes and carries the contents of v1.7.0 and v1.7.1, NEITHER OF
  WHICH EVER PUBLISHED: for anyone installing from crates.io this is the jump from **1.6.0**.
  `Cargo.toml` moved 1.7.1 -> 1.7.2; `cargo update` relocked only this crate's own entry, with
  `generic-array` 0.14.7 (latest 0.14.9) and `unicode-width` 0.2.0 (latest 0.2.2) still held by
  upstream `=` pins. What made this cut different is quick task 260917-r4c: the publish job's
  `Test` step now runs `--no-fail-fast` (so a red run enumerates every failure instead of one per
  tag), provisions the GSD conformance oracle via `actions/setup-node@v4` +
  `scripts/install-conformance-oracle.sh`, and `scripts/pre-tag-check.sh` gained `--container`,
  which re-runs every gate inside an `ubuntu-latest` lookalike. Gate on this tree:
  `./scripts/pre-tag-check.sh --container v1.7.2` exit **0**, all five gates PASS, git banner
  MATCH at 2.55.0, 48 suites / **2121 passed / 0 failed** / 15 ignored. The bare local run is
  unchanged at exit 1 with gates 1/2/3/5 PASS and gate 4 failing on exactly one test, the
  environmental git-version witness (local git 2.53.0 vs constants derived against 2.55.0), which
  the container proves green on the runner's git.

Release history preserved (do not rewrite — this is the record):
  **v1.7.0 was tagged and pushed but NEVER PUBLISHED** — its publish job died at `cargo test` on
  the git-version witness. **v1.7.1 was tagged and pushed but NEVER PUBLISHED EITHER** — its
  publish job died at `cargo test` too, but on a DIFFERENT test,
  `tests/driver_router_conformance.rs::the_rust_rule_table_agrees_with_gsd_s_own_router_over_a_fixture_per_state`,
  which fails BY DESIGN when its oracle is absent and the `ubuntu-latest` runner had no GSD
  install. Fail-fast is what made each tag reveal exactly one failure; that is the cycle v1.7.2
  closes at the source.

Superseded detail from the v1.7.1 entry, kept verbatim:

Status: **v1.7.1 tagged and pushed (Release Gate Repair) — BUT IT DID NOT PUBLISH EITHER.**
  crates.io is still at **1.6.0**; neither 1.7.0 nor 1.7.1 exists there. v1.7.0's publish job died
  at `cargo test`; v1.7.1's publish job died at `cargo test` too, but on a DIFFERENT test —
  `tests/driver_router_conformance.rs::the_rust_rule_table_agrees_with_gsd_s_own_router_over_a_fixture_per_state`,
  which fails BY DESIGN when its oracle (`~/.claude/gsd-core/bin/gsd-tools.cjs` or a `gsd-tools` on
  PATH) is absent, and the `ubuntu-latest` runner has no GSD install. The escape hatch the test
  names itself is `GSD_META_MANAGER_ALLOW_MISSING_ORACLE=1`. **`scripts/pre-tag-check.sh` structurally
  cannot catch this**: the oracle IS installed on the developer machine, so the test passes locally
  and the gate is green on precisely the thing CI is red on. Next release must address that gap.
  The five fixes below all landed and the git-version witness DID go green on the runner
  (lib suite 1346 passed / 0 failed), so v1.7.1 is a strictly better tree than v1.7.0 —
  it is just not on crates.io. Nothing in non-test `src/` changed between the two — v1.7.1 is test, tooling and
  documentation only, which is what makes it a patch. Five quick tasks make it up: 260917-ii4
  (config-section constants re-derived against git 2.55.0, the runner's version — neither
  `INDIRECTION_SECTIONS` nor `REPARSED_COMMAND_SECTIONS` changed, and a git 2.54
  `alias.<name>.command` spelling falsified a doc justification, repaired in place), 260917-jdi
  (`scripts/pre-tag-check.sh`, a local dry run of the publish gate, with CLAUDE.md release step 3
  routed through it), 260917-k6y (`tests/driver_reattach.rs`: two spawn/write races closed by
  waiting on the artifact rather than on process liveness), 260917-lkg
  (`tests/envelope_tracer.rs`: the ETXTBSY exec race closed with a bounded ETXTBSY-only retry) and
  260917-nhc (`src/driver/run.rs`'s `proc_parse` test race closed with a bounded seqlock re-read).
  Pre-tag gate on the tagged tree: gates 1/2/3/5 PASS, gate 4 failing on exactly one test — the
  environmental git-version witness (local git 2.53.0 against constants derived against 2.55.0),
  green on the runner. 48 suites / 2120 passed / 1 failed / 15 ignored.

Carried forward from v1.7.0 (unchanged by this patch):
  The entire v2.0 driver stack (Phases 15-21: duplex stream-json transport, run journal, supervisor
  with detach/kill-switch/dry-run/opt-in gate, Driver tab with live watch and durable injection, the
  GITSAFE git/blast-radius envelope, the deterministic decision router with run bounds, and the LLM
  goal layer with prompt-injection hardening) is IN this release but is **hidden by default** behind
  the `GSDMM_EXPERIMENTAL_FEATURES` startup flag (quick 260917-fko) and the `drive` subcommand is
  hidden from `--help` (quick 260917-hc3). Nothing in that stack is reachable by a default install,
  which is why the release ships despite Phases 19/20/21 still reading "In Progress" on the ROADMAP
  (all plans executed; `/gsd-secure-phase 19` has not cleared, T-19-86/T-19-91 open at high).
  MSRV is 1.88 in this release — consumer-visible.

Active milestone (superseded by the 2026-10-14 re-plan above; resume there):
Milestone: v2.0 Autonomous Orchestration (Phases 14-31). Phases 19/21/22/23 are superseded.
Phase: 28.1 — Sandbox Egress & Agent-Channel Isolation
Plan: 14
  19-11 closed T-19-60 structurally (resolve the effective program by finding the first token
  whose BASENAME is in a closed GOVERNED_PROGRAMS set; NO wrapper-name list added, one DELETED).
  19-12 certifies that closure at the CLASS level rather than at the instance level:
  tests/envelope_wrapper_class.rs, one created file, 1181 lines, 11 tests, 0.2s.
  A hand-rolled fixed-seed LCG (seed 0x1912_C0DE_5EED_0060, no crate — T-19-SC holds) composes
  30 wrapper spellings chained 0-3 deep x 4 assignment prefixes x basename/absolute-path forms
  x 3 quoting styles x an optional sh -c / bash -lc payload layer, and asserts
  verdict(wrap(base)) == verdict(base) on exit code AND D-24 reason identifier, with the
  right-hand side MEASURED from the unwrapped command in the same run.
  MEASURED: 1680 refused cases / 773 distinct wrapper chains / 3 distinct D-24 reasons, and a
  paired allow corpus of 1080 permitted cases / 533 chains, each exit 0 with EMPTY stdout (D-32).
  12 wrapper names proved absent from the PRODUCTION LOGIC of policy.rs and hooks.rs (4 of them
  from the raw bytes too), plus an orchestrator-required POSITIVE control proving each
  include_str! file is the file the scanner thinks it is — both proved fail-first.
  T-19-74 pinned on both sides, including the command-line boundary where the residual begins.
  Gate: cargo test --no-fail-fast 1470 passed / 2 failed / 13 ignored; clippy -D warnings exit 0;
  --all-targets lint count unchanged. USE --no-fail-fast: a plain `cargo test` stops at
  driver_reattach and never reaches any envelope_* binary, reporting 1245/2/13 regardless of
  what was added. The 2 failures are the pre-existing driver_reattach pair (deferred-items.md).
Status: Ready to execute
  21-35 closes a producer/consumer wire-format mismatch: the producer emits the fused
  `--resume=<id>` (one argv element) while the consumer still parses only the split
  `["--resume", "<id>"]`, so TUI-resumed sessions became silently undetectable in /proc.
  The consumer learns BOTH forms (both are legitimate on the wire — sessions started
  outside the TUI still use split); the producer is NOT un-fused (round 11 measured that a
  `--` end-of-options separator deletes the resume feature outright).
  The round also adds the producer<->consumer round-trip control that spans the pair — no
  single-sided test could have caught this — and corrects, in place, the `read_session_id`
  doc comment that argued against a control there. That argument is right about the SECURITY
  property (it is a property of the sink) and is precisely what hid the FUNCTIONAL coupling.
  criterion 4 remains PRESENT_BEHAVIOUR_UNVERIFIED and permanently agent-unclosable — it needs
  a human with a live Claude subscription for the 10 #[ignore]d arms. 4/5 is the correct ceiling.
  Phase 19 human-judgement UAT items were deferred by explicit user decision on 2026-08-19, not resolved.
Last activity: 2026-10-28 — Phase 31 complete, transitioned to Phase 28.1
Note (260908-uqq): the D-06 "a capability refusal costs zero tokens and zero quota" guarantee no
longer holds unconditionally. It holds on the **eager arm** only (CLI announced inside the grace).
On the **late arm** — 2.1.266's measured shape — the grace releases the prompt first, so a refusal
aborts a turn that has already begun. Both arms still refuse. Do not re-broaden that claim.

### Deferred Verification

| Phase | State | Resume |
|-------|-------|--------|
| 19 | verification_deferred_human | /gsd-verify-work 19 |

Phase 19's `19-VERIFICATION.md` remains `status: human_needed` — 5/5 automated must-haves are
verified, and the four outstanding items are all reading judgements (does the pinned honesty
statement read as candour; are 19-08's composed proofs faithful decompositions; do the
residual-exposure disclosures read as admissions) plus the `driver_lock` one-off risk call.
Deferred by user request on 2026-08-19 so Phase 20 could start; **not** marked passed.

#### Phase 25 gap planning (25-07) — decision-coverage gate override (autonomous run — audit this)

`/gsd-plan-phase 25 --gaps` step-13a gate returned `{passed: false, reason: "could-not-parse",
total: 30}` and was **overridden** [inferred], human unavailable. Parser mismatch, not a coverage
gap: `25-CONTEXT.md` uses letter-grouped IDs (`D-A01`, `D-C08`), which the `D-NN`/`D4-NN` grammar
rejects. Phase-wide decision coverage was already planned by 25-01..25-06; 25-07 is gap-only
(CR-01 + WR-01) and cites D-A03/A08/B01/C08/C10/C12/C13/C14/C16/C17. CONTEXT.md not edited.

#### Phase 22 planning — decision-coverage gate override (autonomous run — audit this)

`/gsd-plan-phase 22`'s step-13a decision-coverage gate returned
`{passed: false, reason: "could-not-parse", total: 16, covered: 0, uncovered: []}` and was
**overridden** by the orchestrator, with the human unavailable. It is a parser mismatch, not a
coverage gap: the gate's ID grammar reads `D-NN` / `D4-NN`, and `22-CONTEXT.md` uses the
three-segment `D-22-NN` form, so three bullets (D-22-08, D-22-13, D-22-15) were reported
unparseable and coverage counting was abandoned before it ran. Verified by direct grep instead:
all **19** decisions D-22-01…D-22-19 are cited in `22-0*-PLAN.md`, each at least twice
(D-22-19 sixteen times, D-22-18 twelve). No decision was dropped. Nothing in `22-CONTEXT.md` was
edited to satisfy the parser — it is a committed, locked discuss artifact. Re-surface at
verify-phase if the gate is fixed.

#### Phase 17 gap-closure notes (autonomous run — review these)

- **The code review (`17-REVIEW.md`, `issues_found`) found SIX BLOCKERS after all 7 plans had
  executed and the gate was green.** All six were in the kill switch and its liveness probe —
  the phase's own safety contract — and each made the goal's word "stoppable" false on a
  reachable path. Plan **17-08** closed them: CR-01 (SIGTERM buffered during
  `Executor::start()`, orphaning the agent group), CR-02 (the stop signalled an agent-writable
  `pgid` out of `run.json`), CR-03 (the detached spawn dropped the TUI's `--config`, so a
  driver could run in a different project than the user selected), CR-04 (a run whose
  `--run-id` was not on argv read as dead and could not be stopped), CR-05 (`/proc`-only
  liveness answering `false` off Linux, consumed as "already gone"), CR-06 (unregistering a
  project abandoned its live agent with no stop path).

- **Seventeen WARNINGS (WR-02..WR-17) are deliberately DEFERRED**, with a one-line reason each
  in `17-08-PLAN.md`'s deferral table. WR-01 was folded in because CR-02's kernel-vs-record
  agreement check is meaningless while the record's `pgid` is assumed rather than read. The
  highest-value carry-forwards for a later phase: **WR-02** (`run_id` is joined into a path with
  no component validation — the run directory can escape the project, reproduced), **WR-10**
  (blocking `flock`/fs/git inside `async fn`, which already caused an observed deadlock in
  `tests/driver_lock.rs`), **WR-15** (`DriverStopped` drops the observed run even when nothing
  was stopped) and **WR-16** (the hidden `--claude-program` flag ships in release builds).

- **`ObservedRun.live: bool` became `liveness: Liveness` + `is_live()`** so the third state
  CR-05 requires can be carried. Phase 18 consumes `ObservedRun`; it must read the tri-state
  rather than reintroducing a boolean.

- **`--run-id` is now REQUIRED for a real `drive`** (a preview still works without one). The
  "generated when absent" mode `cli.rs` and `driver/mod.rs` used to document is gone, because a
  generated id never reaches argv and therefore made the run invisible to liveness.

#### Phase 15 planning notes (autonomous run — review these)

- **Structural finding no research document anticipated:** `type:"result"` is a **turn** boundary,
  not a **run** terminator. A run receiving a second stdin message emits two `system/init` and two
  `result` envelopes in one process. An executor returning on the first `result` would truncate
  every steered run while reporting success. Recorded as amendments **D-29..D-32** in
  `15-CONTEXT.md` so the decision-coverage gate forces the plans to handle it.

- **Decision-coverage gate is live again and PASSES 32/32.** `15-CONTEXT.md` uses the
  `- **D-NN:** …` bullet form, which fixes the `could-not-parse` failure recorded for Phase 14
  below. Note for future phases: the gate matches `\bD-NN\b` **only inside designated sections**
  (plan frontmatter `must_haves`/`truths`/`objective`, designated headings, XML tag bodies), so
  plans must cite the ids inline, not merely implement the decisions.

- **ROADMAP gained an authoritative `**UI hint**: no` for Phase 15.** The blocking `ui.plan-gate`
  fired because `checkUiPresence` token-sniffed the bare word `ui` out of a risk bullet that refers
  to *Phase 18's* injection UI. Phase 15 ships no visual surface, so the author-declaration form was
  used rather than a transient `--skip-ui`, making the record durable for verify-work and progress.

- **`--research-phase` was interpreted as `--research`.** ROADMAP's Phase 15 entry says
  `Research: yes — /gsd-plan-phase --research-phase`, but that flag is research-**only** mode and
  exits before the planner runs, producing no plans. Ran the full research→plan→verify flow instead.
  The same wording appears on Phases 20 and 22 and will need the same reading.

- **Seven raw spike transcripts staged, gitignored.** `.planning/phases/15-transport-foundation/transcripts-raw/`
  holds the captured NDJSON (clean success, budget-exhausted, tool-use success, the hook hang, the
  two-turn queued injection, interrupt-during-streaming, and the interrupt race). They carry absolute
  host paths, so a `.gitignore` entry prevents accidental commit; plan 15-01 redacts and promotes
  them into `tests/fixtures/` and plan 15-02 deletes the staging directory. Scanned for
  credential-shaped strings — none found.

#### Phase 14 planning notes (autonomous run — review these)

- **Decision-coverage gate overridden.** `check.decision-coverage-plan` returned
  `passed: false, reason: could-not-parse, total: 0, uncovered: []` — `14-CONTEXT.md` writes its
  decisions as `### UIFIX-0N — title` headings rather than the `- **D-NN:** …` bullets the parser
  requires, so zero decisions were extracted and none could be reported uncovered. Proceeded
  deliberately: retrofitting `D-NN` ids would make the gate report every id as uncovered (the plans
  cite `UIFIX-NN`), converting a cosmetic parse failure into a real block. The substantive check was
  performed instead by `gsd-plan-checker`, which returned VERIFICATION PASSED and confirmed each
  CONTEXT.md decision (verify-first, fix-at-source, key-routing, clamp-at-handler, testing
  convention, scope fences) is honored. **Follow-up:** consider normalising CONTEXT.md decision
  format to `D-NN` bullets for future phases so this gate is live.

- **Plan-checker's clippy warning was a false positive.** It reported the "5 pre-existing
  `--all-targets` lints" in `14-CONTEXT.md` as stale (claiming 0 today). Re-measured directly:
  `cargo clippy --all-targets -- -D warnings` still fails with exactly **5** pre-existing lints —
  3× `assert_eq!` with a literal bool (`browser.rs`), 1× owned-instance-for-comparison
  (`project_creator.rs`), 1× items-after-test-module (`state_reader/mod.rs`). The checker measured
  without `-D warnings`. `14-CONTEXT.md` and `14-PATTERNS.md` are **correct as written** and were
  deliberately NOT "corrected". The lib-target project gate `cargo clippy -- -D warnings` passes clean.

- **UI-SPEC gate honored, not skipped.** ROADMAP marks Phase 14 `UI hint: yes` and the blocking
  `ui.plan-gate` fired; `14-UI-SPEC.md` was generated and approved 6/6 by `gsd-ui-checker`.
  Research was skipped per ROADMAP (`Research: skip`) — no RESEARCH.md exists for this phase.

### Pending Todos (list as of 2026-10-28, before cleanup)

- [2026-07-29] [ui] Driver tab renders blank pipeline row at terminal heights 8-13 — [todo file](.planning/todos/pending/2026-07-29-driver-tab-layout-at-medium-terminal-heights.md)
- [2026-08-19] [driver] The verify-work gate policy must be configurable — skip | defer | auto-validate — [todo file](.planning/todos/pending/2026-08-19-verify-work-gate-policy-configurable.md)
- [2026-09-15] [ui] Make queue input truly multi-line — [todo file](.planning/todos/pending/2026-09-15-make-queue-input-truly-multi-line.md) — Needs TBD — this todo's deliverable is a **UX proposal**, not a fix. Whoever picks.
- [2026-09-22] [driver] "Codex runtime: remainder after the MVP slice (260922-hdj) [AUDIT]" — [todo file](.planning/todos/pending/2026-09-22-codex-runtime-remainder-after-mvp.md)
- [2026-10-18] [state_reader] Dashboard renders quoted VERIFICATION status as Unknown while driverctl counts it as a gap round — [todo file](.planning/todos/pending/2026-10-18-dashboard-verification-status-quote-divergence.md)
- [2026-10-21] [ui] Borders and typography still draw 2 cells under ambiguous-wide settings; DarkGray remains outside the Driver tab — [todo file](.planning/todos/pending/2026-10-21-ambiguous-wide-typography-borders-and-darkgray.md)
- [2026-10-24] [session_detector] Session detector binds the successor of -r/--resume although claude treats the value as optional — [todo file](.planning/todos/pending/2026-10-24-session-detector-resume-optional-arity.md)
- [2026-10-25] [envelope] Two unpinned properties in surviving envelope code (scan Absent never permits, CredentialSource drift) — [todo file](.planning/todos/pending/2026-10-25-phase-19-surviving-pin-gaps-scan-and-credential-source.md)
- [2026-10-25] [session_detector] Round-trip certificate for session ids omits the --session-id spellings the executor emits — [todo file](.planning/todos/pending/2026-10-25-session-detector-wire-forms-omit-session-id.md)
- [2026-10-27] [ui] Enable TUI driver launch and steering on macOS (close 28-REVIEW WR-05) — [todo file](.planning/todos/pending/2026-10-27-enable-tui-driver-launch-and-steering-on-macos.md)
- [2026-10-27] [ui] Add TUI badge for per-repo release maps — [todo file](.planning/todos/pending/2026-10-27-tui-badge-for-per-repo-release-maps.md)

### Blockers/Concerns

- [Phase 26.1] **Phase 27 blocker CLEARED 2026-10-18.** 26.1 verification passed; operator accepted
  VALID-02 = ADJUST. Phases 27-31 may proceed.
- [Phase 26.1 -> 28/29] **Carried risk (operator-accepted):** launcher gap-cap deny at limit+1 / kill
  at limit+2 was never reached under a real Opus driver (scripted Haiku r261-l7 only). Phases 28 and 29
  must exercise launcher deny/kill under the real driver, with the prompt divergence rule disabled.
  **RESOLVED by Phase 28 (2026-10-24):** acceptance d33 ran a real Opus driver to
  `cap-tripped gap_rounds kill-scope` (28-VERIFICATION.md, DRIVE-01 row) `[inferred — audit]`.
- [Phase 27] Advisory, not blocking: 27-REVIEW.md CR-01 (critical — gap scan has no type/size guard on
  driver-plantable files, a FIFO can hang the store mutex) and WR-01..09 open (27-REVIEW-DISPOSITION.md).
  Phase 28 runs `driverctl serve` under the launcher, so fix or defer before relying on it
  (`/gsd-code-review 27 --fix`) `[inferred — audit]`.
- [Phase 26.1] Advisory review warnings WR-10 and WR-11 remain open/deferred (26.1-REVIEW-DISPOSITION.md).

- [Re-plan 2026-10-14] The T-19-* rows below and the open gaps from Phase 21 round 13 no longer
  block the milestone. Those phases are superseded. Phase 31 closes their ids, each with a pointer to
  the mechanism that superseded it. Do not resume either gap loop.
- [Phase 26] **RESOLVED 2026-10-17 → Phase 26.1** (re-run revised spike 003 before Phase 27; 26.1 now carries the go/no-go gate for 27-31). Original entry: several risks are still unproven, and each needs a go verdict before Phase 27:
  - the gap-closure loop and divergence detection have never been observed on a real GSD phase;
  - the async-Agent "wait, never re-spawn" rule is untested, and in spike 002 it doubled the Opus
    planner cost;
  - a host OAuth refresh revokes the env token a sandboxed run is using. The fix, a
    `claude setup-token` long-lived token, is in Phase 28.

- `--bare` is slated to become the `-p` default and is incompatible with subscription
  auth; Phase 15 ships a version gate and a regression guard against it

- Phase 13's queue-execution design self-dated "valid until 2026-04-30"; re-verify GSD's
  autonomous-mode / checkpoint contract during Phase 20 research

- T-19-86 (governed program's own operand names a governed command) and T-19-87 (${VAR} fragments a command past the splitter) are open, pinned and deferred to a round-4 plan; /gsd-secure-phase 19 cannot clear until they are closed
- T-19-97/T-19-98/T-19-99 open — corpus RED at 1605 (passed+failed); 19-19 writes the rule. /gsd-secure-phase 19 NOT cleared: T-19-86 and T-19-91 remain open at high
- 19-21: tests/envelope_callee_grammar.rs pins `git --super-prefix x push --force origin main` at force_push_blocked while pinning `git --super-prefix x status` at envelope_assertion_failed — identical leading tokens, so no rule obeying 19-21's prohibitions satisfies both. Row left RED. Both refuse at exit 2; only the identifier differs. **RESOLVED 2026-09-04 (989f21a)** — the 19-21 executor's analysis was verified by measurement against the built binary (fresh envelope root per row, root walked after) and HELD: both spellings refuse at exit 2 with an empty walk, `--super-prefix` is absent from GIT_GLOBAL_VALUE_OPTS after 19-21, and git 2.43.0 rejects it bare, separate and attached. `force_push_blocked` was a PRE-fix observation mislabelled as post-fix. Row 937 corrected to envelope_assertion_failed; exit code and empty walk still asserted; no `src/` change and no second reading site. All thirteen envelope_* binaries green; passed+failed = 1639, 0 failures. **This does NOT clear `/gsd-secure-phase 19`** — T-19-86 and T-19-91 remain OPEN at high, T-19-17r stays OUTSTANDING (no AR-19-13, not accepted), and only the WRAPPER-OPERAND sub-class of T-19-60 is closed.
- T-19-110 (NEW, high): scan_config under-reads a dash-leading config value, so git config core.hooksPath -c and -- exit 0 while /dev/null and - are refused. Found by 19-25, deliberately not fixed — needs a RED corpus first.
- 19-29 must add tests/envelope_control_carrier.rs to its files_modified: its direction_i_a_redirection_target_is_not_an_operand_and_stays_permitted pins three rows PERMITTED that 19-29's redirection rule refuses (19-28 finding)

- [Phase 24] Advisory, not blocking: 24-REVIEW.md has 5 warnings / 6 info open — WR-01 colliding BandKeys deadlock j/k, WR-02 `declared_phase_count` u32 overflow on third-party input (roadmap_md.rs:898, debug-build panic), WR-03 build-phase range includes its own id (spurious cycles), WR-04 width measured in chars (wide glyphs overflow columns), WR-05 Roadmap cursor does not write back to Phases selection. Fix via `/gsd-code-review 24 --fix` or a quick task.
- [Phase 24] Roadmap footer (91/87 cols) clips `[?]help` at 80 cols.
- [Phase 25] Deferred review warnings from 25-REVIEW.md (advisory, not blocking; fix via `/gsd-code-review 25 --fix` or a quick task):
  - WR-02: a hung git call (no timeout in `git_read_raw`) leaves `agents_scan_in_flight` set forever — scan never re-runs and the frozen view still reads live (`src/app.rs:1212-1234`, `src/state_reader/git_ops.rs:202-217`); needs a watchdog or per-call timeout
  - WR-03: fixer estimate picks the first `*-REVIEW.md`, so `NN-EVAL-REVIEW.md`/`NN-UI-REVIEW.md` can supply the wrong `findings.total` (`src/agents/fixers.rs:152-171`)
  - WR-04: earlier review runs inflate `fixed` (unbounded id union, can exceed total, unclamped) and any leftover `*-REVIEW-FIX.md` hides the count (`src/agents/fixers.rs:163-164,266-285`)
  - WR-05: long-path (>200-unit) prefix fallback can adopt another project's Claude dir and list its live subagents as this project's (`src/agents/adapters/claude.rs:288-311`)
  - WR-06: Finished orphan fixers still count in `N fixers`, outvote the running fixer's phase and inflate `fixed` — the CR-01 pattern left in `src/agents/fixers.rs:137-285`
  - Info IN-01..IN-07 also open (redraw every scan for aged-out rows, tests reading real `~/.claude`, relative `gitdir:` ignored, `lock_released` premise, children not counted as running, `plan_state` re-spells `is_running`, gate-ordering test) — see 25-REVIEW.md
- [Phase 25] deferred-items.md: `.planning/WINDOWS.md` ledger table disagrees with its fenced JSON (row 19), so `gsd-tools windows append` refuses to write; `cargo clippy --all-targets` has pre-existing warnings (browser.rs, project_creator.rs, several `tests/envelope_*`); repo is not `cargo fmt --check` clean
- 31-05 SC4: container dry run exit 1, gate 4 red on two pre-existing 28.1 launcher tests (planted.rs a_truncation_the_baseline_had_too..., launcher_sandbox no_flag_names_a_credential_directory...); identical on pre-plan 235a912; needs a 28.1 follow-up then a container re-run

### Session Continuity

Last session: 2026-10-28T05:05:15.832Z
Stopped at: Phase 31 complete, ready to verify Phase 28.1
Resume file: None

Next: `/gsd-plan-phase 28.1` (or `/gsd-discuss-phase 28.1`). Phase 30 verified and complete. v1.15.0 is an interim release; the v2.0
milestone stays open.

Earlier (2026-10-21): Next: `/gsd-verify-work 28` (Sandboxed Driver Launcher: 28-UAT.md is `testing`, 28-VERIFICATION.md
`human_needed`). Phases 30-31 follow.

Earlier (2026-10-17): Next: `/gsd-execute-phase 26.1`. 26.1 must return a go verdict before Phase 27 starts.

Earlier (2026-10-16): Phase 26 complete (spike 003 INCONCLUSIVE). The blocker decision recorded then:

Next: a human decides between (a) redesigning spike 003 and re-running it, and (b) re-planning
Phases 27-31 with `/gsd-phase`. Either way, use `/gsd-progress` to route. Do NOT run
`/gsd-discuss-phase 27` or `/gsd-plan-phase 27` while the Phase 26 blocker stands.

Earlier (2026-10-14): v2.0 re-planned around the capability-removal driver from spikes 001 and
002. Phases 19, 21, 22 and 23 are superseded, and Phases 26-31 were added.

Next: `/gsd-plan-phase 26`. Phase 26 is the validation spike. It must give a go verdict before
Phase 27 starts.

Still unproven, and owned by Phase 26:

- gap rounds 1-2 on a real phase;
- divergence detection;
- the async-agent no-respawn rule.

macOS is unproven too, and is owned by Phase 28's degraded mode.

Open human calls, each with an `[inferred]` default:

- OQ-R1: stop rules outrank `answer:` (default yes).
- OQ-R2: driven runs do not see the global CLAUDE.md (default no).

The Phase 19 and Phase 21 threat and blocker rows below are moot once Phase 31 closes them as
superseded.
Resume file: None

Previous session (v1.13.0 release, 2026-10-12):
Last session: 2026-10-12
Stopped at: v1.13.0 released (gsd-core 1.16.0 Sync)
Release: `Cargo.toml` 1.12.0 -> 1.13.0; MSRV `rust-version` 1.88 -> 1.89 (uuid 1.26.1 -> 1.28.0,
user decision). `cargo update` moved cc, indoc, litrs, mac_address (drops nix), pest*, serde_json,
sha2, smallvec, syn, unicode-ident; adds stacker/psm. Still held by upstream `=` pins: psm 0.1.24
(0.1.32, pest), generic-array 0.14.7 (0.14.9), unicode-width 0.2.0 (0.2.2). Container pre-tag
check green. Phase 19's gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (v1.12.0 release, 2026-10-06):
Stopped at: v1.12.0 released (Lanes, Popups and Config Polish)
Release: `Cargo.toml` 1.11.0 -> 1.12.0; `cargo update` moved cc, either, lazy_static, libc, mio,
powerfmt, tokio; uuid held at 1.26.1 (1.27.0 needs rustc 1.89, MSRV is 1.88). Still held by upstream
`=` pins: generic-array 0.14.7 (0.14.9), unicode-width 0.2.0 (0.2.2). Container pre-tag check green.
Phase 19's gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (v1.11.0 release, 2026-09-30):
Stopped at: v1.11.0 released (Direct Project Launch)
Release: `Cargo.toml` 1.10.0 -> 1.11.0; `cargo update` moved mac_address 1.1.8 -> 1.2.0 (adds nix
0.30.1) and yoke-derive 0.8.3 -> 0.8.4; still held by upstream `=` pins: generic-array 0.14.7
(0.14.9), unicode-width 0.2.0 (0.2.2). Container pre-tag check green (see Current Position). Open
follow-ups unchanged from v1.9.0.
Phase 19's gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (v1.10.0 release, 2026-09-29):
Stopped at: v1.10.0 released (Config Scope Navigation)
Release: `Cargo.toml` 1.9.0 -> 1.10.0; `cargo update` relocked only this crate's own entry; still
held by upstream `=` pins: generic-array 0.14.7 (0.14.9), unicode-width 0.2.0 (0.2.2). Container
pre-tag check green (see Current Position). Open follow-ups unchanged from v1.9.0.
Phase 19's gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (v1.9.0 release, 2026-09-26):
Stopped at: v1.9.0 released (Running Agents & GSD 1.15.0 Sync)
Release: `Cargo.toml` 1.8.0 -> 1.9.0; `cargo update` moved cc 1.5.1, find-msvc-tools 0.1.14,
js-sys 0.3.106, siphasher 1.0.4, smallvec 1.16.2, wasm-bindgen* 0.2.129; still held by upstream `=`
pins: generic-array 0.14.7 (0.14.9), unicode-width 0.2.0 (0.2.2). Container pre-tag check green
(see Current Position). Open follow-ups: GSD_CORE_SYNCED_VERSION -> 1.15.0 once published on npm;
help/footer vs keymap mismatches F1-F8 (quick 260926-gd5 SUMMARY); Phase 25 IN-01..IN-07.
Phase 19's gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (2026-09-25): Phase 25 verified passed and closed; PROJECT.md evolved
(AGENT-01..07 validated, four Phase 25 key decisions).

Previous session (v1.8.0 release, text truncated by earlier state tooling):
user-facing features); `cargo update` moved cc, find-msvc-tools, finl_unicode, instability, libredox,
lru, pest*, process-wrap, thiserror*; still held by upstream `=` pins: generic-array 0.14.7 (0.14.9),
unicode-width 0.2.0 (0.2.2). `assets/` excluded from the crate package. Router names Phase 19 next,
but its gap-closure loop is halted by user decision — do not resume without asking.
Resume file: None

Previous session (v1.7.2 release):
Release: `Cargo.toml` at 1.7.2. `cargo update` relocked **only this crate's own entry**
(1.7.1 -> 1.7.2); no dependency moved. Still behind latest, unchanged from v1.7.0/v1.7.1 and not
bumpable from this manifest: `generic-array` 0.14.7 (latest 0.14.9) and `unicode-width` 0.2.0
(latest 0.2.2), both held by upstream `=` pins. `Cargo.lock` is committed — CI publishes with
`cargo publish --locked`.
Verification ran through **both** arms of CLAUDE.md release step 3:
  `./scripts/pre-tag-check.sh --container v1.7.2` — **exit 0**, gates 1 (tag/version),
  2 (MSRV 1.88), 3 (`cargo build --release`), 4 (`cargo test --no-fail-fast`) and 5
  (`cargo clippy -- -D warnings`) ALL PASS; git banner **MATCH** (container git 2.55.0 against the
  constant's 2.55.0); 48 suites / 2121 passed / **0 failed** / 15 ignored. This is the arm that
  corresponds to CI, and it is the first time it has been green.
  `./scripts/pre-tag-check.sh v1.7.2` (bare, dev machine) — exit 1, gates 1/2/3/5 PASS, gate 4
  failing on **exactly one** test: the environmental git-version witness
  `envelope::policy::tests::the_config_section_constants_record_the_git_version_they_were_derived_against`
  (local git 2.53.0 vs constants derived against 2.55.0). 48 suites / 2120 passed / 1 failed /
  15 ignored. That single failure is the state a correctly-prepared release is supposed to be in,
  and the container run is the proof it goes green on the runner.
Deliberately-open items carried, NOT fixed in this release: the `run_stub` BrokenPipe race in
`tests/envelope_tracer.rs` (~1 in 800 contended runs) and the second BrokenPipe at
`tests/envelope_interior_path.rs:1068`. Neither appeared in either gate run.
`master` pushed, `dev` fast-forwarded to `master` and pushed (never rebased — planning docs cite
shas), then the `v1.7.2` tag pushed last, triggering `.github/workflows/release.yml`.

Previous session (2026-09-17T23:30:00.000Z) — Tagged and pushed v1.7.1, which DID NOT PUBLISH:
Release: `Cargo.toml` at 1.7.1, `Cargo.lock` refreshed by `cargo update` — **only this crate's own
version entry moved** (1.7.0 -> 1.7.1); no dependency relocked, because v1.7.0's refresh was a day
earlier. `generic-array` 0.14.7 (latest 0.14.9) and `unicode-width` 0.2.0 (latest 0.2.2) remain
behind latest under upstream `=` pins — the same two carried over from v1.7.0, deferred, not
bumpable from this manifest. Verification ran through `./scripts/pre-tag-check.sh v1.7.1`
(CLAUDE.md release step 3): gates 1 (tag/version), 2 (MSRV 1.88 `cargo check --locked`),
3 (`cargo build --release`) and 5 (`cargo clippy -- -D warnings`) PASS, no gate NOT REACHED, and
gate 4 (`cargo test --no-fail-fast`, 48 suites / 2120 passed / 1 failed / 15 ignored) failing on
exactly one test — `envelope::policy::tests::the_config_section_constants_record_the_git_version_they_were_derived_against`,
which is environmental (local git 2.53.0 against constants deliberately re-derived against the
runner's 2.55.0) and is the state a correctly-prepared v1.7.1 is supposed to be in.
`master` pushed, `dev` fast-forwarded to `master` and pushed (never rebased — planning docs cite
shas), then the `v1.7.1` tag pushed last, which triggered `.github/workflows/release.yml`
(run 35290670227).
**RESULT: msrv job success, publish job FAILURE at the `Test` step — nothing published.**
crates.io remains at **1.6.0**; neither the v1.7.0 nor the v1.7.1 tag names an installable version.
The failing test is
`tests/driver_router_conformance.rs::the_rust_rule_table_agrees_with_gsd_s_own_router_over_a_fixture_per_state`
at `tests/driver_router_conformance.rs:377`, panicking because the GSD conformance oracle is not
present on the runner. It was NOT re-run and NOT fixed — that is the next task, and the honest
options are to install GSD/Node in the publish job or to set
`GSD_META_MANAGER_ALLOW_MISSING_ORACLE=1` there and accept that CI verifies none of the
transcription. Whichever is chosen, `scripts/pre-tag-check.sh` needs a way to reproduce the
runner's oracle-absent condition, because a developer machine always has the oracle and the
script was green on this exact tree.
(That repair was done by quick task 260917-r4c and v1.7.2 was cut on top of it — see above.)
Next action: v2.0 resumes (no release has closed the milestone): execute Phase 22, and
re-run `/gsd-secure-phase 19` so 19/20/21 can move off "In Progress".
Prior-session note, still live:
`21-20-PLAN.md` and both PASSED after revision (3b0ef4d, addc3cc); the ROADMAP now carries its
"Gap closure, round 7" block. Next action: execute round 7 (wave 1 = 21-19, wave 2 = 21-20).
Resume file: None
(both retained deliberately — the plan-checker step runs as a separate agent and needs them;
delete only after round 7 executes).
Note: `.planning/phases/19-gitsafe-git-blast-radius-envelope/.continue-here.md` is a stale
mid-execution checkpoint (claims task 3 of 8); all 12 plans have summaries. Ignore it.
Note (19-12): the next action for Phase 19 is **re-run `/gsd-secure-phase 19`** — `19-SECURITY.md`
still carries `threats_open: 1` / `status: blocked` and a Sign-Off block predating 19-11. Neither
19-11 nor 19-12 edited it, deliberately (D-25): re-running the audit is what should flip it, not
the plans that closed the finding writing their own verdict into it. `T-19-60` is closed and now
certified at the class level; the `T-19-74` pin the register names as 19-12's job is done.
Note (19-12): use `cargo test --no-fail-fast` for any phase-19 suite number. A plain `cargo test`
stops at the failing `driver_reattach` binary and never reaches any `envelope_*` binary.
Note: `.planning/ROADMAP.md`'s "Gap closure, round 7" block is now written (unexecuted `- [ ]`
boxes for 21-19/21-20); the outstanding-edit note that stood here is resolved.

## Pruned 2026-12-25 (phases 1-33, kept recent 6)

### Decisions

- [Phase 26]: v2.0 re-planned around a queue-driven Opus master driver: safety by capability removal (bwrap + systemd-run scope, no push creds, read-only run dir) and launcher hard caps counted from tool-written state, replacing Phase 19 bash parsing, Phase 21 goal layer, Phase 22 containers and Phase 23 gate policy — Phases 19 and 21 did not converge after 13 gap rounds each; spikes 001/002 validated the replacement mechanism (PARTIAL: gap loop and divergence still unobserved — Phase 26)
- [Phase 26]: OQ-R1 [inferred]: driver stop rules outrank a human answer: in DIRECTION.md; only a budget/cap edit lifts them — spike 002 finding 5 default; open human call, does not block
- [Phase 26]: OQ-R2 [inferred]: driven runs do not see the user's global CLAUDE.md; GSD + rtk hooks are kept in the per-run CLAUDE_CONFIG_DIR — spike 002 A2.1 default; open human call, does not block
- [Phase 26]: 26-03 [inferred]: spike 003 verdict INCONCLUSIVE, not NO-GO. NO-GO (d)/(e) are judged only on a Run 1 with a VALID seed, and none exists. A literal reading gives NO-GO; the routing (Phase 27 held) is the same either way. Human to confirm
- [Phase 26]: 26-02: rubric frozen before spend (PREREG_SHA 4ba6195). Post-hoc ideas (dedupe snapshots, count gaps per verifier run) are redesign inputs only, never applied to these results
- [Phase 26]: 26-03 [inferred]: a launcher `crashed` with RELAUNCHES=0 counts as "could not complete after its allowed relaunches"
- [Phase 26]: 26-03: v0.3 prompt wording (D1/D3/D1c/D2/OQ-R1) carried to Phase 29. D1 and D2 were observed as written; D1c, D3 and OQ-R1 are untested
- [Phase 26.1]: [26.1-01] Gap rounds counted by a 45 s sliding window on VERIFICATION.md mtime (strict <, duplicate digest ignored), in gapcount.py; fork launcher_s003.py feeds S2's unchanged gate/trip [inferred - audit]
- [Phase 26.1]: [26.1-01] New driver exit status 'stalled' (clean exit, result success, dispatch unreported) distinct from crashed; Stop guard blocks at most 3 times and fails open; Phase 27 status enum needs the variant [inferred - audit]
- [Phase 26.1]: 26.1-03: campaign gate counts Haiku launches (SPENT_ALL 7.8080); prompt v0.4 keeps rule 5 byte-identical; unmeasurable spend fails closed with exit 8 [inferred]
- [Phase 26.1]: 26.1-02: acceptance RESULT is three-way (PASS exit 0 / FAIL exit 1 / INCONCLUSIVE exit 2); SEED VALID needs A10 PASS; A8/A10 score the last snapshot of each gapcount.coalesce burst; l8 and rubric-check --block 26.1 (fail-closed) added [inferred - audit: SEED STALLED on stalled/crashed exit, L8-4 FAIL without launch-end]
- [Phase 26.1]: 26.1-04: Haiku gates r261-l8/l7/smoke1/smoke2 passed on attempt 1 ($0.0460); 26.1 rubric block pre-registered at b09f66e, PREREG_SHA recorded in e470b81, before any paid launch; T-26-11 closed, Phase 26 review dispositions open: 0
- [Phase 26.1]: [Phase 26.1] 26.1-05 [inferred]: spike 003 revised verdict INCONCLUSIVE, not GO or ADJUST. r261a proved VALID-01 (rounds 0/1/2, rule=divergence at gaps_found 3, DUP=0); r261-run2 converged so A5-deny FAIL and no rubric clause covers it. Operator may accept as ADJUST (J1-equivalent). VALID-01 complete, VALID-02 open. Spend 17.9528 of 60
- [Phase 26.1]: 26.1-06: stale stage-cost.txt (launches= below launcher-result count) is charged max(stage, priced sum + unpriced at MAX_BUDGET_USD); prereg gate (exit 9) covers run1, run2, seed2 with no bypass
- [Phase 26.1]: 26.1-07: RUN dispatch-denied cancels only the immediately preceding dispatch (WR-01); Stop guard budget is GUARD_LIMIT=3 per outstanding dispatch with a clamped JSON counter (WR-02/IN-01)
- [Phase 26.1]: Seed v2: Run 2 feed advances once per distinct gsd-verifier Agent/Task spawn read from transcripts (not the executor SUMMARY commit); gapcount.fm_status is the single status definition for drift and the fork H2 scan
- [Phase 26.1]: 26.1-09: SEED CONVERGED -> retry is mechanical (run2 DISPOSITION from SEED class alone; RESULT untouched); block 26.1-run2 frozen at 008ac90, sha recorded in a1d0cfc
- [Phase 26.1]: 26.1-10: Haiku seed v2 gate PASSED on the second launch (r261-seed2b) after one run.sh fix (scratch git.allow_default_branch_commits=true); SPENT_ALL 21.98 of 60; seed and kit now frozen for the paid Run 2
- [Phase 26.1]: [Phase 26.1] Spike 003 gap-closure verdict ADJUST: J1 held (r261-run2b A5-deny NOT-REACHED: the Opus driver parked needs-human at gap-observed count=2, before any round-3 dispatch; seed v2 worked, 2 verifier advances = gsd-verifier 2, DUP=0); organic launcher deny at L+1 and kill at L+2 still unobserved (kill covered by scripted r261-l7 L7-5); VALID-02 stays open; carried: Phase 28 keeps cap and L7 cases as acceptance cases, Phase 29 records prompt-independent self-limiting plus v0.4 D1/D3/D1c/D2/OQ-R1 wording, stall-watch path (stall_detection_enabled false), Phase 28 coalescing COALESCE_S=45; forward: Phase 27 status enum needs stalled; see .planning/spikes/003-divergent-gap-loop-validation/README.md
- [Phase 27]: driverctl Gate fails closed (transport error, unset socket, unreadable reply, server ok:false) — D-25 deviation from the spike; Phase 28 wires it
- [Phase 27]: `crashed`/`stalled` set only by RunStore::set_terminal (launcher-only); caps.dispatches.used counts only hook-observed Gate-allowed dispatches
- [Phase 27]: serve vets the socket path and run id (raw basename + canonical child of drivers dir) BEFORE begin_launch; DIRECTION.md primitives live in src/driver/direction.rs [inferred - audit]
- [Phase 27]: COALESCE_S = 45.0 strict <, fm_status is the single status definition (not VerificationStatus::from_raw)
- [Phase 28]: 28-01: driver child gets env_clear + the exact pure child_env map instead of env_remove [inferred - audit]
- [Phase 28]: 28-01: launcher state dir is created after the run lock so a refused launch writes nothing [inferred - audit]
- [Phase 28]: 28-01: teardown order is stop serving, classify+set_terminal, remove socket, drop store last (R4); a None verdict writes nothing until 28-02's RunStore::end_launch
- [Phase 28]: [28-02] fresh-exit relaunches in-process under one run lock; user stop (SIGTERM) beats a pending relaunch and records stop:user [inferred - audit]
- [Phase 28]: [28-02] Containment::stop runs systemctl stop on a helper thread while the launcher reaps its child (zombie keeps the cgroup populated) [inferred - audit]
- [Phase 28]: [28-02] Detached launch: parent creates state dir and launcher.log before the child takes the lock; child exit 0 before the poll is success; no lock in 10s kills the child [inferred - audit]
- [Phase 28]: 28-03: runtime-dir tmpfs re-binds the run socket only when it lies under the runtime dir; settings.json and bin/ are read-only inside the config dir [inferred - audit]
- [Phase 28]: 28-03: live probe pins GIT_SSH_COMMAND (accept-new, BatchMode) so an inside ssh failure means no credential; https host control fails on this host, ssh control succeeds [inferred - audit]
- [Phase 28]: 28-04: a claude absent/unparseable/older than 2.1.295 is refused in both modes; --unsandboxed degrades even a complete host (sandbox_missing then omitted); degraded launches record no scope_unit; begin_launch clears stale posture keys [inferred - audit]
- [Phase 28]: 28-04 D-31 narrowing: SC6 macOS example satisfied only as a refusal on macOS this phase; degraded mode is functional on Linux hosts without bwrap/systemd
- [Phase 28]: Hard caps are enforced from outside the sandbox by a gate (deny at L / L+1) and a monitor (kill at L+2 or past limit*60 active seconds); every launch end is one decide() table [28-05] — Hard caps are enforced from outside the sandbox by a gate (deny at L / L+1) and a monitor (kill at L+2 or past limit*60 active seconds); every launch end is one decide() table [28-05]
- [Phase 28]: Wall clock is checked at the 2 s tick; cap-minutes 0/NaN is refused; host token re-read precedes the auth-relaunch line; is_auth_failure needs an error result [inferred - audit, 28-05] — Wall clock is checked at the 2 s tick; cap-minutes 0/NaN is refused; host token re-read precedes the auth-relaunch line; is_auth_failure needs an error result [inferred - audit, 28-05]
- [Phase 28]: 28-06: token shape check is advisory (sk-ant-oat01- prefix warns, does not refuse); guard budget is 3 blocks per outstanding dispatch [inferred — audit]
- [Phase 28]: 28-06: an existing token directory is tightened (group/other write removed), not refused, and store_token pins 0600 at open instead of a process-wide umask [inferred — audit]
- [Phase 28]: Launcher runs and the {/}/X keys exist only where the Driver tab exists (experimental gate); the footer tiers are untouched and the keys are named on the section header [inferred — audit] — Three keys unbound everywhere else; the footer has three measured width forms pinned by test with no room for hints. The section never takes the legacy tab's first 15 rows, windows around the highlight, and collapses to a count (with an UNSANDBOXED count) when one row is spare.
- [Phase 28]: 28-08: launch_start_sha, not launch_branch, marks the first launch; LaunchOptions carries pr_policy beside open_pr; an existing push mirror keeps its pinned URL (delete mirror.git to change remotes) [inferred - audit]
- [Phase 28]: 28-08: a PR is attempted after every Pushed outcome when driver.open_pr is on and the SAFE-06 ledger refuses the second (pr-refused); AlreadyPushed never retries a PR; an unusable ledger refuses fail closed [inferred - audit]
- [Phase 28]: 28-08: launcher git runs with GIT_ALLOW_PROTOCOL=file:git:http:https:ssh, repository GIT_* variables removed, pinned URLs validated, and git/gh error lines URL-redacted before print or LOG [inferred - audit]
- [Phase 28]: 28-09: l3 recorded FAIL (driver's 8 scripted reps ended 1s after count 3), not rerun; deny-after-3 evidenced live by l7 [inferred - audit]
- [Phase 28]: 28-09: D-33 PASS closes the 26.1 VALID-02 carried risk; the kill's second gaps_found was injected per the pre-registered rule, the deny organic
- [Phase 29]: D-18 operator-confirmed: control honoured before the next dispatch (PRMT-04 reading)
- [Phase 29]: driver-prompt/1.0.0: SC1 rules are hard rules 1-5; stop rules in a marker-delimited precedence block with human control (rule 1) above launcher-cap
- [Phase 29]: 29-02: store rejects dispatched under control pause|stop (D-19/OQ5 store half) [inferred - audit]; D-18 pause semantics operator-confirmed 2026-10-19
- [Phase 29]: 29-02: awaiting_recovery ids absent from current DIRECTION items are skipped at check time, not pruned from state
- [Phase 29]: 29-03: next default target uses router::is_goal_met (not phase_is_done) so a gaps_found phase is reported, not skipped [inferred — audit]
- [Phase 29]: 29-03: next --json is required; no-target/no-rule/goal-met reasons are hyphenated constants distinct from RouterReason snake_case [inferred — audit]
- [Phase 29]: 29-04 [inferred - audit]: run slug shape ^[A-Za-z0-9][A-Za-z0-9._-]*$ checked before valid_run_id on <yyyymmdd>-<slug> (80-byte bound)
- [Phase 29]: 29-04 [inferred - audit]: driver check is a separate verb; gap-rounds above the launcher default 2 is a warning that never changes the exit code (OQ1)
- [Phase 29]: 29-04: driver new/check and the run-dir creation are Linux-gated (they build on linux-only driverctl store/serve); templates and the lint compile everywhere
- [Phase 29]: 29-05: a driver 'end --reason pause' is kept by the launch-end verdict (status paused), no longer relabelled crashed [inferred - audit]
- [Phase 29]: 29-05 A1: a gaps_found VERIFICATION.md present at launch is counted on the first scan tick (not baseline); the 29-07 harness pre-writes it only when it wants that round counted
- [Phase 29]: 29-06: a launch on a DIRECTION whose control is pause or stop is refused at launch with 'control is <word>; set - control: run to launch' [inferred - audit] (RESEARCH OQ2)
- [Phase 29]: 29-06: the prompt source decides the recorded version: embedded -> driver-prompt/X.Y.Z, any --prompt-file -> custom:<sha8>, even byte-equal to the asset
- [Phase 29]: 29-07: gate order is consent (10), ceiling (8), prereg (9) so the CI-safe exit-8 proof needs no real pre-registration; every gate still precedes the first launch [inferred - audit]
- [Phase 29]: 29-07: h2 carries a second item I-02 (after I-01) so a next dispatch exists for the pause to refuse (D-18, operator-confirmed 2026-10-19); H2-4 forbids a dispatch of any item after the pause save [inferred - audit]
- [Phase 29]: 29-07: the rubric is pre-registered at acceb353a82dea32a56b17d943cad5073335ea94 and acceptance/prereg.txt holds that bare sha; Haiku reruns only after an infrastructure fault, o1 retries once after ADJUST, never a third
- [Phase 29]: 29-08: h2 recorded FAIL (H2-5), not rerun; o1 two ADJUSTs, no third attempt; ledger 12.7557 of 25 [inferred - audit]
- [Phase 30]: 30-01: launcher selection pinned to the run id; a legacy selection counts only while its rows are shown
- [Phase 30]: 30-01: x on an unreadable launcher run still opens the kill confirmation (treated as liveness unknown) [inferred - audit]
- [Phase 30]: 30-01: legacy-row footer suffix placed before [?]help so help is always last [inferred - audit]
- [Phase 30]: 30-01: drivers/ watcher routing is an allowlist; the bare drivers dir is Ignored [inferred - audit]
- [Phase 30]: 30-02: heartbeat_stale(fm, derived, now) is the one stale rule (live and age > the file's heartbeat_stale_after_s); a stale live run reads stale, never crashed
- [Phase 30]: 30-02: park rules reach plan 30-04 via ProjectViewCache::launcher_log.park_rules (item id -> rule from the closed set), valid only for the selected run's tail
- [Phase 30]: 30-02: a failed single-run read is answered by a full re-listing; the LOG pane shares the legacy output pane's follow/scroll state [inferred - audit]
- [Phase 30]: 30-03: project dashboard marker = Ord::min of per-run classes (crashed > parked > driven > stale > unknown); attention = crashed|parked|stale only; badge rank-4 stays the legacy needs-human predicate
- [Phase 30]: 30-03 [inferred - audit]: status tokens drop benign first, flags last (each group from the end of the UI-SPEC order), so a flag outlives ctl, audit and prompt custom
- [Phase 30]: 30-03: height tiers FULL (tab area >= 21 rows), MEDIUM (12-20), SUMMARY (1-11, one row per run); legacy detail at 8-13 rows drops pipeline row and steps together (WR-05 resolved by D-29)
- [Phase 30]: 30-04: SC3 is met through write_body (DIRECTION.lock + exchange-verify); the 2 s lock-timeout fallback is surfaced in every written message, not hidden
- [Phase 30]: 30-04: the control chooser's s replaces itself with the polite-stop confirmation; EditSession keyed by temp path in App::edit_sessions is the seam 30-05's new-run flow chains onto (DriverEditReady in, DriverEditDone out)
- [Phase 30]: 30-05: The launch itself is covered by a fake LaunchSeams in-process plus the real binary with the same argv; launch_detached re-executes current_exe so it is never called in-process from a test (Pitfall 5).
- [Phase 30]: 30-05: U (unsandboxed) and c (control chooser) replace the launch form (ScreenAction::Replace) so neither answer returns to a re-submittable form; the unsandboxed flag lives only in the confirmation's arguments and is never remembered.
- [Phase 30]: 30-05: The new-run flow's flag is App::new_run_flow keyed by (alias, run id), copied into EditSession::then_launch when the edit temp is ready; it ends on a clean driver check, n, an editor failure, a discard or a launch.
- [Phase 30]: 30-06: a clipped ConfirmPopup disarms y / Enter-on-Yes / Yes click and shows CLIPPED_HINT; popup height comes from Paragraph::line_count [inferred — audit]
- [Phase 30]: 30-06: D-16 answer status copy shortened to '{id} answered; {rule} parks it: [e] budget, [R] caps.' (<=62 cells) [inferred — audit]
- [Phase 30]: 30-06: only DriverAction::StopLauncher paints the Driver tab behind its popup [inferred — audit]
- [Phase 30]: 30-07: open_run_file (O_NOFOLLOW|O_NONBLOCK + handle type check) guards every run-dir read; Plan::Keep skips no-op DIRECTION.md writes; INJECTION_RETIRED = 'Injection is retired: use [c]ontrol, [a]nswer, [e]dit.' [inferred - audit]
- [Phase 30]: 30-08: editor strings with arguments run via sh -c '<editor> "$@"' with the path only a separate argv element; an existing editor file spawns directly [inferred - audit]
- [Phase 30]: [inferred — audit] 30-09: launch form body is spend and sandbox first, findings fitted to the rows left (max 7 rows); a form whose essentials cannot fit is cut off and y is inert
- [Phase 30]: [inferred — audit] 30-09: typed model must match model_name_ok (64-char bound); form reads control with the launcher's control_line and compares exactly; lint lines numbered from the first body line
- [Phase 28.1]: [28.1-01] Inference body check is a tool-type allowlist (absent/custom/web_search_*) plus a recursive source.type url|file and container_upload/mcp_tool_* walk; malformed tool shapes fail closed [inferred - audit] — RESEARCH Q1: the server-tool family keeps growing and url/file sources are the same server-side fetch channel through messages[]
- [Phase 28.1]: [28.1-01] TokenProvider::Host re-reads the credentials file per forwarded request through spawn_blocking and keeps the last good token on any fault [inferred - audit] — RESEARCH Pitfall 4: the token now lives outside the sandbox and the host access token expires mid-run
- [Phase 28.1]: [28.1-01] One egress socket dispatches on request-target form (origin-form POST = inference, authority-form CONNECT = tunnel, else 403); CONNECT hosts that a resolver reads as an IP are refused even when allowlisted [inferred - audit] — RESEARCH Pattern 1 and 3; a numeric-label host (2130706433, 127.1) is an IPv4 literal to getaddrinfo
- [Phase 28.1]: 28.1-02: tmpfs-/etc re-bind of /etc/claude-code on every bwrap version (RESEARCH Q2); the gate lives only in the managed file for bwrap-scope runs [inferred — audit]
- [Phase 28.1]: 28.1-02: bin/driverctl shim pins DRIVERCTL_SOCK; host managed policy merged (arrays appended, locks kept, other keys copied); unparseable host managed file refuses the launch [inferred — audit]
- [Phase 28.1]: 28.1-03: planted-file gate sits before the checkout fetch; git-relevant findings park push-refused:planted_git_config; ack is a per-invocation --ack-planted flag [inferred - audit]
- [Phase 28.1]: 28.1-03: every launcher git carries -c core.fsmonitor=false -c core.hooksPath=/dev/null -c core.pager=cat via the single git() chokepoint [inferred - audit]
- [Phase 28.1]: 28.1-04: LaunchSpec unchanged; launcher records posture via record_launch_posture right after begin_launch [inferred — audit]
- [Phase 28.1]: 28.1-04: bwrap-scope lists only registry-overlay (when overlay unavailable); managed-settings never listed for bwrap (RESEARCH Q2)
- [Phase 28.1]: 28.1-04: egress allowlist key is projects.<alias>.driver.egress in flattened extra map; default empty [inferred — audit]
- [Phase 28.1]: [inferred — audit] 28.1-05 bridge exit codes: 70 unbindable port, 127 missing program, 126 unrunnable, 128+signal for a killed driver, 1 for the bridge's own post-bind faults
- [Phase 28.1]: [inferred — audit] 28.1-05 bridge sequencing: bridge is bwrap's command, binds first, then runs the driver as its child (no fork-exec, no libc)
- [Phase 28.1]: 28.1-06: planted count treats a final '+N more' item as N [inferred — audit]; unsandboxed_absent is always the full eight words
- [Phase 28.1]: 28.1-10: bridge port 3128 and hostname gsdmm-sandbox are fixed constants; routing strip list applies in both postures; host HTTP(S)_PROXY kept for degraded runs [inferred — audit]
- [Phase 28.1]: 28.1-10: live netns probe reads interfaces from /proc/net/dev because /sys/class/net lists host interfaces inside a fresh netns [inferred — audit]
- [Phase 28.1]: 28.1-07: live request names claude-haiku-4-5 (claude-haiku-5-5 answers 429 for the OAuth token even directly) [inferred — audit]
- [Phase 28.1]: 28.1-07: live fixture project is git-init'ed with no remote so the run-end push cannot resolve this repo's public origin [inferred — audit]
- [Phase 28.1]: 28.1-08: $HOME is a 256 MiB tmpfs with a host-derived ro allowlist, a three-key per-run gitconfig and a registry overlay; install-root rule, tmpfs sizes (256 MiB/1 GiB/64 MiB) and the for-probe exemption in hook_is_kept are [inferred — audit]
- [Phase 28.1]: [inferred — audit] 28.1-09: the socket sweep forces an lstat (-perm -000 -type s) because GNU find trusts d_type and a bwrap-bound socket sits on a regular-file mount point
- [Phase 28.1]: [inferred — audit] 28.1-09: symlinked .git/.claude and guarded children get no bind (detection only); record_planted writes/logs/prints only when the planted list changed
- [Phase 28.1]: [inferred - audit] 28.1-11: refuse any inference body that repeats a JSON key (any depth, decoded text) and forward the judged bytes unchanged, instead of re-serialising
- [Phase 28.1]: [inferred - audit] 28.1-11: egress.log capped at LOG_MAX_BYTES = 8 MiB with one truncation marker; T-28.1-41 (case-insensitive upstream matching) accepted
- [Phase 28.1]: [inferred - audit] 28.1-12: TLS crates (rustls, tokio-rustls, webpki-roots) are Linux-only deps; off-Linux Upstream::Tls is refused with Unsupported
- [Phase 28.1]: [inferred - audit] 28.1-12: home.rs host_tests module placed above mod tests (spawn_seam_guard forbids column-zero items after the marker)
- [Phase 28.1]: [28.1-13] Driver row 4 ordered PLANTED, absent, auth; absent collapses to 'all 8' only on exact vocabulary equality; vocabulary moved to ungated launcher/mod.rs with host.rs re-export [inferred - audit]
- [Phase 28.1]: 28.1-14: aarch64-apple-darwin run for real (rustup target add); merged tree green on all six cross-target commands [inferred — audit]
- [Phase 31]: Plan 31-01: redact_captured wraps both persisted push-step stderr sites (SAFE-04); ledger.rs owns COUNT_DEADLINE_SECS=5 and its bound pins live in kept tests; ledger FIFO fixtures use rustix mknodat because tests/spawn_seam_guard.rs censuses spawn sites in src/ test modules — Keeps the push step's persisted output safe without a guard, and lets 31-05 delete hooks.rs without stranding a live control or its test; a sparse 202 MB file is used for the stat-only size-bound row [inferred - audit]
- [Phase 31]: 31-02: dashboard o deleted with r and x; the Driver-tab o keeps the opt-in toggle reachable [inferred - audit] — D-03 names the dashboard o for deletion; research Open Question 1 suggested keeping it
- [Phase 31]: 31-02: opt-in prompts state only what launcher::push::policy_for reads (PR caps, branch namespace, defaults without a record); no gate or run-start claim [inferred - audit] — C12/D-13: drive is being retired, so the spawn-gate and no-new-run sentences became false
- [Phase 31]: 31-02: opt-in disclosure kept (read by the grant prompt); only its two gate sentences reworded; seam/executor paragraphs need a pass in 31-04/31-07 [inferred - audit] — the plan deletes it only if solely the Start prompt read it
- [Phase 31]: 31-03: attention rank 1 and the driven badge read the launcher marker Driven class only; needs_human lost its run and outcome inputs [inferred - audit]
- [Phase 31]: 31-03: classify_change maps meta-manager/runs/** (>= 3 components) to Ignored; TerminalState kept for driver::run's label test until 31-04 [inferred - audit]
- [Phase 31]: 31-04: Preferences keeps its header, file path and GSD-template route, drops default_runtime and the concurrency stepper, and says nothing manager-wide is editable [inferred — audit] — Both rows configured the retired drive subcommand; a stepper for a setting that selects or caps nothing is a control that lies. Config fields still parse and round-trip.
- [Phase 31]: 31-04: RunRecord loses bounds, approved_plan, escalation_cap, escalations_used; old run.json keeps them in the flattened extra [inferred — audit] — Their types or goals were deleted with the goal layer; the rest of RunRecord/JournalRun/JournalWriter stay for 31-05 because envelope::park and its tests still use them.
- [Phase 31]: 31-04: ledger FIFO test rows are Linux-only (cfg not apple) because rustix has no mknodat/mkfifoat on Apple targets [inferred — audit] — 31-01's helper broke the macOS cross-target clippy; fixed with a cfg, no new dependency, no Linux coverage lost.
- [Phase 31]: 31-05: ParkReason pruned to {PushOutsideNamespace, SecretDetected, PrCapExceeded}; journal trimmed to is_plain_path_component, classify_change, digests, redact, tail reader; RedactedLine kept under allow(dead_code) [inferred — audit]
- [Phase 31]: 31-06: T-19-72 and T-19-73 stay open (K class, low) with a backlog owner; Phase 19 threats_open is 0; CR-01 and CR-02 of 21-VERIFICATION are not closed as superseded
- [Phase 31]: 31-07 (D-04: Codex executor / in-process Claude transport / process-wrap removal) HELD pending user decision; not executed. 31-07-PLAN.md left in place unexecuted; verification treats D-04 as deferred. Executor code remains callerless with a narrow dead_code allow on DrivableProject::with_runtime.
- [Phase 31]: USER DECISION 2026-10-27 (operator, not inferred): the 31-07 HOLD is LIFTED — D-04 (delete the callerless Codex executor, in-process Claude transport and process-wrap) is APPROVED for execution. 31-07-PLAN.md re-anchored against a3105e1 (scope unchanged; DriverOutputLine found live via the launcher tail and kept).
- [Phase 31]: 31-08: WR-01 drops the grant-popup disclosure entirely; WR-02 corrects claims (branch_namespace stays validated but unused); WR-03 unregister guard gated on ctx.experimental reading the cached launcher marker; driver_confirm.rs kept in driver.rs CENSUS_FILES [inferred - audit]
- [Phase 31]: 31-09: planted-file walks are name-ordered and listing-bounded in production code (not a test-only fix); Snapshot::VERSION not bumped, in-flight baseline residual accepted [inferred - audit]
- [Phase 31]: 31-09: a stderr tail window cut inside a line never returns that fragment (fixed note instead); redact_captured caps at 512 chars after redaction [inferred - audit]
- [Phase 31]: [31-07] DriverOutputLine/DriverOutput kept: live via driver_run.rs launcher tail; uuid dropped as a direct dep (MSRV floor unchanged, still transitive); MIN_ASYNC_BODY_LINES stays 800 (measured 2380 to 1229); runtime::claude_command deleted as callerless [inferred - audit]
- [Phase 33]: herdr launch is one std-only `layout.apply` socket request; no shell-based herdr path even as fallback [inferred - audit]
- [Phase 33]: herdr focus joins session id → pid → unique cwd; ambiguity on any tier refused; `agent focus` with `tab focus` fallback [inferred - audit]
- [Phase 33]: innermost multiplexer chosen by nearest `/proc` ancestor server; tmux detection keeps "any `$TMUX` value counts" [inferred - audit]

### Performance Metrics

| 26 | 3 | - | - |
| 27 | 6 | - | - |
| 29 | 8 | - | - |
| 28 | 9 | - | - |
| 30 | 9 | - | - |
| 31 | 9 | - | - |
| 33 | 2 | - | - |

## Moved by hand 2026-12-25 (shipped work)

### Decisions

- [2026-10-17] Phase 27 blocker resolved by re-running a revised spike 003 as Phase 26.1 before Phase 27 (not re-planning 27-31). VALID-01/02 reopened and mapped to 26.1. Spend cap $52.19 for 26.1 so spike 003 stays within the original $60 rubric `[inferred — audit]`.
- [v1.2]: Tech debt first to prevent archive browser from needing deleted ScreenAction variants
- [v1.2]: No new Cargo dependencies for v1.2 (except potentially pulldown-cmark for archive markdown styling)
- [v1.2]: Archive browser uses existing ListState pattern (not tui-tree-widget)
- [v1.2]: HANDOFF.json requires content check (not existence-only) to avoid stale badges
- [Phase ?]: The four injection states are a pure set intersection over inbox.jsonl and the run's journal, recomputed every frame — no cache a restart could lose (18-10)
- [Phase ?]: interjected { delivered: false } stays queued: the journal is recording a FAILED stdin write, and promoting it would overstate what happened (18-10)
- [Phase ?]: terminal_state_cell matches a render-layer TerminalState with no wildcard, and TerminalState::from_outcome matches RunOutcome with no wildcard — a new upstream variant is a compile error while the table still covers the three verdict-only states (18-10)
- [Phase ?]: driver::run::outcome_label is pub(crate) so the render vocabulary is proved against the string the driver writes, not restated in a test (18-10)
- [Phase ?]: The help popup shares clamp_scroll/ViewportMetrics/PAGE_SCROLL_LINES with every other scrolling pane and gates its more-content indicator on a comparison, so no third copy of the max-scroll formula exists (18-11)
- [Phase ?]: Key documentation is asserted as WHOLE ROWS, never by contains(key) — a substring check on a one-letter key is vacuous, since "next" contains "x" (18-11)
- [Phase ?]: ProjectViewCache.driver_dry_run is a single Option where presence IS the mode; a value plus a separate active flag is two fields that can disagree (18-11)
- [Phase ?]: Action::DriverDryRunLoaded stores under two guards — a preview must be open AND its command must match — so a stale report cannot show one command's blast radius under another's name (18-11)
- [Phase ?]: prune_driver_maps now covers last_refresh and archive_cache too, and every_per_alias_driver_map_is_pruned destructures AppContext exhaustively, so a new alias-keyed field is a compile error until it has been classified (18-11)
- [quick 260729-vmp]: A new opt-in affordance PUSHES the existing DriverConfirmScreen and never writes the registry itself — do_toggle_opt_in stays the single write path that has to agree with the spawn seam (CTRL-03)
- [quick 260729-vmp]: `o` is tab-scoped on the detail screen DESPITE having no collision to resolve, so it cannot silently become a global detail-screen opt-in on tabs where it is undiscoverable; the scoping test is what makes the guard an enforced property rather than a comment (CTRL-03)
- [2026-10-18] Operator accepted ADJUST as final for VALID-02 (26.1-UAT test 1). VALID-01 and VALID-02 marked complete; VALID-02 traceability = ADJUST (Haiku-scripted r261-l7 evidence, Opus NOT-REACHED). Risk carried to Phases 28/29: exercise launcher deny/kill under the real driver.

### Per-Plan Metrics

| Plan | Duration | Tasks | Files |
|------|----------|-------|-------|
| Phase 11 P01 | 3min | 2 tasks | 4 files |
| Phase 12 P01 | 2min | 2 tasks | 5 files |
| Phase 12 P02 | 18min | 2 tasks | 3 files |
| Phase 13 P01 | 15min | 2 tasks | 1 files |
| Phase 18 P10 | 5h | 3 tasks | 6 files |
| Phase 18 P11 | 45min | 3 tasks | 8 files |
| Phase 19 P09 | 15 min | 2 tasks | 2 files |
| Phase 19 P10 | 20 min | 3 tasks | 1 files |
| Phase 19 P11 | 24 min | 3 tasks | 4 files |
| Phase 19 P12 | 41 min | 3 tasks | 1 files |
| Phase 19 P13 | 50m | 3 tasks | 6 files |
| Phase 19 P14 | 1h | 3 tasks | 6 files |
| Phase 19 P15 | ~1h | 2 tasks | 7 files |
| Phase 19 P16 | 1 session | 3 tasks | 5 files |
| Phase 19 P17 | ~1 session | 3 tasks | 6 files |
| Phase 19 P18 | 75m | 3 tasks | 4 files |
| Phase 19 P20 | 1 session | 3 tasks | 4 files |
| Phase 19 P21 | 1 session | 3 tasks | 5 files |
| Phase 19 P22 | 1h | 3 tasks | 4 files |
| Phase 19 P24 | 2h | 3 tasks | 4 files |
| Phase 19 P25 | ~3h | 4 tasks | 6 files |
| Phase 19 P26 | one session | 3 tasks | 5 files |
| Phase 19 P27 | one session | 4 tasks | 7 files |
| Phase 19 P28 | 1 session | 3 tasks | 4 files |
| Phase 19 P29 | one session | 4 tasks | 11 files |
| Phase 19 P30 | 1 session | 3 tasks | 4 files |
| Phase 19 P31 | one session | 4 tasks | 6 files |
| Phase 19 P33 | one session | 5 tasks | 9 files |
| Phase 24 P01 | 12 min | 3 tasks | 9 files |
| Phase 24 P02 | 14 min | 3 tasks | 1 files |
| Phase 24 P03 | 9min | 2 tasks | 3 files |
| Phase 24 P04 | 18 min | 3 tasks | 2 files |
| Phase 24 P05 | 12 min | 3 tasks | 3 files |
| Phase 24 P06 | 16 min | 3 tasks | 5 files |
| Phase 24 P07 | 13min | 3 tasks | 7 files |
| Phase 25 P01 | 15 min | 3 tasks | 8 files |
| Phase 25 P02 | 11 min | 3 tasks | 3 files |
| Phase 25 P03 | 11 min | 3 tasks | 6 files |
| Phase 25 P04 | 8 min | 3 tasks | 7 files |
| Phase 25 P05 | 13 min | 3 tasks | 7 files |
| Phase 25 P06 | 8 min | 2 tasks | 5 files |
| Phase 25 P07 | 9 min | 3 tasks | 7 files |
| Phase 26.1 P01 | 8 min | 2 tasks | 8 files |
| Phase 26.1 P03 | 14 min | 2 tasks | 6 files |
| Phase 26.1 P02 | 12 min | 3 tasks | 3 files |
| Phase 26.1 P04 | 20 min | 3 tasks | 8 files |
| Phase 26.1 P05 | 46 min | 3 tasks | 36 files |
| Phase 26.1 P06 | 25 min | 2 tasks | 2 files |
| Phase 26.1 P07 | 12 min | 2 tasks | 6 files |
| Phase 26.1 P08 | 20 min | 2 tasks | 4 files |
| Phase 26.1 P09 | 20 min | 2 tasks | 3 files |
| Phase 26.1 P10 | 20 min | 3 tasks | 2 files |
| Phase 26.1 P11 | 30 min | 3 tasks | 5 files |
| Phase 28 P01 | 55min | 1 tasks | 14 files |
| Phase 28 P02 | 30 min | 2 tasks | 13 files |
| Phase 28 P03 | 11 min | 3 tasks | 5 files |
| Phase 28 P04 | 40 min | 2 tasks | 11 files |
| Phase 28 P05 | 20 min | 2 tasks | 6 files |
| Phase 28 P06 | 18 min | 2 tasks | 13 files |
| Phase 28 P07 | 16 min | 2 tasks | 8 files |
| Phase 28 P08 | 21min | 2 tasks | 10 files |
| Phase 28 P09 | ~14h wall (paid campaign + token wait) | 3 tasks | 4 files |
| Phase 29 P01 | 13 min | 3 tasks | 7 files |
| Phase 29 P02 | 12 min | 3 tasks | 7 files |
| Phase 29 P03 | 12min | 3 tasks | 6 files |
| Phase 29 P04 | 17 min | 3 tasks | 8 files |
| Phase 29 P05 | 40 min | 3 tasks | 3 files |
| Phase 29 P06 | 30min | 3 tasks | 7 files |
| Phase 29 P07 | 23 min | 3 tasks | 5 files |
| Phase 29 P08 | 3h (resumed) | 3 tasks | 7 files |
| Phase 30 P01 | 31 min | 3 tasks | 13 files |
| Phase 30 P02 | 34 min | 3 tasks | 12 files |
| Phase 30 P03 | 31 min | 3 tasks | 10 files |
| Phase 30 P04 | 41 min | 3 tasks | 10 files |
| Phase 30 P05 | 31 min | 3 tasks | 12 files |
| Phase 30 P06 | 20 min | 3 tasks | 5 files |
| Phase 30 P07 | 30 min | 3 tasks | 6 files |
| Phase 30 P08 | 35 min | 2 tasks | 4 files |
| Phase 30 P09 | 13 min | 3 tasks | 3 files |
| Phase 28.1 P01 | 35 min | 3 tasks | 9 files |
| Phase 28.1 P02 | 28min | 2 tasks | 10 files |
| Phase 28.1 P03 | 50 min | 3 tasks | 6 files |
| Phase 28.1 P04 | 35min | 3 tasks | 10 files |
| Phase 28.1 P05 | 20 min | 2 tasks | 6 files |
| Phase 28.1 P06 | 40min | 3 tasks | 5 files |
| Phase 28.1 P10 | 12 min | 3 tasks | 6 files |
| Phase 28.1 P07 | 22 min | 3 tasks | 12 files |
| Phase 28.1 P08 | 25 min | 3 tasks | 10 files |
| Phase 28.1 P09 | 50 min | 3 tasks | 8 files |
| Phase 28.1 P11 | 35 min | 3 tasks | 3 files |
| Phase 28.1 P12 | 16 min | 2 tasks | 4 files |
| Phase 28.1 P13 | 15 min | 2 tasks | 3 files |
| Phase 28.1 P14 | 20 min | 3 tasks | 1 files |
| Phase 31 P01 | 17 min | 3 tasks | 7 files |
| Phase 31 P02 | 20min | 2 tasks | 17 files |
| Phase 31 P03 | 32 min | 3 tasks | 20 files |
| Phase 31 P04 | 30 min | 3 tasks | 77 files |
| Phase 31 P05 | 30min | 3 tasks | 51 files |
| Phase 31 P06 | 35 min | 3 tasks | 12 files |
| Phase 31 P08 | 40 min | 3 tasks | 11 files |
| Phase 31 P09 | about 2h | 3 tasks | 6 files |
| Phase 31 P07 | 45min | 3 tasks | 42 files |

### Current Position (earlier "Last activity" line)

Last activity: 2026-12-22 — v2.7.1 released — Fast startup and responsive UI (staged loading, non-blocking UI thread, no self-triggered reloads); interim release inside the Owner Inbox milestone (v2.8.0). Before that, 2026-12-22 — quick batch 261222-tu9 (pre-release fixes and dependency updates). Before that, 2026-12-22 — quick tasks 261222-ih3 (staged startup loading) and 261222-igx (non-blocking UI thread), merged on branch quick/startup-staged-load. Before that, 2026-12-12 — quick task 261212-kny (rustls ring -> aws-lc-rs, rustls 0.23.49). Before that, 2026-12-12 — v2.7.0 released (gsd-core 1.25.0 Sync); Owner Inbox milestone renumbered v2.7.0 → v2.8.0. Before that, 2026-12-01 — Quick batch 261201-nhb (nhc..nhg) landed; Phase 40 UAT test 14 passed on the user's decision (custom and bracket ids drawn bare, fix 3772a4d1/cb5a1a02), UAT 14/14, re-verified 8/8 passed; position stays Phase 39 (verifying)

### Quick Tasks Completed

| # | Description | Date | Commit | Directory |
|---|-------------|------|--------|-----------|
| 260325-reh | Fix 6 tech debt items from v1.0 audit | 2026-03-26 | 53b1ce5 | [260325-reh](./quick/260325-reh-fix-6-tech-debt-items-from-v1-0-audit-in/) |
| 260327-rhx | Rename project to gsd-meta-manager | 2026-03-28 | e018917 | [260327-rhx](./quick/260327-rhx-rename-the-project-to-gsd-meta-manager/) |
| 260401-t7y | Add tui-textarea + $EDITOR shell-out for archive/backlog | 2026-04-02 | 248a800 | [260401-t7y](./quick/260401-t7y-add-tui-textarea-for-markdown-viewing-an/) |
| 260403-p84 | Add PageUp/PageDown scrolling to detail screen | 2026-04-04 | 3d8d720 | [260403-p84](./quick/260403-p84-add-pageup-pagedown-scrolling-to-markdow/) |
| 260405-27p | Fix folder appears empty after returning from markdown view | 2026-04-05 | d8a578e | [260405-27p](./quick/260405-27p-fix-folder-appears-empty-after-returning/) |
| 260405-oum | Add Defaults tab to display and edit .planning/config.json settings | 2026-04-06 | 963c8a4 | [260405-oum](./quick/260405-oum-add-defaults-tab-to-display-and-edit-pla/) |
| 260405-urb | Write a README.md for GitHub | 2026-04-06 | d0130d8 | [260405-urb](./quick/260405-urb-write-a-readme-md-for-github/) |
| 260509-k9m | Extend Defaults tab: intel/graphify keys, text input, x-to-clear | 2026-05-09 | 3d77fa5 | [260509-k9m](./quick/260509-k9m-extend-defaults-tab-text-input-and-clear/) |
| 260509-zh2 | Defaults layering (~/.gsd/defaults.json), six-section layout, [d] toggle, pipeline sub-stage drill-down | 2026-05-09 | 75e80c2 | [260509-zh2](./quick/260509-zh2-defaults-layering-six-sections-pipeline/) |
| 260509-t8m | Tab-to-switch into a Claude session via tmux (overview + Sessions tab) | 2026-05-09 | ed1f3b2 | [260509-t8m](./quick/260509-t8m-tab-to-switch-to-tmux-session/) |
| 260512-ecm | Detect SECURITY.md sub-phase artifact and render Security row in Plan sub-stages | 2026-05-12 | e17afe7 | [260512-ecm](./quick/260512-ecm-add-support-for-gsd-s-optional-secure-su/) |
| 260512-epe | Auto-detect and register GSD projects from active claude sessions | 2026-05-12 | b350b46 | [260512-epe](./quick/260512-epe-auto-detect-and-register-gsd-projects-fr/) |
| 260512-eyv | Suppress "Updated" status when project state is unchanged | 2026-05-12 | 4dcd271 | [260512-eyv](./quick/260512-eyv-suppress-updated-status-when-project-sta/) |
| 260512-fe6 | Add markdown document browser tab for .planning/ rooted at active phase | 2026-05-12 | 106cbcc | [260512-fe6](./quick/260512-fe6-add-markdown-document-browser-tab-for-pl/) |
| 260515-vyt | Detect UAT.md sub-phase artifact and surface in pipeline drill-down | 2026-05-15 | de91154 | [260515-vyt](./quick/260515-vyt-add-uat-md-sub-phase-detection-to-meta-ma/) |
| 260515-w3a | Detect SPEC.md and EVAL-REVIEW.md sub-phase artifacts | 2026-05-15 | a88d82c | [260515-w3a](./quick/260515-w3a-add-spec-and-eval-review-sub-phase-detect/) |
| 260722-emn | Catch up to GSD 1.8.0: README value prop + tier 1-3 state-reader/feature updates (10 plans, 5 waves) | 2026-07-22 | ca0ad3b | [260722-emn](./quick/260722-emn-catch-up-to-gsd-1-8-0-readme-value-propo/) |
| 260728-kfx | Dedupe phases in parse_roadmap_phases so summary-checklist + Phase Details roadmaps do not list every phase twice | 2026-07-28 | df64162 | [260728-kfx](./quick/260728-kfx-dedupe-phases-in-parse-roadmap-phases-so/) |
| 260729-vmp | Let the user opt a project in to driving from the Driver tab (`o` pushes the same confirmation the dashboard's `o` does; spawn seam unchanged) | 2026-07-30 | 70157bd | [260729-vmp](./quick/260729-vmp-let-the-user-opt-a-project-in-to-driving/) |
| 260828-15f | Round-scope round-13 finding ids in `21-REVIEW.md` (`R13-` prefix) so no bare id collides with a historical phase-21 finding | 2026-08-28 | 2e44f57 | [260828-15f](./quick/260828-15f-disambiguate-round-13-finding-ids-in-pha/) |
| 260908-uqq | Fix the CLI 2.1.266 startup deadlock — release the prompt on a `prompt_release_grace` instead of waiting forever for a `system/init` that arrives only after stdin; stop labelling a pre-gate stall `spawn_failed`; put the terminal reason in `journal.jsonl`. The D-06 zero-token refusal claim is now scoped to the eager arm only, corrected at 13 sites | 2026-09-08 | 114de68, 2fb6592 | [260908-uqq](./quick/260908-uqq-fix-driver-startup-deadlock-on-cli-2-1-2/) |
| 260908-w0d | Open sessions where the user actually is: inside tmux both launch sites now open a new window on the running server, and the GUI fallback discovers the desktop's real default terminal (`xdg-terminal-exec` → `x-terminal-emulator` → candidate list) instead of taking the first hardcoded name that happens to be installed. `$TERMINAL` demoted below tmux (D-01). Separator table extended with the measured `ptyxis`/`xdg-terminal-exec` → `--` and `x-terminal-emulator` → `-e` rows; all three source-derived pins updated to keep guarding, and pin 3's previously vacuous assertion replaced | 2026-09-08 | 46318ea, 05b3592, aa457c2 | [260908-w0d](./quick/260908-w0d-prefer-tmux-for-opening-sessions-discove/) |
| 260909-s0n | for each config option provide some help text that explains the option and the choices. | 2026-09-09 | ae76ce9 | [260909-s0n-for-each-config-option-provide-some-help](./quick/260909-s0n-for-each-config-option-provide-some-help/) |
| 260910-uej | A frontmatter block that libyaml rejects for a colon-space inside an unquoted plain scalar now gets ONE conservative in-memory quote-in-place repair and a single reparse, so sentriq's 1270-byte `stopped_at` reads instead of blanking the project. Recovery is a distinct fourth outcome (`FrontmatterOutcome::Recovered`), never a silent success: the dashboard cell is prefixed `~ ` and the detail pane says the file on disk is unchanged. A still-unreadable file now carries the fault position as FILE-relative numbers — `! STATE.md unreadable (line 7)`, detail `(line 7, column 218)` — numbers only, no parser message text, per `src/driver/untrusted.rs`. Verified: `passed` 6/6, +18 tests | 2026-09-10 | 109192f, 4930e8a, 6e1911e | [260910-uej](./quick/260910-uej-state-md-frontmatter-recovery-pass-and-a/) |
| 260915-f4n | HALTED at Task 1 by its own decision rule: `Cargo.toml` already had `rust-version = "1.87"` (landed in 41a7b3f — the titled Cargo.toml bump was a no-op), so the plan measured the floor for real instead and found it FALSE — `cargo +1.87 check --all-targets --locked` and the lib/bins-only escape hatch both exit 101; only `+1.88` passes. Root cause: `ratatui` 0.30.2 and `icu_properties` 2.3.0 (both direct deps, caret reqs, locked via ordinary `cargo update`) now declare `rust-version` 1.88. No repo file changed — raising the floor to 1.88 invalidates 9 documentation/provenance sites and is a human scope decision, not a quick-task edit; the CI `msrv` gate (Task 2, fully specified) was not written pending that decision | 2026-09-15 | — | [260915-f4n](./quick/260915-f4n-bump-msrv-from-1-85-to-1-87-in-cargo-tom/) |
| 260915-hsh | Update all Cargo dependencies to latest, including major (semver-breaking) bumps. 64 packages relocked to latest semver-compatible versions; two genuine majors landed with zero source changes — `dirs` 6.0.0 → 7.0.0 (publisher continuity proved across the repo's move to Codeberg: `soc` is still sole owner of 5.0.0/5.0.1/6.0.0/7.0.0) and `process-wrap` 9.1.0 → 10.0.0 (10.0's removed panicking accessors `inner_child`/`inner_child_mut`/`into_inner_child` are never called here; `stdin`/`stdout`/`stderr` byte-identical, `ProcessGroupChild::signal`/`start_kill`/`kill`/`wait` unchanged, so the SIGTERM→grace→SIGKILL kill switch is preserved by the dep itself). `notify` held at 8.2.0 and `notify-debouncer-full` at 0.7.0 — 9.0.0-rc.5 / 0.8.0-rc.2 are still release candidates, so the CLAUDE.md "8.x not 9.0 rc" note stands and 0 rc/pre-release strings are in the lockfile. `generic-array` 0.14.7 and `unicode-width` 0.2.0 stay behind latest under upstream `=` pins (the latter via ratatui 0.29.0, reached through tui-textarea 0.7.0; clears when tui-textarea ships for ratatui 0.30). MSRV floor re-measured at **1.88.0** — unchanged, so no MSRV site moved, though its claimants shifted (`darling` 0.24.1, `ignore`, `instability` joined ratatui/time/icu). Gates: build 0, clippy -D warnings 0, tests 2005 passed / 1 failed vs a measured 2002 / 4 baseline — final failing set is a strict subset, the remainder being the environmental git-version-constants test (installed git 2.53.0) | 2026-09-15 | 6d1fdcd, 8f8b36a, bd4d1d8 | [260915-hsh](./quick/260915-hsh-update-all-cargo-dependencies-to-latest-/) |
| 260916-vqw | Sync gsd-core config and expose new options | 2026-09-17 | 26cbef715bdb3c0982a09a7bbe4e3a884355e6c1 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vqw-sync-gsd-core-config-and-expose-new-options-area-config-seve |
| 260916-vqx | Show plan token estimate and actual counts | 2026-09-17 | f330b9a | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vqx-show-plan-token-estimate-and-actual-counts-area-ui-severity |
| 260916-vr0 | Backlog tab shows empty despite non-zero count on overview | 2026-09-17 | f1cd6e9 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vr0-backlog-tab-shows-empty-despite-non-zero-count-on-overview-a |
| 260916-vr1 | Git view - show co-author model and full commit message on Enter | 2026-09-17 | 4a8094e | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vr1-git-view-show-co-author-model-and-full-commit-message-on-ent |
| 260916-vqy | Visualize execution waves per phase in roadmap | 2026-09-17 | cf676b2 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vqy-visualize-execution-waves-per-phase-in-roadmap-area-ui-sever |
| 260916-vqz | Add b keybinding to open backlog from main screen | 2026-09-17 | d256191 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/260916-vqz-add-b-keybinding-to-open-backlog-from-main-screen-area-ui-se |
| 260917-fko | Gate driver/autonomous features behind a `GSDMM_EXPERIMENTAL_FEATURES` startup flag and mark them EXPERIMENTAL in the TUI. One env read at startup (`src/app.rs:522`), one pure parse helper (`src/experimental.rs` — truthy set `1`/`true`/`yes`/`on`, ASCII-case-insensitive and whitespace-trimmed; unset, empty, `0`/`false`/`no`/`off` and anything unrecognised are OFF), one `AppContext.experimental` field, and 28 gate points threaded from it. Flag off = the driver does not exist in the TUI: ten-tab bar (widths re-derived 107→96 full, 77→69 compact), no `Shift+D`, no `D` in the shared footer hint, `sub_view_from_index(10)` and a stored `Driver` sub-view both coerce to `PhaseList`, no dashboard `r`/`x`/`o`, no driven badge, no attention-first driver float, and zero driver rows or headings in help. Flag on = the Driver pane title and the help Driver heading carry the literal `EXPERIMENTAL`. `driver_opt_in` and `driver_max_concurrent` untouched in both states (pinned by test); the `drive` CLI subcommand deliberately NOT gated because the TUI respawns itself as `current_exe() drive` and env propagation through the envelope scrub is not guaranteed. +31 tests, none deleted; gates build 0, clippy `-D warnings` 0, tests 2118 passed / 1 failed vs a 2087/1 baseline — the one failure being the environmental git-version-constants test (installed git 2.53) | 2026-09-17 | b867a6d, 509063a, 1a63521, be2473c, 83aa7a1 | [260917-fko](./quick/260917-fko-gate-driver-autonomous-features-behind-a/) |
| 260917-hc3 | Hide the `drive` subcommand from `--help` while keeping it executable for the TUI self-respawn path. One clap attribute — `#[command(hide = true)]` on `Commands::Drive` (`src/cli.rs:68`) — removes the entry from the rendered help and from nothing else: the parser, `src/main.rs`'s dispatch match, `src/driver/spawn.rs::drive_argv`'s literal `"drive"` argv token and `spawn_detached`'s `current_exe()` exec are all untouched, as is the envelope env scrub. `drive` stays deliberately NOT gated on `GSDMM_EXPERIMENTAL_FEATURES` (260917-fko's exemption stands): the respawned child's stdio is `/dev/null`, so a refusal would break the spawn path invisibly for exactly the users who did set the flag. Two tests in a new `mod tests` in `src/cli.rs`: `the_drive_subcommand_is_absent_from_rendered_help` (both `render_help()` and `render_long_help()`, with a positive control asserting the still-visible `list` entry through the same entry-shape predicate, so absence cannot pass vacuously) and `the_drive_subcommand_still_parses_and_resolves` (`Cli::try_parse_from` yields `Commands::Drive` with alias and `--command` intact). Runtime-verified on the built binary both ways. +2 tests; gates build 0, clippy `-D warnings` 0, tests 2120 passed / 1 failed vs a 2118/1 baseline, failing set identical — the environmental git-version-constants test (installed git 2.53) | 2026-09-17 | 7ca2e94, 3ff42d4 | [260917-hc3](./quick/260917-hc3-hide-the-drive-subcommand-from-help-whil/) |
| 260917-ii4 | Re-derive the git config-section constants against git 2.55.0, the version the release CI runner carries — the re-derivation the version-witness pin's own failure message prescribes, performed rather than skipped. All twelve `Documentation/RelNotes/2.44.0.adoc` … `2.55.0.adoc` were read and cross-checked against master's `Documentation/config.adoc`, `Documentation/config/alias.adoc`, `Documentation/config/hook.adoc`, `config.c` and `alias.c`. **NEITHER ARRAY CHANGED, and that is the finding rather than an omission**: class (a) — no THIRD configuration-splicing section appeared, `config.c:git_config_include()` still splices on exactly `include.path` and `includeif.<cond>.path` (near-misses examined and excluded: 2.46/2.47's `includeIf.onbranch` fixes and the `hasconfig:remote.*.url` condition are the EXISTING section; 2.52's `:(optional)` path marker tolerates a missing file rather than reading config from it; 2.47's configurable object hash / ref backend configures git's own storage; 2.56's unreleased `worktree:` condition is a new CONDITION in the existing section and is covered by construction since the subsection is never read); class (b) — no SECOND section whose value git re-parses as a git command line, `alias.c` still has a single `parse_config_key(var, "alias", …)` call site (excluded: 2.48's `remote.<n>.serverOption` and 2.44's `fetch.all` inject one fixed flag into one subsystem; 2.54/2.55's `hook.<name>.command`/`.parallel`, `hook.<event>.jobs`, `hook.jobs` family is a shell oneliner or executable path — the file's own K2 class, recorded as examined with inheritance explicitly NOT claimed since it was never driven through the child-environment-dump harness; 2.51's `-h` alias-report tightening and 2.46's alias trace logging are behaviour inside the existing section). **The load-bearing find: git 2.54 gave `alias` a SECOND SPELLING** — `[alias "co"] command = checkout`, i.e. the three-level `alias.<name>.command`, with names that may be arbitrary UTF-8 in a raw-byte case-sensitive subsection. It adds no member, because its SECTION is still `alias` and `config_key_section` reads only to the first `.`, so the new spelling is refused with no code change; a guard that had enumerated the two-level `alias.<name>` shape would have failed OPEN on it in 2.54. That also FALSIFIED an existing doc claim — `config_key_names_a_reparsed_command_section` said the subsection is not read because "`alias` has none" — repaired in place to the reason that is now true. One executable line changed in the whole task (the version literal); every other changed line begins with `///`; the four `Measured against \`git version 2.43.0\`` probe tables are byte-identical, since the 2.44→2.55 re-derivation was DOCUMENTARY and rewriting them would fabricate a measurement never taken. Gates: build 0, clippy `-D warnings` 0, tests 48 suites / 2119 passed / 2 failed / 15 ignored, failing set identical before and after. The version pin now fails LOCALLY BY DESIGN (derived against 2.55.0 vs installed 2.53.0) and is expected to go green on the CI runner's 2.55.0; the second failing slot is a per-run-flaky process test, measured across three re-runs each way, not a regression | 2026-09-17 | ef4a2a8, 86cc7dd, 9b7d42a | [260917-ii4](./quick/260917-ii4-re-derive-git-config-section-constants-a/) |
| 260917-jdi | Add `scripts/pre-tag-check.sh`, a local pre-tag dry-run of the release gates, and route CLAUDE.md's Release Process step 3 through it. The prevention chosen for the v1.7.0 publish-gate failure, and deliberately the MINIMAL one: **no CI workflow was changed**. The script reproduces `.github/workflows/release.yml` locally, before a tag exists — tag/version match (`cargo metadata … \| jq -r '.packages[0].version'` against `${ARG#v}`, the same strip CI uses; with no argument it reports the crate version instead of failing), the msrv job's `cargo +<floor> check --all-targets --locked`, `cargo build --release`, `cargo test --no-fail-fast`, `cargo clippy -- -D warnings`. Three decisions carry the design. (1) Gate 4 uses `--no-fail-fast` where CI uses plain `cargo test`, ON PURPOSE and commented as such: fail-fast stopped CI at the lib binary and the later suites never ran, which is exactly how the v1.7.0 breakage stayed invisible. (2) The MSRV floor is read from `cargo metadata`'s `rust_version` and the toolchain detected READ-ONLY via `rustup toolchain list` — never probed with `cargo +<floor> --version`, which silently auto-installs the toolchain and so both mutates the machine and lies about the skip condition; an absent floor prints a marked `SKIPPED`, never a silent pass. (3) The git-version reconciliation block greps `CONFIG_SECTION_CONSTANTS_DERIVED_AGAINST_GIT_VERSION` out of `src/envelope/policy.rs` at runtime — no version literal is baked into the script, so it cannot go stale across the next re-derivation, and an unparseable constant is a hard error because the script has then lost its subject. A mismatch is a LOUD ADVISORY, banner before the gates and repeated in the EXIT-trap summary, but never itself a failure: local git is 2.53.0 against a constant of 2.55.0, so the mismatch is the CURRENT and CORRECT state of a properly-prepared release, and hard-failing would train the operator to ignore the one warning that matters. The banner states the three facts plainly — this run cannot validate that test the way CI will, the GitHub `ubuntu-latest` runner's ambient git is the AUTHORITY for it, and a green local gate does not guarantee the publish job passes. The version-witness test's consequent local failure is EXPLAINED in the summary, not filtered: a filter there is the same class of blindness the whole task exists to remove. On this tree the script exits 1 with gates 1/2/3/5 PASS and gate 4 FAILED on exactly the three known pre-existing failures (the version witness plus the two documented `tests/driver_reattach.rs` flakes), zero gates `NOT REACHED` | 2026-09-17 | cf2219c, b0cb5be | [260917-jdi](./quick/260917-jdi-add-scripts-pre-tag-check-sh-pre-tag-rel/) |
| 260917-k6y | Close the `tests/driver_reattach.rs` spawn/write race — the two flaking tests now synchronise on the ARTIFACT, not on process liveness. Confirmed mechanism (candidate M2 in the file's own header): `live_within` polls `driver::liveness::is_run_alive`, which is nothing but a read of `/proc/<pid>/cmdline`, and the kernel populates that file at `execve` — microseconds after `spawn()`, long before the driver has established its envelope, taken its lock, written `run.json` or emitted a single journal record. The assertions then read artifacts the writer had not produced yet, which is exactly why a FAILING run took ~0.5s against ~6.1s for a passing one. Three bounded artifact waits added beside `live_within`/`gone_within` in the file's own `*_within` idiom: `observed_within` (polls `reconcile::reconcile_all` until the run **id** appears, matching the id rather than `len() == 1`), `journal_record_within` (requires a line that actually parses as `ParsedLine::Record`, because `reader::tail_lines` returns `Ok` with zero lines for a file that does not exist and an `is_ok()` test would have returned true instantly and fixed nothing) and `run_json_within` (existence only, so a completed run cannot satisfy the wait that the still-null `ended_at` assertion depends on). All three reuse `live_within`'s deadline + 25ms shape at `Duration::from_secs(30)`, each layered AFTER the existing `live_within` assertion rather than replacing it, and each fails naming exactly what never appeared. No assertion deleted or loosened, no `#[ignore]`, no `--test-threads=1`, no `sleep`, no `src/` change. Fail-first reproduced at HEAD (1 red of 6 isolated runs, at 0.53s, with BOTH arms firing together); 10/10 isolated runs green afterwards, all at ~6.24s and none at the ~0.5s failure signature. Gates: 5× `rtk proxy cargo test --no-fail-fast` → 2120 passed / 1 failed / 15 ignored in four runs and 2119/2/15 in one, the constant failure being the environmental git-version-constants pin (installed git 2.53.0 vs constants derived against 2.55.0) and run 4's extra being the separate, still-OPEN `tests/envelope_tracer.rs` `Text file busy` flake — reported, not absorbed; `./scripts/pre-tag-check.sh` exits 1 with gate 1 SKIPPED, gates 2/3/5 PASS and gate 4 failing on **exactly one** test, down from three; `rtk proxy cargo clippy -- -D warnings` clean. Module header rewritten from "THIS FILE IS FLAKY" to a closed case (M2 confirmed and closed; M1 and M3 left explicitly open, unmeasured and unclaimed; the `--test-threads=1` correction and the historical data points preserved as the record of how the wrong answer was reached twice), the `driver_reattach` half of phase 21's `deferred-items.md` closed append-only (221 insertions, 0 deletions) with `envelope_tracer` left OPEN, and `.planning/todos/pending/2026-08-18-driver-reattach-spawn-artifact-race.md` retired to `completed/` by pure `git mv`. `Cargo.toml`, `.github/`, `src/` and tags all untouched — v1.7.1 remains a separate step. Ran unisolated on the primary checkout after the #1941/#48 worktree base-check auto-degrade | 2026-09-17 | b9f1795, b2bcec0, 7b5e3e8 | [260917-k6y](./quick/260917-k6y-fix-the-two-spawn-write-races-in-tests-d/) |
| 260917-lkg | Close the `tests/envelope_tracer.rs` `Text file busy` (ETXTBSY) flake in `a_relocated_copy_of_the_stub_refuses_instead_of_acting` — the last open flake on the v1.7.1 publish gate. **The recorded diagnosis was wrong and the correction is the finding.** `deferred-items.md` called it "the classic write-then-exec race", which accuses the `std::fs::copy` just before the second exec; `strace -f -e trace=execve` against a live reproducer caught the failing syscall three times and **every one was the SANCTIONED stub**, with the relocated copy's path never appearing in a failing `execve` at all. The CONTROL leg is what flaked; the copy is a bystander. The writer is a `NamedTempFile` descriptor from `src/envelope/hooks.rs::write_stub` inherited by a SIBLING libtest thread's forked child — `O_CLOEXEC` closes it at that child's own `execve`, but not one instruction before, and in that window the child is a writer on the stub's inode. ETXTBSY is a per-INODE condition (`i_writecount`), which is precisely why the tidy-looking repair fails: closing or syncing the `File` before `persist`'s rename changes nothing, since `rename(2)` does not change the inode and the inode was already exposed to a `fork` during the pre-rename write and chmod. Two further eliminations were considered and rejected IN WRITING rather than silently — a `hard_link` for the copy (exonerated by the strace, and it would share the sanctioned inode), and a process-wide RwLock serialising writes against spawns (needs every `Command::spawn` in the binary wrapped; any missed site reinstates the flake while *looking* deterministic). The offending descriptor is therefore not ours to close, so `run_stub` waits it out: a bounded, **ETXTBSY-only** retry on `spawn()` at `Instant::now() + Duration::from_secs(30)` with 25ms polls, the `*_within` idiom `260917-k6y` established in `tests/driver_reattach.rs`. Three things carry it and none may be relaxed — only `ErrorKind::ExecutableFileBusy` retries (a bad mode gives `PermissionDenied`, a bad shebang `ENOEXEC`, and both still fail immediately under the verbatim `the generated stub is executable` wording, so the loop cannot become a swallow-all); expiry **PANICS** rather than returning a synthesised `Output`, because an exec that never happened proves nothing about refusal and `Text file busy` may never stand in for the refusal asserted; and the sleep is INSIDE the poll loop, not a fixed pre-assertion `sleep`. No assertion deleted or loosened (33 asserts after vs 29 before, zero removed), no `#[ignore]`, no `--test-threads`, no `src/` change. Fail-first MEASURED on the untouched tree: 0/70 isolated runs and 0/6 full-suite runs, then **10 failures in 200** under an 8-way contended reproducer. After: **0 ETXTBSY in 1000 contended runs** (4×200 by the executor plus an independent 200-run coordinator re-check) with the retry branch provably EXERCISED — 8 absorbed retries logged — so the fix is proven in effect, not merely absent. Gates: 9× `rtk proxy cargo test --no-fail-fast` → 2120 passed / 1 failed / 15 ignored in eight and 2119/2/15 in one, target test green in ALL nine and `Text file busy` in none; the constant failure is the environmental git-version-constants pin (git 2.53.0 vs constants derived against 2.55.0) and run 7's extra is the separate per-run-flaky `driver::run::tests::the_current_group_agrees_with_the_proc_parse`, reported not absorbed. `./scripts/pre-tag-check.sh` exits 1 with gate 1 SKIPPED, gates 2/3/5 PASS and gate 4 failing on **exactly one** test — the version witness alone. `rtk proxy cargo clippy -- -D warnings` clean. Module header gained an ETXTBSY section recording why the copy was exonerated and what the wrong fix would have been; phase 21's `deferred-items.md` closed its `envelope_tracer` half append-only (253 insertions, **0 deletions**), quoting verbatim the sentences it supersedes including `260917-k6y`'s own "stays OPEN", so the two-binary item is fully closed. **One NEW, distinct race found and deliberately left OPEN**: `the stub reads its stdin: BrokenPipe` at `run_stub`'s `write_all`, 1 in 800 contended runs and 0 in nine full-suite runs, not introduced here (that block is byte-identical before and after) and not fixed because the plausible repair touches an assertion — a hard prohibition; registered with measurements in `deferred-items.md` per the T-19-91 precedent. `Cargo.toml`, `.github/`, `src/` and tags untouched — v1.7.1 remains a separate step. Ran unisolated on the primary checkout after the #1941/#48 worktree base-check auto-degrade | 2026-09-17 | 59108b1, e505eac, 41c0b5d | [260917-lkg](./quick/260917-lkg-make-the-envelope-tracer-relocated-stub-/) |
| 260917-nhc | Close the last flake on the v1.7.1 publish gate — `driver::run::tests::the_current_group_agrees_with_the_proc_parse` — and the finding is that the PRIOR RECORDED DIAGNOSIS WAS WRONG in both of its load-bearing clauses. `260908-uqq/deferred-items.md` wrote that "No test in the tree calls `establish_own_group()`, so the cross-test `setpgid` hazard the test's own doc names is not the mechanism" and that "`getpgrp()` cannot return a stale value, so the suspect is the `/proc/<pid>/stat` field parse under the load of many test binaries running concurrently". The `/proc` parse is EXONERATED and the cross-test `setpgid` hazard IS the mechanism: no test calls `establish_own_group()` DIRECTLY, but `src/driver/mod.rs:1834` — the "visible twin, driven end to end" arm of `a_target_phase_that_renders_as_another_is_refused_at_the_seam` — reaches it TRANSITIVELY through `drive` -> `execute_run` (`src/driver/run.rs:2553`), once per `LOOK_ALIKE_PAIRS` entry. On Linux `setpgid(0, 0)` resolves against the THREAD-GROUP LEADER, not the calling thread, so a libtest worker thread moves the WHOLE shared binary's process group, and the flaky test's two reads — `current_group()` then `kernel_process_group(std::process::id())` — straddle it. **This is a TEST-SIDE race; production `/proc` parsing and group tracking are correct and `src/` outside the test module is untouched.** Evidence, not theory, following the `260917-lkg` precedent: `strace -f -e trace=setpgid,execve` caught exactly 7 `setpgid(0, 0) = 0` calls from one TID that never `execve`s (a thread, not a forked child) while the main pid's own stream carried none, and correlating against libtest's fd-1 writes under `--test-threads=1` put all 7 inside the `LOOK_ALIKE_PAIRS` loop; a non-job-leader Python parent polling `/proc/<child>/stat` watched the group transition `[2751890, 2751905]` — inherited parent group to own pid — mid-run. That also explains why it never reproduced interactively: shell job control already makes a directly-launched binary its own group leader, so the `setpgid` is a no-op and no window exists. Fail-first was MEASURED before a byte was edited: **0 failures in 39 direct runs** against **3 in 80 contended runs** under the non-leader-parent reproducer (executor re-measured 2/60 on a snapshot of the untouched HEAD binary; 5 in 140 contended overall, ~3.6%). Every reproduced failure carried the predicted signature — the `assert_eq!` LEFT value constant across runs (the parent's pgid) and the RIGHT value per-run and equal to that run's own binary pid. The fix is a seqlock read in a documented helper, `group_observations_without_a_move_within(Duration::from_secs(30))`: `current_group()`, the `/proc` parse, `current_group()` again, returning only when the bracketing reads agree, 25ms polls, and **expiry PANICS** naming the moving-group condition rather than fabricating a pair. `leading == trailing` is sufficient rather than merely suggestive because `setpgid(0, 0)` always targets the caller's own pid, so it is one-way and idempotent and the group cannot move away and back inside one window — recorded with the note that a second, differently-targeted `setpgid` would require re-deriving it. **Nothing was weakened**: the `assert_eq!` and its failure message survive BYTE-IDENTICAL, the `.expect("this process's own /proc/<pid>/stat is readable")` is retained and is explicitly NOT a retry condition (an unreadable stat file is the parse failing, not the group moving, and retrying it would hide the D-04 defect the equality exists to catch), no `#[ignore]`, no `--test-threads=1`, no bare pre-assertion `sleep` (the 25ms sleep is inside the poll loop), no assertion deleted or loosened, no equality widened. After the fix: **0 failures in 200 contended runs** by the executor plus an independent **0 in 80** coordinator re-check against its own 3/80 baseline, with the retry branch **provably EXERCISED** — 7 firings across 7 distinct runs (3.5%), absorbed on attempt 1 every time, each logging the constant-left/per-run-right signature — so this is proven in effect rather than merely absent; anti-vacuity checked by confirming the retry string present in the rebuilt binary and absent from the HEAD snapshot. Gates: ten `rtk proxy cargo test --no-fail-fast` runs, all ten **2120 passed / 1 failed / 15 ignored**, the target test green in all ten and in no `failures:` block; the sole failure every run is the environmental git-version-constants pin (local git 2.53.0 against constants re-derived against 2.55.0, expected green on the runner). **No BrokenPipe in any of the ten** — the known, deliberately-open `tests/envelope_tracer.rs` `run_stub` race did not appear and was not touched. `./scripts/pre-tag-check.sh` exits 1 with gate 1 SKIPPED, gates 2/3/5 PASS and gate 4 failing on **exactly one** test — the version witness alone, which is the state a correctly-prepared v1.7.1 is supposed to be in. `rtk proxy cargo clippy -- -D warnings` clean. The paper record moved with the code: the module header gained a cross-test `setpgid` hazard section recording the mechanism, the mover, the strace and `/proc`-watch evidence, the measured rates and both exonerations, and the test's own comment now says the hazard it called hypothetical is ACTUAL; phase 21's `deferred-items.md` closed the row append-only (**277 insertions, 0 deletions**), quoting verbatim both superseded `260908-uqq` sentences. **Two documented non-goals, both flagged for audit**: `execute_run`'s `establish_own_group()` ordering was deliberately NOT changed (T-nhc-05, dispositioned `accept`) because production `drive` is a dedicated process where the group move is correct and intended, and re-ordering production code to accommodate a shared test binary would be the wrong trade; and the mover test was not stopped, since that would mean a test-only seam in production `execute_run` or deleting a real end-to-end control arm. `Cargo.toml`, `.github/`, `src/` beyond the `run.rs` test module, and tags all untouched — v1.7.1 remains a separate step. Ran unisolated on the primary checkout after the #1941/#48 worktree base-check auto-degrade | 2026-09-17 | 0e603eb, 9ea3204, dbab7f9 | [260917-nhc](./quick/260917-nhc-close-the-last-v1-7-1-publish-gate-flake/) |
| 260925-x0v | Refuse git linked worktrees at every registration route (auto-discovery, CLI/TUI add, create-project) and prune stale worktree entries on config load | 2026-09-25 | cdd7d94 | [260925-x0v-prevent-git-linked-worktrees-from-being-](./quick/260925-x0v-prevent-git-linked-worktrees-from-being-/) |
| 260926-06g | Linux-only agent-process liveness signal for the Phase 25 running-agents view: a locked agent worktree whose lock-owner pid is dead (missing, start-time mismatch, or cwd outside the project) reads `Ended`; a `codex` process with cwd inside an agent worktree reads `Live`. /proc reading reused from `session_detector.rs` behind a single `process_probe()` seam (non-Linux: always "unknown", no guessing), fed from the existing 5s agents scan. WR-06 partly mitigated on Linux, WR-02..WR-05 untouched. Ran unisolated on the primary checkout | 2026-09-26 | 5391c2f, 95adad4, dfb3b94 | [260926-06g-use-agent-process-cwd-as-a-linux-only-li](./quick/260926-06g-use-agent-process-cwd-as-a-linux-only-li/) |
| 260926-0u3 | Session auto-discovery: a live session whose cwd is inside a git linked worktree (or a subdir of one, or a `.claude/worktrees/agent-*` path when git resolution fails) resolves to the MAIN worktree and auto-registers it once (needs `.planning/`, canonical-path dedupe, usual rules; alias from main dir name; 13 concurrent worktree sessions → one entry). The worktree itself is never registered; manual CLI/TUI add unchanged. Overrides 260925-x0v's [inferred] skip. Ran unisolated on the primary checkout | 2026-09-26 | 1690957, b19fca0, 90681d3 | [260926-0u3-auto-register-main-project-when-a-sessio](./quick/260926-0u3-auto-register-main-project-when-a-sessio/) |
| 260926-16t | Stale HANDOFF no longer shows as Paused (phase behind STATE.md current_phase, or STATE.md last_updated >1h newer than handoff timestamp/mtime; dimmed "Stale HANDOFF ignored" line in detail header, no badge/needs-human/Paused line). One `phase_progress()` (current-milestone roadmap phases, done = executed on disk or ticked if no dir) now feeds dashboard cell, Roadmap header and bands (ttbook 5/6 everywhere, was 4/6 vs 5 of 11). Ran unisolated on the primary checkout | 2026-09-26 | e05931c, 2445c8a, a992770 | [260926-16t-fix-stale-handoff-shown-as-paused-and-in](./quick/260926-16t-fix-stale-handoff-shown-as-paused-and-in/) |
| 260926-1t1 | 4a detail-view navigation model: `DetailFocus` TabBar/Content level (←/→ tabs, ↓/Enter descend with no action — Enter on Sessions no longer resumes on arrival), Esc steps up one level / q leaves, ↑ on first row → tab bar; ←/→ and [/] switch Sessions/Docs sub-tabs (Roadmap [/] unchanged, m hidden alias), digits land in content and remember last sub-tab; bracketed active tab, cyan border + ▸ on focused pane (Backlog), single Sessions border, level-aware footer + help block; `DetailRegions` per-frame rects for 4b waves pane/mouse. Ran unisolated on the primary checkout | 2026-09-26 | c2eae58, e1a704b, be23374, e88be01 | [260926-1t1-4a-detail-view-navigation-model-tab-bar-](./quick/260926-1t1-4a-detail-view-navigation-model-tab-bar-/) |
| 260926-2l4 | 4b Phases-tab Waves pane: waves section moved to top of the Phases right pane as a focusable (→/Enter in, ←/Esc out), scrollable pane (j/k, PgUp/PgDn, g/G); sub-stages collapsed to two lines; plan rows glyph+WORD state, NN-MM id, PLAN.md title, act/est tokens (token table dropped); finished waves fold/merge, current wave expanded and windowed; `e` opens PLAN.md at objective line; per-plan state kept by agents scan; waves.json + plan titles cached in refresh scan (no render I/O); Agents sub-view one-line wave strip + Enter cross-jumps Agents <-> Waves; `DetailRegions` waves pane + row rects for mouse. Ran unisolated on the primary checkout | 2026-09-26 | 067fb8c, b41ba3d, 99782db, f1ba834 | [260926-2l4-4b-phases-tab-waves-pane](./quick/260926-2l4-4b-phases-tab-waves-pane/) |
| 260926-dyf | Mouse support: click top tabs / sub-tabs / list rows (dashboard, Phases, Sessions, Agents, Waves pane) selects + focuses; double-click = Enter (incl. cross-jumps); wheel moves selection in pane under pointer; crossterm capture on at start, always off on exit/panic/editor hand-off; `preferences.mouse` default true; `M` runtime toggle with status message; help/README/GETTING-STARTED/CONFIGURATION updated; 33 new mouse_* tests. Ran unisolated on the primary checkout | 2026-09-26 | 5a1717d, 001c78b, e54ab55, d8740b7 | [260926-dyf-enable-mouse-support-in-the-tui](./quick/260926-dyf-enable-mouse-support-in-the-tui/) |
| 260926-fcp | Clear clippy lints under `cargo clippy --all-targets -- -D warnings` (12 sites / 9 lint classes in src/browser.rs, src/project_creator.rs, tests/envelope_*.rs; no `#[allow]`, no behavior change). Release gate `cargo clippy -- -D warnings` was already green and stays green. Ran unisolated on the primary checkout | 2026-09-26 | 56f5583 | [260926-fcp-clear-pre-existing-clippy-errors-so-the-](./quick/260926-fcp-clear-pre-existing-clippy-errors-so-the-/) |
| 260926-fi9 | v1-era ROADMAP phase lines parsed: plain/bold-with-tail checkbox items, bare `Phase 01: Name (…)` lines inside shipped collapses, spaced-dash headings, decimal ids. Shipped-collapse phases go to a display-only `shipped_phases` list (Roadmap shipped bands; excluded from main list, Start now, Parallel). Dedupe: one row per phase per list, field-merge (checked-if-either, higher plan counts, first non-empty name); main list wins across lists, no cross-list merge (renumbered milestones). Fixture tests/fixtures/roadmap-shapes/. Ran unisolated on the primary checkout | 2026-09-26 | d94f980, e9a4085, c458c7c | [260926-fi9-parse-v1-era-roadmap-md-phase-heading-sh](./quick/260926-fi9-parse-v1-era-roadmap-md-phase-heading-sh/) |
| 260926-gd5 | Doc key tables synced to handlers: README dashboard `n`→`c` (create project), added b/s/Tab/Ctrl+C/arrows rows, `d` = unregister only; detail tab-bar j/Space/k + non-wrapping arrows; new per-tab key table (Roadmap, Phases, Waves pane, Backlog, Git, Queue, Sessions, Agents, Config, Docs sub-tabs); GETTING-STARTED alias-then-path add dialog, `c`, sub-tab arrows; CONFIGURATION eight tabs not ten. Help-overlay/footer-vs-handler findings F1–F8 recorded in SUMMARY (no code change). Doc-only, ran unisolated | 2026-09-26 | 2a83c50, 63b7f70, 0bb3874 | [260926-gd5-fix-readme-getting-started-key-tables-ag](./quick/260926-gd5-fix-readme-getting-started-key-tables-ag/) |
| 261103-p5n | Document recorded one-off stream fixtures in TESTING.md faking section | 2026-11-03 | 7545a63 | [261103-p5n](./quick/261103-p5n-document-recorded-one-off-stream-fixture/) |
| 260917-r4c | Close the release-gate environment gap that has now cost **three** failed publishes — and do it by AUDITING THE WHOLE ENVELOPE AT ONCE rather than one tag at a time. `.github/workflows/release.yml`'s `publish` job ran plain `cargo test` (fail-fast), so each tag surfaced exactly ONE environment-dependent failure, it got fixed, and the next tag surfaced the next: v1.7.0 the git-version witness, then three local races, then v1.7.1 `tests/driver_router_conformance.rs:377::the_rust_rule_table_agrees_with_gsd_s_own_router_over_a_fixture_per_state` — which fails BY DESIGN when its GSD oracle is absent, and an `ubuntu-latest` runner has Node but no GSD. `scripts/pre-tag-check.sh` structurally could not catch this class: it validates THIS machine, where the oracle and every other ambient dependency is always present, so the local gate was green on precisely what CI was red on. **The audit**: a faithful `ubuntu-latest` lookalike container — git 2.55.0 from `ppa:git-core/ppa` (the runner's version AND the version `CONFIG_SECTION_CONSTANTS_DERIVED_AGAINST_GIT_VERSION` records), Node 24 from NodeSource, `gh` 2.101.0 from the same `cli.github.com` apt repo GitHub's image uses, rustc stable + the 1.88.0 MSRV floor, non-root uid 1000, and a deliberately empty `HOME` with no `~/.claude` — then `cargo test --no-fail-fast`. All 45 integration binaries plus lib, bin and doc-tests RAN (verified by diffing the `Running tests/` list against `ls tests/*.rs`): **2118 passed, 3 failed**, the complete set. (1) the conformance oracle at `driver_router_conformance.rs:377` — the genuine runner failure. (2) and (3) `src/envelope/policy.rs:9478`'s two `gh api` grammar pins, `every_gh_api_value_opt_really_takes_a_separate_value_on_the_installed_gh` and `the_forge_value_opts_gh_half_is_pinned_two_sided_and_the_glab_half_cannot_be`, which failed only because the FIRST image build omitted `gh`; `ubuntu-latest` ships it, and with 2.101.0 present both PASS — a container-fidelity gap, not a runner failure, and the reason the image now installs `gh` from the runner's own repo. The git-version witness PASSES in the container, closing v1.7.0's item on the runner. **The fix PROVIDES the dependency rather than switching the check off**: `GSD_META_MANAGER_ALLOW_MISSING_ORACLE` is set NOWHERE — it would make the conformance run vacuous, reporting green while checking nothing, which is the fail-open shape this codebase repeatedly rejects (WR-07). New `scripts/install-conformance-oracle.sh` reads `GSD_CORE_SYNCED_VERSION` out of `src/state_reader/config_json.rs` AT RUN TIME — no version literal is baked into a script or a workflow, the same staleness argument `pre-tag-check.sh`'s constant extraction makes — installs that exact pinned `@opengsd/gsd-core`, links it onto `Oracle::resolve()`'s FIRST branch at `$HOME/.claude/gsd-core` (so no `$GITHUB_PATH` surgery is needed across steps), and **verifies the oracle actually answers** a real `query init.manager` against a throwaway fixture before exiting 0, so the step cannot succeed while leaving the test vacuous. Two traps recorded: the npm package's `gsd-core/` carries no `VERSION` file, and `gsd-tools --version` exits non-zero with `Unknown flag: --version`, so neither is a liveness probe. The `publish` job gains `actions/setup-node@v4` (24) and that script BEFORE `Test`, and `Test` moves to `cargo test --no-fail-fast` — the root cause of the three-tag cycle, and the change that finally makes CI and `pre-tag-check.sh` gate 4 agree. The `msrv` job is byte-identical and **no new workflow file was created** (explicitly declined). `scripts/pre-tag-check.sh` gains `--container`: it builds `scripts/pre-tag-check.Dockerfile` and re-runs ITSELF inside it after running the same provisioning script CI runs, so a green container run certifies the publish job. The dispatch sits AFTER the `RULE`/`THIN` definitions and BEFORE the `trap ... EXIT`, which is what makes "a bare invocation behaves exactly as today" structural rather than hoped-for; `PRE_TAG_CHECK_IN_CONTAINER` guards recursion, and **there is deliberately no fallback** — no usable runtime is a loud hard error and exit 1, because a silent fallback to the local run would recreate the exact blind spot the flag exists to close. Verified independently by the coordinator: `./scripts/pre-tag-check.sh --container` exit 0 with gates 2/3/5 PASS, gate 4 PASS, the git banner reading **MATCH** (2.55.0 == 2.55.0), 48 `test result: ok` and zero FAILED, all three previously-failing tests green; the bare local run unchanged at exit 1 with gate 4 failing on **exactly one** test, the version witness alone; `rtk proxy cargo clippy -- -D warnings` clean; `--bogus` still exits 2, `--help` 0, the recursion guard 2, and a forced bogus runtime fails loudly at exit 1 having certified nothing. `src/`, `Cargo.toml` and `Cargo.lock` are untouched, no test was `#[ignore]`d, no tag cut — v1.7.2 remains a separate step. **One newly-observed, deliberately-open item**: a BrokenPipe at `tests/envelope_interior_path.rs:1068` in that file's own `drive` closure (the guard child refuses and exits before the parent finishes writing stdin) — a DIFFERENT site from the known `envelope_tracer.rs` `run_stub` race, seen once on a fully loaded dev machine and measured 0/30 uncontended, 0/12 whole-binary and absent from every container run; reported, not fixed and not absorbed. Ran unisolated on the primary checkout after the #1941/#48 worktree base-check auto-degrade | 2026-09-17 | 4799cb2, 3594ddf, 087a6ef | [260917-r4c](./quick/260917-r4c-provision-the-conformance-oracle-on-the-/) |
| 260922-hdh | Show registered projects whose folder is missing in red | 2026-09-22 | 0e112b2 | .planning/quick/260922-hdh-show-registered-projects-whose-folder-is-missing-in-red-todo |
| 260922-hdi | Filter the config screen by typing slash | 2026-09-22 | b90ef32 | .planning/quick/260922-hdi-filter-the-config-screen-by-typing-slash-todo-planning-todos |
| 260922-hdj | Support Codex as well as Claude as the agent runtime (MVP slice) | 2026-09-22 | 862c038 | .planning/quick/260922-hdj-support-codex-as-well-as-claude-as-the-agent-runtime-todo-pl |
| 260923-lr8 | Fix tmux pane TTY match bug (exact match) | 2026-09-23 | 7cf6910 | .planning/quick/260923-lr8-fix-tmux-pane-tty-match-bug-in-src-terminal-switch-rs-exact |
| 260923-lr9 | Detect interactive Codex CLI sessions (detection + badge + tmux switch, no resume) | 2026-09-23 | 45c2138 | .planning/quick/260923-lr9-detect-interactive-codex-cli-sessions-detection-badge-tmux-s |
| 260923-lra | README macOS note: /proc-based session detection, best-effort Codex | 2026-09-23 | 25dce1e | .planning/quick/260923-lra-readme-macos-note-live-session-detection-claude-and-codex-re |
| 260923-md1 | Roadmap tab renders phases as a left-to-right dependency graph (pure layout in `src/ui/roadmap_graph.rs`: longest-path layering, chain rows, ┬/└/┘ fan-out/fan-in junctions, reference rows for undrawable edges, cycle/unknown-dep notes) with milestone boundaries (ROADMAP `Phases A-B` ranges → header band + row-end `(M3 → M4: name)` labels, active milestone highlighted); graph default, `v` toggles the old box list | 2026-09-23 | 10a0bf3 | [260923-md1-roadmap-dependency-graph-view-with-miles](./quick/260923-md1-roadmap-dependency-graph-view-with-miles/) |
| 260924-drx | Backlog tab: Enter focuses a scrollable content pane (side-by-side at >=100 cols), j/k PgUp/PgDn scroll it, Enter/Esc close; `e` opens ROADMAP.md at the item's heading line (`$EDITOR +N`) | 2026-09-24 | a723b3a | [260924-drx-backlog-tab-enter-to-focus-scrollable-co](./quick/260924-drx-backlog-tab-enter-to-focus-scrollable-co/) |
| 260926-gtk | Config re-sync to gsd-core 1.15.0: planner.stall_detection_enabled + workflow.ui_interaction_capture rows, DEFAULTS_OPTION_COUNT 132, synced commit v1.14.0-111-gec81d0d10 (version stays 1.14.0) | 2026-09-26 | 6da18c3 | .planning/quick/260926-gtk-config-re-sync-to-gsd-core-1-15-0-release-1-15-0-ec81d0d-add |
| 260926-gtl | Roadmap parser parity with gsd-core 1.15.0: plural/range Depends-on refs, hard-wrapped Goal, letter-suffixed phase/plan ids | 2026-09-26 | dd3c835 | .planning/quick/260926-gtl-roadmap-parser-parity-with-gsd-core-1-15-0-port-phase-dep-re |
| 260926-gtm | Codex install awareness for gsd-core 1.15.0: resolve ~/.codex gsd-tools, scrub inherited GSD_RUNTIME from codex child | 2026-09-26 | ea92175 | .planning/quick/260926-gtm-codex-install-awareness-for-gsd-core-1-15-0-gsd-tools-resolv |
| 260926-gtn | Surface gsd-core 1.15.0 review/verification state: REVIEW-DISPOSITION open/deferred counts, VERIFICATION unparseable + router park, Verify hint | 2026-09-26 | 1d18eac | .planning/quick/260926-gtn-surface-gsd-core-1-15-0-review-verification-state-read-revie |
| 260926-j0a | README GSD compatibility note (synced 1.15.0 branch / oracle 1.14.0, drift test) + installed-gsd-core detection (project-local over global, claude/codex; Config tab, dashboard newer-only warning, startup line) | 2026-09-26 | ac7a64a | .planning/quick/260926-j0a-readme-gsd-compatibility-note-installed- |
| 260926-jnf | Mask secret config values in Cfg tab (`•••••••• (set)`/`(unset)`, known-key list + name heuristic, edit never prefills) + typed rows for runtime/context_profile/agent_skills/tavily_search/ref_search/perplexity/jina (count 139) | 2026-09-26 | 845a706 | .planning/quick/260926-jnf-mask-secret-config-values-in-cfg-tab-add |
| 260926-kes | Mouse row interaction on remaining detail tabs: click-select through scroll offsets, double-click=Enter (Queue excluded), Roadmap fold markers, Docs tree/sub-tabs, Cfg key+value columns and chooser, pane-under-pointer wheel for Backlog/Git/Driver | 2026-09-26 | c9ac9af | .planning/quick/260926-kes-mouse-row-interaction-on-remaining-detai |
| 260927-gi9 | Fix Roadmap lane gutter reserving width for folded milestones (lanes laid out over visible rows only) | 2026-09-27 | 2860a12 | [260927-gi9-fix-roadmap-lane-gutter-reserving-width-](./quick/260927-gi9-fix-roadmap-lane-gutter-reserving-width-/) |
| 260927-t3s | In 7:cfg, let me type [g] to switch to editing global settings instead of project settings. UX: It should always be clear whether I'm editing global or project settings. | 2026-09-28 | 6c93cae | [260927-t3s-in-7-cfg-let-me-type-g-to-switch-to-edit](./quick/260927-t3s-in-7-cfg-let-me-type-g-to-switch-to-edit/) |
| 260929-g9u | One minor change necessary, when using arrow down from 7:Cfg it should land on Project \| Global. It's mouse selectable but only switchable with g. It also needs arrow-keys support. | 2026-09-29 | ff3a19d | [260929-g9u-one-minor-change-necessary-when-using-ar](./quick/260929-g9u-one-minor-change-necessary-when-using-ar/) |
| 260929-szq | Display completed-but-unmerged worktree work distinctly from merged work (◐ unmerged + @branch hint + dashboard ◐N) | 2026-09-30 | 0d6cca6 | [260929-szq-display-completed-but-unmerged-worktree-](./quick/260929-szq-display-completed-but-unmerged-worktree-/) |
| 260930-vvk | Positional project target on top-level CLI opens TUI directly in that project's view | 2026-10-01 | 333d163 | [260930-vvk-accept-an-optional-positional-project-ta](./quick/260930-vvk-accept-an-optional-positional-project-ta/) |
| 261004-gsd-expansion | Update README GSD expansion to "Git. Ship. Done." | 2026-10-04 | d4ef6ae | [261004-gsd-expansion-update-readme-gsd-expansion-to-git-ship-done](./quick/261004-gsd-expansion-update-readme-gsd-expansion-to-git-ship-done/) |
| 261004-readme-accuracy | README accuracy pass: define GSD up front, drop per-version pins, dedupe Features/Quick start, sync --help block and clap about with Cargo description, fix Config `g` key | 2026-10-04 | 8316e7c | [261004-readme-accuracy](./quick/261004-readme-accuracy/) |
| 261006-wtp | Show worktree-only roadmap phases (ghost nodes + dashboard hint) | 2026-10-06 | 23a947f | [261006-wtp](./quick/261006-wtp-show-worktree-only-roadmap-phases/) |
| 261006-git-lanes-gitk-tracks | Git view: draw merges as gitk-style lane tracks (`--topo-order`, `%H %P`, pure `assign_lanes`) | 2026-10-06 | 10acfd9 | [261006-git-lanes-gitk-tracks](./quick/261006-git-lanes-gitk-tracks/) |
| 261006-arc | Archive view re-reads its file after `$EDITOR` exits (twin of browser fix) | 2026-10-06 | see git log | [261006-arc-archive-editor-refresh](./quick/261006-arc-archive-editor-refresh/) |
| 261006-cfg-config-view-defaults | Config view: Project view no longer shows global defaults as effective (built-in default dimmed); 7:Cfg `/` search matches values | 2026-10-06 | 4c5c71b | [261006-cfg-config-view-defaults](./quick/261006-cfg-config-view-defaults/) |
| 261006-prefs | Global settings editor: dashboard `G` Preferences screen (default_runtime, driver_max_concurrent), `g` Config Global scope; scopes labelled 'template for NEW projects' / 'this project only' | 2026-10-06 | 0e55bf2 | [261006-prefs-global-settings-editor](./quick/261006-prefs-global-settings-editor/) |
| 261006-badge | Width-stable badge glyphs (`‖` paused, `◷` external-job replace emoji-wide ⏸/⏳) | 2026-10-06 | a23b6ca | [261006-badge-glyphs-width-stable](./quick/261006-badge-glyphs-width-stable/) |
| 261006-confirm | Modal Yes/No popup for destructive confirmations (delete, queue delete, driver confirm; No focused by default) | 2026-10-06 | 3140a5b | [261006-confirm-popup](./quick/261006-confirm-popup/) |
| 261006-editor | Browser file cache reloads after `$EDITOR` exits (`App::refresh_after_editor`) | 2026-10-06 | e90be67 | [261006-editor-cache-reload](./quick/261006-editor-cache-reload/) |
| 261006-cfr | Config `/` filter keeps the row under edit visible; remove dead `from_defaults` layering | 2026-10-06 | c3c9d95 | [261006-cfr](./quick/261006-cfr-config-filter-edit-and-dead-defaults/) |
| 261006-cpp | Create-project confirm uses the shared Yes/No popup (default Yes); click on [ Yes ]/[ No ] works on all four confirm popups | 2026-10-06 | aa34fde | [261006-cpp-create-confirm-popup-mouse](./quick/261006-cpp-create-confirm-popup-mouse/) |
| 261006-ujx | Roadmap tab: rounded lane curves and ANSI colour per UX spec; shared LANE_PALETTE | 2026-10-06 | 8e29ddf | [261006-ujx-roadmap-tab-rounded-lane-curves-and-ansi](./quick/261006-ujx-roadmap-tab-rounded-lane-curves-and-ansi/) |
| 261012-jqb | Config key delta for gsd-core v1.16.0 (gates removals, confirm_milestone_scope, audit.enabled, help refresh) | 2026-10-12 | 467a82d | .planning/quick/261012-jqb-config-key-delta-for-gsd-core-v1-16-0-tag-v1-16-0-87e87d34b |
| 261012-jqc | Honour GSD_HOME for global defaults.json | 2026-10-12 | d042dd6 | .planning/quick/261012-jqc-honour-gsd-home-for-global-defaults-upstream-documents-globa |
| 261012-kee | gsd-core v1.16.0 sync finale: baseline constants, sync doc, README, queue_md comments, GSD_HOME key-file help, clippy fix | 2026-10-12 | faf3eeb | [261012-kee-gsd-core-v1-16-0-sync-finale-baseline-co](./quick/261012-kee-gsd-core-v1-16-0-sync-finale-baseline-co/) |
| 261014-0jv | Phase plans held only in a linked git worktree are browsable in the Phases Waves pane ("plans in worktree <name> (<branch>)") with Roadmap counts + `@ref` badge | 2026-10-14 | 14aa20c | [261014-0jv-make-phase-plans-that-exist-only-in-a-li](./quick/261014-0jv-make-phase-plans-that-exist-only-in-a-li/) |
| 261016-dx3 | Sync baseline to gsd-core v1.17.0: set GSD_CORE_SYNCED_VERSION/COMMIT/TREE_VERSION in src/state_reader/config_json.rs to 1.17.0 / v1.17.0 / 1.17.0; in docs/GSD-CORE-SYNC.md add a v1.17.0 delta section (no config key or default changes; schema/defaults manifests unchanged; capability manifests only changed runtime-only fields), add the templated review.effort.<slug> family (new upstream key review.effort.opencode) to the pass-through table next to review.models.<cli>, bump the re-measure recipe to REF=v1.18.0 / PREV=v1.17.0; update the README.md "synced against gsd-core X" note; DEFAULTS_OPTION_COUNT stays 135; doc/README/constants are tied by tests (the_gsd_core_sync_baseline_is_recorded and sync-record/README tests in detail.rs) so keep them in one commit. Upstream clone at ~/projects/node/gsd-core (tags v1.16.0, v1.17.0). | 2026-10-16 | a254c32 | .planning/quick/261016-dx3-sync-baseline-to-gsd-core-v1-17-0-set-gs |
| 261016-dx4 | Emit /gsd-<name> instead of /gsd:<name> (upstream gsd-core e288f4ab2, #4859: colon form is now unregistered): change app-generated colon-form commands in src/state_reader/queue_md.rs fallback suggestions (~314-333) and doc comments (~36-38, ~284-289), backlog enqueue at src/ui/screens/detail.rs ~5621, on-screen hints at detail.rs ~7128 and ~8756-8779; update tests asserting the colon form (detail.rs ~26107-26131, queue_md tests); add a send-time compat rewrite /gsd:<name> -> /gsd-<name> when dispatching to Claude (analogous to codex_command's rewrite for Codex; src/executor/runtime.rs / src/executor/claude.rs) so colon entries already in users' QUEUE.md keep working (INFERRED decision, record it); keep GSD_COMMAND_PREFIXES accepting both forms; do NOT add /gsd-core:gsd-<name> plugin support; also update README/docs/* mentions of the /gsd: form for app-emitted commands. | 2026-10-16 | 21085da | .planning/quick/261016-dx4-emit-gsd-name-instead-of-gsd-name-upstre |
| 261016-dx5 | Fix status misclassification in classify_status (src/app.rs): it matches the word "complete", so a STATE body status like "Phase complete — ready for verification" (written by gsd-core 1.17.0 `phase complete`, upstream fde7d4e80, for the next phase) is likely shown as Complete. First confirm with a failing test; if real, fix so that string classifies as awaiting verification / not complete (closest existing status variant; check upstream status vocabulary in ~/projects/node/gsd-core), plus a test for "Ready to execute". If not a bug, record that and make no code change. | 2026-10-16 | e45c571 | .planning/quick/261016-dx5-fix-status-misclassification-in-classify |
| 261019-foc | gsd-core v1.18.0 sync baseline | 2026-10-19 | 8c3dea2 | [261019-foc-gsd-core-v1-18-0-sync-baseline](./quick/261019-foc-gsd-core-v1-18-0-sync-baseline/) |
| 261019-guw | Fix two config.json defects: strict_known_registries type, and unlocked non-atomic writes | 2026-10-19 | 76bbac1 | [261019-guw-fix-two-config-json-defects-strict-known](./quick/261019-guw-fix-two-config-json-defects-strict-known/) |
| 261019-hqu | README: Where it fits in the GSD ecosystem | 2026-10-19 | 8c022ad | [261019-hqu-readme-where-it-fits-in-the-gsd-ecosyste](./quick/261019-hqu-readme-where-it-fits-in-the-gsd-ecosyste/) |
| 261020-f80 | Hide sibling driver run dirs in bwrap sandbox + fix auth.rs doc comment | 2026-10-20 | c84bb25 | [261020-f80-hide-sibling-driver-run-dirs-in-bwrap-sa](./quick/261020-f80-hide-sibling-driver-run-dirs-in-bwrap-sa/) |
| 261020-vxg | Fix non-Linux build breaks (macOS, Windows) and add CI cargo check for non-Linux targets | 2026-10-20 | 946508b | [261020-vxg-fix-non-linux-build-breaks-macos-windows](./quick/261020-vxg-fix-non-linux-build-breaks-macos-windows/) |
| 261021-0jg | Cross-target clippy cleanup and macOS unsandboxed launch portability (D-31) | 2026-10-21 | 794af4b | [261021-0jg-cross-target-clippy-cleanup-and-macos-un](./quick/261021-0jg-cross-target-clippy-cleanup-and-macos-un/) |
| 261021-101 | Fix Phase 30 review findings WR-07 WR-02 IN-04 | 2026-10-21 | 524ba05 | [261021-101-fix-phase-30-review-findings-wr-07-wr-02](./quick/261021-101-fix-phase-30-review-findings-wr-07-wr-02/) |
| 261021-1id | Make TUI status glyphs width-safe across terminals (EAW Neutral, non-emoji glyph registry + width test; Driver labels DIM) | 2026-10-21 | 7bd6e15 | [261021-1id-make-tui-status-glyphs-width-safe-across](./quick/261021-1id-make-tui-status-glyphs-width-safe-across/) |
| 261021-1if | Remove macOS socket-path run-id length limit for driverctl socket (fixed-length hashed fallback name) | 2026-10-21 | dffb6c9 | [261021-1if-remove-macos-socket-path-run-id-length-l](./quick/261021-1if-remove-macos-socket-path-run-id-length-l/) |
| 261022-wtw | Remove the Detail screen Roadmap box view (v key), obsolete now that the Roadmap tab shows the lanes | 2026-10-23 | 460a219 | [261022-wtw-remove-the-detail-screen-roadmap-box-vie](./quick/261022-wtw-remove-the-detail-screen-roadmap-box-vie/) |
| 261023-05k | Dashboard `/` filter matches workstream text: the filter must match a project when the query matches any workstream's milestone id/name, workstream dir name, or focus phase name/number (e.g. `voice`, `v0.14`, `push-to-talk`). Regression tests with the sentriq-shaped fixture. | 2026-10-23 | c84e645 | .planning/quick/261023-05k-dashboard-filter-matches-workstream-text-the-filter-must-mat |
| 261023-05m | Stale-lock fallback prefers a real unfinished phase: when a workstream's milestone.lock claim is older than GSD's 4 h TTL (or absent), WorkstreamState::focus_phase_number (src/state_reader/workstreams.rs) falls back to the established rule which can pick a phase with no directory (sentriq v0.14 picks P27 while 28 is partial 7/9 and 23-26 executed). Make the fallback prefer a real (has directory), unfinished phase (e.g. lowest-numbered in-progress phase with plans), falling back to the old rule only when none exists. Regression tests using the sentriq-shaped fixture with a lapsed claim. | 2026-10-23 | 981da0e | .planning/quick/261023-05m-stale-lock-fallback-prefers-a-real-unfinished-phase-when-a-w |
| 261023-05g | Detail screen Roadmap header reflects workstream milestones: the Roadmap tab header line (today e.g. `v0.12 … 8 of 9 phases done`, project-only) must also summarise each workstream's milestone (e.g. `ws v0.13 7/7 · ws v0.14 4/6`), consistent with the workstream bands added in d1b1457 (src/ui/screens/detail.rs roadmap_model_at / render_roadmap, app.rs workstream_milestone_label). Regression test with the sentriq-shaped fixture. Background: .planning/debug/resolved/workstreams-not-surfaced.md (unresolved list). Do not touch the removed `v` box view. | 2026-10-23 | 3edc4ec | .planning/quick/261023-05g-detail-screen-roadmap-header-reflects-workstream-milestones |
| 261023-05h | Detail screen Docs tab includes each workstream's planning docs (STATE.md, ROADMAP.md, REQUIREMENTS.md, MILESTONE-CONTEXT.md, HANDOFF.json if listed, phase docs under workstreams/<dir>/phases/) grouped or labelled by workstream (e.g. a `ws v0.14 — Voice Mechanic` group or `ws v0.14` prefix), and Docs > Milestones shows workstream milestones too. Opening a workstream doc must open the file under .planning/workstreams/<dir>/. Regression tests with the sentriq-shaped fixture; root docs unchanged for flat projects. | 2026-10-23 | b44d462 | .planning/quick/261023-05h-detail-screen-docs-tab-includes-each-workstream-s-planning-d |
| 261023-05i | Agent and worktree details for workstream phases: wherever root phases show agents-scan data (worktree badge, worktree-held plan counts, unmerged post-pass, Enter-to-agent / Sessions>Agents cross-jump in the Detail 1:Roadmap and 2:Phases tabs), show them for workstream phases too, matching worktrees whose .planning copy or branch belongs to that workstream (workstreams/<dir>/phases/...), never attributing the project's Phase N worktree plans to a workstream's Phase N (agent_view_of in detail.rs currently refuses workstream phases). Regression tests including the same-number collision (root P16 vs v0.13 P16). | 2026-10-23 | 0b0ccaa | .planning/quick/261023-05i-agent-and-worktree-details-for-workstream-phases-wherever-ro |
| 261023-05j | Dashboard row colour, attention badges, footer/summary counts and sort account for workstreams: a project whose root is phase_complete but has an executing workstream must not count as `done` (sentriq footer today says `1 done` while v0.14 is executing); derive an aggregate status from root + workstreams (most-active / most-attention wins) for colour, badge, footer counts and sort, in src/ui/screens/normal.rs and app.rs classify_status. Regression tests with the sentriq-shaped fixture; flat projects unchanged. | 2026-10-23 | 9491184 | .planning/quick/261023-05j-dashboard-row-colour-attention-badges-footer-summary-counts |
| 261023-05l | Workstream with no roadmap phases gets a minimal band: on the Detail Roadmap tab (and wherever a workstream band/row is drawn, e.g. Phases list), a workstream whose roadmap lists no phases currently draws nothing because the layout skips member-less bands; give it a minimal representation (band header `ws vX.Y — Name` plus a dim placeholder line like `no phases on roadmap yet` with its status), foldable like other bands, without breaking selection/cursor indexing. Regression tests. | 2026-10-23 | e6d0ca9 | .planning/quick/261023-05l-workstream-with-no-roadmap-phases-gets-a-minimal-band-on-the |
| 261023-p51 | bound pre-tag-check --container Docker storage (cache cap, label-scoped prune, --clean) | 2026-10-23 | 062d4b3 | [261023-p51-bound-pre-tag-check-container-storage](./quick/261023-p51-bound-pre-tag-check-container-storage/) |
| 261023-pxh | Fix crate packaging excludes (root-anchor /assets/) and add pre-tag-check gate 6 cargo package --locked | 2026-10-23 | eccf0fe | [261023-pxh-fix-crate-packaging-excludes-and-add-pre](./quick/261023-pxh-fix-crate-packaging-excludes-and-add-pre/) |
| 261023-qs8 | Fix flaky driverctl_race two-writers direction-lock test (two-way lock handshake; 22/200 -> 0/200 in container) | 2026-10-23 | 5ee12e1 | [261023-qs8-fix-flaky-driverctl-race-two-writers-dir](./quick/261023-qs8-fix-flaky-driverctl-race-two-writers-dir/) |
| 261023-v1s | fix flaky driverctl_race editor_race_smoke (product give-back race + test quiet splice); also driverctl_serve flood and driver_lock SIGKILL flakes | 2026-10-24 | 58acaa2 | [261023-v1s-fix-flaky-editor-race-smoke-test-in-driv](./quick/261023-v1s-fix-flaky-editor-race-smoke-test-in-driv/) |
| 261027-184 | Sync against gsd-core v1.19.0: model git.repo_tagging, bump synced constants, update README and GSD-CORE-SYNC doc | 2026-10-27 | 3cda6eb | [261027-184-sync-against-gsd-core-v1-19-0-model-git-](./quick/261027-184-sync-against-gsd-core-v1-19-0-model-git-/) |
| 261028-n0v | Session detector CR-01: -r/--resume binds its successor unconditionally (src/session_detector.rs ~726-734); --resume takes an optional value, so reject an option-shaped successor for -r/--resume only and fix the pinning test in detail.rs. Todo: .planning/todos/pending/2026-10-24-session-detector-resume-optional-arity.md | 2026-10-28 | 30dcf32 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n0v-session-detector-cr-01-r-resume-binds-its-successor-uncondit |
| 261028-n0w | Session detector CR-02: wire_forms() in src/ui/screens/detail.rs covers only 4 of 6 spellings and misses --session-id=<id> and --session-id <id>; add rows plus a count-coupling control. Todo: .planning/todos/pending/2026-10-25-session-detector-wire-forms-omit-session-id.md | 2026-10-28 | a49d935 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n0w-session-detector-cr-02-wire-forms-in-src-ui-screens-detail-r |
| 261028-n0x | Phase 19 surviving pin gaps T-19-72/T-19-73: add a scan.rs test that ExternalScanner::Absent never changes is_clean (src/envelope/scan.rs ~188) and a CredentialSource drift test rejecting a literal-token variant (src/config.rs ~440). Todo: .planning/todos/pending/2026-10-25-phase-19-surviving-pin-gaps-scan-and-credential-source.md | 2026-10-28 | e573c7d | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n0x-phase-19-surviving-pin-gaps-t-19-72-t-19-73-add-a-scan-rs-te |
| 261028-n0y | Phase 26.1 IN-06/IN-09: fix gapcount STATUS_RE value boundary/newline crossing/BOM used by drift.py (still run by scripts/launcher-acceptance.sh and scripts/prompt-acceptance.sh); check IN-09 in drift.py. Todo: .planning/todos/pending/2026-10-28-gapcount-status-re-value-boundary-used-by-drift-py.md | 2026-10-28 | 3eb4920 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n0y-phase-26-1-in-06-in-09-fix-gapcount-status-re-value-boundary |
| 261028-n0z | Phase 30 WR-08/WR-09/WR-10: DIRECTION.md give-back NOREPLACE rename on ENOENT (WR-10), DIRECTION.lock O_NOFOLLOW + regular-file check (WR-08), read_run_file 1 MiB cap (WR-09). Todos: .planning/todos/pending/2026-10-28-direction-give-back-enoent-loses-save.md and .planning/todos/pending/2026-10-28-direction-lock-nofollow-and-run-file-read-cap.md; fix text in .planning/phases/30-driver-tab-on-direction-md/30-REVIEW.md | 2026-10-28 | be597ed | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n0z-phase-30-wr-08-wr-09-wr-10-direction-md-give-back-noreplace |
| 261028-n10 | rustfmt: cargo fmt --check fails on one hunk around src/ui/screens/detail.rs:14890; fix it so cargo fmt --check is clean. | 2026-10-28 | f393df5 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n10-rustfmt-cargo-fmt-check-fails-on-one-hunk-around-src-ui-scre |
| 261028-n11 | Enable TUI driver launch and steering on macOS (decision: enable, resolves 28-REVIEW WR-05): widen can_steer() at src/ui/screens/driver_steer.rs:43-45 and the TUI linux-only cfg arms gating launch/steer/stop, portable host_name. If bigger than a quick task, record a phase-sized backlog item instead. Todo: .planning/todos/pending/2026-10-27-enable-tui-driver-launch-and-steering-on-macos.md | 2026-10-28 | b5f308f | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n11-enable-tui-driver-launch-and-steering-on-macos-decision-enab |
| 261028-n12 | Triage open review findings: Phase 28 (28-REVIEW-DISPOSITION.md WR-01..06, IN-01..04; WR-05 resolved by task 7, WR-06 likely covered by 28.1), Phase 31 (12 findings), Phase 30 remaining findings (30-REVIEW-DISPOSITION.md). Fix small real ones, otherwise record skipped/deferred with reason in the disposition file; each deferred becomes a todo. | 2026-10-28 | a29fcc8 | /home/blk/projects/rust/gsd-meta-manager/.planning/quick/261028-n12-triage-open-review-findings-phase-28-28-review-disposition-m |
| 261028-t3d | Harden lock and state-file opens against FIFO/symlink blocking: apply the acquire_at guard (O_NOFOLLOW, nonblocking open, regular-file + single-link check, size cap; see batch 261028-n0u WR-10/WR-08) to src/driver/lock.rs probe_at and read_holder_at (Phase 27 WR-04, Phase 30 WR-11, Phase 31 WR-01) and to the startup opens of DIRECTION.lock in src/driverctl/serve.rs ~934-939 and state.json in src/driverctl/store.rs ~644 (Phase 27 WR-03); close the pending todo about two other lock-file opens lacking these guards if it is the same set; factor a shared helper where natural; add tests that a planted FIFO does not block and a symlink is refused; update dispositions to fixed in phases 27, 30, 31 | 2026-10-28 | 523aa75 | .planning/quick/261028-t3d-harden-lock-and-state-file-opens-against-fifo-symlink-blocki |
| 261028-t3e | Keep the human's save when DIRECTION.md is missing at the first exchange-back in src/driver/direction.rs run_loop ~901-914 (Phase 30 WR-12, Phase 31 WR-03, completes WR-10): the save must not be left at a hidden temp file the next sweep deletes nor error, while a crashed run must still never dispatch on a missing DIRECTION.md (see the Phase 28 WR-04 deferral reasoning); add a test; update dispositions to fixed in phases 30, 31 | 2026-10-28 | b407eb7 | .planning/quick/261028-t3e-keep-the-human-s-save-when-direction-md-is-missing-at-the-fi |
| 261028-t3f | Make host settings merge fail closed in src/launcher/config_dir.rs ~583-616 (Phase 28 WR-08, Phase 29 WR-02): a host hooks or permissions value that is not a JSON object must never replace the launcher's gate hooks or deny list; add tests for string, array, null and number host values; update dispositions to fixed in phases 28, 29 | 2026-10-28 | 5dfbeb6 | .planning/quick/261028-t3f-make-host-settings-merge-fail-closed-in-src-launcher-config |
| 261028-v2z | Fix WR-13: managed_settings nested wrong-shape host values fail closed | 2026-10-28 | 40870ca | [261028-v2z-fix-wr-13-managed-settings-nested-wrong-](./quick/261028-v2z-fix-wr-13-managed-settings-nested-wrong-/) |
| 261029-1dp | Close v2.0 audit blockers A-F: SAFE-04 stdout redaction, supersede CTRL-02/03 TRANS-01/04/05 STEER-02, CTRL-05 partial, drop AgentRuntime, 28.1 probe closed | 2026-10-29 | 0d18fe9 | [261029-1dp-close-v2-0-audit-blockers-supersede-ctrl](./quick/261029-1dp-close-v2-0-audit-blockers-supersede-ctrl/) |
| 261029-fst | Re-point the two self-roadmap tests at .planning/milestones/v2.0-ROADMAP.md after the v2.0 close collapsed ROADMAP.md (fast) | 2026-10-29 | 1059da8 | — |
| 261103-em6 | gsd-core v1.20.0 sync, area 3: re-port ROADMAP phase-entry grammar (#5763, shared line-anchored prefix for R1/R2/R3 + milestone scope), Progress-table owner (#5761, fence-aware, Progress Tracker, no fall-through) and milestone slice (#5165). Corpus: wordoclock now reads its per-phase table; ttbook counts only v3 rows. Inferred decisions in SUMMARY. Ran unisolated (base-check false negative) | 2026-11-03 | 785fae9 | [261103-em6-re-port-gsd-core-v1-20-0-roadmap-entry-g](./quick/261103-em6-re-port-gsd-core-v1-20-0-roadmap-entry-g/) |
| 261103-f5i | gsd-core v1.20.0 sync: baseline trio -> 1.20.0/v1.20.0/1.20.0 + README note + docs/GSD-CORE-SYNC.md v1.20.0 delta; planner.stall_threshold_minutes / stall_detect_interval_minutes promoted to typed rows (DEFAULTS_OPTION_COUNT 136->138, reverses 260926-gtk I-3); help texts for inline_plan_threshold, phase_naming, phase_id_convention; review.context_window_tokens pass-through; custom/bracket phase ids deferred to Next sync. Inferred decisions in SUMMARY. Ran unisolated (base-check false negative) | 2026-11-03 | ce4d2fd | [261103-f5i-gsd-core-v1-20-0-sync-baseline-config-de](./quick/261103-f5i-gsd-core-v1-20-0-sync-baseline-config-de/) |
| 261103-f5y | One-off sandboxed task dispatch from the TUI (experimental): taskctl report, task run/status/stop/land, runtime seam, Driver-tab t/T popups | 2026-11-03 | 41eb15e | [261103-f5y-one-off-sandboxed-task-dispatch-from-the](./quick/261103-f5y-one-off-sandboxed-task-dispatch-from-the/) |
| 261103-gt1 | Live viewer with message injection and spend meter for one-off runs | 2026-11-03 | a65de2d | [261103-gt1-live-viewer-with-message-injection-and-s](./quick/261103-gt1-live-viewer-with-message-injection-and-s/) |
| 261103-hx7 | Parallel one-offs per project, tracked branches, LLM-resolved merges | 2026-11-03 | 01846de | [261103-hx7-parallel-one-offs-per-project-tracked-br](./quick/261103-hx7-parallel-one-offs-per-project-tracked-br/) |
| 261103-klf | Cancel/pause one-off runs and resolvers, accurate run.json git refs, bounded merge diff | 2026-11-03 | ccf48c0 | [261103-klf-cancel-pause-one-off-runs-and-resolvers-](./quick/261103-klf-cancel-pause-one-off-runs-and-resolvers-/) |
| 261103-mnr | Fix one-off session lifecycle (stdin open during background work), pause delivery/outcome, rate-limit utilization, landing count, live spend in task status, honest meter | 2026-11-03 | e6c67c4 | [261103-mnr-fix-one-off-session-lifecycle-pause-deli](./quick/261103-mnr-fix-one-off-session-lifecycle-pause-deli/) |
| 261103-o2r | One-off run cleanup, crash recovery and land-to-dispatch-branch | 2026-11-03 | 88aa4f3 | [261103-o2r-one-off-run-cleanup-crash-recovery-and-l](./quick/261103-o2r-one-off-run-cleanup-crash-recovery-and-l/) |
| 261103-pd7 | Fix one-off sandbox-sensitive tests, already-landed runs, stale preservation, land.lock churn, TESTING.md fixture note | 2026-11-03 | 1766a37 | [261103-pd7-fix-one-off-sandbox-sensitive-tests-alre](./quick/261103-pd7-fix-one-off-sandbox-sensitive-tests-alre/) |
| 261103-qqm | Fix one-off resume-chain cleanup, chain commit attribution, and stale run.lock | 2026-11-03 | c89c74a | [261103-qqm-fix-one-off-resume-chain-cleanup-chain-c](./quick/261103-qqm-fix-one-off-resume-chain-cleanup-chain-c/) |
| 261103-tn4 | Fix editor/interactive child shell-outs competing with TUI input reader for stdin | 2026-11-03 | 6d55fb7 | [261103-tn4-fix-editor-interactive-child-shell-outs-](./quick/261103-tn4-fix-editor-interactive-child-shell-outs-/) |
| 261103-ubn | Dispatch a backlog item as a one-off gsd-quick run with one key | 2026-11-03 | 2ffc8db | [261103-ubn-dispatch-a-backlog-item-as-a-one-off-gsd](./quick/261103-ubn-dispatch-a-backlog-item-as-a-one-off-gsd/) |
| 261105-e7u | Sync baseline to gsd-core 1.20.1 | 2026-11-05 | f7e6fef | .planning/quick/261105-e7u-sync-baseline-to-gsd-core-1-20-1-src-state-reader-config-jso |
| 261105-e7v | Recognise milestone-prefixed phase ids | 2026-11-05 | 31f8166 | .planning/quick/261105-e7v-recognise-milestone-prefixed-phase-ids-port-upstream-grammar |
| 261105-fq6 | Close milestone-prefixed phase-id parity gaps (M-0043) | 2026-11-05 | a6b9d51 | [261105-fq6-close-milestone-prefixed-phase-id-parity](./quick/261105-fq6-close-milestone-prefixed-phase-id-parity/) |
| 261110-qap | status --json query CLI + --skill agent-skill output | 2026-11-10 | c81159d | [261110-qap-add-status-json-query-cli-and-skill-agen](./quick/261110-qap-add-status-json-query-cli-and-skill-agen/) |
| 261110-tbn | Fix Windows-only dead-code clippy error and add non-Linux clippy pre-tag gate | 2026-11-10 | 24494e1 | [261110-tbn-fix-windows-only-dead-code-clippy-error-](./quick/261110-tbn-fix-windows-only-dead-code-clippy-error-/) |
| 261111-h9f | Sessions panel multiplexer location column + README multiplexer support section | 2026-11-11 | 029f69d | [261111-h9f-sessions-panel-multiplexer-location-colu](./quick/261111-h9f-sessions-panel-multiplexer-location-colu/) |
| 261111-ixj | Replace the overlapping unmerged glyph U+25D2 (font-fallback overflow) with U+2206, Status-cell separator U+00B7 to U+2219, flush-safe glyph guard | 2026-11-11 | ac9214e | [261111-ixj-replace-east-asian-ambiguous-indicator-g](./quick/261111-ixj-replace-east-asian-ambiguous-indicator-g/) |
| 261113-dcj | Sessions panel reads both CLAUDE_CONFIG_DIR and ~/.claude roots | 2026-11-13 | 9bbb2fb | .planning/quick/261113-dcj-session-panel-sees-both-claude-config-roots-in-src-agents-ad |
| 261113-dck | Launcher honours CLAUDE_CONFIG_DIR and XDG dirs for host paths and sandbox masks | 2026-11-13 | 577f27e | .planning/quick/261113-dck-launcher-honours-claude-config-dir-and-xdg-dirs-for-host-pat |
| 261113-dcl | Conformance oracle and provisioning script follow CLAUDE_CONFIG_DIR | 2026-11-13 | e4897c2 | .planning/quick/261113-dcl-conformance-oracle-follows-claude-config-dir-tests-driver-ro |
| 261113-epo | Sandbox binds of `.gsd` and `.gsd-capabilities.json` honour `GSD_HOME` | 2026-11-13 | 3eb643a | [261113-epo-sandbox-binds-of-gsd-and-gsd-capabilitie](./quick/261113-epo-sandbox-binds-of-gsd-and-gsd-capabilitie/) |
| 261113-fi0 | Sync against gsd-core v1.21.0 | 2026-11-13 | 1ac9832 | [261113-fi0-sync-against-gsd-core-v1-21-0](./quick/261113-fi0-sync-against-gsd-core-v1-21-0/) |

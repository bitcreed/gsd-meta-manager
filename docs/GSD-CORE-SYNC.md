# gsd-core config sync record

**Config surface synced against gsd-core `v1.25.0`**
(`5365a9354b15c454167748b730aa17e7079d4d76`, `package.json` 1.25.0, tagged
2026-12-12) **on 2026-12-12. Conformance oracle / `GSD_CORE_SYNCED_VERSION`
pinned at `1.25.0`**, the latest version published on npm.

`src/state_reader/config_json.rs` carries the machine-readable copy of those
values as three constants, which at this sync all name the same release:

| Constant | Value | What it means |
|---|---|---|
| `GSD_CORE_SYNCED_VERSION` | `1.25.0` | The **conformance-oracle pin**: the latest gsd-core release published on npm at or below the synced commit. `scripts/install-conformance-oracle.sh` greps this declaration and runs `npm install @opengsd/gsd-core@<version>` — in the publish job (`.github/workflows/release.yml`) and inside `./scripts/pre-tag-check.sh --container`. The floor of the installed-GSD comparison's in-sync range. |
| `GSD_CORE_SYNCED_COMMIT` | `v1.25.0` | The tree the config surface was diffed against, as `git describe --tags --always` spells it. |
| `GSD_CORE_SYNCED_TREE_VERSION` | `1.25.0` | The `package.json` version of that tree. The ceiling of the installed-GSD comparison's in-sync range (quick task 260926-j0a). |

This file is the human-readable half: the full key inventory, per-key status,
and the exact commands that produced it, so the *next* sync starts from a
measured point instead of a blank slate.

Before this record existed the drift was silent in both directions. The sync
before quick task 260916-vqw was at GSD 1.8.0 (quick task 260722-emn), nothing
in the tree said so, and by 1.14.0 gsd-core documented **57 scalar keys this
build modelled nowhere** — including `workflow.compact_content`, the one a human
happened to notice. The 1.14.0 re-sync (260916-vqw, at `v1.14.0-52-g651511d1e`)
closed that gap; the release-1.15.0 re-sync (260926-gtk, at the untagged
`v1.14.0-111-gec81d0d10`) was the first delta sync made FROM this record. Quick
task 260926-jnf then promoted the seven real top-level keys gtk had left
pass-through and made every secret-bearing key display masked — see
[Top-level key promotion](#top-level-key-promotion-quick-task-260926-jnf) and
[Secret-bearing keys](#secret-bearing-keys). The v1.16.0 sync was three quick
tasks: 261012-jqb (the key delta — six `gates.*` keys retired, `audit.enabled`
added), 261012-jqc (`$GSD_HOME` for the global defaults file) and 261012-kee
(the v1.16.0 baseline). The v1.17.0 sync (quick task 261016-dx3) was
baseline-only, with no config key, default or loader change — see
[The v1.17.0 delta](#the-v1170-delta-quick-task-261016-dx3). The v1.18.0 sync
(quick task 261019-foc) was baseline-only as well, with no config key or default
change and a loader refactor that keeps the `GSD_HOME` rule — see
[The v1.18.0 delta](#the-v1180-delta-quick-task-261019-foc). The v1.19.0 sync
(quick task 261027-184) modelled one new key, `git.repo_tagging` — see
[The v1.19.0 delta](#the-v1190-delta-quick-task-261027-184). The v1.20.0 sync
was two quick tasks: 261103-em6 re-ported the `.planning` formats (the ROADMAP
phase-entry grammar, the Progress-table owner and the milestone slice), and
261103-f5i moved the baseline, promoted the two planner stall knobs to typed
rows and corrected three help texts — see
[The v1.20.0 delta](#the-v1200-delta-quick-task-261103-f5i). The v1.20.1 sync
(quick task 261105-e7u) was baseline-only, a hotfix release with no config key,
default or loader change; the milestone-prefixed phase-id readers it touches are
ported by quick task 261105-e7v — see
[The v1.20.1 delta](#the-v1201-delta-quick-task-261105-e7u). The v1.21.0 sync
(quick task 261113-fi0) modelled `hooks.secret_read_exempt` as a read-only row,
exempted it and `review.context_window_tokens` from the secret-name heuristic,
and aligned the `claude_orchestration.*` help texts with the deprecated
`min_agent_sdk_version` — see
[The v1.21.0 delta](#the-v1210-delta-quick-task-261113-fi0). The v1.22.0 sync
(quick task 261119-ikn) modelled `workflow.cross_runtime_execution` as a typed
row, kept `execute.models.<runtime>` pass-through, corrected the namespaced
`commit_docs` / `search_gitignored` help, and ported two `.planning` reader
fixes (real ATX phase headings, #5880; the phase-token VERIFICATION/UAT
resolver, #5931) — see
[The v1.22.0 delta](#the-v1220-delta-quick-task-261119-ikn). The v1.23.0 sync
(quick task 261124-fox) modelled `workflow.deep_verify` and
`workflow.deep_verify_all_phases`, corrected the cross-runtime help, stopped the
Config tab inventing null sections that gsd-core now reads as barriers (#5096),
showed the global values gsd-core now merges per key (#4071), and ported the
leading-version milestone heading rule (#6149) and the recorded-pause gate
(#6431) — see [The v1.23.0 delta](#the-v1230-delta-quick-task-261124-fox). The
v1.24.0 sync (quick task 261130-mh5) modelled `workflow.advisor_prefilter` and
the secret `serply_search`, ported the Nothing/None dependency lead (#6507) and
per-session pause ownership (#6797) to the router, and deferred the dashboard's
read of per-session handoffs (done at quick task 261201-89h) — see
[The v1.24.0 delta](#the-v1240-delta-quick-task-261130-mh5). The v1.25.0 sync
was three quick tasks: 261212-fpx modelled `git.commit_timeout_ms`,
`webrouter_search` and the eight `autopause.*` keys and moved the baseline;
261212-fpy re-ported the `.planning` readers (halted and blocked plans, YAML-null
`current_phase`, Progress Status cells) and the autopause pending record; and
261212-fpz audited the routing and every gsd-tools invocation, ported #6176 to
the keyword fallback, followed verify-work's first-token parse (#6684) in the
settle flow and wrote this record — see
[The v1.25.0 delta](#the-v1250-delta-quick-task-261212-fpz).

> **Keep this file, `config_json.rs`'s three constants and README.md's
> `**GSD compatibility:**` note in step, in the SAME commit.** A record that
> outlives its subject tells the next reader a surface is covered when it is
> not; `the_sync_record_names_every_modelled_key_and_the_measured_baseline` and
> `the_readme_compatibility_note_names_the_synced_baseline` go red otherwise.

**When the three disagree.** The oracle pin can only name a version that is on
npm. If a sync targets an untagged tree past the last published release (as the
release-1.15.0 sync did: `package.json` 1.15.0, describe
`v1.14.0-111-gec81d0d10`, pin `1.14.0`), keep the pin at the last published
version and bump it — re-describing the commit and replacing any provisional
`since` values with step 5's measured tag — once the tag ships on npm.
`the_gsd_core_sync_baseline_is_recorded` requires COMMIT to CONTAIN VERSION and
the pin to be at or below the tree version, which is what flags a half-done
bump.

**The release-1.15.0 tree is not an ancestor of the tags.** `ec81d0d10` (the
previous `GSD_CORE_SYNCED_COMMIT`) is reachable from neither `v1.15.0`
(`b10ab3fde`) nor `v1.16.0` — upstream re-cut the release branch. Diff from a
TAG (`v1.15.0`), not from that sha, when measuring the v1.15.0..v1.16.0 delta.

---

## How to re-measure (run these, do not trust this file's numbers)

The sibling checkout is **read-only** for this purpose. Nothing below writes to
it, and nothing below checks out a branch there.

**Measure against a REF, never the working tree.** The local checkout's HEAD is
whatever branch someone last worked on (at the time of writing: the `next`
branch at `v1.24.0-112-gbc63f5476`, which carries `v1.24.0` but does NOT contain
the `v1.25.0` tag: `git merge-base --is-ancestor v1.25.0 HEAD` exits 1, so it is
112 commits past `v1.24.0` on a line that the release tag is not part of) — not
the sync target. A
plain `cat "$CORE/docs/CONFIGURATION.md"` or `node -p require(package.json)`
measures the wrong tree.

```bash
CORE=~/projects/oss/gsd-core
REF=v1.26.0                          # the sync target: the next release tag
PREV=v1.25.0                         # the previous GSD_CORE_SYNCED_COMMIT

# 1. The baseline constants.
git -C "$CORE" describe --tags --always "$REF"   # -> GSD_CORE_SYNCED_COMMIT
git -C "$CORE" show "$REF:package.json" | grep '"version"'   # -> GSD_CORE_SYNCED_TREE_VERSION; the tree's version
npm view @opengsd/gsd-core version               # -> GSD_CORE_SYNCED_VERSION

# 2. The two key sets. Pipe RAW output — rtk filters piped command output and
#    can make a count pass vacuously; use `rtk proxy` when a count matters.
git -C "$CORE" show "$REF:docs/CONFIGURATION.md" \
  | grep -oP '^\| `\K[a-z0-9_.<>-]+(?=`)' \
  | LC_ALL=C sort -u > /tmp/core-keys.txt
grep -oP 'push\(cat, "\K[^"]+' src/ui/screens/detail.rs \
  | LC_ALL=C sort -u > /tmp/gmm-keys.txt

# 3. What gsd-core documents and this build does not push a row for.
LC_ALL=C comm -23 /tmp/core-keys.txt /tmp/gmm-keys.txt

# 4. The delta since the previous baseline — keys, defaults, capability-
#    registered keys, and loader semantics.
git -C "$CORE" diff "$PREV" "$REF" -- docs/CONFIGURATION.md \
  gsd-core/bin/shared/config-schema.manifest.json \
  gsd-core/bin/shared/config-defaults.manifest.json \
  'capabilities/*/capability.json' src/config-loader.cts

# 5. Per-key introduction version (ID-4 — MEASURED, never recalled).
K=workflow.compact_content
C=$(git -C "$CORE" log "$REF" --reverse --format=%H -S"$K" -- docs/CONFIGURATION.md src/ capabilities/ | head -1)
git -C "$CORE" tag --contains "$C" --sort=v:refname | head -1
git -C "$CORE" describe --tags "$C"
```

**When the sibling checkout lacks REF**, never fetch into it. Measure from a
throwaway bare clone that borrows its objects, and set `CORE` to the clone:

```bash
S=$(mktemp -d) && git clone --bare --reference ~/projects/oss/gsd-core \
  https://github.com/open-gsd/gsd-core.git "$S/core.git"
CORE="$S/core.git"        # then run steps 1-5; remove "$S" afterwards
```

The v1.21.0 sync measured this way (the sibling checkout had no `v1.21.0`
tag); the v1.22.0 through v1.25.0 syncs did not need a clone, because the
sibling checkout carried each tag (it carries `v1.25.0` as a tag, though its
HEAD does not contain it).

**Step 5's needle is the DOTTED key, not the leaf name.** A leaf like `enabled`
or `auto_update` matches dozens of unrelated commits across `src/`, and the
first of those is a `since` that is wrong by several releases. Every key below
resolved on the dotted form; the leaf-name fallback was never reached.

**When `tag --contains` prints nothing**, the key is not in any release tag
yet. The `since` is then `v` + the REF's `package.json` version, and it is
**provisional** until that tag exists — re-run step 5 at
the next sync and replace it with the measured tag.

**gsd-core's early tags are spelled oddly and that is not a typo here.**
`v1.01.0` (2026-05-24) and `v1.03.0` sit between `v1.0.0` and `v1.2.0` in that
repository's own tag list. A `since: v1.01.0` below is the measured tag name,
reproduced verbatim.

**Capability-registered keys are not in the schema manifest.** A key declared in
`capabilities/<name>/capability.json` (like `workflow.ui_interaction_capture`)
shows up in CONFIGURATION.md and in step 4's capability diff, but not in
`config-schema.manifest.json`'s `validKeys`. Diff both.

---

## The v1.25.0 delta (quick task 261212-fpz)

Measured on 2026-12-12 between `v1.24.0` and `v1.25.0`
(`5365a9354b15c454167748b730aa17e7079d4d76`), against the tags in the sibling
checkout, read-only: 138 commits (133 non-merge, 5 merges), 914 files (60512
insertions, 15649 deletions). v1.24.0 is an ancestor of v1.25.0. npm
`@opengsd/gsd-core` 1.25.0 is `latest` and its `gitHead` equals the tag sha. The
installed `~/.claude/gsd-core/VERSION` is 1.25.0. The sync was three quick tasks
of one batch (261212-fpw): **261212-fpx** (config keys and baseline),
**261212-fpy** (the `.planning` readers and the agent and session conventions)
and **261212-fpz** (the routing and gsd-tools audit, the settle parse and this
record). Every upstream issue number of the 133 non-merge commit subjects is
named below, in a block that ports it or in a `No gsdmm surface` block; all
decisions are INFERRED, none made by a human.

### 1. Baseline (261212-fpx, commit `e7970c24`)

`GSD_CORE_SYNCED_VERSION` `1.25.0`, `GSD_CORE_SYNCED_COMMIT` `v1.25.0` and
`GSD_CORE_SYNCED_TREE_VERSION` `1.25.0` (they all name the same release), README's
`**GSD compatibility:**` note and this file's header move together.
`package.json` is 1.25.0 and tagged 2026-12-12. The oracle pin was certified
by `scripts/install-conformance-oracle.sh` in a throwaway `HOME` (probe PASS;
the config round trip and the router conformance both passed against
`@opengsd/gsd-core@1.25.0`); the release-time obligation stays
`./scripts/pre-tag-check.sh --container vX.Y.Z`. #6046 (`gsd_run` resolves the
main checkout install before config homes and `PATH`) changes one launcher line
in `next.md`, `progress.md` and `manager.md` and in
`gsd-core/references/gsd-run-resolver.md` (a `_gsd_main` step for a linked
worktree). This app's own resolver order (`src/state_reader/queue_md.rs`) is not
changed (I-fpz-5): a registered worktree whose install lives only in its main
checkout falls through to the user install, which `gsd-tools` shares.

### 2. Config keys (261212-fpx, commits `142d1d78`, `ed246e98`)

| Measurement | v1.24.0 | v1.25.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 273 | 283 | **+10 / -0**. `git.commit_timeout_ms` (cad82f9e0, #5231 / PR #6969; integer 1..3600000, default 30000), `webrouter_search` (455f1a639, #7005 / PR #7054; boolean, not secret) and eight `autopause.*` keys (57966263c, #7026 / PR #7035); `since` `v1.25.0` for all ten |
| `config-schema.manifest.json` | — | — | +2 `validKeys` |
| `config-defaults.manifest.json` | — | — | +`git.commit_timeout_ms: 30000` |
| capability manifests | — | — | the `autopause.*` keys are capability-registered (`capabilities/autopause/capability.json`); the claude capability drops the host behavior `skipCompactAgents` for `excludeSuffixes: [".compact.md"]` (3102e77c9, #6973 / PR #7008) |
| `src/config-loader.cts` | — | — | `git.commit_timeout_ms` joins the git key list and an invalid value warns once on stderr (#5231); `GLOBAL_DEFAULTS_RESOLUTION_KEYS` (now `:586`) and `CONFIG_KEY_ALIASES` unchanged; the rest of the diff is the ProjectContext refactor |
| `src/config.cts` | — | — | `config-set` validates `git.commit_timeout_ms` as an integer 1..3600000; `parseConfigArgValue`, `DECIMAL_LITERAL`, the `project_code` exception and `GLOBAL_FLAGS` untouched |
| `src/secrets.cts` | — | — | **no diff**; the heuristic re-diff finds the same six cells, none of the ten new keys secret |
| Existing keys whose default changed | — | — | none; `review.models.*` default text `null` -> `""` has no gsdmm text |

Step 3 (`comm -23`) at the tree after this sync: 155 against the v1.24.0 key
set and 155 against v1.25.0's (the ten new keys are rows here; 163 unique
`push(cat, "…"` keys).

**How this build models the change** (fpx, I-fpx-1..11, INFERRED):

- `git.commit_timeout_ms` is a typed Number row (I-fpx-1), `webrouter_search` a
  plain Bool, not secret (I-fpx-2), and the eight `autopause.*` keys a typed
  `AutopauseConfig` block under a new `Autopause` category (I-fpx-3);
  `DEFAULTS_OPTION_COUNT` goes 163 -> 173, pinned by `RESYNCED_KEYS_1_25_0`.
- The four `*_command` keys are Global-only: upstream's reader
  (`hooks/lib/autopause-shared.js`) reads a command only from the environment
  `GSD_AUTOPAUSE_<KEY>` or the user defaults file and lists a project value as
  `ignored`. The Project view shows them read-only as `(ignored) <v>` beside
  `(global: ..)`, the Global view edits them (I-fpx-4, I-fpx-6, I-fpx-9: blank,
  over 4096 characters or NUL refused). The non-command rows inherit the global
  value by a post-pass (nested member before the flat `autopause.<key>`, first
  layer where present decides; I-fpx-5), and the derived threshold default is
  `100 - hooks.context_critical_threshold` (integer 0..99), else 75 (I-fpx-7).
  Cycles stay inside upstream's ranges (I-fpx-8).
- `x` is refused on every `Not modelled` row (I-fpx-10); no surface for
  `skipCompactAgents`, `.compact.md` or the `review.models` defaults (I-fpx-11).
- `config-set` probes against the installed 1.25.0: `git.commit_timeout_ms
  60000` stored, `0`, `1.5` and `3600001` refused; `autopause.threshold_used_pct
  1.5` and `500` stored (no range check); `autopause.guard_command true`
  refused; `autopause.clear_command <text>` stored; `<key> null` deletes.
- `config-set <key> null` in detail, for the Config tab's `x` (probed in a temp
  project against 1.25.0): `cmdConfigSet` checks the key name, then deletes the
  leaf before any typed value check. It leaves the parent object in place and
  never stores a JSON `null`. So these 12 rows can be unset: `mode`,
  `granularity`, `model_profile`, `agent_skills` (one call per
  `agent_skills.<type>`, because the bare key is refused; `{}` stays),
  `git.protected_branches`, `hooks.secret_read_exempt`, `planning.sub_repos`,
  `review.default_reviewers`, `review.max_prompt_tokens_per_reviewer` (one call
  for the whole key, because an unknown lane slug below it is refused),
  `workflow.code_review_depth_overrides`, `workflow.security_asvs_level` and
  `workflow.security_block_on`. gsd-core refuses `sub_repos null` and
  `review.reviewer_instances null`, so `x` refuses both rows in a project;
  `tests/config_set_roundtrip.rs` fails when a later gsd-core accepts one, and
  the refusal can then go. `capabilities.strict_known_registries null` is
  accepted, but `x` refuses it by choice: without the key every source is
  allowed.

### 3. `.planning` formats (261212-fpy, commits `e674c9a4`, `1203a0ef`)

- **Halted and blocked plans (#5823 / PR #6101, aad930d8a; #2830, ef823ca9d;
  #3345, da7d4dac5, first in `v1.11.0`; I-fpy-1..4).** Ported. A SUMMARY with
  `status: halted` stays a completion record (`summary_count`,
  `summarized_plans` and `DiskStatus` count it, as upstream's counters do); a
  `status: blocked` SUMMARY is no completion record. `depends_on` resolves in
  upstream's three tiers over surviving plans, and `halt_propagation` is a port
  of `computeHaltPropagation`. The Waves pane draws `ǁ halted` and `◌ blocked`
  (the registry glyphs; `✗` is the crashed badge the flag-gated help test pins).
- **YAML-null `current_phase` (#7010 / PR #7034, 349005533; I-fpy-5).** Ported:
  `null`, `Null`, `NULL`, `~` or an empty value, bare or quoted, is no phase; only
  `current_phase` is scoped, as upstream scopes it.
- **Progress Status cell prose (#6170 / PR #6188, 83b92aad1; I-fpy-6).** Ported:
  a leading `Complete` or `Completed`, then the end or a non-word character, counts
  as complete; an exact `Done` keeps counting (a gsdmm extra).
- **Pinned, no code change.** #6506 (bb2a0a23a, PR #7125): a
  `| 15.2.1. Name | 0/0 | Not started |` row adds to the totals only and the
  `Phases execute in numeric order:` line inside Progress is skipped; #5583
  (06f677d16, PR #6970): `15 < 15.2 < 15.2.1 < 15.3 < 16`, headings and checklist
  lines parse and `15.2.1-01-SUMMARY.md` pairs with `15.2.1-01-hotfix-PLAN.md`.
  Both pass on the first run.
- **#6176 (590287abe, PR #7021) reader side.** `Awaiting next milestone` was
  already `state_md::is_milestone_terminal` and `app.rs` `classify_status`; the
  routing side is area 4.
- **No gsdmm surface (I-fpz-5).** #6531 (0fd8eff1d, PR #7059; BATCH.json schema 2:
  `grep -rn BATCH.json src tests` has 0 matches, the item SUMMARYs still land in
  `.planning/quick/<id>-<slug>/`); #6509 (4ca72e745, PR #7126; the `Also planned:`
  line is a STATE.md body line never read, and the kept executing `current_phase`
  reads as before); #6174 (859bc7f41, PR #6192; milestone-switch keeps custom
  frontmatter keys and moves operator Current Position lines under Accumulated
  Context, a writer-side change that keeps the template fields gsdmm reads);
  #6168 (b9c2760a3, PR #6186; `state.advance-plan` leaves STATE.md untouched on a
  refusal, a writer); #6388 (785438a43, PR #6549; plan execution loads only the
  STATE.md sections it uses, a workflow); #6683 (337291bf0, PR #7083; the
  new-project saved-defaults prompt).

### 4. Workflow and routing (261212-fpz, commits `fdbce515`, `e20a2fe2`)

**Router (#6176; I-fpz-1, I-fpz-2).** Smart-entry reads `Awaiting next milestone`
through the shared status vocabulary (`normalizeStateStatus` -> `completed`, bare
`done` excluded as `BARE_DONE_KEY`) and classifies `complete`, so the
recommended action is `new-milestone` (measured on the installed 1.25.0:
`situation` `complete`, `recommended` `new-milestone`, actions `new-milestone`,
`extract-learnings`, `quick`, `progress`; `signals.status` `awaiting next
milestone`). `queue_md` consumes smart-entry verbatim, so that path inherits the
change with no code. The keyword fallback (`keyword_suggestions`, used when
smart-entry is unavailable) gained a milestone-terminal branch: a status whose
key (trimmed, lowercased, whitespace collapsed) is `awaiting next milestone`,
`milestone complete`, `all phases complete` or `<one token> milestone complete`
returns `/gsd-new-milestone`, `/gsd-extract-learnings`, `/gsd-quick`,
`/gsd-progress` in upstream's order and names no phase. Phase-level completion
and bare `done` keep the `/gsd-progress` branch. `src/init.cts` changed only
through the ProjectContext refactors (#6931 11ffcb53b, #6934 a7a7a2617, #6935
429c3ef92, #6937 4b8a176da, #6898 b1af5fe4a) and #7010; `next.md`, `progress.md`
and `manager.md` changed only by the #6046 launcher line; neither smart-entry nor
`/gsd-next` Gate 0 reads an autopause record, so a pending record never parks the
router. `router::decide` needed no change (I-fpz-2): the five new `v1_25_`
fixtures in `tests/driver_router_conformance.rs` agree with `query init.manager`
(`v1_25_awaiting_next_milestone`, no upstream action; `v1_25_halted_summary`,
`executed` and the `verify` gate, as for any SUMMARY, so a halted plan is not
offered for execution again; `v1_25_decimal` and `v1_25_nested_decimal`,
`01.1` and `01.1.1`, the same command; `v1_25_current_phase_null`, the same
command). Run: 26 command comparisons, 8 declared divergences, 5 silent states,
39 fixtures, no `SKIP` line.

**Settle (#6684 / PR #7080, cbe780613; I-fpz-3).** verify-work now takes only the
first token of the text left after the `--ws` words as the phase argument and
prints `Extra text after the phase argument was ignored.` for anything else.
That made `the_installed_verify_work_still_parses_arguments_this_way` red against
1.25.0 (the `sed | xargs` line is gone). `tests/owner_settle_oracle.rs` now pins
the four lines byte for byte (`WS_PIPELINE`, `TXT_PIPELINE`, `PHASE_ARG_PIPELINE`,
`NOTICE_PIPELINE`) and runs them verbatim: for every settle case the phase
argument equals the command's own phase token, the workstream is the group's own,
stderr is empty and the notice is printed (every settle launch carries an
instruction after the phase). Every settle instruction ends with one fixed
sentence (`PARSE_NOTICE_SENTENCE`, no interpolation, no ASCII quote) saying the
notice concerns only the phase argument and the instruction still applies;
Phase 39's pending human UAT is where that is exercised (Next-sync item 13). To keep the
full argv view of the longest Move inside the 25 body rows of an 80x30 popup the
stop clause lost its two example commands (`such as /gsd-secure-phase or
/gsd-ui-review`). The module's quote rule stays for installs that still run
the older `xargs` parse. **Other emitters.** #6684 changed eight workflows
(eval-review, extract-learnings, new-milestone, secure-phase, ship, ui-review,
validate-phase, verify-work). Only two of them are spelled by this app with
arguments: `/gsd-verify-work <phase> [--ws NAME]` (the phase is the first token)
and `/gsd-new-milestone [--ws NAME]` (measured: `--ws imaging` leaves
`MILESTONE_ARG` empty under the new `awk` parse). No other emitter carries extra
text.

### 5. CLI verbs (261212-fpz; I-fpz-4)

`docs/CLI-SURFACE-MANIFEST.json` and `src/cli-surface.cts`: **no diff** between
v1.24.0 and v1.25.0 (`cmp` identical). 98 declared verbs; `global.flags` 7 (`cwd`,
`default`, `json-errors`, `pick`, `project-dir`, `raw`, `ws`) and
`global.rejected` (`--version`, `-v`) unchanged; `undeclared` 136, still holding
`smart-entry` and `init.manager`. The five CLI commits named for this sync touch
nothing this repository sends: #6712 (9cb027145, PR #7078; `--pick` prints compact
JSON: no `--pick` use under `src/`, `tests/` or `scripts/`, only a doc comment at
`src/state_reader/config_set.rs:30`), #6713 (2e4c0ac2c, PR #6817; `review-lane plan`
without `--json`: `tests/config_set_roundtrip.rs` sends none), #6542 (b544dd25b,
PR #7002; `state prune --keep-recent`), #6278 (085af5413, PR #6289; a dotted
`frontmatter set` field whose prefix is a map is refused) and the commit verbs
(#6256, 0af80cdf2, PR #7061, `--` before the path; #5506, #6912). Every
invocation this repository makes, run against the installed 1.25.0:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:234` | `smart-entry --json` (`GSD_RUNTIME=claude`); undeclared verb | exit 0, JSON `{situation, recommended, summary, signals, actions[]}`; `Awaiting next milestone` -> `complete` / `new-milestone` |
| `src/state_reader/config_set.rs:87-98` | `config-set <key> <value>`, `config-set <key> null` | exit 0, `{updated, key, value}` (`unset` and `previousValue` for `null`); one positional, no preview flag |
| `src/state_reader/config_set.rs:87-98` | `config-set-model-profile <profile>` | exit 0, `{updated, profile, previousProfile, agentToModelMap}`; an unknown profile exits 1 with `Error: Invalid profile` |
| `src/ui/screens/owner_actions.rs:456` (`ACK_VERB`), argv from `:683` | `audit-open acknowledge --category … --milestone … [--slug|--phase|--file|--archived-milestone|--ws]` | exit 1 with `Error: …` on a bad category or a missing phase directory; the accepted shape is `tests/owner_acknowledge_roundtrip.rs` (4 passed). The v1.24.0 table missed this row |
| `tests/launcher_live_isolation.rs:126` | `runtime-identity --raw` | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.25.0"}` |
| `tests/driver_router_conformance.rs:177` (`ORACLE_VERB` at `:56`), `scripts/install-conformance-oracle.sh:247` (`ORACLE_VERB` at `:109`) | `query init.manager`; undeclared verb | exit 0, JSON with `recommended_actions` |
| `tests/owner_audit_conformance.rs:117` (`ORACLE_VERB` at `:44`), `tests/owner_settle_oracle.rs:515` | `query audit-uat [--raw]` | exit 0 on a project with phases; exit 1 `No phases directory found` otherwise. The v1.24.0 table missed this row |
| `tests/owner_open_conformance.rs:116` (`ORACLE_VERB` at `:46`) | `query audit-open` | exit 0, text report. The v1.24.0 table missed this row |
| `tests/owner_settle_oracle.rs:336` | `query init.verify-work <phase> [--ws=<name>]` | exit 0, JSON with `phase_found`, `phase_number`. The v1.24.0 table missed this row |
| `tests/config_set_roundtrip.rs:326` | `review-lane plan --selected <lanes>` | exit 0, JSON array of lanes (no `--json`, #6713) |
| `tests/config_set_roundtrip.rs:442` | `config-set <key> <arg> --dry-run` | exit 0, `{dry_run, would_update, key, value}` |
| PATH probes `gsd-tools --version` (`tests/config_set_roundtrip.rs:74`, `tests/owner_settle_oracle.rs:115`, `tests/owner_audit_conformance.rs:96`, `tests/owner_open_conformance.rs:95`, `tests/owner_acknowledge_roundtrip.rs:70`, `tests/driver_router_conformance.rs:137`) | `--version` | rejected flag (exit 1, `Unknown flag: --version`); the probes only check that a binary spawns |

Gsd-tools-backed tests with the opt-out unset and `--nocapture`: `config_set_roundtrip`
(7, including `review_prompt_cap_replica_agrees_with_review_lane_plan`),
`owner_settle_oracle` (4), `owner_audit_conformance` (3), `owner_open_conformance`
(3) and `owner_acknowledge_roundtrip` (4) all pass, with no `SKIP` line.
`parseConfigArgValue`, `DECIMAL_LITERAL`, the `project_code` exception and
`GLOBAL_FLAGS` have no diff, so the `config_set.rs` replica stays. **I-fpz-4:**
the only oracle test that needed a fix was the #6684 pin of area 4. The CLI
command surface: `commands/gsd` goes from 72 to 73 files (8 changed:
`autopause.md` new, `discuss-phase`, `graphify`, `import`, `ns-manage`,
`pause-work`, `phase`, `surface`); the `argument-hint` changes are
`pause-work` `[--report] [--request-now | --keep-session] [--role <text>]`,
`phase` `[--insert [--sibling] | --remove | --edit]` and the new `autopause`
`[status | request | keep | logs]`. This app emits none of the new flags, and
the slash flags it does emit (`--ws`, `--gaps`, `--role`, `--backlog`,
`--advanced`; `--gaps-only` and `--next` are named by upstream only) are all
still present. `uat.record-result` (#6390) is **not** in the v1.25.0 manifest:
settle keeps the LLM route.

### 6. Agents, worktrees and sessions (261212-fpy, commit `dfe70f01`)

- **Autopause pending record (#7025 ADR-7025, PRs #7166 and #7030; #7026, #7027
  PR #7041, #7028 PR #7063, #7029 PR #7072, #7164 PR #7165; I-fpy-7, I-fpy-8).**
  Ported to the Owner Inbox only. `session_handoffs::autopause_pending_records`
  reads `.planning/autopause/pending.<pid>.json` (bounded: positive pid without
  leading zero, 64 names in byte order, regular non-symlink file of at most 4096
  bytes, plain directories, only `role_id` and `created_at`); a fresh record (at
  most 30 minutes, the default TTL; `autopause.pending_ttl_minutes` is not read)
  for a role drops that role's `/gsd-resume-work --role` command (`autopause
  resume in flight`) and is the group's first item. Stale, claimed, resumed,
  malformed, oversize, symlinked and other-role records change nothing, and the
  dashboard pause is unchanged. No record enters `ProjectState`, so
  `DISCLOSED_PROMPT_INPUTS` needs no entry. `src/session-store.cts` has no diff;
  `classifyHandoffName` and `sanitizeSessionId` agree with `session_handoffs.rs`.
  #6796, #6797 and #6798 are the v1.24.0 grammar this agrees with.
- **No gsdmm surface (fpy area f).** #6887 (cc7015bd2, PR #6895; compact agent
  variants excluded at staging; `ls ~/.claude/agents | grep -c compact` is 0) and
  #6973 (PR #7008, the claude capability's `excludeSuffixes`);
  `src/launcher/home.rs` links the host agents dir whole,
  `FIXER_AGENT_TYPE` is `gsd-code-fixer` exactly and `src/agents/worktrees.rs`
  still reads `.claude/worktrees/agent-*` and `worktree-agent-*`. The only
  isolation diff is `executor-isolation-dispatch.md` Pattern A (a `<workstream>`
  tag in the executor prompt). #6178 (295da3b00, PR #6184; ADR-6178 execution
  contexts for quick-task capability hooks) and #5318 (db8ff4a6d, PR #5396; gate
  phase context as environment data) are workflow-side.

### 7. Codex (261212-fpy, area g)

No gsdmm surface. #5991 (1c8b505ba, PR #6559; duplicate markerless Codex agents
tables) and #5329 (66d27978a, PR #5411; shared `omit` disabling Claude profiles)
change a codex capability version, a codex install-tree fixture and the Claude
compact-agent staging in `src/install-engine.cts`;
`src/state_reader/gsd_install.rs` reads only `<config home>/gsd-core/VERSION`,
unchanged upstream.

### 8. TUI and docs

On screen: the `Autopause` category and the ten typed rows (fpx), the
`ǁ halted` and `◌ blocked` Waves states with their legend rows, `N halted` in the
wave header and title and ` ǁN` on `Executing 2/3` (fpy), the Owner Inbox
`autopause resume in flight` reason (fpy), and the settle popup's longer
instruction (fpz). Docs: README's compatibility note (fpx), `GETTING-STARTED.md`
(halted and blocked; the stale `∆ leftover` fixed to `∆ unmerged`),
`OWNER-INBOX.md` (the autopause reason and the settle sentence) and
`SCRIPTING.md` (fpy).

### No gsdmm surface (I-fpz-5)

Reasons by group; each number is named in this section so the next sync can see
it was read, not skipped. INFERRED from the commit subjects and `git show
--stat`.

- **ADR-4908 and #6898 ProjectContext refactors and ratchets** (#6930 3e11483dd,
  #6931, #6932 3cba8526b, #6933 461f6c01e, #6934, #6935 with d5f5d140d, #6936
  231ccad85, #6937, #6897 7a0e537bc, #6898, #6045 1409c9ea5, #6047 693674323):
  internal API reshaping of the library; the CLI surface manifest has no diff.
- **The secret-read guard and shell-reading fixes** (#5267, #5523, #6242, #6282,
  #6419, #6445, #6560, #6565, #6584, #6749, #6818, #6899, #6946, #6982): hook
  and guard code that reads shell commands; no config key or file format.
  #6748 (inert defaults on different lines) and #6602 (a warning when an
  automated check pipes into `tail`, `head` or `grep`) are lint and planner
  checks of the same kind.
- **Windows, WSL, Kimi and Windsurf installer fixes** (#5888 WSL win32 probe,
  #6522 Kimi uninstall, #6524 Windsurf `hooks.json`, #6953 `acquireLock`
  waiting out `EPERM`, #5807 and #7102 test-chunk splits for Windows runs): the
  installer's `<config home>/gsd-core/VERSION` path has no diff.
- **CI-timeout budget and test-seam changes** (#4036 history updates, #4223,
  #6958, #7122, #7148, #7155, #7158, #7167, #7170, #7174 ADR-7174 with PRs #7175
  and #7180, #7179, #7184, #5427, #6939 changeset-fragment lint, #7047, #7048
  `glob` / `minimatch` override, #7023 and #6963 dependency bumps): upstream's
  own test and release plumbing.
- **WebRouter MCP wiring beyond the config key** (#7005): the key is modelled in
  area 2; the research-provider wiring is upstream's.
- **Review-lane and antigravity** (#5491 87aca7034, #6482, #6488, #6474, #6235,
  #6237, #6713): reviewer-lane behavior of `/gsd-code-review` and `/gsd-review`;
  `review-lane plan` output is pinned by the round trip and unchanged.
- **TDD gate fixes** (#5181, #6641, #6700, #6701): the RED-commit and citation
  gates of the executor workflows.
- **Planner, verify and summary tooling** (#6230 verify-work reads the commit
  claim from the indented `actuals` field, #6233, #6236 and #7024 verify-summary
  probes, #6256, #6409 planner stall watch, #6511 post-merge gate, #6542, #6278,
  #6689 `applySurface`, #6692 classifier output file, #6698 and #4944
  `requirements.ready-ids`, #6708 and #6709 roadmapper counts and numbering,
  #6712, #6912, #6925, #6940 `extractLinks`, #6961 plan-structure, #7039 the
  skills table, #6146 `gsd_read_state` confinement, #5506 retained `--auto`
  backups, #6173 the ship-note commit): workflow and CLI internals. The two
  verb pins that name a path this repository could send (`--pick`, `review-lane
  plan`) are in area 5.
- **`/gsd-autopause` and `pause-work --request-now` / `--keep-session`**: no
  emitter here; the pending-record decision is fpy's (area 6).
- **`/gsd-phase --insert --sibling`**: no emitter; the readers are fpy's #5583
  and #6506 pins (area 3).
- **#6390 not shipped**: `uat.record-result` is not in the v1.25.0 manifest, so
  settle keeps the LLM route (Next-sync item 12).
- **The release chores**: `chore: promote CHANGELOG for v1.25.0`, `chore: bump
  version to 1.25.0 for release` and the two `sync next package version`
  commits carry no number.

### Decisions (INFERRED, none made by a human)

- **I-fpz-1.** Only the keyword fallback needs #6176; the status key is
  anchored on the whole key like upstream's exact tokens and anchored pattern, so
  prose around it, phase-level completion and bare `done` stay on `/gsd-progress`.
  fpy added no status-key helper, so `queue_md.rs` carries a private one.
- **I-fpz-2.** `router::decide` is unchanged; it agreed with `init.manager` on all
  five new fixtures, including the halted plan (declared as the `verify` gate).
- **I-fpz-3.** The settle instruction gains the notice sentence (above); the
  stop clause gives up its two example commands to keep the full view inside 80x30.
  Reversible; unproven with a model until Phase 39's UAT.
- **I-fpz-4.** No gsd-tools-backed test needed a fix except the #6684 pin.
- **I-fpz-5.** The `No gsdmm surface` classification above.
- **I-fpz-6.** Next-sync items 12 and 13 are added as re-checks; item 11's
  re-check stays open (see there).

---

## The v1.24.0 delta (quick task 261130-mh5)

Measured on 2026-11-30 between `v1.23.0` and `v1.24.0`
(`9302bb79b05978f2f061cbaf0cfe4e9929dac960`), against the tags in the sibling
checkout, read-only: 118 commits (4 merges), 1055 files (mostly the Diátaxis docs
restructure). v1.23.0 is an ancestor of v1.24.0. npm `@opengsd/gsd-core` 1.24.0
(published 2026-11-29, `gitHead` equal to the tag sha) is `latest`.

| Measurement | v1.23.0 | v1.24.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 268 | 273 | **+9 / -4**. Two new keys: `workflow.advisor_prefilter` (boolean, default `false`; capability-registered in the new `capabilities/advisor-prefilter/capability.json`, the `when` gate of two orchestrator contributions at `verify:post` and `ship:pre`; 1940a37eb, #4795 / PR #6722, 2026-11-26; first tag `v1.24.0`, describe `v1.23.0-65-g1940a37eb`) and `serply_search` (`string \| boolean \| null`, auto-detected from `SERPLY_API_KEY` or `$GSD_HOME/.gsd/serply_api_key`; 39976d60b, #4942 / PR #6672, 2026-11-25; first tag `v1.24.0`, describe `v1.23.0-42-g39976d60b`). Seven first cells for keys that predate v1.24.0 (all in `validKeys` or already modelled at v1.23.0): `hooks.community` (step 5: f11462e58, `v1.5.0`; the docs-only recipe gives 3e61f1368, `v1.17.0`), `hooks.commit_types` (4e1c44928, `v1.13.0`, measured over `hooks/ src/ gsd-core/bin/shared/` because `gsd-validate-commit.sh` is its reader; the docs-only recipe gives the v1.24.0 doc commit 580c91574), `ship.pr_body_sections` (e79c472d7, `v1.01.0`), `agent_tools` (925a36387, `v1.13.0`), `resolve_model_ids` (d478e7f48, `v1.01.0`), and `commit_docs` (d20fa8a9f, `v1.01.0`) and `workflow.specless_probe_fallback` (580c91574, `v1.24.0`), which already have typed rows here. Four removed cells, none a key: `augment`, `kg_backend` and `replace` (the mempalace memory-mode VALUE table moved to an explanation page) and `review.effort.opencode` (its OpenCode-section row left CONFIGURATION.md in 6a18636a6, #6774 / PR #6882, the Diátaxis restructure; still capability-registered through `effortConfigKey`, still pass-through here) |
| `config-schema.manifest.json` | — | — | +1 `validKeys` entry, `serply_search` |
| `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | no diff |
| `src/config.cts` | — | — | `planNewProjectConfig` writes `serply_search: <key detected>` into every new project config; config paths now come from `planningWorkspace.projectConfigPath` (#6032) |
| `src/config-loader.cts`, `src/config-value-resolver.cts` | — | — | +74 lines (`readConfigFilesQuiet`, `claudeSettingsPath`, `claudeSettingsLayers`, #6032) and an `allowUndeclared` read for activation switches; no key, default, `GLOBAL_DEFAULTS_RESOLUTION_KEYS`, alias or barrier change |
| `_resolveActivationValue` (1940a37eb) | — | — | an empty, `false`, `0`, `no` or `off` STRING at a capability activation key now reads as off; `config-set` still refuses a non-boolean for a capability boolean, so only a hand edit produces one. Here a string at any typed Bool key stays a whole-file parse failure (the accepted gtk I-5 divergence) |
| `src/secrets.cts`, `gsd-core/references/gsd-run-resolver.md` | — | — | unchanged (no diff); `SECRET_CONFIG_KEYS` is still `brave_search`, `firecrawl`, `exa_search` |
| Existing keys whose default changed | — | — | **none** |
| `capabilities/` directories | 46 | 47 | +`advisor-prefilter`; `intel` gains `"agents": ["gsd-intel-updater"]`, `opencode` gains the runtime-only `rewritesClaudeOnlyForms`; the rest change `version` only |

Step 3 (`comm -23`) at the tree after this sync: 173 against v1.23.0 and 174
against v1.24.0 (134 unique `push(cat, "…"` keys). `workflow.advisor_prefilter`
and `serply_search` both resolve to `v1.24.0` through step 5.

**How this build models the change.**

- `workflow.advisor_prefilter` is a typed, editable Bool row in Execution
  between `code_review_depth` and `ui_review` (the order of upstream's table),
  since `v1.24.0`, built-in default `false` (I-mh5-1). A hand-edited string at
  it (`"off"`), which upstream's activation reader treats as off, stays a
  whole-file parse failure here.
- `serply_search` is a typed Secret row in Features directly after `jina`,
  since `v1.24.0`, and joins `SECRET_CONFIG_KEYS` (7 -> 8) although upstream's
  code list has no diff and its "Search API keys" row carries no masking claim:
  it is an API-key slot of that table whose name trips no heuristic marker, so
  leaving it pass-through would draw a stored key in clear (I-mh5-2, T-mh5-01).
- The Modelled count and `DEFAULTS_OPTION_COUNT` go 142 -> 144, pinned by
  `RESYNCED_KEYS_1_24_0`. Both keys save through upstream's own `config-set`
  (`tests/config_set_roundtrip.rs`, feat commit `cdcb26dd`).
- Stay as they are (I-mh5-3): `hooks.community` (promoted to a typed row at 261201-89m),
  `hooks.commit_types`, `ship.pr_body_sections`, `agent_tools` and
  `resolve_model_ids` stay pass-through (see the Pass-through table; neither `/gsd-config` nor
  `/gsd-settings` exposes them); `commit_docs` and
  `workflow.specless_probe_fallback` already have typed rows; the four removed
  cells need no change.

**Reader and router ports.**

- **A Nothing/None lead declares no dependencies (#6507 / PR #6703; fix commit
  `1fc9236b`; I-mh5-4).** `parse_depends_on` returns no dependencies for a value
  whose first word (after whitespace and the `**` the `**Depends on:**` spelling
  leaves in this build's capture) is `nothing` or `none`, as `init.manager`'s
  `isNegatedDependencyLead` does. sentriq's phase 12 line, `Nothing in this
  milestone — opportunistic, and blocks on nothing in Phases 9-11`, stopped
  yielding 9 and 11. Non-leading negation prose is still read, as upstream reads
  it (`Phase 3, and blocks on nothing in Phases 9-11` keeps 3, 9 and 11), and
  `Phase 9 (Nothing else)` keeps 9. Probed against the installed 1.24.0.
- **Gate 0 follows session ownership (#6796, #6797, #6798 / PRs #6815, #6819,
  #6823, ADR-4962; fix commit `41f2e9d0`; I-mh5-5).** `/gsd-pause-work` writes
  `.planning/HANDOFF.latest.<role_id>.json` with `--role`,
  `.planning/HANDOFF.<session_id>.json` without one, and the legacy
  `HANDOFF.json` only for a session with no id (Claude Code >= 2.1.132 exports
  `CLAUDE_CODE_SESSION_ID`); it never writes `paused_at`. `/gsd-next` Gate 0 and
  `smart-entry` pause only on the caller's OWN handoff. `router::decide` parks
  with `gate_paused` and the fixed detail `recorded_pause` only when STATE.md
  carries `paused_at` or the legacy `HANDOFF.json` is a JSON object naming no
  valid `role_id` (the view of the new, role-less session the driver launches);
  a keyed handoff alone, a malformed or non-object legacy file and a legacy file
  naming a role do not park it. The reader still follows a symlink and reads up
  to `READ_TEXT_CAP` where upstream refuses a symlink and caps at 256 KiB, a
  divergence in the park direction.

**Ported at quick task 261201-89h (I-mh5-6).** The dashboard's read of
per-session handoffs (`HANDOFF.<session_id>.json`,
`HANDOFF.latest.<role_id>.json`, `HANDOFF.claimed.<role_id>.<session_id>.json`).
`src/state_reader/session_handoffs.rs` follows `src/session-store.cts`'s
`classifyHandoffName` grammar (kinds latest, session and claimed; the legacy
name stays with `detect_handoff`). A keyed file counts only as a regular,
non-symlink file of at most 256 KiB holding a JSON object (`readJsonObject`,
`session-store.cts:236-258`; `{}` counts, as upstream's). At most the first 64
grammar-valid names in byte order are read, as the statusline's
`HANDOFF_ENTRY_CAP` (`hooks/gsd-statusline.js:90`), a refused name still using
its slot; the legacy pair is read outside that bound. The dashboard is an
observer with no session identity, so any keyed handoff pauses the project, the
newest current candidate supplies `pause_context` and staleness is judged per
candidate; `pause_recorded` / `gate_paused` are unchanged (the 41f2e9d0
ownership rule), so a keyed handoff never parks the driver. The decisions,
INFERRED, none made by a human:

- I-89h-1: observer view. Every keyed handoff the grammar accepts pauses the
  dashboard whoever owns it (the statusline shows `paused` or `⏸N` for any
  readable handoff); ownership stays the router's question.
- I-89h-2: the 64 bound applies to the keyed names; the legacy pair is read
  first, outside it (upstream counts `HANDOFF.json` as one of its 64, so the
  divergence is at most one read).
- I-89h-3: upstream picks no newest handoff. The dashboard takes the newest
  current candidate by written time (JSON `timestamp`, else mtime; ties to the
  legacy pair, then to name byte order) for `pause_context`; `stale_handoff` is
  the newest stale one only when none is current, so `stale_handoff` Some still
  implies not paused.
- I-89h-4: body. The `lstat` check runs before an open that follows symlinks (a
  race accepted as T-89h-01); the legacy pair keeps its lenient reading.
- I-89h-5: scope. Keyed files are read in the planning directory being parsed;
  upstream writes them only to the root `.planning/`, so the root scope carries
  the pause and a workstream sub-parse finds none.
- I-89h-6: disclosure. `DISCLOSED_PROMPT_INPUTS` (`src/registry.rs`) gains ONE
  templated entry, `.planning/HANDOFF.<key>.json` (`ModelSeam`), with one
  aggregate digest over the reader's own bounded enumeration (name, member
  digest or a `refused` marker, per name); no member gives `None`. A keyed
  handoff appearing, changing or vanishing after opt-in is `OptInDrift::Changed`
  for that entry, a 65th name the reader never reads moves nothing, and the
  record keeps one entry per list entry. Rejected: one entry per file at opt-in,
  because a later handoff under a new name would have no entry to compare. Older
  records read as `Undisclosed`; nothing on the launcher path consults the record
  (WR-01).
- I-89h-7: the owner inbox's legacy handoff stale flag reads the new
  `ProjectState::legacy_handoff_stale` (the legacy pair's own verdict), because a
  current keyed handoff clears `stale_handoff` while the legacy file is still
  stale. The inbox lists the keyed handoffs since quick task 261201-aox
  (Next-sync item 11).
- I-89h-8: `session_handoffs.rs` is this build's single follower of upstream's
  store grammar; the legacy role check reuses its `is_role_id`.

**No gsdmm surface (I-mh5-8).**

- Seeds `status: closed` and outcome fields (#4647 / PR #6675; no seed reader
  here); `roadmap upgrade --convention bracket` relabelling STATE.md and
  PROJECT.md (#4751 / PR #6702; bracket identity has been read since Phase 40,
  Next-sync item 8; the relabelling itself has no gsdmm surface).
- `model_overrides.<agent>` runtime-keyed objects (#4669 / PR #6680) and the
  `gsd-executor:tdd-red` / `:tdd-green-refactor` keys (#4696 / PR #6682):
  `model_overrides` is a pass-through object and a global-layer family
  (Next-sync item 10).
- The statusline and context-monitor per-session changes;
  `.planning/sessions/<session_id>.json` records and `state session-resume`'s
  legacy `status: paused` repair (this build writes no STATE.md); plan-phase
  `.gsd-returns/` receipts (#5182 / PR #6661; phase-directory scans here are not
  recursive); `TDD-DEVIATIONS.md` (#6451 / PR #6673); the resolved-project-context
  verbs (#6821, #6878, #6879, #6896); skill discovery (`skill-manifest`, #4649,
  #5248, #6719); health W033 / W010.
- The secret-read guard (`GSD_SECRET_READ_GUARD_ON_CRASH`, #5784; `env -S`,
  #5514); Codex cleanup (#5395, #5716) and OpenCode rewrites (#4779) (the
  installer's `<config home>/gsd-core/VERSION` path has no diff); JSONC fixes
  (#5989, #5990); plan-parser performance (#6420); quick-batch `--options`
  (#6655); worktree comma scopes (#6510); `uat render-checkpoint` under a
  symlinked store (#6820); the Diátaxis docs restructure and coverage matrix.

**The gsd-tools invocation audit.** v1.24.0's `docs/CLI-SURFACE-MANIFEST.json`:
94 -> 98 declared verbs (+`config-ensure-section` and `config-set-model-profile`,
moved out of `undeclared`; +`state.session-resume` and `state.sessions`);
`global.flags` (`cwd`, `default`, `json-errors`, `pick`, `project-dir`, `raw`,
`ws`) and `global.rejected` (`--version`, `-v`) unchanged; `undeclared` 138 -> 136,
still holding `smart-entry` and `init.manager`. One verb changed:
`migrate-config` (+`rejectedGlobalFlags` `default` / `pick`, `rejectShortFlags`),
not called here. #5403: `config-ensure-section`, `config-set-model-profile` and
`migrate-config` refuse preview flags and extra positionals. Every invocation
this project makes, run against the installed 1.24.0:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:234` | `smart-entry --json`; undeclared verb | exit 0, valid JSON with `actions` (`signals.paused` is now per session: false here) |
| `tests/driver_router_conformance.rs:187` (`ORACLE_VERB` at :56), `scripts/install-conformance-oracle.sh:247` (`ORACLE_VERB` at :109) | `query init.manager`; undeclared verb | exit 0 |
| `tests/launcher_live_isolation.rs:126` | `runtime-identity --raw` | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.24.0"}` |
| `tests/driver_router_conformance.rs:137` | PATH probe `gsd-tools --version` | rejected verb (exit 1), unchanged; the probe only checks that a binary spawns |
| `src/state_reader/config_set.rs:83` / `:86` | `config-set <key> <value\|null>` | exit 0 for `workflow.advisor_prefilter true`, `serply_search <key>` and `serply_search null`; one positional, no preview flag, so #5403 refuses nothing it sends |
| `src/state_reader/config_set.rs:89` | `config-set-model-profile <profile>` | exit 0; one positional, no preview flag |
| `tests/launcher_config_dir.rs:299` | `query init` inside a hook-command string fixture | never executed |

The v1.23.0 table omitted the two `config-set` rows (the Project-scope save path
since quick task 261116-kft); `cargo test --locked --test config_set_roundtrip`
passes against 1.24.0, and `parseConfigArgValue`, `DECIMAL_LITERAL` and
`GLOBAL_FLAGS` have no diff. Conclusion: no code change (I-mh5-7).

**Other areas.**

- **Routing.** `src/smart-entry.cts` changed only for #6797 (`hasOwnHandoff` over
  the caller's identity), which the queue inherits as it consumes `smart-entry`
  verbatim; `src/init.cts` changes are #6507 (the manager's dependency
  extraction), the #6032 project-context and config-path owner, and #6719 skill
  discovery; `src/phase-id.cts` gains `isNegatedDependencyLead`. The conformance test
  `tests/driver_router_conformance.rs` is green (8 passed) against the installed
  1.24.0 and against the npm-pinned 1.24.0 oracle that
  `scripts/install-conformance-oracle.sh` provisions into a throwaway HOME (see
  the 261130-mh5 SUMMARY).
- **The CLI.** `commands/gsd` has 72 files at both tags, 4 modified, none added
  or removed; three `argument-hint` lines changed, all additive (`capture`
  `--seed [--close …]`, `execute-phase` `--force-mvp-gate "<reason>"`,
  `pause-work` `--role <text>`) and `resume-work` documents `--role <text>` in
  its body; the slash flags this app emits (`--gaps`, `--gaps-only`, `--next`,
  `--advanced`, `--backlog`) are all still present.
- **Agents.** 65 files at both tags, 40 modified (frontmatter-first skill
  discovery); this build hard-codes no agent-type list.
- **Codex and installs.** The `<config home>/gsd-core/VERSION` root
  `src/state_reader/gsd_install.rs` reads is unchanged.
- **Secret-bearing keys.** `src/secrets.cts` and
  `gsd-core/references/gsd-run-resolver.md` have no diff; the heuristic matches
  stay 6 -> 6 (the same six, all already exempt); CONFIGURATION.md still has 6
  "Masked in display" cells; `serply_search` trips no marker and is explicit
  since this sync.

---

## The v1.23.0 delta (quick task 261124-fox)

Measured on 2026-11-24 between `v1.22.0` and `v1.23.0`
(`e3dcca27e73c3b50d9063192f67fc159769c9f9a`), against the tags in the sibling
checkout, read-only: 114 commits, 645 files. v1.22.0 is an ancestor of v1.23.0.
npm `@opengsd/gsd-core` 1.23.0 (published 2026-11-23, `gitHead` equal to the tag
sha) is `latest`.

| Measurement | v1.22.0 | v1.23.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 266 | 268 | **+2 / -0**: `workflow.deep_verify` and `workflow.deep_verify_all_phases` (both boolean, default `false`; capability-registered in the new `capabilities/deep-verify/capability.json`; e43a9e4c6, #3858 / PR #6378, 2026-11-19; first tag `v1.23.0`) |
| Existing cells whose text changed | — | — | `workflow.cross_runtime_execution` and `execute.models.<runtime>` are now read by `dispatch-isolation` (82ff25f3c, #6303 / PR #6350); defaults unchanged |
| `config-schema.manifest.json`, `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | no diff (the two new keys live in the capability, not in `validKeys`) |
| `src/config-loader.cts`, new `config-value-resolver.cts` and `config-schema-defaults.cts` | — | — | section barriers (f7d00363d, #5096 / PR #6497): a top-level `workflow`, `git`, `planning`, `planner` or `review` that is present but not an object removes every default of that section. Per-key global layer (0a17d0742, #6030 fixing #4071 / PR #6540): `$GSD_HOME/.gsd/defaults.json` merges beneath a project for the 26 names of `GLOBAL_DEFAULTS_RESOLUTION_KEYS`, `runtime` never fills in, the whole `git.*` namespace stays project-only, a gitignored `.planning/` outranks a global-only `commit_docs`, and the #3532 "global keys are ignored" warning is gone |
| `src/secrets.cts`, `gsd-core/references/gsd-run-resolver.md` | — | — | unchanged (no diff) |
| Existing keys whose default changed | — | — | **none** |
| `capabilities/` directories | 45 | 46 | +`deep-verify`; the 45 existing `capability.json` files change `version`, and mempalace's contribution point moves `execute:wave:post` -> `execute:post` (#5984 / PR #6349) |

Step 3 (`comm -23`) at the tree after this sync: 173 against v1.22.0 and 173
against v1.23.0 (the two new keys are rows here). `workflow.deep_verify` and
`workflow.deep_verify_all_phases` both resolve to `v1.23.0` through step 5
(`git describe` of e43a9e4c6 is `v1.22.0-24-ge43a9e4c6`).

**How this build models the change.**

- `workflow.deep_verify` and `workflow.deep_verify_all_phases` are typed,
  editable Bool rows in Execution between `workflow.live_dom_uat` and
  `workflow.ui_interaction_capture`, since `v1.23.0`, built-in default `false`
  (feat commit `2ba4a15f`; I-fox-1). The Modelled count and
  `DEFAULTS_OPTION_COUNT` go 140 -> 142, pinned by `RESYNCED_KEYS_1_23_0`.
- The `workflow.cross_runtime_execution` help, its doc comment, the Execution
  sentence and the `execute.models.<runtime>` Pass-through row now say
  `dispatch-isolation` reads them (#6303); the `workflow.live_dom_uat` help no
  longer claims no browser tooling is driven while it is off, because deep
  verification drives Playwright whatever it says (fix commit `31059eea`;
  I-fox-2). The historical v1.22.0 delta below stays as written.
- **The save path (fix commit `9897d8d2`; I-fox-3).** Before this sync every
  top-level `Option` field of `GsdConfig` without `skip_serializing_if` was
  written as `null` and the three `String` fields as `""`: a scratch probe at
  eeb8aa93 re-serialized `{"mode":"yolo"}` with `"workflow": null`,
  `"git": null`, `"hooks": null`, `"intel": null`, `"graphify": null`,
  `"commit_docs": null` and twelve more blanks. Since v1.23.0 a null `workflow`
  removes research, plan-check, verifier, Nyquist and security defaults, so one
  Config-tab save of a config without a `workflow` block disabled them. A save
  now writes no top-level key the file did not carry; an explicit null at one of
  the five barrier sections is recorded at parse time in
  `GsdConfig::null_barrier_sections` and written back while its section is
  unset, so a deliberate barrier survives a save of an unrelated row.
- **The per-key global layer (feat commit `b578fae6`; I-fox-4, I-fox-5).**
  `gsd_core_honors_global_default` ports upstream's `honorsGlobalDefaults`. In
  the Project view an unset row among the 20 `GLOBAL_LAYER_ROWS` shows
  `(global: <value>)` when the global file supplies one; `runtime`, every `git.*`
  row, `mode` and `search_gitignored` keep the built-in default, as does a row
  the project sets under either spelling or whose section the project nulls.
  Editing, the prompt prefill and the saved file are unchanged. The scope strip,
  the Global status text and the preferences doc no longer say existing projects
  ignore the global file. Corrected at quick task 261201-89j: the `agent_skills`
  row, counted among the 20, never inherited until then (its unset form was not
  read as unset), and the flat-spelling limit stated in the I-fox-6 bullet was
  fixed there. Since quick task 261201-aoy an explicit project `null` at the
  row's path, its section or its flat spelling also blocks the global value; the
  fox port read a flat `null` as unset, while gsd-core's `_getConfigValue` returns
  it.
- **Not ported (I-fox-6).** A Project-view row for a global-only pass-through
  family (`effort`, `model_overrides`, `models`, `model_profile_overrides`,
  `model_policy`, `granularities`, `fast_mode`, `resolve_model_ids`) and the
  gitignored-`.planning/` rung; see "Next sync" item 10. A global file that
  spells a short `workflow.*` key flat (`plan_checker`) does not feed the
  inherited display. Ported at quick task 261201-89j except the member-level
  merge; see Next sync item 10. The member-level merge followed at quick task
  261201-aoy.

**Reader and router ports.**

- **A heading opens a milestone only when its version leads (#6149 / PR #6416;
  fix commit `dbbfb3c0`; I-fox-7).** `## Requirement Coverage (v1.5)` (daily-vow)
  and `## Scope Explicitly Excluded from v0.12` (sentriq) stopped being
  milestones; their two pinned tests lost those entries. This build keeps its
  local acceptance of a bare-major `v2`.
- **Gate 0, a recorded pause (#6431 / PR #6477; feat commit `6e7346be`;
  I-fox-8).** `router::decide` parks with `gate_paused` and the fixed detail
  `recorded_pause` when `HANDOFF.json` is non-empty or STATE.md carries
  `paused_at`, before every other gate, even for a handoff the dashboard reads
  as stale. The queue inherits the smart-entry change as it consumes
  `smart-entry` verbatim.
- **gaps_found over stale (#6078 / PR #6381; docs commit `0f527e37`;
  I-fox-9).** A `gaps_found` report whose covered-input fingerprint moved reads
  `stale` upstream; this build does not derive fingerprint staleness and parks on
  both, so only comments changed.

**No gsdmm surface (I-fox-10).**

- `DEEP-VERIFY.md` / `DEEP-VERIFY-CHECKPOINTS.md`: a Checks chip would add a
  "not run" entry to every phase while the capability is default-off; upstream
  merges the checkpoint file into the UAT list through verify-work, which this
  build already reads as `*-UAT.md`.
- #6239 deferred-items closure headings (this build only flags
  `deferred-items.md` presence); #6270 roadmap V006/V007 and
  update-plan-progress row drops (validator and writer); #6257 / #6258 / #6399 /
  #6122 STATE.md writers (this build reads `current_phase_name` and
  `progress.*`, which they now fill); #6096 `verification all-summarized` (a new
  query, not called).
- 82ff25f3c cross-runtime dispatch (reuses the existing `orchestrator-worktree`
  block); c17bd847c orphan reaper (the registry already skips
  `.claude/worktrees` paths); 663f9ad90 `baseRefLayer`, 0e73a6976 `held` /
  `decidedAt` and #6355 `provenance.layout` (verbs this build never calls).
- Codex #6158 (b79843d27) and #6165 (2ec0e6604): this build reads only
  `<config home>/gsd-core/VERSION`, whose installer path has no diff; #5236
  unknown-runtime init; #6124 `_auto_chain_active` no-op writes; #6125 budget-low
  presets; the secret-read / Bash guard and hook fixes; the mempalace
  contribution-point move.

**The gsd-tools invocation audit.** v1.23.0's `docs/CLI-SURFACE-MANIFEST.json`:
94 declared verbs at both tags; `global.flags` (`cwd`, `default`, `json-errors`,
`pick`, `project-dir`, `raw`, `ws`) and `global.rejected` (`--version`, `-v`)
unchanged; `undeclared` identical (138 entries, still holding `smart-entry` and
`init.manager`). One verb changed: `dispatch-isolation` (`plan` `value` ->
`value-or-bare`, +`renew-held`), not called here (it appears only as prose in
`src/launcher/assets/MASTER-PROMPT.md`). Every invocation this project makes,
run against the installed 1.23.0:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:186` | `smart-entry --json`; undeclared verb | exit 0, valid JSON with `actions` (and `signals.paused`) |
| `tests/driver_router_conformance.rs:187` (`ORACLE_VERB` at :56), `scripts/install-conformance-oracle.sh:242` (`ORACLE_VERB` at :104) | `query init.manager`; undeclared verb | exit 0 |
| `tests/launcher_live_isolation.rs:126` | `runtime-identity --raw` | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.23.0"}` |
| `tests/driver_router_conformance.rs:137` | PATH probe `gsd-tools --version` | rejected verb, unchanged; the probe only checks that a binary spawns |
| `tests/launcher_config_dir.rs:299` | `query init` inside a hook-command string fixture | never executed |

This build calls no `worktree base-check`, `query dispatch-isolation` or
`project-context`, so `baseRefLayer`, `held` / `decidedAt` and
`provenance.layout` reach nothing here. Conclusion: no code change (I-fox-11).

**Other areas.**

- **Routing.** `src/smart-entry.cts` changed only for #6431 (a non-empty root
  `.planning/HANDOFF.json` classifies as paused alongside STATE.md `paused_at`);
  `src/init.cts` changes are the #5096 / #6030 resolver adoption, #6431 and
  #5236. `tests/driver_router_conformance.rs` is green (8 passed) against the
  installed 1.23.0 and against the npm-pinned 1.23.0 oracle that
  `scripts/install-conformance-oracle.sh` provisions into a throwaway HOME (see
  the 261124-fox SUMMARY).
- **The CLI.** `commands/gsd` has 72 files at both tags, 4 modified, none added
  or removed; two `argument-hint` lines changed, both additive
  (`plan-review-convergence` +`[--on-escalation ask|exit]`, `review`
  +`[--cycle-summary]`); the slash flags this app emits (`--gaps`, `--gaps-only`,
  `--next`, `--advanced`, `--backlog`) are all still present.
- **Agents.** 64 -> 65 files (+`gsd-behavior-verifier`), 3 modified; this build
  hard-codes no agent-type list.
- **Codex and installs.** The `<config home>/gsd-core/VERSION` root
  `src/state_reader/gsd_install.rs` reads is unchanged.
- **Secret-bearing keys.** `src/secrets.cts` and
  `gsd-core/references/gsd-run-resolver.md` have no diff; the heuristic matches
  stay 6 -> 6 (the same six, all already exempt); the new key names trip no
  marker; CONFIGURATION.md still has 6 "Masked in display" cells.

---

## The v1.22.0 delta (quick task 261119-ikn)

Measured on 2026-11-19 between `v1.21.0` and `v1.22.0`
(`1f800effd5c33c155c57ad89ca7ec620f4b56035`), against the tags in the sibling
checkout, read-only: 74 commits, 482 files. v1.21.0 is an ancestor of v1.22.0.

| Measurement | v1.21.0 | v1.22.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 264 | 266 | **+2 / -0**: `workflow.cross_runtime_execution` (boolean, default `false`) and `execute.models.<runtime>` (string, target default), both first committed in e99b85854 (#6302 / PR #6307, 2026-11-18; first tag `v1.22.0`) |
| `config-schema.manifest.json` | — | — | +1 `validKeys` entry (`workflow.cross_runtime_execution`) and +1 dynamic pattern (`topLevel: "execute"`, `^execute\.models\.[a-zA-Z0-9_-]+$`) |
| `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | defaults gain `workflow.cross_runtime_execution: false`; the template has no diff |
| `src/config.cts` | — | — | the new default; `planNewProjectConfig` now writes `agent_hint_routing: true` into new configs (#6211 / PR #6225); `config-get` resolves `commit_docs` and `search_gitignored` through the loader under either spelling (#5470 / PR #5502) |
| `src/config-loader.cts` | — | — | new `CONFIG_KEY_ALIASES` table (#5470); the flat key is read first and the nested `<section>.<field>` only when the flat key is unset; no key or default semantics change |
| `src/secrets.cts` | — | — | unchanged (no diff) |
| Existing keys whose default changed | — | — | **none** |
| `capabilities/*/capability.json` | 1.21.0 | 1.22.0 | 45 files, all 45 change only `version` |

Step 3 (`comm -23`) at the tree after this sync: 172 against v1.21.0, 173
against v1.22.0 (one more than before, for the new pass-through family
`execute.models.<runtime>`; `workflow.cross_runtime_execution` is now a row).

**How this build models the change.**

- `workflow.cross_runtime_execution` is one typed, editable Bool row in
  Execution directly after `workflow.agent_hint_routing`, since `v1.22.0`, built-in
  default `false` (feat commit `51d0520c`; I-ikn-1). Upstream's `config-set`
  accepts it and nothing dispatches on it yet, and the help says so. The
  Modelled count and `DEFAULTS_OPTION_COUNT` go 139 -> 140, pinned by
  `RESYNCED_KEYS_1_22_0`.
- `execute.models.<runtime>` stays pass-through (I-ikn-2): it is templated by
  runtime name, so a typed field per runtime is not expressible. The top-level
  `execute` object shows as one read-only, unmasked row and is preserved on save.
- `workflow.agent_hint_routing` needs no change (I-ikn-3): it is typed since
  260916-vqw, its help still describes it, and its built-in default `true`
  matches what new-project configs now write.
- The namespaced `planning.commit_docs` and `planning.search_gitignored` help
  texts now say the namespaced spelling is read only when the flat key is unset
  (fix commit `6b3f8849`; I-ikn-4). This build has no resolver for an effective
  value, so there was nothing else to port.

**Reader ports.**

- **Real ATX phase headings (#5880 / PR #6291).** gsd-core's `total_phases`
  now counts only level 2-4 headings of at most three leading spaces outside
  fenced code. This build reads `total_phases` from STATE.md, which upstream
  writes, but its own phase list, goals and milestone scope followed the same
  heading rule loosely, so a fenced or four-space-indented `### Phase 9:` became
  a phase. They now follow upstream's tokenizer rule (fix commit `6de749e0`;
  I-ikn-5).
- **The VERIFICATION/UAT resolver (#3492 + #5931 / PR #6263).** A phase's own
  report is chosen by the directory's phase token first, then the code-stripped
  zero-padded spelling, so `XR-03-demo` and `5-demo` read `03-` / `05-UAT.md`
  and `-VERIFICATION.md` even when a sibling sorts first. Bare `VERIFICATION.md`
  is read only when no dashed report exists (fix commit `a8a4a2ca`; I-ikn-7).
  The phase-scoped fallback of #3511 was ported later, at quick task
  261201-89i ("Next sync" item 9); since then the bare `VERIFICATION.md` is read
  when no dashed report of this phase exists.
- **Decimal `02.1` vs `2.1` dedup (#5895 / PR #6252).** Already equivalent:
  `phase_key` makes them one phase and keeps the first-seen spelling (I-ikn-6).

**No gsdmm surface (I-ikn-8).**

- `executor_runtime` plan frontmatter (#6302): `PlanMeta` reads no such field
  and upstream dispatches nothing on it yet.
- `resolve_model_ids: "omit"` (#3703 / PR #6217): not a CONFIGURATION.md key
  cell; a project carrying it sees the generic pass-through row.
- Requirements traceability Status read by leading word (#6238 / PR #6293):
  this build reads no REQUIREMENTS.md traceability table.
- `audit-uat` `files_scanned` (#6231 / PR #6294): no audit-uat here.
- STATE.md over 3x its target as health warning W031 and the 240-char quick-row
  warning (#5830 / PR #5882): this build writes no STATE.md.
- `state record-session` keeps `total_plans` after a milestone close (#6279).
- Verification scaffolds written without `status` (#5398): a status-less report
  already reads as Missing here.
- Lazy module loading (#5865 / PR #6098); the secret-read guard, symlinked
  install, quick-batch and workstream-scoping fixes: upstream runtime or
  installer behavior.

**The gsd-tools invocation audit.** v1.22.0's `docs/CLI-SURFACE-MANIFEST.json`:
94 declared verbs at both tags; `global.flags` (`cwd`, `default`, `json-errors`,
`pick`, `project-dir`, `raw`, `ws`) and `global.rejected` (`--version`, `-v`)
unchanged; `undeclared` identical (138 entries, still holding `smart-entry` and
`init.manager`). Three verbs changed: `record-dispatch-isolation`
(+`--executor-type`), `resolve-agent` (+`--phase`, `--plan`) and `resolve-model`
(positionals 2 -> 1, +`--fallback-agent`); none is called here. Every invocation
this project makes, run against the installed 1.22.0:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:186` | `smart-entry --json`; undeclared verb | exit 0, valid JSON with `actions` |
| `tests/driver_router_conformance.rs:177` (`ORACLE_VERB` at :56), `scripts/install-conformance-oracle.sh:242` (`ORACLE_VERB` at :104) | `query init.manager`; undeclared verb | exit 0 |
| `tests/launcher_live_isolation.rs:126` | `runtime-identity --raw` | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.22.0"}` |
| `tests/driver_router_conformance.rs:137` | PATH probe `gsd-tools --version` | rejected, but the rejection predates v1.21.0 and the probe only checks that a binary spawns |
| `tests/launcher_config_dir.rs:299` | `query init` inside a hook-command string fixture | never executed |

Conclusion: no code change (I-ikn-9).

**Other areas.**

- **Routing.** `src/smart-entry.cts` has no diff; `src/init.cts` changes
  planningDir scoping of MILESTONES.md / research_dir, a new `state_path` and the
  shared 240-char cap. `tests/driver_router_conformance.rs` is green (8 passed)
  against the installed 1.22.0 and against the npm-pinned 1.22.0 oracle that
  `scripts/install-conformance-oracle.sh` provisions into a throwaway HOME (see
  the 261119-ikn SUMMARY).
- **The CLI.** `commands/gsd` has 72 files at both tags, 17 modified, none added
  or removed, and no `argument-hint` line changed; the slash flags this app emits
  (`--gaps`, `--gaps-only`, `--next`, `--advanced`, `--backlog`) are all still
  present.
- **Agents.** 64 files at both tags, 20 modified.
- **Codex and installs.** The capabilities change only `version`; the
  `<config home>/gsd-core/VERSION` root `src/state_reader/gsd_install.rs` reads
  is unchanged.
- **Secret-bearing keys.** `src/secrets.cts` and
  `gsd-core/references/gsd-run-resolver.md` have no diff; the heuristic matches
  stay 6 -> 6 (the same six, all already exempt); the new key names
  `workflow.cross_runtime_execution` and `execute.models.<runtime>` trip no
  marker; CONFIGURATION.md still has 6 "Masked in display" cells.

---

## The v1.21.0 delta (quick task 261113-fi0)

Measured on 2026-11-13 between `v1.20.1` and `v1.21.0`
(`357508df233ccca0dcf4332b385d6bee9b113da9`), against the tags, from a throwaway
clone, not the working tree: 101 commits, 411 files. v1.20.1 is an ancestor of
v1.21.0. v1.21.0's CHANGELOG re-lists the v1.20.1 hotfixes because it carries
their `next`-branch originals; they are already recorded in the v1.20.1 delta
below.

| Measurement | v1.20.1 | v1.21.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 263 | 264 | **+1 / -0**: `hooks.secret_read_exempt` (array of strings, default `[]`; b39076563, #4432 / PR #5834, 2026-11-08; first tag `v1.21.0`) |
| `config-schema.manifest.json` | — | — | +1 `validKeys` entry (`hooks.secret_read_exempt`) |
| `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | unchanged (no diff) |
| `src/config.cts` | — | — | `config-get --default` now emits the JSON value it spells (#6029 / PR #6077); `config-set` refuses a `hooks.secret_read_exempt` that is not an array of repo-relative paths |
| `src/config-loader.cts` | — | — | bounded config reads (#5759: a FIFO or device no longer hangs, a config.json over 1 MiB is refused); no key or default semantics change |
| `src/secrets.cts` | — | — | unchanged (no diff) |
| Existing keys whose default changed | — | — | **none** |
| `capabilities/*/capability.json` | 1.20.1 | 1.21.0 | 45 files bump `version`; non-version lines change in `claude-orchestration` (descriptions), `claude` (runtime-only `powershellHooksOnWindows`) and `mempalace` (`activationKey`, a step's `when`); no key added |

**How this build models the change.**

- `hooks.secret_read_exempt` is one typed **read-only** Misc row, since
  `v1.21.0` (feat commit `3d13fd1`): it is a list and this TUI has no list
  editor, so it is edited in the file and round-trips verbatim (I-fi0-1). The
  Modelled count and `DEFAULTS_OPTION_COUNT` go 138 -> 139, pinned by
  `RESYNCED_KEYS_1_21_0`.
- Its name contains "secret", so it is a measured exemption from the secret-name
  heuristic: its value names committed files, not a secret (I-fi0-2).
- `review.context_window_tokens` (gsd-core 1.20.0, a per-reviewer-slug map of
  token counts) was masked as a secret in its pass-through row, a v1.20.0 sync
  miss: that sync re-diffed only `src/secrets.cts`. It is exempted too (fix
  commit `ed60cc9`, I-fi0-3). The exemption list holds 6 keys.
- `claude_orchestration.min_agent_sdk_version` is deprecated and ignored upstream
  (#4747) but still capability-registered and loadable, so it KEEPS its typed
  editable row (`x` removes it from the file) with a rewritten help text
  (I-fi0-4). The `execution_backend` and `enabled` help texts follow v1.21.0
  semantics too (I-fi0-5). Commit `715801c`.

**The gsd-tools invocation audit (#6087 / PR #6100).** v1.21.0 rejects unknown
flags and stray words and takes the first value of a repeated flag.
`docs/CLI-SURFACE-MANIFEST.json` is new at v1.21.0 (absent at v1.20.1): global
flags `cwd`, `default`, `json-errors`, `pick`, `project-dir`, `raw`, `ws`;
rejected `--version` and `-v`; 94 declared verbs; an `undeclared` list of verbs
still on legacy parsing that holds `smart-entry` and `init.manager`. Every
invocation this project makes, run against the installed 1.21.0:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:186` | `smart-entry --json` (TUI next-command suggestions); undeclared verb | exit 0, valid JSON |
| `tests/driver_router_conformance.rs:177` (`ORACLE_VERB` at :56), `scripts/install-conformance-oracle.sh:242` (`ORACLE_VERB` at :104) | `query init.manager`; undeclared verb | exit 0 |
| `tests/launcher_live_isolation.rs:126` | `runtime-identity --raw`; declared verb, `--raw` is a global boolean | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.21.0"}` |
| `tests/driver_router_conformance.rs:137` | PATH probe `gsd-tools --version` | rejected (exit 1), but the rejection predates v1.21.0 and the probe only checks that the binary spawns |
| `tests/launcher_config_dir.rs:299` | `query init` inside a hook-command string fixture | never executed |

No invocation repeats a flag, and nothing calls `commit`, `config-get`,
`config-set` or `project-context`. Conclusion: no code change (I-fi0-6).

**Other leads, each measured as no change (I-fi0-7).**

- `gsd-tools commit` refuses `outside_worktree` and takes a new `--project-dir`,
  and `query project-context` is a new verb (#6043 / PR #6071): this project
  never runs `commit` and calls no new verb.
- `config-get --default` prints JSON (#6029 / PR #6077): no caller; the app
  reads config.json directly.
- The project-root walk stops at a symlinked `$HOME` (#5624 / PR #5847): the TUI
  runs `smart-entry` with its cwd at the registered project root, which has its
  own `.planning/`, so no walk happens.
- The `.gsd/` fork-probe cache gets its own `.gitignore` (#5757): already in
  v1.20.1; this build reads no project `.gsd/`.
- init's `phase_name` drops "(INSERTED)" (#5824 / PR #6023): this app reads no
  init `phase_name` and keeps "(INSERTED)" as a visible tag by design.

**Other areas.**

- **Routing.** `src/smart-entry.cts` has no diff; `src/init.cts` changes only
  bounded config reads, `readRecordedPlanTotal` and the "(INSERTED)" stripping.
  `tests/driver_router_conformance.rs` is green (8 passed) against the installed
  1.21.0 and against the npm-pinned 1.21.0 oracle that
  `scripts/install-conformance-oracle.sh` provisions into a throwaway HOME (see
  the 261113-fi0 SUMMARY).
- **The CLI.** `commands/gsd` has 72 files at both tags; only `autonomous.md`'s
  description line changes. No verb was added or removed, and the slash-command
  flags this app emits still appear in the argument hints.
- **Agents.** 4 files, small text changes (the executor's Workflow structured
  output, #4747).
- **Codex and installs.** The codex capability changes only `version`; install-tree
  fixtures add three hook libraries and a plan-phase step file; the
  `<config home>/gsd-core/VERSION` root `src/state_reader/gsd_install.rs` reads
  is unchanged.
- **Secret-bearing keys.** `src/secrets.cts` and
  `gsd-core/references/gsd-run-resolver.md` have no diff; the heuristic matches
  go 5 -> 6 (see [Secret-bearing keys](#secret-bearing-keys)).

---

## The v1.20.1 delta (quick task 261105-e7u)

Measured on 2026-11-05 between `v1.20.0` and `v1.20.1`
(`9385f4618b52ef68ed8a5e8bdd93cfb25bd87765`), against the tags, not the
working tree. v1.20.1 is a hotfix release: 20 commits, two of them
release-branch merges (#5894), and a CHANGELOG with a Fixed section only.

| Measurement | v1.20.0 | v1.20.1 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 263 | 263 | **+0 / -0** (the file has no diff) |
| `config-schema.manifest.json`, `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | unchanged (no diff) |
| `src/config.cts`, `src/secrets.cts`, `src/config-loader.cts` | — | — | unchanged (no diff) |
| Existing keys whose default changed | — | — | **none** |
| `capabilities/*/capability.json` | 1.20.0 | 1.20.1 | 45 files bump `version`; no other line changes |

The Modelled count stays 138 and `DEFAULTS_OPTION_COUNT` stays 138. No Defaults
row, typed field or reader changes in this build.

**Milestone-prefixed phase ids (#5675, #5676).** Under
`phase_id_convention: milestone-prefixed`, `src/phase-id.cts` now has one owner
per convention for the numeric phase token: `phaseNumberTokenSource(convention)`
returns the #5626 M-NN grammar `\d+(?:-\d+)?[A-Z]?(?:\.\d+)*` for
milestone-prefixed and the unchanged numeric source otherwise. #5676
(30322c042) covers `phase complete`, `state sync`, init progress, init
manager's heading scans and checked-phase fallback, `find-phase` and the
planning snapshot; #5675 (a195bbc38) covers `drift-guard phase-status` and
workstream progress. A `03-02-beta` directory is phase `3-02`, not `3`. For
every other convention the token source is byte-identical, so default-convention
`.planning` reads are unchanged. This build's port of the grammar is owned by
quick task 261105-e7v (same batch); this sync changes no reader.

**`<project>/.gsd/` tool state (#5682, #5757).** Both the dispatch-isolation
sentinel (`.gsd/dispatch-isolation-sentinel.json`) and the harness fork-probe
cache (`.gsd/harness-fork-probe.json`) already lived under `<project>/.gsd/` at
v1.20.0. v1.20.1 adds per-dispatch keyed records at
`.gsd/dispatch-isolation/<phase>--<plan>.json` (#5682, a8e0f1a1d), so two
orchestrators in one checkout stop overwriting each other's decision. It also
adds `src/gsd-tool-dir.cts` as the single owner of the directory (#5757,
3e2e1f331), which never writes through a `.gsd` symlink resolving outside the
project and seeds `.gsd/.gitignore` so the cache stays out of git. This build
reads neither. The only `.gsd` paths under `src/` are `$HOME/.gsd` (the sandbox
read-only bind list, `src/launcher/home.rs`) and `$GSD_HOME/.gsd` (the defaults
store), and the only dispatch-isolation hit is instruction prose in
`src/launcher/assets/MASTER-PROMPT.md`.

**Other areas.**

- **The CLI.** `commands/gsd` changes only `new-project.md` and
  `new-milestone.md`. The closing hand-off now recommends `/gsd:discuss-phase`,
  with `/gsd:plan-phase` to plan directly and `/gsd:execute-phase` to execute
  (#5723), and both `requires:` lists gain `discuss-phase` and `execute-phase`.
  No verb is added or removed, and this app calls no new verbs. Also:
  `effort sync --apply` records rewritten agent hashes in
  `gsd-file-manifest.json` (#5683), which this build does not read, and
  `phase insert` names the owning milestone in its error (#5679).
- **Routing.** `init.manager`'s output shape is unchanged. `src/init.cts` only
  threads the phase-id convention into its scans, byte-identical except under
  milestone-prefixed, and `src/smart-entry.cts` has no diff.
  `tests/driver_router_conformance.rs` is green against the installed gsd-core
  1.20.1 (see quick task 261105-e7u's SUMMARY for the run). Any
  milestone-prefixed conformance fixture belongs to 261105-e7v.
- **Agents/worktrees.** `agents/` has no diff. The isolation-guard hook change is
  the #5682 keyed record above.
- **Codex and installs.** `capabilities/codex/capability.json` changes only
  `version`, and the upstream install-tree fixtures (`tests/fixtures`) have no
  diff. #5715 (5a7cfecf7) rewrites each config-dir reference once in installed
  files (nested or `$&` config dirs, including the Codex agent TOML). The
  install roots `src/state_reader/gsd_install.rs` reads
  (`<config home>/gsd-core/VERSION` for Claude and Codex, global and
  project-local) are unchanged.
- **Secret-bearing keys.** `git diff` of `src/secrets.cts` and
  `gsd-core/references/gsd-run-resolver.md` over the range is empty: no change.
  The resolver-order comments in `src/state_reader/queue_md.rs` stay accurate.
- **Release pipeline only.** #5890, #5894, #5902, #5903 and #5904 (merge-commit
  release PRs, ancestry checks, changeset lint, issue-link and title gates,
  prompt-injection-scan fixtures) plus two CI timeout history updates. Nothing
  here reads them.

---

## The v1.20.0 delta (quick task 261103-f5i)

Measured on 2026-11-03 between `v1.19.0` and `v1.20.0`
(`b14172e38d02aeab483856949453264228886517`), against the tags, not the
working tree:

| Measurement | v1.19.0 | v1.20.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 262 | 263 | **+1 / -0**: `review.context_window_tokens` (object, default `{}`, each slug `-1`; first commit `a032f9fed`, #4559 / PR #5839, 2026-11-01; first tag `v1.20.0`) |
| `config-schema.manifest.json`, `config-defaults.manifest.json`, `gsd-core/templates/config.json` | — | — | unchanged (no diff) |
| `src/config.cts`, `src/secrets.cts` | — | — | unchanged (no diff) |
| `src/config-loader.cts` | — | — | an `env` parameter on `isGitIgnored` only (3 insertions, 3 deletions); no config semantics change |
| Existing keys whose default changed | | | **none**. The manifest already had `inline_plan_threshold` at `2`; only the DOC default was corrected, from `3` to `2` |
| `capabilities/*/capability.json` | | | 45 files bump `version` 1.19.0 -> 1.20.0; 10 of them register `review.context_window_tokens.<slug>`: antigravity, claude, codex, cursor, kimi-code, llama_cpp, lm_studio, ollama, opencode, qwen (the capability directories are `llama-cpp` and `lm-studio`; the key slugs use underscores) |

**How this build models the change.**

- **Planner stall knobs promoted (typed rows).** `planner.stall_threshold_minutes`
  and `planner.stall_detect_interval_minutes` were documented key cells at
  v1.19.0 already, so they are a promotion, not a key-cell delta; they are
  pinned by `PROMOTED_PLANNER_KEYS_1_20_0`, and there is no
  `RESYNCED_KEYS_1_20_0`. gsd-core 1.20.0 (#3923) lists both in
  `/gsd-config --advanced` (Planning Tuning) as whole minutes, minimum 1,
  defaults 10 and 5 (`src/config.cts`), which reverses 260926-gtk's
  pass-through decision (I-3) [inferred — audit]. `since` is `v1.10.0`,
  MEASURED by step 5: `git log v1.20.0 --reverse -S<dotted key>` gives
  `067a4d1c6` (#2650, PR #3015, 2026-08-03) for both, and `tag --contains`
  gives `v1.10.0`. The rows are `Option<u32>` Integer rows, skipped when unset
  so a clear removes the key instead of writing `null`. A cycle from unset
  writes 1, steps by 1, and wraps to 1 after 30 (threshold) or 15 (interval)
  — never to 0, because upstream's minimum is 1. There is no `set_config_value`
  arm, as for every Integer row in this build. A hand-edited non-integer
  value is a whole-file parse failure (the accepted divergence of
  `PlannerConfig`'s I-5), and a hand-edited `0` is shown verbatim. Modelled and
  `DEFAULTS_OPTION_COUNT` go 136 -> 138. `executor.stall_*` stays pass-through:
  `settings-advanced.md` does not expose it.
- **`review.context_window_tokens` stays pass-through.** See the Pass-through
  table; it joins `review.effort.<slug>` in the templated row.
- **Doc-only changes to existing keys:**
  - `workflow.inline_plan_threshold`: the doc default was corrected to `2` and
    its meaning is now inline execution — plans with that many tasks or fewer
    execute inline instead of spawning an executor subagent, and `0` always
    spawns one. The help text was fixed (the pre-1.20 help gave default 3 and
    "own file" semantics).
  - `phase_naming`: documented as `"sequential"` | `"custom"`
    (case-insensitive), default sequential, other values keep numeric
    allocation. The help text was fixed; the row stays a free-form String
    (inferred I-7).
  - `phase_id_convention`: the help gains `bracket`; the row stays a String
    row (inferred I-7).
  - `planner.stall_*`: the docs now point at `/gsd-config --advanced`.
  - `review.max_prompt_tokens*`: the cap now REFUSES an oversized prompt
    instead of trimming it, and the default is 65% of the lane's context
    window. These keys are pass-through here, so this is recorded only.

**Areas** (each from a measured command or file):

- **.planning formats.** Re-ported in quick task 261103-em6 (commits
  `e3b32a1`, `b2af8ac`, `785fae9`): the ROADMAP phase-entry grammar (#5763);
  the Progress-table owner (#5761), which is fence-aware, uses
  `## Progress Tracker` and has no fall-through; and the milestone slice
  (#5165). DEFERRED: custom phase ids and bracket ids (inferred I-8; see
  "Next sync" item 8). Built at Phase 40 (Next sync item 8). The bracket read paths predate 1.20; the write paths are
  new in 1.20 (`57942161d`, #5528 / PR #5750; custom directories `3befe44bd`,
  #5186 / PR #5756; #4304 in `src/smart-entry.cts`). A project that uses custom
  ids, `.phase-id` markers or bracket ids is not recognised: the readers
  abstain.
- **Routing.** The `init.manager` output shape is unchanged;
  `tests/init-manager.test.cjs` adds convention cases only, and
  `src/smart-entry.cts` only threads the custom/bracket directory context. The
  router conformance test `tests/driver_router_conformance.rs` is green
  against the installed gsd-core 1.20.0 (`~/.claude/gsd-core/VERSION`); see this
  task's SUMMARY for the run.
- **The CLI.** `git diff --stat v1.19.0 v1.20.0 -- commands/gsd` shows only
  `update.md` (`--reapply --interactive`). This app calls no new verbs.
  [inferred — audit]
- **Agents/worktrees.** `agents/` changed 5 files (`gsd-code-fixer`,
  `gsd-code-fixer.compact`, `gsd-code-reviewer`, `gsd-code-reviewer.compact`,
  `gsd-executor`); the executor now writes ROADMAP progress BEFORE STATE.
  Branch and worktree naming did not change. The `.compact` variants live under
  `agents/` in the source tree (29 of them at v1.20.0:
  `git ls-tree --name-only v1.20.0 agents/ | grep -c compact`) and under
  `~/.claude/gsd-core/agents/` when installed. This app takes the agent type
  verbatim from subagent meta `agentType` (`src/agents/adapters/claude.rs`) and
  enumerates no agent files, so `.compact` stems cannot be misclassified:
  `grep -rnE 'compact\.md|agents/gsd-' src` hits only the
  `workflow.compact_content` help string.
- **Codex.** `capabilities/codex/capability.json` changes only the `version`
  and the reviewer-lane context-window keys. `tests/fixtures/install-tree/codex.json`
  adds two references files (`cicd-review-patterns.md`, `necessity-review.md`).
- **Secret-bearing keys.** `git diff v1.19.0 v1.20.0 -- src/secrets.cts
  gsd-core/references/gsd-run-resolver.md` is empty: no change.

**Deferred.** Custom and bracket phase identity, which is scope-changing
(it generalises phase identity beyond the numeric `PhaseNum`). It has an owner
under "Next sync" item 8. Built at Phase 40 (Next sync item 8).

---

## The v1.19.0 delta (quick task 261027-184)

Measured on 2026-10-27 between `v1.18.0` and `v1.19.0`
(`9dc57a772195de423ab788e4d0d8734b162db35d`), against the tags, not the
working tree:

| Measurement | v1.18.0 | v1.19.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 255 | 262 | **+7 / -0**: one key, `git.repo_tagging`. The other six cells (`environment`, `reference`, `release`, `repo`, `status`, `tag`) are the columns of the new per-repository release-map table, not keys |
| `config-schema.manifest.json` | — | — | +`git.repo_tagging` |
| `config-defaults.manifest.json` | — | — | +`repo_tagging: "single"` |
| `gsd-core/templates/config.json` | — | — | +`repo_tagging` |
| `src/config-loader.cts` | — | — | `resolveRepoTagging`: only `per_repo` is honoured; anything else reads `single` and never throws |
| `src/config.cts` | — | — | `VALID_REPO_TAGGING_MODES = ['single','per_repo']` and the `config-set` enum assertion |
| `src/secrets.cts` | — | — | unchanged (no diff) |
| Existing keys whose default changed | | | **none** |
| `capabilities/*/capability.json` | | | 45 files bump `version` 1.18.0 -> 1.19.0; `pi` also changes runtime `bun` -> `node` and gains install surfaces; none adds or changes a config key |

**How this build models the key.** `GitConfig.repo_tagging` is an
`Option<String>`, skipped when unset so a clear removes the key instead of
writing `null`. The Defaults row is an Enum `[single, per_repo]` with built-in
default `single` and `since` `v1.19.0`, MEASURED by step 5: the first commit
naming it is `754e886bf` (#5706, PR #5720, 2026-10-25) and its first
containing tag is `v1.19.0`. Set, cycle and clear write `/git/repo_tagging`; a
cycle from unset starts at `single`, so the first press lands on `per_repo`.
Modelled and `DEFAULTS_OPTION_COUNT` go 135 -> 136 and Enum rows 13 -> 14 (Task
1, 261027-184). A hand-edited value outside the two choices is shown verbatim,
while gsd-core's loader reads it as `single` (inferred I-4).

**Areas that needed no change:**

- **.planning formats.** `milestone complete --release-map` writes
  `milestones/<ver>-RELEASE-MAP.json`. At that sync this build did not read
  it, and `grep -rn 'RELEASE-MAP' src` was empty; quick task 261201-89k then
  added the reader (Next-sync item 7).
- **Routing.** The conformance oracle test `tests/driver_router_conformance.rs`
  is green against the installed gsd-core 1.19.0 (`~/.claude/gsd-core/VERSION`
  reads `1.19.0`); see this task's SUMMARY for the full-suite result line.
- **The CLI.** `git diff --shortstat v1.18.0 v1.19.0 -- commands/gsd` is
  empty: no slash-command file changed. `src/` changed in many modules
  (release-map, milestone-lock, config); none is a surface this build shells
  out to. [inferred — audit]
- **Agents/worktrees.** `agents/` changed in 3 files (+7 / -6:
  `gsd-code-fixer`, `gsd-code-fixer.compact`, `gsd-verifier`), and the
  `per-plan-worktree-gate` and `worktree-pre-dispatch-commit` workflow steps
  changed. This build reads no agent file and does not drive worktree dispatch.
  [inferred — audit]
- **Codex.** `capabilities/codex/capability.json` is a 1-line change, the
  `version` bump.
- **Secret-bearing keys.** The re-diff found no change:
  `git diff v1.18.0 v1.19.0 -- src/secrets.cts
  gsd-core/references/gsd-run-resolver.md` is empty.

**Deferred.** A TUI badge surfacing a milestone's per-repository release map is
not built in this sync. It has an owner under "Next sync". Built at quick task
261201-89k.

---

## The v1.18.0 delta (quick task 261019-foc)

Measured on 2026-10-19 between `v1.17.0` and `v1.18.0`
(`35f5a452239b897b8d6352c973e1e4efd683370f`), against the tags, not the
working tree:

| Measurement | v1.17.0 | v1.18.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 255 | 255 | **+0 / -0** |
| `config-schema.manifest.json` | — | — | unchanged (no diff) |
| `config-defaults.manifest.json` | — | — | unchanged |
| `src/config.cts`, `src/secrets.cts` | — | — | unchanged |
| `src/config-loader.cts` | — | — | global-defaults home lookup now `resolveGsdHome()` (#5017), same rule |
| Existing keys whose default changed | | | **none** |
| `capabilities/*/capability.json` | | | 45 files bump `version` 1.17.0 -> 1.18.0; 3 also gain a runtime-only `hostBehaviors` field |

The sorted key-cell sets are identical, so the Modelled count stays 135 and
`DEFAULTS_OPTION_COUNT` stays 135.

**`GSD_HOME` and `resolveGsdHome()` (#5017).** The config loader's two inline
`process.env['GSD_HOME'] || os.homedir()` lookups became calls to the new
`resolveGsdHome()` in `src/runtime-homes.cts`. Its body is the same `||` rule,
now shared by every reader and writer of the store. `GSD_HOME` moves only
`$GSD_HOME/.gsd/`: capability overlays (`capabilities/<id>/capability.json`),
`consent.json`, `defaults.json` and the `*_api_key` files. It does not move the
install root. This build's `user_defaults_path` already implements that rule,
so only its docstring citation moved. The install detection in
`src/state_reader/gsd_install.rs` never consulted `GSD_HOME`.

**Config-adjacent diffs in the range that are NOT new keys:**

- The 45 capability `version` bumps.
- `runtime.hostBehaviors.defaultHomeIncludeRoot` was added to antigravity
  (`.gemini/antigravity`) and copilot (`.copilot`) (#5123).
- kimi gained `runtime.hostBehaviors.retargetsGsdCoreProsePath: true`, another
  runtime-only field.
- `.planning` writer-side changes this build does not read:
  - the ROADMAP Plans line pending-tail reconcile in `update-plan-progress`
    (#4947);
  - the STATE body Completed Phases counter ratchet in `phase complete`
    (#4901). This build reads the frontmatter `progress.completed_phases`;
  - `phase add` writing `Depends on: Nothing` (or the nearest declared lower
    phase) instead of `N-1` (#5113). No `Depends on` parser exists here;
  - `/gsd-pause-work` handoff commits typed `docs(pause):` instead of `wip:`
    (#4943).
- smart-entry's `situation` text fix (#4890). Only the summary wording changed
  (`phaseSummary` replaces `phasePosition`); the JSON shape is unchanged, and
  `parse_smart_entry_json` reads only `actions`.
- The Community Capability Registry (`docs/registries/`) gained its
  `ponytail-everywhere` entry (#5380). It is docs-only and ships no code.

**Third-party capability keys.** `ponytail.*` (that registry entry's
`configKeys`: `ponytail.enabled`, `ponytail.enforcement`, `ponytail.level`) and
`musk.*` (the `config` block of a locally installed third-party capability, not
part of gsd-core) are not gsd-core keys. When a project's config.json carries
them they land in the top-level `extra` map and show as read-only `Not modelled`
pass-through rows that round-trip on save, with no code change. They are
recorded under Pass-through.

The secret-bearing re-diff found no change: `src/secrets.cts` is unchanged and
the heuristic still matches only the four exempt budget keys.
`gsd-core/references/gsd-run-resolver.md` is unchanged, so the resolver-order
comments in `src/state_reader/queue_md.rs` stay accurate.

---

## The v1.17.0 delta (quick task 261016-dx3)

Measured on 2026-10-16 between `v1.16.0` and `v1.17.0`
(`962c1192e062b5278281cd3a7bfd671a67a4db44`), against the tags, not the
working tree:

| Measurement | v1.16.0 | v1.17.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 254 | 255 | **+1 / -0** (`review.effort.opencode`) |
| `config-schema.manifest.json` | — | — | unchanged (no diff) |
| `config-defaults.manifest.json` | — | — | unchanged |
| `src/config-loader.cts`, `src/config.cts` | — | — | unchanged |
| Existing keys whose default changed | | | **none** |
| `capabilities/*/capability.json` | | | 45 files bump `version` 1.16.0 -> 1.17.0; 8 also change runtime-only fields |

**`review.effort.opencode`** is the one added key cell, and it is not a new
family. The `review.effort.<slug>` family has been capability-registered since
v1.13.0 (5ad9a36f3, #4255) through the `effortConfigKey` entries of the
claude, codex and opencode `capability.json` files; v1.17.0 is merely the first
release whose CONFIGURATION.md gives one of its members a leading key cell, so
step 2 sees it. Accepted values: `minimal`, `low`, `medium`, `high`, `xhigh`,
`max`, `inherit`. This build parses it into `ReviewConfig.extra`; it shows as a
read-only `Not modelled` row and round-trips on save with no code change. It
is recorded under Pass-through, so the Modelled count stays 135 and
`DEFAULTS_OPTION_COUNT` stays 135.

**Config-adjacent diffs in the range that are NOT new keys:**

- `runtime.hostBehaviors.unsupportedFeatures: ["context-warnings"]` was added
  to the antigravity, augment, codebuddy, hermes, kimi-code, kimi and qwen
  capability manifests.
- opencode's `dispatch.nested` went from `"undocumented"` to `false` and
  `dispatch.maxDepth` from `"undocumented"` to `1`.
- opencode gained a `nativeCliPlugin` block (the OpenCode statusline TUI
  plugin, `plugins/gsd-statusline/tui.tsx`).
- CONFIGURATION.md gained an "OpenCode 1.x and 2.x" subsection. Its new names
  are environment variables (`GSD_OPENCODE_GENERATION`, `GSD_HOOK_RUNTIME`,
  `GSD_HOOK_SHELL`), not config keys; its `review.models.opencode` row
  re-documents a key already documented at v1.16.0.
- The 45 capability `version` bumps.

The secret-bearing re-diff found no change: `src/secrets.cts` is unchanged and
the heuristic still matches only the four exempt budget keys.
`gsd-core/references/gsd-run-resolver.md` is unchanged, so the resolver-order
comments in `src/state_reader/queue_md.rs` that cite 1.16.0 stay accurate.

---

## The release-1.15.0 delta (quick task 260926-gtk)

Measured on 2026-09-26 between the previous baseline `651511d1e`
(`v1.14.0-52-g651511d1e`, an ancestor of the target) and `ec81d0d`:

| Measurement | 651511d1e | ec81d0d | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 258 | 260 | **+2 / -0** |
| `config-schema.manifest.json` `validKeys` | 120 | 121 | + `planner.stall_detection_enabled` (121 -> 122 counting the one `runtimeStateKeys` entry) |
| `config-defaults.manifest.json` | — | — | one new top-level block, `"planner": { "stall_detection_enabled": true }` |
| Existing keys whose default changed | | | **none** |

The two added keys, both now modelled as editable Bool rows with `since`
`v1.15.0` — `git tag --contains` resolved both introducing commits to v1.15.0
once the tag existed, re-measured at quick task 261012-jqb:

| Key | Type / default | Introduced by | Notes |
|---|---|---|---|
| `planner.stall_detection_enabled` | boolean, `true` | 1e3e1f7cd (#4570 / PR #4585, `v1.14.0-98`) | New top-level `planner` block. `resolvePlannerStallDetectionEnabled` in `src/config-loader.cts` lets only a real JSON boolean override the default; a string, number or null fails safe to `true`. CONFIGURATION.md warns that `false` gives up bounded recovery if the runtime loses the completion handoff. |
| `workflow.ui_interaction_capture` | boolean, `false` | 88b5775dc (#4223 / PR #4477, `v1.14.0-80`) | Declared in `capabilities/ui/capability.json:43`, not in the schema manifest. Lets `gsd-ui-auditor` add post-interaction captures (hover, focus ring, open menus, filled forms) through the chrome-devtools CLI run from Bash; needs an installed Chrome (`CHROME_BIN` overrides); read by `/gsd-ui-review`. |

**A deliberate divergence (INFERRED I-5).** gsd-core fails a non-boolean
`planner.stall_detection_enabled` safe to `true`; this build types the key as
`Option<bool>`, so a hand-edited string or number is a whole-file parse failure
— the same as every other typed key here. A failed parse draws no Defaults rows
and therefore cannot save over the file, and gsd-core's own `config-set` coerces
`"false"` to a real boolean, so only a hand edit can produce the case.

**Config-adjacent diffs in the range that are NOT new keys:**

- `src/config-loader.cts` runtime-identity fill (#4717, 9a41a9521): fills the
  existing `runtime` key from `GSD_RUNTIME` / the per-install marker. Loader
  semantics, not a key — handled by the batch's Codex-awareness item.
- Every `capabilities/*/capability.json` `version` bumped `1.14.0` -> `1.15.0`
  (45 files).
- `capabilities/opencode` drops the installer flag `skipCodexSkillsManifest`
  (installer metadata, not a config key).
- CONFIGURATION.md prose edits to the `phase_id_convention`, `worktree.baseRef`
  and `resolve_model_ids` rows, and a new graphify-CLI prose section (no key).

### Step 3's output is not a gap list — read it with these buckets

RE-MEASURED at quick task 260926-jnf, at `ec81d0d` against this build: **162
lines, 113 of them dotted** (171 before gtk modelled its two keys, 169 after,
162 after jnf promoted seven top-level keys):

| Bucket | Count | What it is |
|---|---:|---|
| Undotted rows that are not config keys | 48 | The grep matches any leading table cell, so enum *values* (`balanced`, `codex`, `true`, `v1`, and `kg_backend` — see below), table headings, and the field names of tables that describe something other than config (`heading`/`source`/`template`/`fallback`/`enabled` of a custom PR-body section entry; `active_phase`/`next_action`/`next_phases`/`progress` of STATE.md frontmatter) come through as if they were keys. |
| Undotted top-level keys, pass-through | 1 | `context` — see "Still pass-through at the top level" below. |
| Dotted value rows, not keys | 3 | `gpt-5.6-luna`, `gpt-5.6-sol`, `gpt-5.6-terra` — model ids from a value table. |
| Modelled under an unprefixed row label | 30 | `git.base_branch` is this tab's `base_branch` row, `intel.enabled` is `intel_enabled`, and 21 `workflow.*` keys are spelled bare. The JSON path each row reads is correct; only the label is unprefixed. See "Known inconsistency" below. |
| Pass-through families | 80 | The nested and templated keys in the [Pass-through](#pass-through) section, which get no typed row **by design**. |

**Two corrections to the gtk bucketing.** gtk counted 48 value rows and 8
undotted top-level keys. `kg_backend` was one of the 8, but it is not a key: it
is an enum VALUE of the capability-registered `mempalace.memory_mode`
(`capabilities/mempalace/capability.json:36`), and step 2's grep caught it in
CONFIGURATION.md:1098's "Memory modes in detail" value table. It now sits in
the value-row bucket. Conversely `context` (CONFIGURATION.md:255, and in
`config-schema.manifest.json`'s `validKeys`) was counted as a value row, but it
IS a real top-level key. The seven real keys of the 8 are promoted below;
`context` is the only undotted top-level key still pass-through.

### Still pass-through at the top level: `context`

Upstream contradicts itself on its type. CONFIGURATION.md:255 documents it as a
free-form string ("Custom context string injected into every agent prompt"),
while `src/config.cts:903-904` makes `config-set context` an enum over
`dev`/`research`/`review` — the same values as `context_profile`. A typed row
would have to pick one, so quick task 260926-jnf left it as a read-only `Not
modelled` row (visible, lossless on save) rather than guess (INFERRED I-13).

---

## Top-level key promotion (quick task 260926-jnf)

The seven real top-level keys the release-1.15.0 re-sync left pass-through, now
typed rows. `since` is step 5's recipe (earliest commit touching the key in
`docs/CONFIGURATION.md src/ capabilities/`, then `tag --contains`), MEASURED
against `upstream/release-1.15.0`:

| Key | Type / default upstream | Row kind here | since | Introducing commit |
|---|---|---|---|---|
| `tavily_search` | `string \| boolean \| null`, `null` | Secret | v1.4.0 | 11afca296 ("feat(#656): Research module — content-addressed cache + provider seam") |
| `ref_search` | `string \| boolean \| null`, `null` | Secret | v1.4.0 | 11afca296 |
| `perplexity` | `string \| boolean \| null`, `null` | Secret | v1.4.0 | 11afca296 |
| `jina` | `string \| boolean \| null`, `null` (effective default: available) | Secret | v1.4.0 | 11afca296 |
| `runtime` | string, `claude` / `codex` / any; no default | String | v1.01.0 | d478e7f48 |
| `context_profile` | enum `dev` / `research` / `review`; no default | Enum | v1.01.0 | 641ea8ad4 |
| `agent_skills` | object, `{}` — agent type to an array of skill entries | ReadOnly | v1.01.0 | db3eeb8fe |

- The four search keys' CONFIGURATION.md table rows arrived later, at fd576528a
  (v1.7.0); step 5's earliest-commit rule wins (INFERRED I-7). `brave_search`,
  `firecrawl` and `exa_search` predate this record and keep an empty `since`.
- `runtime` is gsd-core's own selector. This manager does not read it (ID-2):
  the manager's own per-project `runtime` key (`src/config.rs` `RUNTIME_KEY`) is
  kept and written back unchanged so an old config loads, but since Phase 31 retired the legacy
  `drive` subcommand it no longer selects a driven agent (the launcher runs
  Claude only), and a project whose GSD config says `codex` is not driven
  differently. gsd-core's loader also fills it from `GSD_RUNTIME` / the install marker (#4717), so the
  file value is not the whole story.
- `context_profile` has no upstream default. From unset, the first toggle writes
  `dev` (the first option) rather than stepping through `cycle`, which would
  skip to `research` (INFERRED I-10).
- `agent_skills` is read-only, like `review.reviewer_instances`: its value is a
  map of arrays, edited in the file. Its `agent_skills.<agent-type>` members are
  shown inside that value, with any secret-named member masked.
- `kg_backend` gets no row: it is a `mempalace.memory_mode` value, not a key
  (see the correction above). So the promotion is 7 rows, 132 -> 139.

---

## Review, refactor and security key promotion (quick task 261201-89m)

The flat `review.*` keys, the `refactor.*` block, `security.injection_blocking`
and `hooks.community` were pass-through at v1.24.0; Next-sync items 3 and 4
promote them to typed rows. `since` is step 5's recipe (earliest commit
touching the key in `docs/CONFIGURATION.md src/ capabilities/`, then
`tag --contains`), MEASURED against v1.24.0. Upstream types, defaults and
readers are in `docs/CONFIGURATION.md:354,372,670,955-958,1183,1220-1227` at
v1.24.0.

| Key | Type / default upstream | Row kind here | since | Introducing commit |
|---|---|---|---|---|
| `review.default_reviewers` | `string[] \| null`, `null` (all detected reviewers); config-set lowercases and de-duplicates it and rejects `[]` | ReadOnly | v1.01.0 | 245d5f66a (#3464) |
| `review.max_prompt_tokens` | `number \| null`, `null` | Integer | v1.01.0 | 6a5fa5912 (#3708) |
| `review.max_prompt_tokens_per_reviewer` | object keyed by reviewer slug, `{}`; -1 inherits, 0 = no cap for that lane | ReadOnly | v1.01.0 | 6a5fa5912 (#3708) |
| `review.parallel_lanes` | boolean, `false` | Bool | v1.12.0 | a2387a054 (#3034 / #3822; `describe` v1.11.0-55-ga2387a054) |
| `review.ollama_host` | string, effective `http://localhost:11434` | String | v1.01.0 | b40110111 (#2718) |
| `review.lm_studio_host` | string, effective `http://localhost:1234` | String | v1.01.0 | b40110111 |
| `review.llama_cpp_host` | string, effective `http://localhost:8080` | String | v1.01.0 | b40110111 |
| `refactor.trigger_enabled` | boolean, `false` (the capability's activation key) | Bool | v1.11.0 | b901d1e06 (#1953 / #3261; `describe` v1.10.0-87-gb901d1e06) |
| `refactor.complexity_threshold` | number, `15` | Integer | v1.11.0 | b901d1e06 |
| `refactor.complexity_jump_delta` | number, `5` | Integer | v1.11.0 | b901d1e06 |
| `refactor.trigger_strict` | boolean, `false` | Bool | v1.11.0 | b901d1e06 |
| `security.injection_blocking` | boolean, `false` | Bool | v1.6.0 | a63684c22 (#1577 / #1585) |
| `hooks.community` | boolean, `false` | Bool | v1.5.0 | f11462e58 |

**Derived default.** Upstream's `resolveLaneCap`
(`src/review-lane-invocation.cts:496-532`, `CONTEXT_WINDOW_HEADROOM = 0.65` at
:466) resolves a lane's prompt cap as: a spawn lane whose prompt channel is
`none` (coderabbit) never has one; else the lane's own
`review.max_prompt_tokens_per_reviewer.<slug>` when it is a finite number other
than -1; else a finite `review.max_prompt_tokens`; else
`floor(window * 0.65)`, where the window is the lane's
`review.context_window_tokens.<slug>` (exactly 0 means no cap, a positive finite
number replaces the declared window, anything else falls back to it) or its
declared `contextWindowTokens`. A lane over its cap is REFUSED, not trimmed, and
a cap of 0 or below never refuses. So the two rows show no constant default; an
UNSET row draws ` (GSD default: …)` from the config being viewed
(`ConfigEntry.derived_default`, I-89m-3):

- `65% of window: claude 130000, codex 176800, kimi-code 170393, qwen 85196; others uncapped`
  with no cap and no override (`; others uncapped` when any of the ten lanes has
  no cap, `no lane capped` when none has one).
- On the per-reviewer row, a numeric global `g`: `every lane: g (<source key>)`
  when `g > 0`, else `no cap (<source key> g)`. On the max row, only the flat
  alias can be the global (the row itself is unset): `n (flat max_prompt_tokens)`
  or `no cap (flat max_prompt_tokens n)`.
- A SET row shows only its own value.

The flat top-level `max_prompt_tokens` is honored because upstream's
`CONFIG_KEY_ALIASES` (`src/config-loader.cts:252`) lets it WIN over
`review.max_prompt_tokens` (probed: flat 9000 with nested 120000 resolves to
9000), although `config-set` refuses it ("Unknown config key"); it stays a
top-level pass-through row (I-89m-4). The replica is pinned by
`review_prompt_cap_replica_agrees_with_review_lane_plan`
(`tests/config_set_roundtrip.rs`), which compares `review_lane_window_caps` and
`review_effective_global_cap` with the installed `gsd-tools review-lane plan`
on five fixtures (empty, window overrides, a global, the flat alias, a global of
0).

- **I-89m-1** (INFERRED): the list-valued `review.default_reviewers` and the
  object-valued `review.max_prompt_tokens_per_reviewer` are typed READ-ONLY rows,
  edited in the config file, like `git.protected_branches`,
  `hooks.secret_read_exempt` and `review.reviewer_instances`.
- **I-89m-2** (INFERRED): the numeric fields are `Option<serde_json::Number>`,
  not `u32`: upstream's own `config-set` stores -1 and 1.5, and a `u32` would
  turn a file upstream wrote into a whole-file parse failure. Booleans stay
  `Option<bool>` (the 260926-gtk I-5 divergence, as I-mh5-1): a non-boolean such
  as the `"yes"` upstream `config-set` accepts fails the parse (T-89m-02). The
  TUI never sends a negative number.
- **I-89m-3** (INFERRED): the derived default is a separate
  `ConfigEntry.derived_default`, set only on an UNSET row, computed from the
  config being viewed (Project or Global scope) and matched by the `/` filter.
  It is built only from static lane slugs and parsed numbers, never from a
  config string (T-89m-03).
- **I-89m-4** (INFERRED): the derived text honors the flat `max_prompt_tokens`
  alias because upstream lets it win; the flat key stays a pass-through row.
- **I-89m-5** (INFERRED): `REVIEW_LANE_DECLARED_WINDOWS` replicates the ten
  first-party prompt-fed lanes (claude 200000, codex 272000, kimi-code 262144,
  qwen 131072; antigravity, cursor, llama_cpp, lm_studio, ollama and opencode
  declare none); overlay and third-party lanes are not modelled. If the oracle
  test disagrees with upstream, fix the replica, never the expectation.
- **I-89m-6** (INFERRED): placement. The Review rows come in upstream's table
  order (`default_reviewers`, the two caps, `parallel_lanes`, the three hosts)
  and before `review.reviewer_instances`; `review.context_window_tokens` sits in
  that table too but stays a templated pass-through family. The rest: a new
  `Refactor` category (its own capability) directly after Review;
  `security.injection_blocking` in Execution directly after
  `workflow.security_enforcement`; `hooks.community` in Misc directly after
  `hooks.workflow_guard` (upstream's hooks table order).
- **I-89m-7** (INFERRED): the three host rows' built-in defaults come from the
  capability manifests' `invoke.defaultHost` (`capabilities/{ollama,lm-studio,
  llama-cpp}/capability.json:26`), not from `config-defaults.manifest.json`
  (whose value is `""`; `src/review-lane-invocation.cts:226-231` treats blank as
  unset and :723-727 resolves `configured ?? declaredDefault`).
  `builtin_default_for_key`'s doc comment says so. A host is where the full
  review prompt is sent, so its help summary says that (T-89m-01); editing it
  needs a typed value (no cycle), and a value starting with `-` is refused by
  `plan_config_set` (`a_flag_shaped_host_is_refused_and_nothing_runs`).
- **I-89m-8** (INFERRED, max_prompt_tokens part): Enter on
  `review.max_prompt_tokens` cycles from `as_u64().unwrap_or(0)` by 50000 and
  wraps from 400000 to 0, the documented "cap off"; `x` clears to unset.
- **I-89m-8, refactor part** (INFERRED): Enter on `refactor.complexity_threshold`
  cycles from `unwrap_or(15)` by 5 and wraps from 40 to 5;
  `refactor.complexity_jump_delta` from `unwrap_or(5)` by 1, wrapping from 15 to
  1; both clear with `x`. The Bool rows toggle. Upstream's own `config-set`
  accepts 1.5 and -3 for both numbers, so the fields are `Number`s (I-89m-2).
- **I-89m-9** (INFERRED): `refactor` and `security` become typed `GsdConfig`
  blocks placed before `audit`, so `audit` stays the last typed field (I-3 of
  261012-jqb); an unknown member of either shows as a pass-through row and the
  census `an_unmodelled_key_in_every_nested_block_becomes_a_visible_pass_through_row`
  covers both. `safety` gets no field and stays in the top-level extra map: no
  `safety.*` key is live at v1.24.0 (measured: no reader under `src/`,
  `gsd-core/`, `capabilities/` or `hooks/`, and `config-set safety.always_confirm_destructive true`
  fails "Unknown config key"); the two `safety.always_confirm_*` keys were
  retired at v1.16.0 (ded8b6259, #4974).
- **I-89m-10** (INFERRED): the four `refactor.*` keys carry the measured `since`
  `v1.11.0`, not upstream's prose "Added in v1.10.0".
- **I-89m-11** (INFERRED): one pin table, `PROMOTED_SMALL_BLOCK_KEYS`, holds
  every key of this promotion.
- **I-89m-13** (INFERRED): `SECRET_CONFIG_KEYS` (8) and `NON_SECRET_CONFIG_KEYS`
  (6) are unchanged; the two promoted rows stay exempt by exact and prefix
  match. `docs/CONFIGURATION.md`'s stale secret counts (seven keys by name, four
  exemptions) are corrected.
- **I-89m-12** (INFERRED, doc correction): `review.timeouts.<slug>`
  (CONFIGURATION.md:301-316, #3274) joins the templated Pass-through row; the
  table did not name it.
- **I-89m-14** (INFERRED, in-scope fix): `ReviewConfig.reviewer_instances` and
  `HooksConfig.context_warnings` gain `skip_serializing_if = "Option::is_none"`,
  so a Global-scope save no longer invents a nested `null` into
  `$GSD_HOME/.gsd/defaults.json` for a review or hooks block that lacks the key
  (`serialize_gsd_config` promises no invented null).

---

## Secret-bearing keys

The Config tab never draws a secret value (quick task 260926-jnf). The
classification and masking live in `src/state_reader/config_secrets.rs`; every
`ConfigEntry.value` for a secret-classified path is built from its helpers, so
no render, prompt prefill, status message or log line can reach the raw value.

**The explicit list — 8 keys, and upstream disagrees with itself.**

| Source at `ec81d0d` | Keys |
|---|---|
| Code: `src/secrets.cts` `SECRET_CONFIG_KEYS` | `brave_search`, `firecrawl`, `exa_search` (3) |
| Docs: CONFIGURATION.md "Search API keys" table, each "Masked in display" | the 3 above plus `tavily_search`, `ref_search`, `perplexity`, `jina` (7) |
| Docs at v1.24.0: the same table holds eight rows, seven "Masked in display" | the 7 above plus `serply_search`, whose row carries no masking claim |

This build honours the documented promise: all seven are secret here
(INFERRED I-3), and `serply_search` (gsd-core v1.24.0, #4942) is the eighth
(INFERRED I-mh5-2, quick task 261130-mh5): an API-key slot of that table with no
masking claim upstream and no heuristic marker in its name, so leaving it
pass-through would draw a stored key in clear. Each is typed `string | boolean | null`: a string is the API
key; `true`/`false` override auto-detection from `<X>_API_KEY` or
`~/.gsd/<x>_api_key`. Before 260926-jnf, `brave_search`/`firecrawl`/`exa_search`
were typed `Option<bool>`, so a project that stored its key the documented way
failed to parse as a whole (and the serde error quoted the key into the log).
All seven now share one untagged `ApiKeySetting { Flag(bool), Key(String) }`
with a hand-written `Debug` that prints `Key(<redacted>)`.

Re-diffed at v1.25.0 (261212-fpx): `src/secrets.cts` and the "Search API keys" table are unchanged, the heuristic matches the same 6 upstream cells (all exempt), and none of the ten new keys holds a secret; `webrouter_search` is a keyless provider toggle and the `autopause.*_command` strings are commands, shown in full (I-fpx-2, I-fpx-4).

**The name heuristic** covers keys this build does not model — pass-through
rows and members nested inside read-only JSON values. A full dotted path is
secret when it contains, case-insensitively, one of `api_key`, `apikey`,
`api-key`, `token`, `secret`, `password`, `passwd`. A census test makes it
impossible to add an authored row whose key trips the heuristic unless the row
is Secret-kind.

**The measured exemptions — 6 keys.** Every upstream key cell matching
the markers holds a number, a boolean, a map of numbers or a list of file paths,
not a secret. They are exempt as the exact path or as a `<key>.` prefix:

- `review.max_prompt_tokens`
- `review.max_prompt_tokens_per_reviewer` (and its `.<slug>` entries)
- `statusline.show_context_tokens`
- `workflow.smart_zone_tokens`
- `hooks.secret_read_exempt` (gsd-core 1.21.0, #4432; repo-relative paths of
  committed files the secret-read guard lets agents read)
- `review.context_window_tokens` (and its `.<slug>` entries): a per-reviewer-slug
  map of token counts added in gsd-core 1.20.0. The v1.20.0 sync missed it
  because it re-diffed only `src/secrets.cts`; it was exempted at 261113-fi0,
  after it had been masked as a secret in the pass-through row.

`review.max_prompt_tokens` and `review.max_prompt_tokens_per_reviewer` are typed
rows since quick task 261201-89m and stay in `NON_SECRET_CONFIG_KEYS`, so their
numbers draw in clear.

Measured with (`validKeys` in the schema manifest has five of the six, because
`review.context_window_tokens` is capability-registered rather than listed in
`validKeys`):

```bash
git -C "$CORE" show "$REF:docs/CONFIGURATION.md" \
  | grep -oP '^\| `\K[a-z0-9_.<>-]+(?=`)' | sort -u \
  | grep -iE 'api_key|apikey|api-key|token|secret|password|passwd'
```

**The masking format diverges from upstream on purpose (INFERRED I-1).** A set
secret renders as `•••••••• (set)` — always eight bullets, no suffix, no
length. null, missing and `""` render `(unset)`; a boolean renders `true` /
`false`. Upstream's `maskSecret` renders `****<last-4>` (and `****` below 8
characters). This build drops the last four because the README ships
screenshots of this TUI: four characters leak 16-24 bits of key entropy, the
length reveals the provider's key format, and nothing in the TUI needs to tell
two keys apart. Editing opens an empty prompt that echoes one `•` per typed
character; an empty Enter keeps the key; `x` clears.

Detection is by NAME only. A secret stored under an innocent name, or embedded
in another value, is displayed like any other value (T-jnf-07, accepted).

---

## Modelled

Every key `build_defaults_entries` pushes a row for, in display order. **173
rows**: **51** carry a `since` measured at the 1.14.0 re-sync (260916-vqw
measured 57; six were retired at 261012-jqb), **2** carry `v1.15.0` (added by
260926-gtk, measured against the v1.15.0 tag at 261012-jqb), **7** carry a
`since` measured when quick task 260926-jnf promoted them, **2** carry
`v1.16.0` (261012-jqb), **1** carries `v1.6.0`, measured at 261019-guw, **1**
carries `v1.19.0` (261027-184), **2** carry `v1.10.0`, measured when quick task
261103-f5i promoted them, **1** carries `v1.21.0` (261113-fi0), **1** carries `v1.22.0` (261119-ikn), **2** carry `v1.23.0` (261124-fox), **2** carry `v1.24.0` (261130-mh5), **10** carry `v1.25.0` (261212-fpx), **6** carry `v1.01.0`, measured when quick task 261201-89l promoted them, **13** carry a `since` measured when quick task 261201-89m promoted them, and the **72** without one predate this record
and were not retro-measured.

`DEFAULTS_OPTION_COUNT` in `src/ui/screens/detail.rs` pins this count at 173
(132 -> 139 at 260926-jnf, 139 -> 135 at 261012-jqb, 135 -> 136 at 261027-184,
136 -> 138 at 261103-f5i, 138 -> 139 at 261113-fi0, 139 -> 140 at 261119-ikn, 140 -> 142 at 261124-fox, 142 -> 144 at 261130-mh5, 144 -> 150 at 261201-89l, 150 -> 163 at 261201-89m, 163 -> 173 at 261212-fpx),
`RESYNCED_KEYS` / `RESYNCED_KEYS_1_15_0` / `RESYNCED_KEYS_1_16_0` /
`RESYNCED_KEYS_1_19_0` / `PROMOTED_PLANNER_KEYS_1_20_0` /
`PROMOTED_PARALLELIZATION_KEYS` / `RESYNCED_KEYS_1_21_0` /
`RESYNCED_KEYS_1_22_0` / `RESYNCED_KEYS_1_23_0` /
`RESYNCED_KEYS_1_24_0` / `RESYNCED_KEYS_1_25_0` / `PROMOTED_TOP_LEVEL_KEYS` /
`PROMOTED_SMALL_BLOCK_KEYS` pin the thirteen key lists,
`REMOVED_KEYS_1_16_0` pins the six retired ones, and three coverage assertions
refuse a row with no `ConfigHelp`.

### Planning

| Key | since |
|---|---|
| `research` | |
| `plan_check` | |
| `pattern_mapper` | |
| `nyquist_validation` | |
| `ui_phase` | |
| `ui_safety_gate` | |
| `ai_integration_phase` | |
| `subagent_timeout` | |
| `workflow.specless_probe_fallback` | |
| `workflow.assumption_delta` | |
| `workflow.plan_drift_precheck` | |
| `workflow.plan_chunked` | |
| `workflow.context_guard_mode` | |
| `workflow.context_coverage_gate` | v1.01.0 |
| `workflow.context_drift_precheck` | v1.13.0 |
| `workflow.context_drift_action` | v1.13.0 |
| `workflow.drift_threshold` | v1.01.0 |
| `workflow.drift_action` | v1.01.0 |
| `workflow.inline_plan_threshold` | v1.01.0 |
| `workflow.max_discuss_passes` | v1.01.0 |
| `workflow.smart_zone_tokens` | v1.9.0 |
| `workflow.post_planning_gaps` | v1.01.0 |
| `workflow.plan_bounce` | v1.01.0 |
| `workflow.plan_bounce_passes` | v1.01.0 |
| `workflow.plan_bounce_script` | v1.01.0 |
| `workflow.plan_review_convergence` | v1.01.0 |
| `planning.chunked_parallel` | v1.13.0 |
| `planning.pr_strict` | v1.12.0 |
| `planner.stall_detection_enabled` | v1.15.0 |
| `planner.stall_threshold_minutes` | v1.10.0 |
| `planner.stall_detect_interval_minutes` | v1.10.0 |
| `plan_review.source_grounding` | v1.2.0 |
| `plan_review.source_grounding_authority` | v1.2.0 |
| `features.global_learnings` | v1.01.0 |
| `features.thinking_partner` | v1.01.0 |

### Execution

| Key | since |
|---|---|
| `verifier` | |
| `tdd_mode` | |
| `code_review` | |
| `code_review_depth` | |
| `workflow.advisor_prefilter` | v1.24.0 |
| `ui_review` | |
| `node_repair` | |
| `node_repair_budget` | |
| `workflow.api_coverage_gate` | |
| `workflow.windows_enforce` | |
| `workflow.mvp_mode` | |
| `workflow.test_gate_timeout` | |
| `workflow.code_review_command` | |
| `workflow.security_asvs_level` | |
| `workflow.security_block_on` | |
| `workflow.security_enforcement` | v1.01.0 |
| `security.injection_blocking` | v1.6.0 |
| `workflow.agent_hint_routing` | v1.11.0 |
| `workflow.cross_runtime_execution` | v1.22.0 |
| `workflow.code_review_point` | v1.13.0 |
| `workflow.code_review_depth_overrides` | v1.12.0 |
| `workflow.human_verify_mode` | v1.01.0 |
| `workflow.build_command` | v1.01.0 |
| `workflow.test_command` | v1.01.0 |
| `workflow.worktree_skip_hooks` | v1.01.0 |
| `workflow.live_dom_uat` | v1.12.0 |
| `workflow.deep_verify` | v1.23.0 |
| `workflow.deep_verify_all_phases` | v1.23.0 |
| `workflow.ui_interaction_capture` | v1.15.0 |
| `workflow.cross_ai_execution` | v1.01.0 |
| `workflow.cross_ai_command` | v1.01.0 |
| `workflow.cross_ai_timeout` | v1.01.0 |

gsd-core v1.22.0 registered `workflow.cross_runtime_execution` (#6302) as an opt-in gate (default `false`, 261119-ikn); v1.23.0's `dispatch-isolation` reads it (#6303, 261124-fox), and only the boolean `true` enables it.

gsd-core v1.23.0 registers `workflow.deep_verify` and `workflow.deep_verify_all_phases` through the deep-verify capability (`capabilities/deep-verify/capability.json`, #3858), both default `false`; the second has no effect without the first (261124-fox).

gsd-core v1.24.0 registers `workflow.advisor_prefilter` through the advisor-prefilter capability (`capabilities/advisor-prefilter/capability.json`, #4795), default `false`, consulted at `verify:post` and `ship:pre`; each consult sends the session transcript to the advisor model (261130-mh5).

### Docs & Output

| Key | since |
|---|---|
| `commit_docs` | |
| `planning.commit_docs` | v1.01.0 |
| `skip_discuss` | |
| `use_worktrees` | |
| `text_mode` | |
| `workflow.compact_content` | v1.14.0 |
| `response_language` | |

`commit_docs` / `planning.commit_docs` and `search_gitignored` / `planning.search_gitignored` are modelled as distinct paths. Upstream reads the flat key first and the namespaced one only when the flat key is unset, which gsd-core v1.22.0 documents (#5470); the namespaced rows' help says so (261119-ikn).

### Features

| Key | since |
|---|---|
| `intel_enabled` | |
| `graphify_enabled` | |
| `graphify_build_timeout` | |
| `graphify.graph_path` | |
| `graphify.auto_update` | v1.01.0 |
| `brave_search` | |
| `firecrawl` | |
| `exa_search` | |
| `tavily_search` | v1.4.0 |
| `ref_search` | v1.4.0 |
| `perplexity` | v1.4.0 |
| `jina` | v1.4.0 |
| `serply_search` | v1.24.0 |
| `webrouter_search` | v1.25.0 |

### Model & Pipeline

| Key | since |
|---|---|
| `mode` | |
| `granularity` | |
| `model_profile` | |
| `runtime` | v1.01.0 |
| `context_profile` | v1.01.0 |
| `agent_skills` | v1.01.0 |
| `parallelization` | |
| `parallelization.enabled` | v1.01.0 |
| `parallelization.plan_level` | v1.01.0 |
| `parallelization.task_level` | v1.01.0 |
| `parallelization.skip_checkpoints` | v1.01.0 |
| `parallelization.max_concurrent_agents` | v1.01.0 |
| `parallelization.min_plans_for_parallel` | v1.01.0 |
| `auto_advance` | |
| `auto_chain_active` | |
| `branching_strategy` | |
| `base_branch` | |
| `phase_branch_template` | |
| `milestone_branch_template` | |
| `quick_branch_template` | |
| `git.create_tag` | v1.01.0 |
| `git.commit_timeout_ms` | v1.25.0 |
| `git.repo_tagging` | v1.19.0 |
| `git.allow_default_branch_commits` | v1.13.0 |
| `git.protected_branches` | v1.12.0 |

**`parallelization` (quick task 261201-89l).** One JSON path in two shapes: a
boolean, or an object whose `enabled` holds it (`src/config-loader.cts:229-230`,
the `CONFIG_KEY_ALIASES` entry at `:253`). The loader resolves it at `:1217-1222`:
a boolean is the value, an object holding `enabled` yields that member
unvalidated, and anything else (absent, `null`, an object without `enabled`, a
string, a number) yields the built-in default `true`. The two spellings can never
both be present in one file, so this build treats them as one setting.

- `parallelization` and `parallelization.enabled` both show that resolved value
  and both write it in the file's own shape: on the object form only `enabled`
  changes and every other member survives; on a boolean or an absent key the value
  stays a boolean (I-89l-1, `GsdConfig::set_parallelization_enabled`).
- The five other members (`plan_level`, `task_level`, `skip_checkpoints`,
  `max_concurrent_agents`, `min_plans_for_parallel`) are documented
  (CONFIGURATION.md:996-1006) but read by no gsd-core v1.24.0 code: a `git grep`
  over the tag, excluding `docs/`, tests, the changelog and `CONTEXT.md`, finds
  them only in `gsd-core/templates/config.json:36-43`. Their help says so, they
  carry no built-in default, and they are saved inside the object. Setting one on
  a boolean `b` makes `{"enabled": b, "<member>": v}`; clearing one removes only
  that member. The two integer rows cycle 1 to 10 and wrap to 1 (I-89l-2).
- Every save that changes the key is one `config-set parallelization <true |
  false | the whole object as compact JSON | null>` (I-89l-3,
  `config_set::ATOMIC_KEYS`). `config-set` refuses every `parallelization.<member>`
  path with `Unknown config key` (`assertKnownConfigKey`, `src/config.cts:184-190`),
  and, contrary to CONFIGURATION.md:998 ("without changing other sub-keys"), a
  boolean written over an object replaces it: measured at 261201-89l,
  `config-set parallelization false` on `{"enabled":true,"max_concurrent_agents":5,
  "plan_level":false}` leaves `"parallelization": false`. It has no value check
  either, so a number, a string or `{"enabled":"yes"}` is stored as given.
  `tests/config_set_roundtrip.rs` pins both facts against the installed oracle.
- A value that is neither a boolean nor an object this build can read is
  `Malformed` (I-89l-4): a number, a string, an array, or an object whose known
  member has the wrong type. All seven rows are read-only, the `parallelization`
  row carries a static malformed flag, `x` on it removes the whole value (the
  one repair path), and a save writes the value back verbatim.
- Until this item the field was a plain `Option<bool>`, so a file carrying the
  object form made the whole `config.json` (project or `$GSD_HOME/.gsd/defaults.json`)
  fail to parse: the tab drew no rows and could not save. The sync record's
  earlier Pass-through row and Next-sync item 2 described this as rows that
  disagree with the file; that was wrong.
- The Project view's inheritance follows `_globalDefaultsLayer` (`:583-605`, which
  restates a global boolean `g` as `{enabled: g}` and takes an object as is) and
  `_deepMergeConfig` (`:363`): both enabled rows inherit the global resolved
  value; the five other members inherit from a global object only, and never
  under a project boolean or malformed value, which replaces the global object
  whole (a project `null` does the same since quick task 261201-aoy: the loader
  then uses the built-in `true`). The six rows join `GLOBAL_LAYER_ROWS` (20 -> 26). A malformed global value
  contributes nothing (I-89l-9, accepted: the loader would pass a mistyped
  `enabled` through unvalidated). `NULL_BARRIER_SECTIONS` is unchanged
  (`CONTEXT.md:416`: the flat spelling is a legitimate boolean, I-89l-6).
- `since` is `v1.01.0` for all six, measured by step 5 (all six first appear in
  d20fa8a9f, #1089; I-89l-7). `PROMOTED_PARALLELIZATION_KEYS` pins them as a
  promotion, not a release delta (I-89l-8). Step 2's regex counts one-line
  pushes, and the shorthand's push spans several lines, so step 3 keeps listing
  `parallelization` as a gap that is not one; the six member rows are one-line.

### Misc

| Key | since |
|---|---|
| `context_warnings` | |
| `hooks.context_warning_threshold` | v1.14.0 |
| `hooks.context_critical_threshold` | v1.14.0 |
| `hooks.workflow_guard` | v1.01.0 |
| `hooks.community` | v1.5.0 |
| `hooks.secret_read_exempt` | v1.21.0 |
| `context_window` | v1.01.0 |
| `research_before_questions` | |
| `discuss_mode` | |
| `search_gitignored` | |
| `planning.search_gitignored` | v1.01.0 |
| `project_code` | |
| `phase_naming` | |
| `phase_id_convention` | |
| `claude_md_path` | |
| `sub_repos` | |
| `planning.sub_repos` | v1.01.0 |
| `workflow.auto_prune_state` | v1.01.0 |

`hooks.secret_read_exempt` is read-only (a list of repo-relative paths, edited in
the file), and its name trips the secret heuristic, so it is a measured exemption
(see [Secret-bearing keys](#secret-bearing-keys)).

### Orchestration

| Key | since |
|---|---|
| `claude_orchestration.enabled` | |
| `claude_orchestration.execution_backend` | |
| `claude_orchestration.min_agent_sdk_version` | |

`claude_orchestration.min_agent_sdk_version` is deprecated and ignored upstream
since v1.21.0 (#4747) but still capability-registered, so its row stays and `x`
removes it from the file; the three help texts were aligned at 261113-fi0.

### Statusline

| Key | since |
|---|---|
| `statusline.show_context_tokens` | |
| `statusline.state_format` | |
| `statusline.show_git` | |
| `statusline.context_position` | v1.01.0 |
| `statusline.show_last_command` | v1.01.0 |
| `statusline.show_state_freshness` | v1.12.0 |

### Routing

| Key | since |
|---|---|
| `dynamic_routing.provider_escalation` | |
| `dynamic_routing.max_escalations` | |
| `dynamic_routing.enabled` | v1.01.0 |
| `dynamic_routing.escalate_on_failure` | v1.01.0 |

### External Job

| Key | since |
|---|---|
| `external_job.submit_timeout_ms` | |
| `external_job.poll_timeout_ms` | |
| `external_job.artifact_dir` | |

### Capabilities

| Key | since |
|---|---|
| `capabilities.strict_known_registries` | v1.6.0 |
| `capabilities.auto_update` | |

`capabilities.strict_known_registries` is read-only because upstream types it
`array | null` (CONFIGURATION.md:1035; `null` permits any source, `[]` blocks
every external install). Since 261019-guw a bool written by an earlier build is
preserved verbatim and flagged as malformed rather than making the whole
`config.json` unreadable.

### Review

| Key | since |
|---|---|
| `review.default_reviewers` | v1.01.0 |
| `review.max_prompt_tokens` | v1.01.0 |
| `review.max_prompt_tokens_per_reviewer` | v1.01.0 |
| `review.parallel_lanes` | v1.12.0 |
| `review.ollama_host` | v1.01.0 |
| `review.lm_studio_host` | v1.01.0 |
| `review.llama_cpp_host` | v1.01.0 |
| `review.reviewer_instances` | |

### Refactor

| Key | since |
|---|---|
| `refactor.trigger_enabled` | v1.11.0 |
| `refactor.complexity_threshold` | v1.11.0 |
| `refactor.complexity_jump_delta` | v1.11.0 |
| `refactor.trigger_strict` | v1.11.0 |

### Autopause

| Key | since |
|---|---|
| `autopause.enabled` | v1.25.0 |
| `autopause.threshold_used_pct` | v1.25.0 |
| `autopause.request_interval_minutes` | v1.25.0 |
| `autopause.pending_ttl_minutes` | v1.25.0 |
| `autopause.guard_command` | v1.25.0 |
| `autopause.clear_command` | v1.25.0 |
| `autopause.claim_command` | v1.25.0 |
| `autopause.context_command` | v1.25.0 |

The keys are capability-registered by `capabilities/autopause/capability.json` (claude-only, activation key `autopause.enabled`). gsd-core's hook reader (`hooks/lib/autopause-shared.js` `autopauseConfig`) layers project, then `$GSD_HOME/.gsd/defaults.json`, then the default for the four settings (the nested member before the flat `autopause.<key>` spelling, the first layer where the key is present decides), and reads the four `*_command` keys only from `GSD_AUTOPAUSE_<KEY>` or the user defaults file. So the Project view shows the command rows read-only, a project value as `(ignored) ..` and the global value as `(global: ..)`; the Global view edits them in full; the other four rows inherit the global value; and an unset threshold shows 100 minus `hooks.context_critical_threshold`. gsdmm does not display the environment override: it cannot see the environment the hook runs in (I-fpx-4 to I-fpx-7).

### Gates

| Key | since |
|---|---|
| `gates.execute_next_plan` | v1.01.0 |
| `gates.confirm_transition` | v1.01.0 |
| `gates.confirm_milestone_scope` | v1.16.0 |

gsd-core v1.16.0 (ded8b6259, #4974) retired six never-read gates; they have no
typed row here and are listed under [Pass-through](#pass-through).

### Observability

| Key | since |
|---|---|
| `audit.enabled` | v1.16.0 |

`since` here is the release that made the key EFFECTIVE: af464656e (#4975,
first tag v1.16.0) registered it in the schema and wired the dispatch seams to
read it. Step 5's first-mention recipe answers v1.2.0 (2d14eb887), but that
commit only documented a key `config-set` rejected and nothing read — a
prose-only promise, so v1.2.0 would advertise an inert key (INFERRED I-1).

---

## Pass-through

These gsd-core keys deliberately get **no typed row**. They are not missing:
each one still appears in the Defaults tab under the **`Not modelled`**
category, is rendered read-only, and round-trips byte-for-byte through a save.
Recording them here is what makes "deliberately deferred" distinguishable from
"nobody noticed".

Every key of a parsed block that this build has no field for lands in that
block's `#[serde(flatten)] extra` map, so the list below is a description of
what is *currently* in there — not a filter. A key gsd-core adds tomorrow, under
a name nobody here has seen, is handled by the same mechanism without an edit.

A family gsd-core merges in from `$GSD_HOME/.gsd/defaults.json` (`effort`,
`model_overrides`, `models`, `model_profile_overrides`, `model_policy`,
`granularities`, `fast_mode`, `resolve_model_ids` and `dynamic_routing.<member>`)
also gets a read-only Project-view row when only the global file carries it:
value `(unset)` with `(global: <value>)` beside it, and the row is never written
by a save (quick task 261201-89j). When both files carry such an object
family, the project's row shows the global members gsd-core merges beneath it as
` (+ global: …)`, and a project `null` at the family shows none (quick task
261201-aoy). `gsd-tools config-get` does not resolve a global flat spelling of
a nested key (`plan_checker`) while `loadConfig` does; the tab follows
`loadConfig` (I-89j-8).

| Family | Why no typed row |
|---|---|
| `review.models.<cli>`, `review.effort.<slug>`, `review.context_window_tokens.<slug>`, `review.timeouts.<slug>`, `review.reviewer_instances.<name>.*` | Templated by CLI / reviewer-lane slug / instance name; a typed field per unknown name is not expressible. The effort family is owned by each lane's capability manifest (`effortConfigKey`). `review.context_window_tokens` (gsd-core 1.20.0, #4559) is a per-reviewer-slug object (10 capability-registered slugs at v1.20.0) that derives the default cap of `review.max_prompt_tokens*`; it round-trips losslessly through `ReviewConfig`'s flatten `extra`. `review.timeouts.<slug>` (CONFIGURATION.md:301-316, #3274) is a per-lane timeout map and was missing from this table until 261201-89m (I-89m-12). |
| `model_policy.*`, `model_profile_overrides.<runtime>.<tier>`, `execute.models.<runtime>` | Keyed by runtime and tier; templated. gsd-core v1.22.0 (#6302) registered `execute.models.<runtime>` (the model id handed to a foreign executor of that runtime); `dispatch-isolation` reads it since v1.23.0 for a plan that declares `executor_runtime`, and passes it only when the target declares a model flag; the whole top-level `execute` object shows as one read-only row, unmasked, and is preserved on save. |
| `effort.*`, `fast_mode.*` | Both carry `agent_overrides.<agent-id>` and `routing_tier_defaults.*`; templated. |
| `dynamic_routing.tier_models.<tier>` | Templated by tier name. |
| `models.<phase_type>`, `granularities.<phase_type>` | Templated by phase type. |
| `agent_tools.<selector>`, `agent_skills_security.trusted_global_roots` | Templated by selector; the security roots key is a list. gsd-core v1.24.0 documents the `agent_tools` container cell itself. (`agent_skills` itself is a typed read-only row since 260926-jnf; its `agent_skills.<agent-type>` members are shown inside that row's value.) |
| `code_quality.fallow.*` | Four keys of one opt-in subsystem this TUI surfaces nowhere else. |
| `mempalace.*` (11 keys) | An optional integration this build has no other awareness of. |
| `gates.confirm_project`, `gates.confirm_phases`, `gates.confirm_roadmap`, `gates.confirm_breakdown`, `gates.confirm_plan`, `gates.issues_review`, `safety.always_confirm_destructive`, `safety.always_confirm_external_services` | Removed upstream at v1.16.0 (ded8b6259, #4974): no longer read by anything and rejected by gsd-core's `config-set`. They never get a typed row; a pre-1.16.0 file keeps them (`GatesConfig.extra` / the top-level extra map) and shows them read-only. No `safety.*` key is live at v1.24.0 (measured at 261201-89m: no reader under src/, gsd-core/, capabilities/ or hooks/, and `config-set` rejects them). The six `gates.*` keys had typed rows from 260916-vqw until 261012-jqb retired them. |
| `executor.stall_*`, `manager.flags.*` | Runtime tuning knobs, rarely edited by hand. `executor.stall_*` is not exposed in `/gsd-config --advanced`, so it stays a runtime knob. `planner` has been a fully typed block since 261103-f5i: it became typed at 260926-gtk with `planner.stall_detection_enabled`, and its two minute knobs became typed rows when gsd-core 1.20.0 (#3923) exposed them in `/gsd-config --advanced` (reversing 260926-gtk I-3). Before 260926-gtk, the whole `planner` object was a single top-level `planner` row. |
| `context` | The one undotted top-level key still pass-through: upstream's docs call it a free-form string, its `config-set` an enum. See "Still pass-through at the top level". |
| `claude_md_assembly.mode`, `learnings.max_inject`, `resolve_model_ids` | Singletons that did not fit an existing category. `resolve_model_ids` (since `v1.01.0`) got a CONFIGURATION.md cell at v1.24.0; a value only the global file supplies shows inherited in the Project view since 261201-89j, and `src/model-resolver.cts:91` ignores a global-only `"omit"` on native-alias runtimes (I-89j-8). |
| `hooks.commit_types`, `ship.pr_body_sections` | Keys that predate v1.24.0 (`since` measured `v1.13.0` / `v1.01.0`) and gained CONFIGURATION.md cells at v1.24.0; neither `/gsd-config` nor `/gsd-settings` exposes them. Both are lists. They round-trip through `HooksConfig.extra` and the top-level extra map (quick task 261130-mh5, I-mh5-3). `hooks.community`, the third key of that decision, became a typed row at 261201-89m. |
| `ponytail.*`, `musk.*` (third-party capability `configKeys`) | Owned by community or locally installed capabilities rather than by gsd-core; open-ended by capability name, so a typed row is not expressible. They reach the tab through the top-level extra map. |

### Known inconsistency — unprefixed row labels

Thirty rows read a namespaced JSON path but are LABELLED without its prefix:
`base_branch` for `git.base_branch`, `intel_enabled` for `intel.enabled`,
`research` for `workflow.research`, and so on. The path each row reads is
correct; only the label a human sees is short. The newer rows all use the full
dotted spelling, so the tab currently mixes both conventions.

This is recorded rather than fixed here because renaming a label changes what
`set_config_value`, `clear_config_value` and `mutate_config_entry` match on, and
those three tables are keyed by the label. Doing it properly means moving all
three to the dotted spelling at once — a change with no user-visible benefit
beyond consistency, and one that would have been buried inside a key re-sync.

---

## Next sync

Start from step 1 above. **Every sync, whatever else it does:** when any of
`GSD_CORE_SYNCED_VERSION`, `GSD_CORE_SYNCED_COMMIT` or
`GSD_CORE_SYNCED_TREE_VERSION` moves, update README.md's `**GSD compatibility:**`
paragraph in the same commit — `the_readme_compatibility_note_names_the_synced_baseline`
fails otherwise. The app's installed-GSD comparison uses the oracle pin as the
floor and the tree version as the ceiling of the in-sync range, so bumping
either one moves the boundary at which users see the "newer than synced"
warning.

Then, in priority order:

1. **Re-measure the baseline trio** with step 1 against the next release tag
   (`REF=v1.26.0`, `PREV=v1.25.0`). If `GSD_CORE_SYNCED_COMMIT` already
   matches the new REF, there is nothing else to do. If the target is an
   untagged tree past the last npm release, see "When the three disagree"
   above. After moving the oracle pin, re-run
   `./scripts/pre-tag-check.sh --container vX.Y.Z` so the new oracle is
   certified.
   **Re-diff the secret-bearing keys every sync** (quick task 260926-jnf):
   upstream `src/secrets.cts` `SECRET_CONFIG_KEYS`, the CONFIGURATION.md
   "Search API keys" table, and the heuristic-matching key cells (the command
   under [Secret-bearing keys](#secret-bearing-keys)). A new secret key goes
   into `SECRET_CONFIG_KEYS` in `config_secrets.rs`; a new non-secret match
   goes into `NON_SECRET_CONFIG_KEYS`.
   **Decide `context`'s type** once upstream's docs and `config-set` agree,
   then promote it.
   **Re-run `cargo test --test config_set_roundtrip`** against the new oracle
   (quick task 261116-kft). If `parseConfigArgValue`, `DECIMAL_LITERAL`, the
   `project_code` exception or `GLOBAL_FLAGS` changed, update the replica in
   `src/state_reader/config_set.rs`. Check whether gsd-core now has a writer
   for `defaults.json`; if so, route the Global scope through it and retire
   `config_write.rs`.
   **Done for v1.25.0 (quick tasks 261212-fpx and 261212-fpz).**
   - The baseline trio moved to `1.25.0` / `v1.25.0` / `1.25.0` at 261212-fpx
     (`e7970c24`); the oracle pin was certified in a throwaway `HOME` and the
     `pre-tag-check.sh --container` run is left to the release.
   - The secret re-diff: `src/secrets.cts` has no diff and the heuristic still
     matches the same six cells, none of the ten new keys.
   - `cargo test --test config_set_roundtrip` passes against 1.25.0 (7 tests, no
     `SKIP`); `parseConfigArgValue`, `DECIMAL_LITERAL`, the `project_code`
     exception and `GLOBAL_FLAGS` have no diff, so the replica in
     `src/state_reader/config_set.rs` stays.
   - The `defaults.json` writer check: there is none at v1.25.0. `src/config.cts`
     writes it only through `defaultsRewrite` in new-project's plan (`:353`,
     present at v1.24.0 too, `:347`), and `/gsd-autopause` only arms, reports and
     lists; `config_write.rs` stays.
   - `context` stays pass-through: still contradictory, `docs/CONFIGURATION.md:204`
     documents a free string ("Custom context string injected into every agent
     prompt") while `src/config.cts:1197-1198` enforces the enum `dev`, `research`
     and `review`. Decide it once the two agree.
   - Left to release: `./scripts/pre-tag-check.sh --container vX.Y.Z` certifies
     the 1.25.0 oracle pin.
2. **Promote `parallelization.*` (6 keys).** **Done at quick task 261201-89l.**
   Six typed rows after `parallelization` (four Bool, two Integer), `since`
   `v1.01.0`; the shorthand row and `parallelization.enabled` mirror the loader
   and edit one setting in the file's own shape; every save is one whole-value
   `config-set parallelization` call, proven against the installed oracle. The
   resolution, the measured `config-set` facts and the inferred decisions
   (I-89l-1..9) are under `### Model & Pipeline`. This item's earlier
   description was wrong: it said a project carrying the namespaced block showed
   a disagreeing row, but until 261201-89l the object form made the whole
   `config.json` (project or global) fail to parse, so the tab drew no rows and
   could not save. Step 3 (`comm -23`) at the tree after this item: 168 against
   v1.24.0 (174 before; 140 unique `push(cat, "…"` keys, 134 before).
3. **Promote the flat `review.*` keys** (`default_reviewers`, the three `*_host`
   keys, `max_prompt_tokens`, `max_prompt_tokens_per_reviewer`,
   `parallel_lanes`). **Done at quick task 261201-89m.** Seven typed rows (two
   read-only), the derived 65% default on the two cap rows pinned by the
   review-lane plan oracle, the templated families still pass-through. The
   original description follows. All are scalars; only the `models.<cli>`,
   `effort.<slug>`, `context_window_tokens.<slug>` and
   `reviewer_instances.<name>.*` families have to stay pass-through.
   `review.max_prompt_tokens*` now REFUSES an oversized prompt instead of
   trimming it (gsd-core 1.20.0), and its default is 65% of
   `review.context_window_tokens.<slug>` or of the lane's declared window. A
   promotion should therefore show that derived default.
   `review.context_window_tokens.<slug>` itself stays templated, like
   `effort.<slug>`.
4. **Then `refactor.*` and `safety.*`**, which are small and fully scalar, and
   `hooks.community`, a boolean (see the Pass-through table).
   **Done at quick task 261201-89m.** Four `refactor.*` rows in a Refactor
   category, `security.injection_blocking` and `hooks.community` typed; no
   `safety.*` key is live at v1.24.0, so the two retired ones stay
   pass-through. The original description follows.
5. **Retro-measure `since` for the 72 rows that have none**, using step 5's
   command, if a reader ever needs the full history rather than the delta.
   Still open: v1.25.0 does not resolve it (the ten new rows carry a measured
   `since`).
6. **Consider the label rename** described under "Known inconsistency" — as its
   own change, never folded into a sync. Still open: v1.25.0 does not resolve
   it.
7. **Release-map TUI badge (deferred at 261027-184).** Surface a milestone's
   per-repository release map (`milestones/<ver>-RELEASE-MAP.json`, written
   when `git.repo_tagging` is `per_repo`) as a badge.
   **Done at quick task 261201-89k.** Docs › Milestones reads each root and
   workstream archive's `<version>-RELEASE-MAP.json` (upstream
   `milestone-release-map.cts:182-190`, written by `milestone.cts:1011-1012`)
   through `read_text_file`'s 1 MiB bound inside the discovery task, and shows
   `release map: N repos, M tagged` (`tag` `created` or `already_tagged`) or
   `release map unreadable` after the milestone's row; an absent map shows
   nothing. Decisions (all inferred): I-89k-1 the badge sits on the Docs ›
   Milestones row only, not on the Roadmap's milestone bands; I-89k-2 counts
   and authored words only, never a string from the file; I-89k-3 absent shows
   nothing, present but unusable shows `unreadable`; I-89k-4 only `repo`
   (non-blank, unique, at most 256 entries) is validated, unknown fields and
   values are ignored, unlike upstream (`:82-87`, `:119-128`); I-89k-5 no
   `DISCLOSED_PROMPT_INPUTS` entry, the badge lives in `ProjectViewCache` and
   never reaches `ProjectState` or a prompt; I-89k-6 the 1 MiB byte cap stands
   in for upstream's UTF-16 measure; I-89k-7 `Modifier::DIM` and ASCII.
8. **Custom and bracket phase identity (deferred at 261103-f5i).** gsd-core
   1.20.0 names a plurality in phase identity: custom ids
   (`phase_naming: "custom"`, `.phase-id` marker files, directories such as
   `CCM-PRODUCT-BOUNDARY-slug`, ROADMAP headings such as
   `### Phase PRODUCT-BOUNDARY:`) and bracket ids (`### [GSD.02] 05:` headings,
   `GSD.02-05-slug` directories). This build's phase identity is the numeric
   `PhaseNum`, so a project that uses either has its phases NOT recognised: the
   readers abstain rather than guess. The work is scope-changing — it
   generalises phase identity beyond `PhaseNum` — and so is not a sync task.
   **Owner:** next-milestone planning, as a dedicated phase. A sync task must
   not attempt it.
   **Done at Phase 40**, against gsd-core v1.24.0, as a dedicated phase.
   What landed:
   - Custom ids: `phase_naming: "custom"` headings, `.phase-id` markers and
     owner resolution (marker, else the longest declared prefix), `{ID}-NN-PLAN.md`
     plan pairing, STATE `current_phase`, the frontier and `active_phase_id()`.
   - Bracket ids: `phase_id_convention: "bracket"` reader intros (`[CODE.MM] PP:`
     headings and checklist rows), qualified-key identity per `vX.Y` milestone,
     M2 dependencies, sentinels, name-only milestones, milestone scoping, the
     migration window and the bracket branch of the report check.
   - Command spelling through one helper (`IdentityContext::command_spelling`)
     for the router, the Owner Inbox (run, settle, move, acknowledge), `next`,
     driverctl gap rounds, the TUI hints and the queue keyword fallback.
   - Consumers: archive, workstream focus (`focus_phase_id`), browser, worktree
     progress, agent and fixer attribution, `status` / `next` / `inbox` JSON with
     an additive `display_id`, and the TUI display forms (`AUTH: Login`,
     `[GSD.02] 05: Real work`; numeric phases keep `P5`, and the `P` before
     custom and bracket ids was dropped at quick task 261201-nhc after phase-40
     UAT test 14).
   - Oracle fixtures: nine `custom_` and six `bracket_` router fixtures in
     `tests/driver_router_conformance.rs`, and the owner trees `custom-ids`,
     `bracket-ids` and `bracket-legacy-window`, all agreeing with the installed
     gsd-core 1.24.0 (no `SKIP:`).
   Decisions (all inferred, `I-40-N`):
   I-40-1 `ScanMode` is a `Copy` struct `{ convention, custom }`, not a fourth
   enum variant, so Legacy and M-NN regexes stay byte-identical; I-40-2 ids stay
   `String` and compare through `IdentityContext`, `PhaseNum` untouched (D-01);
   I-40-3 marker-only custom ids order by sorted directory name; I-40-4 a heading
   token or marker id with a control, invisible-formatting, path-separator or
   `..` character is no phase; I-40-5 the custom pass adds only custom-shaped ids,
   so a numeric-only custom project equals a sequential one; I-40-6 archive
   markers are read once per snapshot and `find_phase_dir` loads the full
   identity; I-40-7 an unsafe custom id parks (`phase id X is not command-safe`)
   only when it would otherwise run a command; I-40-8 a bracket phase is stored
   by its qualified key and `IdentityContext::key` namespaces the folded key with
   a NUL prefix, so a malformed `GSD.2-5` never equals a real key; I-40-9 the
   bracket slot reads the Legacy id token, folds case ASCII-only, takes the
   colon as its only separator, reads a directory token of any phase width and
   keys an unsafe integer as text; I-40-10 the active milestone is STATE's
   `milestone:` read whole, the frontier skips other milestones and a
   `[CODE.MM]` lead is removed from a milestone label; I-40-11 in the migration
   window a legacy numeric phase of the active milestone still reads and a bare
   token is qualified at query time, never at store time; I-40-12 a bracket
   checklist row without a heading still declares its phase (a pinned 40-02
   test); I-40-13 parenthetical groups are stripped from a bracket
   `**Depends on**`, the one documented divergence; I-40-14 the active name-only
   milestone is labelled `{STATE token} {name}`; I-40-15 `dir_phase_id` pads a
   bracket directory canonically and `plan_scope` abstains when two declared ids
   own a scope; I-40-16 the router strips `*`, backtick, `~` and a leading `#`
   from a custom or bracket deferred-verification cell; I-40-17 owner: bracket
   audit membership is audit-only, `acknowledge --phase` is the directory name
   (measured), a spelled command needs a declared roadmap entry and a typed move
   target is accepted only as a spelled candidate; I-40-18 gap-round keys of a
   bracket project are the bare de-padded token shared across milestones
   (fail-closed), a custom archive numbers phases by identity order, attribution
   abstains on ambiguity and a stem reads its longest scope prefix; I-40-19 JSON
   `display_id` is additive and present only for a bracket phase, an argv
   `--target-phase` is echoed as given and `display_id` comes from the resolved
   roadmap phase; I-40-20 TUI: `stale_handoff_line` and `phase_list_label` stay
   as `#[cfg(test)]` wrappers over `_with` identity-aware functions so no function
   is dead under any cfg and no existing test changed; the roadmap post-pass
   changes only `PhaseFacts.id` (cursor, fold and dependency keys and the
   dependency diagnostics keep canonical keys); queue keyword suggestions are
   launchable, so an id with no command spelling gets none, while a detail hint
   (text) shows the stored id followed by `(not command-safe: run it by hand)`;
   `AgentView::summary_forms` keys its executor ladder on `active_phase_id` when
   the active phase has no `PhaseNum` and heads it with the id as displayed
   (`AUTH`, `[GSD.02] 05`; numbers keep `P13`) (fix commits `d299da82`,
   `0327ec8f`).
9. **Phase-scoped report fallback (deferred at 261119-ikn).** Port gsd-core
   #3511's scoping of `resolvePhaseArtifactFile`'s sorted-first tier
   (`scopeToPhase`), so another phase's stray `NN-VERIFICATION.md` in a
   directory can no longer become this phase's report.
   **Done at quick task 261201-89i.** The sorted-first tier of
   `select_phase_report` now keeps only this phase's own files, through
   `upstream_is_phase_artifact`, a port of v1.24.0's non-bracket
   `isPhaseArtifact` / `scopeToPhase` (`phase-id.cts:1432-1487`, `:1656-1658`;
   `verification.cts:1693-1726`), and falls through to the bare report or to
   missing. The VERIFICATION/UAT presence flags and the CONTEXT/RESEARCH flags
   follow it (`core-utils.cts:353-360`, `roadmap.cts:176-183`); the Owner Inbox
   audit scan shares the predicate (`uat.cts:125-127`). The bracket branch was
   ported at Phase 40 (`upstream_is_phase_artifact_with`, item 8). Fix commit
   `6d5acb01`. Decisions (all inferred):
   I-89i-1 port only the non-bracket body, so a bracket directory gets
   upstream's include-everything fail-safe (superseded at Phase 40 for a project
   with `phase_id_convention: "bracket"`); I-89i-2 `has_verification` and
   `has_uat` mean "this phase's own report exists" (true exactly when the scoped
   pick returns a name); I-89i-3 `has_context` and `has_research` are scoped by
   the same predicate while plan and summary counting stays unscoped, as
   upstream; I-89i-4 the audit scan uses the same predicate, which changes
   behavior only for decimal-phase and letter-leading directories (`07.1-alpha`
   no longer admits `07-UAT.md`); I-89i-5 an unavailable directory name keeps the
   selection unscoped; I-89i-6 de-padding strips leading zeros rather than
   round-tripping through a float (differs from JS only for 16-digit-plus
   tokens).
10. **Global layer for pass-through families (deferred at 261124-fox).**
    **Done at quick task 261201-89j**, against gsd-core v1.24.0
    (`src/config-loader.cts:583-605` `_globalDefaultsLayer`, `:703-710`
    `_underGlobalDefaults`, `:1226-1233` the `commit_docs` rung, `:403-415`
    `isGitIgnored`), re-read at the tag and probed against the installed loader.
    What landed:
    - The Project view shows ONE read-only `Not modelled` row for a global-only
      `effort`, `model_overrides`, `models`, `model_profile_overrides`,
      `model_policy`, `granularities`, `fast_mode` or `resolve_model_ids`, and
      for each `dynamic_routing.<member>` this build does not model, when the
      global file carries a non-null value and the project lacks the key (even a
      project `null` blocks): value `(unset)` with `(global: <value>)` beside
      it, secret-named members masked, never written by a save. The predicate is
      `gsd_core_merges_global_family`: the unaliased families of
      `GLOBAL_DEFAULTS_RESOLUTION_KEYS`, never `runtime`, `planning`, a flat
      alias spelling, `agent_tools` or `execute` (I-89j-1).
    - An unset typed row resolves its global value as `_globalDefaultsLayer`
      does: a flat global spelling (`plan_checker`, `research`, `verifier`,
      `nyquist_validation`, `post_planning_gaps`, `text_mode`,
      `subagent_timeout`, `research_before_questions`) outranks the nested one
      and a flat `null` contributes nothing; the `commit_docs` and
      `planning.commit_docs` rows show one resolved value (I-89j-3).
    - An unset `agent_skills` row inherits the global map; its unset form
      (`ConfigValueKind::Null`) was not read as unset before (I-89j-4).
    - The rung: when the project sets neither `commit_docs` spelling, its
      `planning` section is not a null barrier and `git check-ignore -q
      --no-index -- .planning` exits 0 in the project root, both rows show
      `(.planning/ gitignored: false)` in place of the global or built-in value,
      with or without a global file. The probe runs on `spawn_blocking` under a
      5 s budget at Config arrival and on `r`; until it answers, and when git
      is missing, the directory is not a repository or it times out, no rung is
      shown (I-89j-5, I-89j-6).
    - Inferred and recorded: I-89j-8 (the display follows `loadConfig`;
      `src/model-resolver.cts:91` `projectExplicitlySetsOmit` ignores a
      global-only `resolve_model_ids: "omit"` on native-alias runtimes, and
      `gsd-tools config-get` does not resolve a global flat spelling of a nested
      key), I-89j-9 (no count changed: `DEFAULTS_OPTION_COUNT`, the Modelled
      count, `GLOBAL_LAYER_ROWS` (20) and both secret lists stand).

    **What remains.** (a) and (b) are **done at quick task 261201-aoy**,
    against gsd-core v1.24.0 (`src/config-loader.cts:116-127` `_getConfigValue`,
    `:363-380` `_deepMergeConfig`, `:583-605` `_globalDefaultsLayer`, `:703-710`
    `_underGlobalDefaults`, `:1229-1230` `projectExplicit`, `:1268-1290` the
    projections), re-read at the tag and probed against the installed 1.24.0
    loader (`GSD_HOME` pointed at a scratch home). What landed:
    - (I-aoy-1, I-aoy-2) A family both files carry shows the project's value
      with ` (+ global: <members>)` beside it, in magenta. The members are exactly
      what `_deepMergeConfig` keeps of the global value beneath the project's
      (`src/config-loader.cts:363-380`, via `_underGlobalDefaults` `:703-710`):
      recursive, a project member wins (a project `null` or array included),
      arrays replace and never concatenate, global `null` members are left out,
      secret-named members are masked. It covers the merged families
      (`model_overrides`, `effort`, `models`, `model_profile_overrides`,
      `model_policy`, `granularities`, `fast_mode`, `dynamic_routing.<member>`)
      and the typed `agent_skills` row. `agent_tools`, `execute`, `review.models`
      and `mempalace` stay project-only: gsd-core never takes them from the
      global file. The helper is `config_json::global_members_beneath`; the label
      is `InheritedFrom::GlobalMembers`. No row is added and no count changes.
    - (I-aoy-4) A project `null` at a row's path, at its section, at its flat
      spelling (`_getConfigValue` `:116-127`) or at either `commit_docs` spelling
      (`:1229`) hides the global value; a project `dynamic_routing: null` adds no
      global member rows. `GsdConfig::explicit_nulls` records the nulls (two
      levels deep, display only, never saved; the save keeps
      `null_barrier_sections`). This replaces fox's rule that a flat project
      `null` does not block: the loader returns it, and the `?? default` that
      follows skips the global value (probe: project `{"research": null}`
      resolves `true` under a global `workflow.research: false`).
    - (I-aoy-5) A `commit_docs` null at either spelling also stops the
      gitignored-`.planning/` rung (`projectExplicit` is `null`, not
      `undefined`).
    - (I-aoy-6) A global flat `commit_docs: null` contributes nothing
      (`_globalDefaultsLayer` reads the alias through `_getConfigValue`,
      `:589-597`): both rows inherit nothing even when the global
      `planning.commit_docs` is set. This closes the second half of I-89j-7.
    - musk M-0063 and M-0064 are reinstated and closed by this item.

    **Leftovers done at quick task 261201-nhf.** The array half of I-aoy-3 and
    I-aoy-7 are done against gsd-core v1.24.0, re-read at the tag and probed
    against the installed 1.24.0 loader with `GSD_HOME` and `HOME` at a scratch
    home. The refs are `src/config-loader.cts:363-380` (`_deepMergeConfig`),
    `:1229-1230` (`projectExplicit`) and `src/commands.cts:1678`
    (`resolveCommitDocsPolicy`).

    - (I-nhf-1) A global array beneath a project object shows its index members
      in ` (+ global: …)`, as `_deepMergeConfig`'s `{ ...base }` spreads an array
      base. Probe: `fast_mode` `["a","b"]` beneath `{"x":1}` merges to
      `{"0":"a","1":"b","x":1}` and shows `(+ global: {"0":"a","1":"b"})`. This
      holds at any depth and for the typed `agent_skills` row. An index key the
      project carries wins, `null` elements are left out, a global string or
      number is never spread, and a project array still replaces.
    - (I-nhf-3, I-nhf-4) When the project's own `commit_docs` resolves `null`
      (a flat `null`, or no flat key and `planning.commit_docs: null`), both
      unset rows show `(unset)` with no `(GSD default: true)`. The loader
      resolves `null`, `config-get commit_docs` prints `null`, and `commit`
      skips `.planning/`. The Global view is unchanged. The helper is
      `apply_project_commit_docs_null`.

    **Re-checked at v1.25.0 (quick task 261212-fpz).** `src/config-loader.cts`
    gained the `git.commit_timeout_ms` key and warning and the ProjectContext
    refactor; `_deepMergeConfig` (`:365`, with its `__proto__`, `constructor` and
    `prototype` skip), `_globalDefaultsLayer` (`:606`), `_underGlobalDefaults`
    (`:728`), `projectExplicit` (`:1256`) and `_removeBlockedSectionDefaults`
    (`:183`, called at `:1352`) are unchanged in behavior (line numbers moved).
    The accepted list below still stands unchanged.

    **Remaining (accepted).** (I-aoy-3, I-nhf-2) Upstream's skip of the project
    keys `__proto__`, `constructor` and `prototype` is not ported; it is a
    hand-edit-only shape. (I-nhf-5) A project `planning: null` keeps
    `(GSD default: true)` on both rows and nothing is ported, because upstream
    gives no single value: the loader drops `commit_docs`
    (`_removeBlockedSectionDefaults`, `:1320`), `config-get commit_docs` exits 1
    with `Key not found`, and `commit` skips `.planning/`. The `parallelization`
    object form joined item 2 and is done there (261201-89l).
11. **Per-session handoffs on the dashboard (deferred at 261130-mh5).**
    **Done at quick task 261201-89h.** The dashboard badge, the needs-human count
    and `/h` filter, the Roadmap banner and `status` attention read the
    per-session handoff family with upstream's filename grammar (see the v1.24.0
    delta, I-mh5-6 and I-89h-1..8); router parking is unchanged; the family is
    disclosed as one `DISCLOSED_PROMPT_INPUTS` entry.
    **Done at quick task 261201-aox** for the owner inbox: Layer A
    (`owner_items/handoff.rs`) lists each readable per-session handoff of the root
    `.planning/` through `session_handoffs::keyed_handoff_names` /
    `read_keyed_handoff`, the enumeration the `KEYED_HANDOFF_FAMILY` digest
    covers, as one Decide group counting 1 each. `HANDOFF.latest.<role_id>.json`
    runs `/gsd-resume-work --role <role_id>`; session and claimed handoffs carry
    no command. Decisions, all [INFERRED] from the upstream v1.24.0 facts:
    - I-aox-1: every readable keyed handoff (latest, session, claimed) is one open
      pause and one decision, as the statusline counts each readable entry once
      (`hooks/gsd-statusline.js:201-225`); a claimed file is a pause its owner
      claimed and has not consumed (`resume-project.md:330-371`,
      `session-store.cts:387-420`).
    - I-aox-2: no dedupe. Upstream writes one file per pause
      (`session-store.cts:380-384`) and a claim renames the latest file
      (`resume-project.md:94-115`); a claimed file and a newer latest of one role
      are two decisions. The role companion `.continue-here.latest.<role_id>.md`
      (`session-store.cts:441-445`) is the same pause as its handoff and adds no
      group; the `.continue-here.md` checkpoint group is unchanged.
    - I-aox-3: root only, workstream null: upstream writes keyed handoffs to the
      project-root `.planning/` (ADR-4962 Context, `smart-entry.cts:450-459`); a
      keyed-looking file under `workstreams/<ws>/` is not listed.
    - I-aox-4: latest gives `/gsd-resume-work --role <role_id>` (role last, since
      upstream's regex takes everything after `--role`, `resume-project.md:79,87`;
      a valid role id is a fixed point of `sanitizeRoleId`,
      `session-store.cts:122-126`); session and claimed give none, because no
      slash command started from another session reaches them
      (`resume-project.md:79`) and upstream's cleanup is the
      `state session-resume --handoff` CLI verb for the owning session id
      (`session-store.cts:466-472`).
    - I-aox-5: a refused entry (non-object, symlink, directory, FIFO, over 256 KiB)
      lists nothing, unlike the legacy pair's unreadable record, because upstream
      skips it (`session-store.cts:269-279`); it still uses one of the first 64
      slots (I-89h-2).
    - I-aox-6: stale by the inbox age rule only (JSON `timestamp`, else mtime). The
      dashboard's per-candidate verdict (I-89h-3) is not applied: upstream has no
      staleness for a keyed handoff (ADR-4962 Context item 3) and another
      session's STATE.md write would flag a live role pause. The legacy group still
      ORs `legacy_handoff_stale`.
    - I-aox-7: no `DISCLOSED_PROMPT_INPUTS` change; the inbox reads through the
      enumeration the entry already digests, and the owner digest reaches no model
      prompt.
    - I-aox-8: `run_plan` re-checks the role with `is_role_id` before any launch
      (`Refused: <role> is not a safe role id; nothing started`), as it re-checks
      phase tokens and workstream names.

    **Done at quick task 261201-nhe**, against gsd-core v1.24.0: (a) re-checked, no
    resume path reaches a session or claimed handoff from a session this app
    starts. `/gsd-resume-work` takes `--ws` and `--role` only
    (`commands/gsd/resume-work.md:19`, `resume-project.md:79,87`); a session file
    is read only by the session that wrote it and another session's
    `HANDOFF.claimed.*` is never read (`resume-project.md:79`); adopting a claim
    is refused with `claimed by another session` (`session-store.cts:466-471`);
    the one cross-session verb, `state session-resume --handoff`, removes the file
    without reading it (`session-store.cts:453-476`). So each row and `v` now say
    why: `only the pausing session resumes it` (session) and `claimed by another
    session` (claimed). (b) Done: the role's `.continue-here.latest.<role_id>.md`
    is listed first under its role handoff as item `#c<k>`, looked up where
    pause-work writes it, and Enter opens it read-only. Decisions, all [INFERRED]
    from the upstream v1.24.0 facts:
    - I-nhe-1: a session handoff gets no command. v1.24.0 resumes
      `HANDOFF.<session_id>.json` only in its own session
      (`resume-project.md:79`; `isOwnHandoff`, `session-store.cts:209`). Rejected:
      launching under `GSD_SESSION_KEY=<session_id>` impersonates the paused
      session, which ADR-4962 Decision 4 exists to prevent, and shares its
      workstream pointer and locks; instructing `/gsd-resume-work` in plain
      language to read the file would override the workflow's own ownership rule,
      not supply a semantic gsd-core lacks.
    - I-nhe-2: a claimed handoff gets no command: never read by another session,
      adoption refused, only its owning session clears it, and it may be a resume
      in progress (ADR-4962 Decision 3).
    - I-nhe-3: the reason is the first clause of the row phrase, so the end-cut of
      a long row never drops it, and `No command: <reason>` from `v`. `command`
      stays null and the JSON gains no key; the row-action menu still omits `v`
      for these rows, as for every row without a command.
    - I-nhe-4: the companion is looked up exactly where pause-work writes it
      (`pause-work.md:38-43,161`): `.planning/`, `.planning/sketches/`,
      `.planning/deliberations/`, each directory under `.planning/spikes/`, and
      each directory under `<tree>/phases/` for the root and every workstream.
      Not the resume glob's wider reach and not `state sessions`' root-only check
      (`session-store.cts:398`), which misses the phase directory. No milestone
      filter: the pause is the open handoff, wherever its companion sits.
    - I-nhe-5: only a `latest` record gets companions (`companionOf`,
      `session-store.cts:441-445`). A claimed file's role may still have a
      companion on disk, but the role's next pause overwrites it, so it is not
      attributed to the claim. The legacy `.continue-here.md` keeps its own
      checkpoint group (I-aox-2).
    - I-nhe-6: items of the role handoff group, before its action and blocker
      items so `MAX_ITEMS` never hides them: id `<handoff name>#c<k>` (paths in
      byte order), name the POSIX path relative to the project root, result
      `continue_here`, no label. No group and no decision is added (I-aox-2
      stands); `counts.checks` counts them as listed items.
    - I-nhe-7: Enter on a continue-here item opens that file in the read-only
      viewer through `read_owner_file`; Enter on any other item still opens its
      group's file.
    - I-nhe-8: existence only: a companion is listed when `symlink_metadata` says
      regular file, and directories are entered only when they are real
      directories, never through a symlink. Nothing is read at scan time, so
      `DISCLOSED_PROMPT_INPUTS` is unchanged (I-aox-7).

    **What remains.** A future sync re-checks whether `/gsd-resume-work` gains an
    argument that resumes another session's session or claimed handoff; until then
    the rows keep the reason. **Owner:** the next sync, as a re-check only.
    **Re-checked at v1.25.0 (quick task 261212-fpz):** `/gsd-resume-work` and
    `resume-project.md` have no argument change (only the #6046 launcher line).
    The new autopause SessionStart(clear) hook (`hooks/gsd-resume-hook.js`,
    ADR-7025) resumes only the paused ROLE's `latest` slot, for the one host
    process that has a fresh `pending.<host_pid>.json` written by its own Stop
    hook, and only with `autopause.enabled` on (default off): it claims
    `HANDOFF.latest.<role>.json` to `HANDOFF.claimed.<role>.<session>.json` and
    consumes it through `state session-resume --handoff <claimed> --session <own>
    --role-id <role>`. With nothing addressed to its process it prints one line
    naming the unclaimed (latest, session, legacy) handoffs and reads none of them.
    So no resume path reaches another session's session or claimed handoff from a
    session this app starts, and the rows keep their reasons (`only the pausing
    session resumes it`, `claimed by another session`); the one new in-flight state
    is the pending record, shown as `autopause resume in flight` (261212-fpy).
    Kept open as a re-check for the next sync, because the hook is new surface.
12. **`uat.record-result` (#6390), a re-check only.** **Owner:** the next sync.
    Check whether gsd-core ships it (its manifest, `docs/CLI-SURFACE-MANIFEST.json`).
    It is not in v1.25.0, so settle keeps launching a verify-work session with a
    plain-language instruction (39 D-07). If it ships, settle moves to it and
    gsd-core's own recorder replaces the LLM route.
13. **The #6684 notice sentence (I-fpz-3), a re-check only.** **Owner:** Phase 39
    UAT. Exercise one settle launch under gsd-core 1.25.0 and check that the
    launched agent still applies the instruction after verify-work prints `Extra
    text after the phase argument was ignored.`, i.e. that
    `owner_settle::PARSE_NOTICE_SENTENCE` keeps launched agents applying it. If
    it does not, strengthen the sentence or shorten the instruction (the parse
    keeps only the first token, so the instruction cannot move ahead of the notice).

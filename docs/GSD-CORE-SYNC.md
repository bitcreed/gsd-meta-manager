# gsd-core config sync record

**Config surface synced against gsd-core `v1.26.0`**
(`c155d2a20a4fab25fece28eb36655259b918cd8d`, `package.json` 1.26.0, tagged
2026-12-26) **on 2026-12-26. Conformance oracle / `GSD_CORE_SYNCED_VERSION`
pinned at `1.26.0`**, the latest version published on npm.

`src/state_reader/config_json.rs` carries the machine-readable copy of those
values as three constants, which at this sync all name the same release:

| Constant | Value | What it means |
|---|---|---|
| `GSD_CORE_SYNCED_VERSION` | `1.26.0` | The **conformance-oracle pin**: the latest gsd-core release published on npm at or below the synced commit. `scripts/install-conformance-oracle.sh` greps this declaration and runs `npm install @opengsd/gsd-core@<version>` — in the publish job (`.github/workflows/release.yml`) and inside `./scripts/pre-tag-check.sh --container`. The floor of the installed-GSD comparison's in-sync range. |
| `GSD_CORE_SYNCED_COMMIT` | `v1.26.0` | The tree the config surface was diffed against, as `git describe --tags --always` spells it. |
| `GSD_CORE_SYNCED_TREE_VERSION` | `1.26.0` | The `package.json` version of that tree. The ceiling of the installed-GSD comparison's in-sync range (quick task 260926-j0a). |

This file is the human-readable half: the full key inventory, per-key status,
and the exact commands that produced it, so the *next* sync starts from a
measured point instead of a blank slate.

The last sync is [the v1.25.0 delta](#the-v1250-delta-quick-task-261212-fpz). The history of the
syncs before it, their deltas and the finished follow-ups are in
[GSD-CORE-SYNC-ARCHIVE.md](GSD-CORE-SYNC-ARCHIVE.md); a sync does not need them.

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

---

## How to re-measure (run these, do not trust this file's numbers)

The sibling checkout is **read-only** for this purpose. Nothing below writes to
it, and nothing below checks out a branch there.

**Measure against a REF, never the working tree.** The local checkout's HEAD is
whatever branch someone last worked on (at the time of writing: the `next`
branch at `v1.24.0-112-gbc63f5476`, which contains neither the `v1.25.0` nor the
`v1.26.0` tag: `git merge-base --is-ancestor v1.26.0 HEAD` exits 1) — not
the sync target. A
plain `cat "$CORE/docs/CONFIGURATION.md"` or `node -p require(package.json)`
measures the wrong tree.

```bash
CORE=~/projects/oss/gsd-core
REF=v1.27.0                          # the sync target: the next release tag
PREV=v1.26.0                         # the previous GSD_CORE_SYNCED_COMMIT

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
tag); the v1.22.0 through v1.26.0 syncs did not need a clone, because the
sibling checkout carried each tag (it carries `v1.26.0` as a tag, though its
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
IS a real top-level key. The seven real keys of the 8 are promoted since
([Top-level key promotion](GSD-CORE-SYNC-ARCHIVE.md#top-level-key-promotion-quick-task-260926-jnf));
`context` is the only undotted top-level key still pass-through.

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

## Secret-bearing keys

The Config tab never draws a secret value (quick task 260926-jnf). The
classification and masking live in `src/state_reader/config_secrets.rs`; every
`ConfigEntry.value` for a secret-classified path is built from its helpers, so
no render, prompt prefill, status message or log line can reach the raw value.

**The explicit list — 9 keys**, all search-provider slots: `brave_search`,
`firecrawl`, `exa_search`, `tavily_search`, `ref_search`, `perplexity`, `jina`,
`serply_search`, `keenable_search`. Since v1.26.0 (b8dc07b14, #7417 / PR #7480)
gsd-core's code (`SECRET_CONFIG_KEYS` in `src/secrets.cts`) and its docs (the
"Search API keys" table of CONFIGURATION.md, every row "Masked in display")
name the same nine; before, the code listed three. This build masked the
documented ones all along.

A path is secret by its **first segment**, the rule of gsd-core's `isSecretKey`:
key fields are top-level only and a value held inside one is the key too, so
`keenable_search.value` and `jina.0` are masked and `agent_skills.jina` is not.

Each slot is typed `string | boolean | null`: a string is the API key;
`true`/`false` override auto-detection from `<X>_API_KEY` or
`$GSD_HOME/.gsd/<x>_api_key`. All nine share one untagged
`ApiKeySetting { Flag(bool), Key(String) }` with a hand-written `Debug` that
prints `Key(<redacted>)`, so a stored key neither fails the parse nor reaches the
log.

Re-diffed at v1.26.0: `SECRET_CONFIG_KEYS` grew from 3 to 9 keys, `config-set`
masks all nine in its output, the "Search API keys" table gained `keenable_search`
and marks `serply_search` as masked, and the heuristic matches the same 6 upstream
cells (all exempt). `workflow.post_merge_gate` holds no secret.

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
secret renders as `∙∙∙∙∙∙∙∙ (set)` — always eight bullets, no suffix, no
length. null, missing and `""` render `(unset)`; a boolean renders `true` /
`false`. Upstream's `maskSecret` renders `****<last-4>` (and `****` below 8
characters). This build drops the last four because the README ships
screenshots of this TUI: four characters leak 16-24 bits of key entropy, the
length reveals the provider's key format, and nothing in the TUI needs to tell
two keys apart. Editing opens an empty prompt that echoes one `∙` per typed
character; an empty Enter keeps the key; `x` clears.

Detection is by NAME only. A secret stored under an innocent name, or embedded
in another value, is displayed like any other value (T-jnf-07, accepted).

---

## Modelled

Every key `build_defaults_entries` pushes a row for, in display order. **175
rows**: **51** carry a `since` measured at the 1.14.0 re-sync (260916-vqw
measured 57; six were retired at 261012-jqb), **2** carry `v1.15.0` (added by
260926-gtk, measured against the v1.15.0 tag at 261012-jqb), **7** carry a
`since` measured when quick task 260926-jnf promoted them, **2** carry
`v1.16.0` (261012-jqb), **1** carries `v1.6.0`, measured at 261019-guw, **1**
carries `v1.19.0` (261027-184), **2** carry `v1.10.0`, measured when quick task
261103-f5i promoted them, **1** carries `v1.21.0` (261113-fi0), **1** carries `v1.22.0` (261119-ikn), **2** carry `v1.23.0` (261124-fox), **2** carry `v1.24.0` (261130-mh5), **10** carry `v1.25.0` (261212-fpx), **2** carry `v1.26.0` (261226-t20), **6** carry `v1.01.0`, measured when quick task 261201-89l promoted them, **13** carry a `since` measured when quick task 261201-89m promoted them, and the **72** without one predate this record
and were not retro-measured.

`DEFAULTS_OPTION_COUNT` in `src/ui/screens/detail.rs` pins this count at 175
(132 -> 139 at 260926-jnf, 139 -> 135 at 261012-jqb, 135 -> 136 at 261027-184,
136 -> 138 at 261103-f5i, 138 -> 139 at 261113-fi0, 139 -> 140 at 261119-ikn, 140 -> 142 at 261124-fox, 142 -> 144 at 261130-mh5, 144 -> 150 at 261201-89l, 150 -> 163 at 261201-89m, 163 -> 173 at 261212-fpx, 173 -> 175 at 261226-t20),
`RESYNCED_KEYS` / `RESYNCED_KEYS_1_15_0` / `RESYNCED_KEYS_1_16_0` /
`RESYNCED_KEYS_1_19_0` / `PROMOTED_PLANNER_KEYS_1_20_0` /
`PROMOTED_PARALLELIZATION_KEYS` / `RESYNCED_KEYS_1_21_0` /
`RESYNCED_KEYS_1_22_0` / `RESYNCED_KEYS_1_23_0` /
`RESYNCED_KEYS_1_24_0` / `RESYNCED_KEYS_1_25_0` / `RESYNCED_KEYS_1_26_0` /
`PROMOTED_TOP_LEVEL_KEYS` / `PROMOTED_SMALL_BLOCK_KEYS` pin the fourteen key lists,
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
| `workflow.post_merge_gate` | v1.26.0 |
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

gsd-core v1.26.0 adds `workflow.post_merge_gate` (#5822), an enum with the default `always`: `on_merge` skips the build and test gate after a wave when `workflow.use_worktrees` reads `false` and the wave merged nothing. `config-set` refuses any other value.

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
| `keenable_search` | v1.26.0 |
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

**Global saves go through `gsd-tools config-save-defaults` (since v1.26.0,
aa6e745ab, #5681 / PR #6127).** An edit in the Global view is one call with a JSON
patch of only what changed (`config_set::plan_save_defaults`); this build does not
write `$GSD_HOME/.gsd/defaults.json` itself. gsd-core merges the patch, keeps the JSON
type of a value, removes a key for `null` together with a section that becomes empty,
and leaves every other key alone, unmodelled ones included. It keeps one spelling of a
twin: saving `commit_docs` removes a stored `planning.commit_docs`. What it does not take:

- The nine search-provider keys: dropped and listed in `skipped`, with exit 0. So their
  rows are read-only in the Global view, and the planner refuses every secret path.
- `context_profile` and flat `sub_repos` (`Unknown config key`, from `config-set` too),
  and dotted keys.
- `agent_skills` and `autopause` as a whole; `agent_skills.<type>` works one by one.
- `review.reviewer_instances` and one whole instance: only the fields `cli`, `model` and
  `agent` of an instance can be removed, and an instance goes with its last field.

`tests/config_set_roundtrip.rs` pins the merge, the skipped set and these refusals
against the installed oracle.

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
- Every project save that changes the key is one `config-set parallelization <true |
  false | the whole object as compact JSON | null>` (I-89l-3,
  `config_set::ATOMIC_KEYS`). `config-set` refuses every `parallelization.<member>`
  path with `Unknown config key` (`assertKnownConfigKey`, `src/config.cts:184-190`),
  and, contrary to CONFIGURATION.md:998 ("without changing other sub-keys"), a
  boolean written over an object replaces it: measured at 261201-89l,
  `config-set parallelization false` on `{"enabled":true,"max_concurrent_agents":5,
  "plan_level":false}` leaves `"parallelization": false`. It has no value check
  either, so a number, a string or `{"enabled":"yes"}` is stored as given.
  `tests/config_set_roundtrip.rs` pins both facts against the installed oracle.
- A global save names only the changed member in its `config-save-defaults` patch:
  gsd-core merges it into a stored object, turns a stored boolean `b` into
  `{"enabled": b, "<member>": v}`, sets only `enabled` when a boolean meets an object,
  and takes `null` for a member and for the whole key.
- A value that is neither a boolean nor an object this build can read is
  `Malformed` (I-89l-4): a number, a string, an array, or an object whose known
  member has the wrong type. All seven rows are read-only, the `parallelization`
  row carries a static malformed flag, `x` on it removes the whole value (the
  one repair path), and a save of another key leaves it alone.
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
  contributes nothing. gsd-core v1.26.0 agrees for a value that is neither a
  boolean nor an object (`isUnreadGlobalDefault`); only an object with a mistyped
  `enabled` still differs, which the loader passes through unvalidated (I-89l-9,
  accepted). `NULL_BARRIER_SECTIONS` is unchanged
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

### Still pass-through at the top level: `context`

Upstream contradicts itself on its type. CONFIGURATION.md:255 documents it as a
free-form string ("Custom context string injected into every agent prompt"),
while `src/config.cts:903-904` makes `config-set context` an enum over
`dev`/`research`/`review` — the same values as `context_profile`. A typed row
would have to pick one, so quick task 260926-jnf left it as a read-only `Not
modelled` row (visible, lossless on save) rather than guess (INFERRED I-13).

### Known inconsistency — unprefixed row labels

Thirty rows read a namespaced JSON path but are LABELLED without its prefix:
`base_branch` for `git.base_branch`, `intel_enabled` for `intel.enabled`,
`research` for `workflow.research`, and so on. The path each row reads is
correct; only the label a human sees is short. The newer rows all use the full
dotted spelling, so the tab currently mixes both conventions.

This is recorded rather than fixed here because renaming a label changes what
`set_config_value`, `clear_config_value` and `step_integer` match on, and
those three tables are keyed by the label. Doing it properly means moving all
three to the dotted spelling at once — a change with no user-visible benefit
beyond consistency, and one that would have been buried inside a key re-sync.

---

## Next sync

**This file stays small.** Each sync moves the previous delta and the items it
finishes to [GSD-CORE-SYNC-ARCHIVE.md](GSD-CORE-SYNC-ARCHIVE.md) in the same commit,
so that this file holds the last delta and what is still open.

Start from step 1 above. **Every sync, whatever else it does:** when any of
`GSD_CORE_SYNCED_VERSION`, `GSD_CORE_SYNCED_COMMIT` or
`GSD_CORE_SYNCED_TREE_VERSION` moves, update README.md's `**GSD compatibility:**`
paragraph in the same commit — `the_readme_compatibility_note_names_the_synced_baseline`
fails otherwise. The app's installed-GSD comparison uses the oracle pin as the
floor and the tree version as the ceiling of the in-sync range, so bumping
either one moves the boundary at which users see the "newer than synced"
warning.

Then, in priority order. An item keeps its number, because ROADMAP.md and
REQUIREMENTS.md cite it; the missing numbers are finished and in the archive.

**1.** **Re-measure the baseline trio** with step 1 against the next release tag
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

**5.** **Retro-measure `since` for the 72 rows that have none**, using step 5's
command, if a reader ever needs the full history rather than the delta.
Still open: v1.25.0 does not resolve it (the ten new rows carry a measured
`since`).

**6.** **Consider the label rename** described under "Known inconsistency" — as its
own change, never folded into a sync. Still open: v1.25.0 does not resolve
it.

**11.** **Per-session handoffs on the dashboard (deferred at 261130-mh5).**
The finished part is in the archive.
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

**12.** **`uat.record-result` (#6390), a re-check only.** **Owner:** the next sync.
Check whether gsd-core ships it (its manifest, `docs/CLI-SURFACE-MANIFEST.json`).
It is not in v1.25.0, so settle keeps launching a verify-work session with a
plain-language instruction (39 D-07). If it ships, settle moves to it and
gsd-core's own recorder replaces the LLM route.

**13.** **The #6684 notice sentence (I-fpz-3), a re-check only.** **Owner:** Phase 39
UAT. Exercise one settle launch under gsd-core 1.25.0 and check that the
launched agent still applies the instruction after verify-work prints `Extra
text after the phase argument was ignored.`, i.e. that
`owner_settle::PARSE_NOTICE_SENTENCE` keeps launched agents applying it. If
it does not, strengthen the sentence or shorten the instruction (the parse
keeps only the first token, so the instruction cannot move ahead of the notice).

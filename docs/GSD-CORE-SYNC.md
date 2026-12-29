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

The last sync is [the v1.26.0 delta](#the-v1260-delta-quick-task-261226-t22). The history of the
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

## The v1.26.0 delta (quick task 261226-t22)

Measured on 2026-12-27 between `v1.25.0` and `v1.26.0`
(`c155d2a20a4fab25fece28eb36655259b918cd8d`), against the tags in the sibling
checkout, read-only: 195 commits (191 non-merge, 4 merges), 1364 files (161291
insertions, 25224 deletions). v1.25.0 is an ancestor of v1.26.0. npm
`@opengsd/gsd-core` 1.26.0 is `latest` and its `gitHead` equals the tag sha. The
installed `~/.claude/gsd-core/VERSION` is 1.26.0. The sync was three quick tasks
of one batch (261226-t1z): **261226-t20** (config keys, secrets, the Global
writer and the baseline), **261226-t21** (the `.planning` readers and the agent
conventions) and **261226-t22** (the routing, settle, acknowledge and gsd-tools
audit, and this record). Every issue number of the 191 non-merge commit subjects
is named below, as ported or as without gsdmm surface. All decisions are
INFERRED, none made by a human.

### 1. Baseline (261226-t20, commit `ef02a012`)

`GSD_CORE_SYNCED_VERSION` `1.26.0`, `GSD_CORE_SYNCED_COMMIT` `v1.26.0` and
`GSD_CORE_SYNCED_TREE_VERSION` `1.26.0` name the same release; README's
`**GSD compatibility:**` note and this file's header moved with them. The oracle
pin was certified by `scripts/install-conformance-oracle.sh` in a throwaway `HOME`
(probe PASS; `config_set_roundtrip` 17, `driver_router_conformance` 9 and
`owner_audit_conformance` 3 passed against `@opengsd/gsd-core@1.26.0`). The
release-time obligation stays `./scripts/pre-tag-check.sh --container vX.Y.Z`.

### 2. Config keys (261226-t20, commits `ef02a012`, `ed5d889f`, `d1312f96`, `348000f0`)

| Measurement | v1.25.0 | v1.26.0 | Change |
|---|---:|---:|---|
| CONFIGURATION.md key cells (step 2) | 283 | 285 | **+2 / -0**: `workflow.post_merge_gate` (2e111d42a, #5822 / PR #6671) and `keenable_search` (9f523b404, #6563 / PR #6649) |
| `config-schema.manifest.json` | — | — | +2 lines |
| `config-defaults.manifest.json`, capability `configKeys` | — | — | no diff |
| `src/config-loader.cts` | — | — | the 26 `GLOBAL_DEFAULTS_RESOLUTION_KEYS` and 21 `CONFIG_KEY_ALIASES` unchanged; a global `parallelization` that is neither boolean nor object counts as no setting |
| `src/config.cts` | — | — | `config-save-defaults` is new (aa6e745ab, #5681 / PR #6127); `parseConfigArgValue`, `DECIMAL_LITERAL`, the `project_code` exception and `GLOBAL_FLAGS` untouched |
| `src/secrets.cts` | 3 | 9 | b8dc07b14, #7417 / PR #7480: all nine search keys, matched by the first path segment |
| Modelled rows | 173 | 175 | |

Step 3 (`comm -23`) after this sync: 157 unmatched cells, also 157 against
v1.25.0's set. No existing default changed. e1cfe45ea (#4882) changed the help of
`workflow.context_coverage_gate`.

**What a user notices** (I-t20-4, I-t20-5, I-t20-6, I-t20-12):

- **A Global save now needs gsd-core 1.26.0 or newer.** The Config tab no longer
  writes `$GSD_HOME/.gsd/defaults.json` itself; it runs one `gsd-tools
  config-save-defaults` patch. With an older gsd-core nothing is written and the
  status line says to update GSD. There is no fallback to a direct write.
- **The nine search-key rows are read-only in the Global view.** This app could
  store them there before; gsd-core keeps no API key as a global default. A key
  already in the file stays there and still works, but `x` cannot remove it:
  delete it by hand. New keys go into a project, `<X>_API_KEY` or
  `$GSD_HOME/.gsd/<x>_api_key`.
- **`x` on `review.reviewer_instances` in the Global view** removes the instances
  field by field. It is refused when an instance has no field, a field other than
  `cli`, `model` and `agent`, or a name gsd-core does not accept.

No surface: #7517 (98f9f4cf6; config writers and unreadable files,
`.planning/.lock`), #7311 (7d8b43716; a dropped unknown-key warning), #7040
(ab3c89e34; `--auto` keeps hand-edited sections), #7449 (2870b909b; the docs
export), and `config-get --all`.

### 3. `.planning` formats (261226-t21)

Ported:

- **One phase resolver** (#7251 1bb4e9c37, #7252 897b70a0c, #7253 4f891d136, #7254
  753d786bf, #6978 312cea6d6; `4150e84a`). Several live directories for one number
  are no directory: the Roadmap and Phases tabs say `Ambiguous: N directories`.
  Suffixed and `ws-*` archives are searched. gsd-core reports `no_directory` for
  several *archived* candidates too; here the phase reads complete (I-t21-2).
- **Blocked plans** (#7392 a6e9f2589; `4150e84a`): the Waves pane draws a plan whose
  only SUMMARY says `status: blocked` as `blocked`.
- **Undecided discussions** (#4882 e1cfe45ea; `4150e84a`): `Discussion draft` for a
  `*-CONTEXT-DRAFT.md` without CONTEXT.md. The router side is in block 4.
- **Owner statuses** (#7046 f4c721d55; `dda61293`, `4fd8e813`): UAT, VERIFICATION and
  deferred entries close on the first word of their status. #6239 (9630b6539, in
  upstream since v1.23.0) was ported with it.
- **Audited archives and links** (#7419 beb17c906, #7253; `dda61293`, `214ba320`).
- **Progress and counts** (#6920 cf414c2ad, #6643 3f89564ae, #7265 9b0488f1b, the row
  rule of #7455 cf175ed47; `de5d9c77`): the current milestone's Progress section,
  each phase once. #6785 (b2debe5ec) was right already and is pinned.
- **`status: planned`** (#7130 da7c8b8ac; `de5d9c77`) stays Idle on the dashboard.
- **Review ledger and earlier passes** (#7394 2824cec9b, #6699 a408c4466, #7304
  3945835ca; `45636aed`): only the ledger's own table counts, and
  `NN-REVIEW-CARRIED.md` joins the fix-run estimate.
- **Debug statuses** (#7357 5e20f2622; `4fd8e813`): read alike already, pinned.

No surface, by reason:

- STATE.md writers and validators: #7456, #7458, #7457, #5120, #7205, #6996, #6922.
- The stored percentage, which is drawn nowhere: #7266 and the percent of #7455.
- ROADMAP and requirement writers: #6956, #7119, #6651, #7319, #6985.
- Report fingerprints, which are not read here: #6811, #6812, #6813, #6814.
- `planning inspect` only: #6746.
- SUMMARY `actuals.basis` and `coverage`, which are not read here: #7268, #6658.
- Deferred and review prose, same names and grammar: #7420, #7422, #7064, #6915,
  #5019, #4863 (two commits), #4811.
- Planner and checker rules: #7131, #7291, #6710, #6993, #5438, #5995, #7162.
- Verifier and run control: #7233, #6627, #7387, #7305, #7317, #7190.
- `--ws` passed on between GSD's own commands: #7290, #7292, #7117, #7110, #7112,
  #6964, #6968.
- Which commit records a removed file: #7182, #7058.
- #7111 (535d7f11b) archives a workstream's own quick tasks. **Known limit:** the
  unmerged list reads quick tasks of the root scope only.

### 4. Workflow and routing (261226-t22, commits `848b7cde`, `9922eeec`, `b717db0b`)

**Suggestions (#7130; I-t22-1).** smart-entry reads `planned` and `Ready to execute`
as `executing` (measured: `/gsd-progress --next`, `/gsd-execute-phase`, `/gsd-quick`,
`/gsd-code-review`). Its answer is used verbatim. The keyword fallback, used when
smart-entry is not available, gives `/gsd-execute-phase N` and `/gsd-quick` for
exactly these two statuses; `Phase planned` and `Ready to plan` are as before.

**Router (I-t22-2, I-t22-8).** `router::decide` agrees with `query init.manager` on
the plain shapes, so the rule table did not change:

| Fixture (`v1_26_…`) | Issue | `init.manager` | Router |
|---|---|---|---|
| `blocked_summary` | #7392 | `planned`, execute | the same command |
| `partly_blocked` | #7392 | `partial`, nothing | parks |
| `planned_status` | #7130 | `planned`, execute | the same command |
| `ambiguous_directory` | #7252, #7253 | `no_directory`, discuss | the same command |
| `all_phases_complete` | #6724 | `complete`, nothing | goal met |
| `draft_empty`, `draft_researched`, `draft_planned` | #4882 | discuss, plan, execute | **parks**, `gate_context_draft` |
| `draft_decided` | #4882 | `discussed`, plan | the same command |

- *An ambiguous number.* `init.manager` recommends `/gsd-discuss-phase N`, and the
  router follows it; it never plans or executes such a phase. The phase lookup of
  that command then refuses the number (`init.phase-op`: `phase_found: false`,
  `ambiguous_matches`), and so does `query init.verify-work`.
- *A `*-CONTEXT-DRAFT.md` without CONTEXT.md* is a new gate. `init.manager` does not
  look at it, but `next.md` (Route 2, before the plan and execute routes),
  `manager.md` and `autonomous.md` return to the user, and an unattended chain ends
  at `DISCUSS STOPPED`. A drive used to plan or execute such a phase. A finished
  phase with a leftover draft is not affected.

**The end of a milestone (#6724, 17f591601) needs no change.** The audit, the gap
closure and the close are chosen inside GSD's own workflows through
`milestone.next-step`. smart-entry's `complete` actions are identical at both tags,
and this app emits neither `/gsd-complete-milestone` nor `/gsd-audit-milestone`.

**Settle (I-t22-4).** The four pinned lines of `verify-work.md` are unchanged at
1.26.0. Its new sentence, that a phase argument is what the arguments hold apart
from `--ws <name>`, matches the command settle builds.

**Acknowledge (#7419; I-t22-3, I-t22-9).** Two gaps closed:

- A phase number that two directories share: `--phase` is then the directory's name,
  which gsd-core matches exactly since 1.26.0; before, `A` was refused. The number
  stays the usual form, because gsd-core up to 1.25.0 knows only that. With an older
  gsd-core the shared case ends in `no phase directory found` and writes nothing.
- An archived file of a workstream: gsd-core's label is `<workstream>/<version>`,
  which this app refused as unsafe. It is accepted for the group's own workstream
  only. Measured: `--archived-milestone alpha/v0.1 --ws alpha` exits 0, `v0.1` alone
  exits 1.

gsd-core also refuses to write through a link and takes only files the audit lists;
its refusal is shown. #7357 makes an acknowledge of a padded status take effect.

### 5. CLI verbs (261226-t22; I-t22-5)

`docs/CLI-SURFACE-MANIFEST.json` declares 307 verbs (98 at v1.25.0; 209 added, none
removed), the `undeclared` list is gone and `global` is identical. #6088 (d5e468aaf),
#6089 (1b3d277d8) and #6090 (f1a446b1f) make every command refuse flags and words it
does not declare. Every invocation of this repository was run by hand in a temp
project against the installed 1.26.0, and each is accepted:

| Where | Invocation | Result |
|---|---|---|
| `src/state_reader/queue_md.rs:237` | `smart-entry --json` (`GSD_RUNTIME=claude`) | exit 0, JSON `{situation, recommended, summary, signals, actions[]}`; one more word exits 1 (`unexpected positional argument`) |
| `src/state_reader/config_set.rs:120` | `config-set <key> <value>` | exit 0, `{updated, key, value}` |
| `src/state_reader/config_set.rs:123` | `config-set <key> null` | exit 0, adds `unset` and `previousValue` |
| `src/state_reader/config_set.rs:126` | `config-set <key> null --dry-run` | exit 0, `{dry_run, would_unset, key, value}`; an unknown key exits 1 with `Unknown config key` |
| `src/state_reader/config_set.rs:130` | `config-set-model-profile <profile>` | exit 0, `{updated, profile, previousProfile, agentToModelMap}`; an unknown profile exits 1 |
| `src/state_reader/config_set.rs:133` | `config-save-defaults <JSON patch>` (new verb) | exit 0, `{saved, created, path, skipped[]}`; a search key is listed in `skipped` |
| `src/ui/screens/owner_actions.rs:519` (`ACK_VERB`), argv from `ack_args` | `audit-open acknowledge --category … --milestone … [--slug\|--phase\|--file\|--archived-milestone\|--ws]` | exit 0, `{acknowledged, category, phase, file, …}`; an undeclared flag, a missing directory or a shared number exits 1 |
| `tests/launcher_live_isolation.rs:126` (opt-in test, run by hand) | `runtime-identity --raw` | exit 0, `{"packageName":"@opengsd/gsd-core","version":"1.26.0"}` |
| `tests/driver_router_conformance.rs:56`, `scripts/install-conformance-oracle.sh:109` | `query init.manager` | exit 0, JSON with `phases[]` and `recommended_actions[]` |
| `tests/owner_audit_conformance.rs:44`, `tests/owner_settle_oracle.rs:515` | `query audit-uat [--raw]` | exit 0, JSON `{results[], …}` |
| `tests/owner_open_conformance.rs:46` | `query audit-open` | exit 0, text report |
| `tests/owner_settle_oracle.rs:336` | `query init.verify-work <phase> [--ws=<name>]` | exit 0, JSON; `phase_found: false` with `ambiguous_matches` for a shared number |
| `tests/owner_settle_oracle.rs:527` | `phase uat-passed <phase> --uat-only` | exit 0 or 1 as the verdict, JSON `{phase, passed, uat_files, checks[]}` either way |
| `tests/config_set_roundtrip.rs:449` | `review-lane plan --selected <lanes>` | exit 0, JSON array of lanes |
| `tests/config_set_roundtrip.rs:565` | `config-set <key> <arg> --dry-run` | exit 0, `{dry_run, would_update, key, value}` |
| PATH probes in the six oracle tests | `--version` | exit 1, `Unknown flag: --version`; the probes only check that a binary spawns |

Not sent by this repository, for the next reader: `find-phase` (new `--milestone`;
`ambiguous_matches`, `searched_directories`), `init.quick` (new `--resume`),
`capability list`. `uat.record-result` is not among the 307 verbs.

`config-set` stores a value with a leading dash as given (`-x`, `--foo`), except its
own flags; the refusal in `config_set.rs` is wider than needed on purpose (I-t20-11).

**Slash commands.** `commands/gsd` has 73 files at both tags, 9 changed. Only
`cleanup` (`[--ws <name>]`) and `review` (`[--plans <id,...> | --gaps |
--unexecuted]`) changed their arguments, and this app emits neither. `/gsd-quick`
now refuses a slug it used to strip, but only for `status` and `resume`. The commands
and flags this app emits (`--ws`, `--gaps`, `--role`, `--backlog`, `--advanced`,
`--next`) are all still accepted.

### 6. Agents, worktrees and sessions (261226-t21, commit `888368ee`)

- **Quick task ids (#6530, 89c5c2f92).** Ported: a quick task is its whole directory
  name, so two tasks with one id are told apart.
- No surface: worktree cleanup and dispatch (#6512, #6594, #6596, #6687, #6917, #7147,
  #6049, #6919; the names `.claude/worktrees/agent-*` and `worktree-agent-*` are
  unchanged), agent files (#6921, #6696, #6997, #6206), and sessions (#7314 49fe801cb,
  #6208 5248fdc67; `src/session-store.cts` has no diff).

### 7. Codex

No gsdmm surface: #5992 (comments between a user's `[agents]` settings), #6903
(include paths), #5951 and #5940 (dangling links), #5953 (uninstall). This app reads
only `<config home>/gsd-core/VERSION` there.

### 8. TUI and docs

On screen: `workflow.post_merge_gate` and `keenable_search`, the read-only search keys
of the Global view, `Ambiguous: N directories`, `Discussion draft`, `blocked` in the
Waves pane, and `A` on a shared phase number or an archived workstream file. Docs:
README, `CONFIGURATION.md`, `ARCHITECTURE.md`, `GETTING-STARTED.md`, `OWNER-INBOX.md`.

### No gsdmm surface (I-t22-7)

The rest of the range, from each commit's changed paths.

- **The secret-read guard hook**: #7444, #5518, #6132, #7173, #6650, #6116, #6147,
  #6138, #5779, #5945, #6142, and the tests #7257, #5512, #6202.
- **The installer and other runtimes** (no change to where `VERSION` lies): #6052, #7472,
  #7329, #7312, #6648, #6906, #6747, #7019, #6979, #6523, #5037, #5948, #5950, #5315,
  #6331.
- **Hooks beside this app's own**: #6810, #6816, #7081.
- **Shipped prose, checkers and generated instruction files**: #7473, #7219, #7107,
  #7129, #6884, #7113, #6995, #5178, #6693, #7151, #7150 (two commits).
- **`state` arguments this app does not send**: #7011, #7116.
- **Lint, CI and test plumbing**: #4036 (eight history updates), #5279, #7486, #7307,
  #7264, #5798, #6951, #6991, #7248, #7149, #7298, #7156, #7069, #5182, #7299, #7287,
  #7259, #6059, #7231, #7224, #7217, #7216.
- **Documentation and registries**: #7503, #7482, #7373, #7140, #7433, #7440, #7431,
  #6981, #6957, #7214, #7101.
- **Three release commits** (812198098, c155d2a20, 81daea9ee: version bumps and the
  CHANGELOG) carry no number.

### Decisions (INFERRED, none made by a human)

- **I-t22-1.** Only the keyword fallback needs #7130, matched on the whole status. No
  verify command is offered for a phase that has not run.
- **I-t22-2.** The rule table is unchanged. An ambiguous number is discussed, as
  `init.manager` recommends, not parked.
- **I-t22-3.** Acknowledge sends the directory name only where the number is shared.
  Yes is refused when the value differs from the one the popup showed.
- **I-t22-4.** The settle pins and code are unchanged.
- **I-t22-5.** The audit table above; no invocation or command needed a fix.
- **I-t22-6.** No gsd-tools-backed test needed a changed assertion for 1.26.0.
- **I-t22-7.** No change of the range was left between the two sibling tasks except the
  draft gate and the workstream label.
- **I-t22-8.** An undecided discussion parks the driver, also where `init.manager` would
  discuss: the draft waits for a person's decision.
- **I-t22-9.** An archived label may hold one slash, after the group's own workstream.
- **261226-t20:** I-t20-1 (`post_merge_gate` is an enum of two values), I-t20-2
  (`keenable_search` is a secret slot; first-segment rule), I-t20-3 (baseline and record
  move together), I-t20-4 to I-t20-6 and I-t20-12 (above), I-t20-7 (the child gets the
  loaded file's home as `GSD_HOME`), I-t20-8 (the budget stays 3 s although gsd-core
  waits up to 30 s for its lock), I-t20-9 (`context_profile` keeps its row and shows
  gsd-core's refusal), I-t20-10 (the no-surface list of block 2), I-t20-11 (values with a
  leading dash stay refused).
- **261226-t21:** I-t21-1 and I-t21-2 (ambiguous live and archived directories), I-t21-3
  (`blocked` in the Waves pane), I-t21-4 (one leading-keyword rule), I-t21-5 and I-t21-6
  (Progress sections and phase counting), I-t21-7 (no percentage), I-t21-8 (carried
  findings), I-t21-9 (quick task names), I-t21-10 (an unknown ledger word counts as
  open), I-t21-11 (where the notices are drawn), I-t21-12 (links of a CONTEXT document),
  I-t21-13 (`**Resolved:** v1.2` is no closure heading).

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
(`REF=v1.27.0`, `PREV=v1.26.0`). If `GSD_CORE_SYNCED_COMMIT` already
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
`src/state_reader/config_set.rs`.
**Re-check the Global writer:** `config-save-defaults` still skips exactly the nine
search keys and refuses the same patches (`tests/config_set_roundtrip.rs`).
**Done for v1.26.0 (quick tasks 261226-t20 and 261226-t22).** The trio moved to
`1.26.0` / `v1.26.0` / `1.26.0` (`ef02a012`). `src/secrets.cts` went from three to
nine keys and is matched by the first path segment. The `config-set` replica stays.
gsd-core has a writer for `defaults.json` now, so `config_write.rs` is retired and
that question is closed. `context` stays pass-through: `docs/CONFIGURATION.md:218`
still documents a free string, `src/config.cts:1752-1753` still enforces `dev`,
`research` and `review`.
**Left to release:** `./scripts/pre-tag-check.sh --container vX.Y.Z` certifies the
1.26.0 oracle pin.

**5.** **Retro-measure `since` for the 72 rows that have none**, using step 5's
command, if a reader ever needs the full history rather than the delta.
Still open: v1.26.0 does not resolve it (the two new rows carry a measured
`since`).

**6.** **Consider the label rename** described under "Known inconsistency" — as its
own change, never folded into a sync. Still open: v1.26.0 does not resolve
it.

**11.** **Per-session handoffs on the dashboard (deferred at 261130-mh5).**
The finished part is in the archive.
**What remains.** A future sync re-checks whether `/gsd-resume-work` gains an
argument that resumes another session's session or claimed handoff; until then
the rows keep the reason. **Owner:** the next sync, as a re-check only.
**Re-checked at v1.26.0 (quick task 261226-t22):** no argument change.
`hooks/gsd-resume-hook.js` changed only for #7314, and `src/session-store.cts` has no
diff, so no path reaches another session's session or claimed handoff. The rows keep
their reasons. The v1.25.0 re-check, which describes the hook, is in the archive.

**12.** **`uat.record-result` (#6390), a re-check only.** **Owner:** the next sync.
Check whether gsd-core ships it (its manifest, `docs/CLI-SURFACE-MANIFEST.json`).
It is not in v1.26.0 (307 declared verbs), so settle keeps launching a verify-work session with a
plain-language instruction (39 D-07). If it ships, settle moves to it and
gsd-core's own recorder replaces the LLM route.

**13.** **The #6684 notice sentence (I-fpz-3), a re-check only.** **Owner:** Phase 39
UAT. Exercise one settle launch under gsd-core 1.26.0 and check that the
launched agent still applies the instruction after verify-work prints `Extra
text after the phase argument was ignored.`, i.e. that
`owner_settle::PARSE_NOTICE_SENTENCE` keeps launched agents applying it. If
it does not, strengthen the sentence or shorten the instruction (the parse
keeps only the first token, so the instruction cannot move ahead of the notice).

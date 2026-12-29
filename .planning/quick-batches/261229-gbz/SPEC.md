# Planted-file check: a notice, not a stop

Shared specification of batch 261229-gbz. Read it before planning or executing an item.

## Decision (owner)

The planted-file check never stops a push or a landing and never needs `--ack-planted`. New
files in a project are expected. Findings are listed, logged and recorded; the work goes on.
The credential scan and the destination check stay as strict as they are.

## What holds for git (established with git 2.53 on a repository with planted config, hooks and filters)

- `ls-remote` and `fetch` from such a repository, and `rev-parse`, `rev-list`,
  `diff --name-status` of two commits in it, start nothing the repository names.
- `status` does (clean filters, fsmonitor).
- The one gap for fetch and object reads is a lazy fetch (partial clone with a missing object) by
  git older than 2.45, which runs `core.sshCommand` of that repository. With
  `GIT_ALLOW_PROTOCOL=` (empty) on that side nothing runs, also with `GIT_NO_LAZY_FETCH=0`.

## Safety rule (ranks above everything else here)

Before a stop goes away, every git command that afterwards touches a clone or checkout an agent
wrote must be proved, by a test with a marker file, to start nothing named there. Each such test
has a control in the same test that shows the plant works (for example a plain `git status`
there writes the marker). A command that cannot be made safe without a stop keeps that one stop,
and the SUMMARY says so plainly.

## Item 261229-gc0: git in and against agent-written repositories

Files: `src/launcher/push.rs` (the git helpers and `push_tip` / `checkout_tip` / `fetch_tip`; not
the gate in `push_run_with`, which is gc1's), `src/oneoff/removal.rs` (only to keep its own
git call path), `src/state_reader/git_host_dir.rs` if needed, `tests/spawn_seam_guard.rs` if the
guard asks for it, and tests (a new integration test file or unit tests in `push.rs`).

- `git_in_clone` takes the repository's settings from the program's own folder
  (`HostGitDir::for_project`, as reads of a project do), so the clone's `config`,
  `config.worktree`, `hooks/` are never read by a command run in it. It also sets
  `GIT_ALLOW_PROTOCOL` to empty, overriding the launcher's list, keeps `AGENT_CLONE_ENV`, and
  passes `-c diff.ignoreSubmodules=all -c submodule.recurse=false` (or what the marker tests show
  is needed) so that no git starts inside a submodule or nested repository of the clone.
  No folder means git is not run.
- A clone whose git data is not its own is not read or written by the host: `.git` must be a real
  directory, without `commondir`, and `HEAD`, `index`, `packed-refs`, `refs/**`, `logs/**` and
  the object directories must not be links. This is the one check that still fails a git call; it
  is about where a host command would write, not about new files. Hooks and ordinary new files
  or nested repositories never fail it.
- `removal.rs` pins `--git-dir` and works on moved worktrees, and it runs git only after its own
  planted-file check found nothing. It keeps a call of its own (plain config of the clone, plus
  the empty `GIT_ALLOW_PROTOCOL`), named so that nobody else picks it up.
- A helper for `--upload-pack=GIT_ALLOW_PROTOCOL= git-upload-pack`, used by every `ls-remote` and
  `fetch` whose source is an agent-written repository. In `push_tip` both `checkout_tip`
  (`ls-remote`) and `fetch_tip` use it when `may_complete_itself` is false. gc2 uses the helper
  for its fetches.
- Marker tests cover, in a clone with planted hooks, `core.fsmonitor`, `core.sshCommand`,
  `core.pager`, clean/smudge/process filters with `.git/info/attributes`, a merge driver, diff
  textconv and external, `log.showSignature` with `gpg.program`, `commit.gpgSign`,
  `merge.verifySignatures`, an `include.path`, a submodule and a nested repository with their own
  filters, every subcommand the program runs in a clone (`status`, `merge`, `switch`,
  `checkout`, `log`, `diff`, `rev-list`, `rev-parse`, `for-each-ref`, `ls-files`, `update-ref`,
  `cat-file`, `merge-base`, `symbolic-ref`), and `ls-remote`/`fetch` from it, including a partial
  clone with a missing object under `GIT_NO_LAZY_FETCH=0`.

## Item 261229-gc1: driver runs

Files: `src/launcher/push.rs` (gate in `push_run_with` and what only served it), `src/launcher/run.rs`,
`src/launcher/push/planted/across_runs.rs`, `src/oneoff/hooks.rs`, `src/cli.rs`,
`src/driver_cli.rs`, `src/driver_templates/assets/LOG.md`, `tests/launcher_push.rs`,
`tests/launcher_e2e.rs`, other driver tests. Not `tests/oneoff_e2e.rs` and not the other
`src/oneoff/` files.

1. Push (`push_run_with`): git-relevant findings are listed and logged, and the push goes on. No
   refusal, no park, no `planted_git_config` for new pushes. `scan-truncated` and
   `scan-incomplete` do not stop it either. A run that an older version parked with
   `planted_git_config` is pushed by a plain `driver push` and gets its status back.
2. The checkout side gets no protocol (`may_complete_itself: false`) when the run has
   git-relevant findings, when the project's record has open entries, or when that record cannot
   be read.
3. Launch (`run.rs`): an open entry of an earlier run makes nothing wait, so that message goes. A
   record that cannot be read or written is a warning and the launch goes on; the run still gets
   a baseline where one can be written.
4. Across runs: a finding is listed by the run that made it, not again by each later run. So a
   run's baseline is the checkout as it is at its launch. The record of open entries stays for one
   use, `src/oneoff/hooks.rs`: a git hook (or configured hook) that a driver run left behind does
   not run at a landing (the landing goes on and names it) until the owner accepts it. A record
   that could not be read or written means such hooks are unproved, so they do not run; a record
   whose folder cannot be written counts as that.
5. `--ack-planted` stays valid and optional: it accepts what is open, for point 4 only. A failure
   to save it is a warning, the push goes on. Help text and messages never tell the user to pass
   it in order to push. The message that names a skipped hook says how to accept it
   (`gsd-meta-manager driver push <alias> <run-id> --ack-planted`, for a finished driver run of
   the project; it counts for one-off runs started afterwards).
6. The Driver tab keeps `PLANTED <n>` as a notice. Code and tests that only served the stop are
   removed; no dead paths.

Required tests (each red first against the old behavior or without the protection):
- A driver push with a planted hook, `core.fsmonitor`, `core.sshCommand`, a clean filter and a
  new nested repository sends the commits, does not park, lists the findings, and a marker file
  proves none of them ran; a control in the same test shows the plant works.
- A partial clone with a missing object and planted `core.sshCommand`, `GIT_NO_LAZY_FETCH=0`
  set: nothing runs, the push fails with a clear message.
- A run parked by the old version is pushed without the flag.
- A second run after one with findings neither waits nor lists them again.
- A hook a driver run left behind does not run at a landing; after `--ack-planted` it does.
- An unwritable record: the launch goes on with a warning.
- A credential in the commits still stops the push when there are findings.

## Item 261229-gc2: one-off runs

Files: `src/oneoff/land.rs`, `launch.rs`, `resolve.rs`, `recycle.rs`, `removal.rs` (texts only),
`testing.rs`, `tests/oneoff_e2e.rs`. Not `src/launcher/push.rs`, not `src/oneoff/hooks.rs`.

- `settle_work`, `track_branch`'s callers, merge, push, preserving an orphan's commits and the
  resolver's result no longer refuse or leave a clone unread because of findings. Findings go into
  the message and the record as a note.
- A finished run that an older version left unread (the note ending as `UNREAD_FOR_PLANTED` did)
  is read by the next scan. `with_planted`, `unread_for_planted`, `MergeFacts::planted` and what
  else only served the refusal go away.
- Every fetch whose source is a run clone or a land clone uses the `--upload-pack` helper of gc0
  (`track_branch`, the landing fetch in `land.rs`, both fetches in `resolve.rs`).
- Every git call in an agent-written clone goes through `git_in_clone`. Check each one. The
  resolver's `status` in the land clone also passes `--ignore-submodules=all`.
- The run clone's planted baseline is taken before a resume merge can start a resolver session,
  so that whatever a session wrote counts as a finding for the automatic removal.
- `removal.rs` stays careful: it keeps a clone it cannot check (`recycle.rs`'s orphan removal
  included, after its commits are preserved). That is housekeeping, not a stop, and its text does
  not ask for an acknowledgment.

Required tests: for a one-off with a planted hook, `core.fsmonitor`, `core.sshCommand`, a clean
filter and a new nested repository, settle, merge, push and the resolver path all go through, list
the findings, and a marker file proves none ran (with a control showing the plant works). An
unread one-off of the old version is read by the scan.

## Item 261229-gc3: documentation

`docs/DRIVER-SANDBOX.md` (Planted-file guard, Large checkouts, residual risks),
`docs/CONFIGURATION.md`, `README.md`, `docs/ARCHITECTURE.md` where it speaks of the check, and
module docs or comments that still describe a stop (for example `planted.rs`, `planted/plain.rs`,
`launcher/sandbox.rs`). The residual risks say plainly that a config or hook an agent left behind
runs when the user runs git there himself, and whatever the code shows still holds after gc0-gc2
(see their SUMMARY files), for example that a landing runs the checkout's own git configuration
as the user's merge would, and that a driver push sends what git finds in the checkout.

## Writing rules (every item)

- The repository is public and the owner reads the commits. Code, comments, tests, docs, planning
  files and commit messages say what holds now and why. No history, no description of how an
  earlier version could be attacked, no names of private projects, no local home paths.
  Threat-model blocks in plans name the protection in neutral terms.
- US spelling. Simple, plain wording in messages shown to the user.
- Targeted tests only (`cargo test --lib <filter>`, `cargo test --test <file>`), through `heavy`
  (in the background when it may wait); counts from raw output (`rtk bypass`). The full suite
  runs once after the whole batch, not per item.
- Commits end with these trailers:
  `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`
  `Claude-Session: https://claude.ai/code/session_017Bewm6FeSkiFV14jQGJXXb`
- Never push, tag, bump the version or rewrite history.

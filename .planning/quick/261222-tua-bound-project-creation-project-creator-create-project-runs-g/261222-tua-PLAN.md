---
quick_id: 261222-tua
mode: quick-batch
phase: quick-261222-tua
plan: 01
type: execute
wave: 1
depends_on: []
files_modified:
  - src/project_creator.rs
  - src/bounded_output.rs
  - src/ui/screens/create_project.rs
  - src/app.rs
  - tests/spawn_seam_guard.rs
  - Cargo.toml
  - Cargo.lock
  - docs/CONFIGURATION.md
  - .planning/codebase/CONCERNS.md
  - .planning/codebase/STACK.md
autonomous: true
requirements: [TUA-LIMIT, TUA-TREE, TUA-ERROR, TUA-TESTS]

must_haves:
  truths:
    - "`git init` ends after at most 30 s and each creation hook after at most 120 s, so `q` never waits longer for a project creation than the sum of these limits"
    - "When a limit passes, the command and everything it started are killed: background children, children in a process group or session of their own, and on Windows every process of the command's job"
    - "The user sees on the dashboard which step failed, why, and which command it was; a failed creation is never silent"
    - "A hook that ends in time but leaves a background process running succeeds at once, and that process is left alone, as before"
  artifacts:
    - path: "src/project_creator.rs"
      provides: "the limited run of `git init` and the hooks, the kill of the whole tree per platform, and the tests"
      contains: "HOOK_LIMIT"
    - path: "src/bounded_output.rs"
      provides: "the wait with a deadline, shared by the bounded reads and project creation"
    - path: "Cargo.toml"
      provides: "windows-sys (Job Objects) for Windows only"
      contains: "Win32_System_JobObjects"
    - path: "docs/CONFIGURATION.md"
      provides: "the hook time limit and what happens to background processes"
  key_links:
    - from: "src/project_creator.rs"
      to: "src/bounded_output.rs"
      via: "the shared wait with a deadline"
    - from: "src/project_creator.rs"
      to: "src/driver/kill.rs"
      via: "signal_group, the one place that signals a process group"
    - from: "src/ui/screens/create_project.rs"
      to: "src/app.rs"
      via: "Action::CreateProjectResult carries the full error chain to the status line"
---

<objective>
Project creation (`project_creator::create_project`) gets time limits. When a step runs out of
time, its whole process tree is killed and the user reads why on the dashboard.

Purpose: `create_project` runs on tokio's blocking pool and `q` waits for that pool, so a hanging
hook or `git init` keeps the app from ending, today without any limit.
Output: a limited run on Linux, macOS and Windows, a visible error, tests with hanging hooks.

Sources (item 261222-tua): TUA-LIMIT time limit for `git init` and hooks; TUA-TREE kill the whole
child process tree; TUA-ERROR show a clear error; TUA-TESTS a hanging hook, also one that leaves a
grandchild behind.
</objective>

<execution_context>
@~/.claude/gsd-core/workflows/execute-plan.md
@~/.claude/gsd-core/templates/summary.md
</execution_context>

<executor_constraints>
- Run unattended. Mark decisions you infer as inferred in the SUMMARY.
- The machine is busy: prefix builds with `nice`, `cargo -j 6` at most. Run only the tests named
  here; the coordinator runs the full suite and the clippy of all cross targets at the end.
- An `rtk` hook filters command output. Use `rtk bypass <cmd>` whenever a check depends on raw output.
- Never skip or weaken a test. No crate version bump, tag, push or publish.
- Real-app checks only in a private tmux server (`tmux -L <own name>`) with a scratch `--config` and
  scratch HOME and XDG directories. Never touch running gsd-meta-manager processes, the user's real
  config or `~/.cargo/bin`.
- US spelling. Path-scoped conventional commits (never `git add -A`), one per task, each ending with:
  Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_016vUsZpWABXBteWvLgfNFkd
</executor_constraints>

<context>
@./CLAUDE.md
@.planning/STATE.md
@src/project_creator.rs
@src/bounded_output.rs
@src/driver/kill.rs
</context>

<facts>
Checked in the code on `e1145cae`:

- `bounded_output::finish` kills only the direct child and reads stdout through a pipe. A background
  process that inherits the pipe makes a command that ended well look like a timeout
  (`tests/bounded_output.rs`, `a_leftover_process_holding_stdout_cannot_stall_the_caller`). So
  project creation must not use a pipe. Its output goes nowhere today and stays that way.
- `bounded_output.rs` must not build commands or set a process group: it is not on the spawn
  allowlist (`tests/spawn_seam_guard.rs`). `project_creator.rs` is on it.
- The repo kills trees with `process_group(0)` and `driver::kill::signal_group` (`pub(crate)`, Unix
  only, refuses group 0). There is nothing for Windows.
- A group alone does not cover the whole tree. Measured: under `dash -c 'timeout 1 …; :'`,
  `timeout` leads a group of its own, and `setsid` children do too. Both can be found by their
  parent links as long as the hook's shell is alive, that is, before the kill.
- The create screen closes at once. `Action::CreateProjectResult` writes a failure into
  `ctx.error_message`, but only the footers of the create and add screens draw that field, and the
  `n` key clears it. So today nobody ever sees why a creation failed. The sent text is also only
  the outermost sentence ("Pre-create hook failed"), without the cause.
- The dashboard and the project view draw `ctx.status_message` (escaped where it is drawn) for 3 s.
  `OWNER_ACK_STATUS_EXTRA` in `src/app.rs` is the existing way to keep a line for 12 s.
- On Windows `sh` is Git Bash (MSYS). Its `exec` replaces a process by a new one and ends the old
  one, so parent links break and `taskkill /T` misses such children. A Job Object does not.
- `windows-sys` 0.61.2 is already compiled for the Windows target (tokio, mio, notify, tempfile).
  Its features `Win32_Foundation`, `Win32_Security` and `Win32_System_JobObjects` give
  `CreateJobObjectW`, `AssignProcessToJobObject` and `TerminateJobObject`; `HANDLE` is the same type
  as std's `RawHandle`.
</facts>

<decisions>
Inferred; name them in the SUMMARY.

- Limits: 30 s for `git init`, 120 s for each hook (the limit the diff export has). No setting for
  them. Longer work belongs in the background of the hook (`command &`), which the docs will say.
- On expiry the kill is immediate, as in `bounded_output`, without a grace period.
- A process that made its own session and whose parent has already ended (a real daemon) cannot be
  found on Unix. It keeps running and holds nothing up. The docs and the code comment say so.
- A hook now leads its own process group. Ctrl-C in the terminal after `q` therefore ends the app
  but no longer reaches the hook, and the limit ends with the app.
- Hook stdin becomes `/dev/null`. Until now a hook could take keys from the app, and a hook in its
  own group that reads the terminal would be stopped by the kernel.
- Windows uses a Job Object. This brings the first `unsafe` code into the crate (three calls); there
  is no safe way in std, and the crates that wrap it are new dependencies.
</decisions>

<tasks>

<task type="tracer" tdd="true">
  <name>Task 1: A hanging hook is killed at its limit, with everything it started</name>
  <files>src/bounded_output.rs, src/project_creator.rs, tests/spawn_seam_guard.rs</files>
  <behavior>
    All in the test module of `src/project_creator.rs`, `#[cfg(unix)]`. Each test makes a FIFO with
    `mkfifo` and opens it for reading with NONBLOCK before the hook runs. The hook opens it with
    `exec 3>'…'`, so everything it starts holds it. End of file on the FIFO then proves that every
    process of the tree is gone, on Linux and macOS, without pids and without `/proc`.
    - Test 1: a pre-create hook that writes a marker from a background child
      (`(echo grandchild >&3; exec sleep 600) &`) and then hangs in `sleep 600` itself. The call
      returns an error, the marker was written, the FIFO reaches end of file, the project directory
      does not exist. The error, printed with its whole chain, is
      `Pre-create hook failed: still running after N s, so it was stopped: <hook>`, N being the limit.
    - Test 2 (Linux only, macOS has no `setsid`): the same with a child in a session of its own that
      the hook waits for (`setsid sh -c 'echo own session >&3; exec sleep 600'; :`).
    - Test 3: a post-create hook that starts `sleep 120 &`, writes its pid to fd 3 and ends. The
      call returns Ok (so nobody waited for the background process), a read of the FIFO then says
      "would block" and not end of file (so it is alive). The test kills it by the pid.
    - Test 4: a hook that exits with 3 gives an error whose chain contains `exit status: 3` and the
      hook, and does not claim a timeout.
    - Test 5: the pure function that reads `ps` output, on an inline table: it returns the groups of
      the root and of its descendants at any depth and in any line order, and of nobody else;
      lines that do not parse are ignored.
    On a busy machine the shell may not even start within a second. So Tests 1 and 2 repeat the run
    with limits of 1, 4, 16 and 64 s until the marker was written, and judge that run. Waiting for
    end of file polls with a deadline of 30 s.
  </behavior>
  <action>
    In `src/bounded_output.rs`, take the polling loop out of `finish` into a `pub(crate)` function
    that gets a child and a deadline and answers with the exit status, or with none when the child
    is still running at the deadline. It never kills. `finish` uses it and behaves as before
    (TUA-LIMIT).

    In `src/project_creator.rs`, add the constants `GIT_LIMIT` (30 s) and `HOOK_LIMIT` (120 s), each
    with one line that gives the reason. Move the body of `create_project` into a private function
    that also takes the hook limit; `create_project` keeps its signature and calls it with
    `HOOK_LIMIT`. Tests call the private one. `execute_hook` keeps its name, takes the limit and
    becomes private; nothing outside the file uses it.

    Add one function that runs a command for at most a given time. Both `git init` and the hooks go
    through it. It sets stdin, stdout and stderr to null, starts the command as the root of a tree,
    and waits with the shared function. When the command ends in time, it returns the status and
    touches nothing else. When time is up or the wait fails, it kills the tree, then the child
    itself, and waits up to 5 s more for the child to be gone, also through the shared function,
    because a process stuck in the kernel does not die and an unlimited wait would bring the bug
    back. The error is `still running after N s, so it was stopped`, or, when the child is still
    there after the 5 s, `still running after N s and could not be stopped`. Log one warning with
    the limit and without the hook text, which may hold secrets.

    The tree is a small type with a start and a kill, one version per platform (TUA-TREE). Unix:
    start puts the command in a process group of its own. Kill first runs
    `ps -A -o pid=,ppid=,pgid=` through `bounded_output::stdout_within` with a limit of 5 s, collects
    the groups of the child and all its descendants with the pure function of Test 5, takes out the
    app's own group (`rustix::process::getpgrp`), and sends KILL to each group through
    `driver::kill::signal_group`. The `ps` run comes before the first signal, because the parent
    links are gone afterwards. Without a usable `ps` answer the child's own group is still killed.
    The comment names what this cannot find (see decisions). Windows: in this task only the child
    itself is killed; Task 3 completes it.

    Errors: name the failed step first and the hook text last, because the status line cuts at the
    right edge. For `git init` that is `git init failed: …`. A command that ended badly shows the
    standard text of its exit status instead of an `Option`. Correct the doc comments, and add `ps`
    to the reason of the `src/project_creator.rs` entry in `tests/spawn_seam_guard.rs`.

    Work test first. Then prove that the tree tests test the tree: with the group kill taken out for
    a moment, so that only the child is killed, Test 1 must fail; with the `ps` part taken out, Test 2
    must fail. Kill what these two runs leave behind and report both results in the SUMMARY.
  </action>
  <verify>
    <automated>nice cargo test -j 6 --lib project_creator && nice cargo test -j 6 --test bounded_output --test spawn_seam_guard --test async_blocking_guard</automated>
    <automated>test "$(sed '/^#\[cfg(test)\]/,$d' src/project_creator.rs | grep -cE '\.(status|output)\(\)')" -eq 0 # [HEAD=2 EXPECT==0 @e1145cae]</automated>
  </verify>
  <done>Both kinds of hanging hook return the stated error at the limit and no process of them is
  left; a hook that ends keeps its background process; `git init` runs under its own limit through
  the same function; the two mutation runs failed as described.</done>
</task>

<task type="auto" tdd="true">
  <name>Task 2: The dashboard shows why a creation failed</name>
  <files>src/ui/screens/create_project.rs, src/app.rs, docs/CONFIGURATION.md</files>
  <behavior>
    - Test 1 (`src/ui/screens/create_project.rs`, `#[cfg(unix)]`, tokio test, event channel set as in
      `ack_confirm.rs`): with the pre-create hook `exit 3`, confirming sends an
      `Action::CreateProjectResult` without success whose error contains `Pre-create hook failed`,
      `exit status: 3` and the hook.
    - Test 2 (`src/app.rs`): after a failed `CreateProjectResult`, `render_top_screen` shows
      `Could not create "demo": ` and the error. The line is still there after a tick that comes 3 s
      later than the message (set the stamp back, do not sleep), and text the user was typing in the
      meantime is unchanged.
  </behavior>
  <action>
    Send the error with its whole chain (`{:#}`) from the create screen (TUA-ERROR). In the failure
    branch of `Action::CreateProjectResult`, put `Could not create "<alias>": <error>` on the status
    line instead of in `ctx.error_message`, and keep it for the longer time that an acknowledge
    outcome gets. Give `OWNER_ACK_STATUS_EXTRA` a name and a comment that fit both uses, and share
    the few lines that compute the stamp.

    A creation can now end up to minutes after the screen closed. Remove the two places in this
    handler that clear `ctx.input_buffer`: the create screen emptied it when it asked for
    confirmation, and by now it holds what the user types elsewhere.

    In `docs/CONFIGURATION.md`, correct the `hooks.pre_create` and `hooks.post_create` rows and the
    paragraph under the table: a hook gets no input and its output is dropped; it has 120 s and is
    then killed with everything it started, and the project is not registered; a process that a
    finished hook leaves in the background keeps running, so longer work can go there; a process
    that fully detached itself is not found on Linux and macOS.
  </action>
  <verify>
    <automated>nice cargo test -j 6 --lib create_project && nice cargo test -j 6 --test ui_thread_blocking_guard</automated>
    <automated>grep -c "120 s" docs/CONFIGURATION.md # [HEAD=0 EXPECT>=1 @e1145cae]</automated>
  </verify>
  <done>A failed creation is readable on the dashboard for 12 s with step, reason and command, does
  not eat typed text, and the docs state the limit. The names of both new tests contain
  `create_project`, so the filter above runs them; the test count in the output proves it.</done>
</task>

<task type="auto">
  <name>Task 3: Windows kills the whole tree through a Job Object</name>
  <files>Cargo.toml, Cargo.lock, src/project_creator.rs, .planning/codebase/CONCERNS.md, .planning/codebase/STACK.md</files>
  <action>
    Add `windows-sys` 0.61 for `cfg(windows)` only, with the features `Win32_Foundation`,
    `Win32_Security` and `Win32_System_JobObjects`. The comment in the style of the file says why it
    is there, that parent links are not enough with Git Bash, and that it adds no package. Update
    `Cargo.lock` offline; the only change may be the new entry in this crate's own dependency list.

    Complete the Windows version of the tree in `src/project_creator.rs` (TUA-TREE). Start creates
    an unnamed job and holds it in an `OwnedHandle`, so it is closed on every path; a failure is
    returned before anything runs. It then starts the command and assigns it to the job right away.
    When the assignment fails, which is also what happens when the command has already ended, log a
    warning and go on: the child itself is still killed at the limit. Kill ends the job with exit
    code 1. Do not set the limit that kills a job when it is closed, because the background process
    of a finished hook must live on. Each `unsafe` block holds one call and has a `SAFETY` comment.
    The type's comment names the gap that remains: what the command starts in the moment between its
    own start and the assignment is not in the job.

    `.planning/codebase/CONCERNS.md` says that the crate has no real `unsafe` code and recommends to
    forbid it. Correct both statements: the three calls and their file are the exception, `deny`
    with an allowance there is what is possible. Add `windows-sys` to `.planning/codebase/STACK.md`
    with its purpose.
  </action>
  <verify>
    <automated>rtk bypass nice cargo clippy -j 6 --locked --target x86_64-pc-windows-gnu --lib --bins -- -D warnings && nice cargo test -j 6 --lib project_creator</automated>
    <automated>grep -c "Win32_System_JobObjects" Cargo.toml # [HEAD=0 EXPECT==1 @e1145cae]</automated>
    <automated>base=$(git merge-base HEAD master) && changes=$(git diff "$base" -- Cargo.lock) && ! grep -qE '^[-+](name|version|checksum) ' <<<"$changes" # no package added, removed or changed</automated>
    <automated>awk '/^name = "gsd-meta-manager"/,/^$/' Cargo.lock | grep -c '"windows-sys 0.61' # [HEAD=0 EXPECT==1 @e1145cae]</automated>
  </verify>
  <done>The Windows build passes clippy and the job covers start, limit and kill. The lock file has
  no new package. The SUMMARY says plainly that the Windows code was compiled and reviewed but never
  run, because there is no Windows or wine here and the target cannot be linked.</done>
</task>

</tasks>

<threat_model>
## Trust Boundaries

| Boundary | Description |
|----------|-------------|
| user's config to shell | a hook is trusted shell code of the user; it may hang, fork or detach |
| `ps` output to signals | process numbers read from a tool decide which groups are killed |

## STRIDE Threat Register

| Threat ID | Category | Component | Severity | Disposition | Mitigation Plan |
|-----------|----------|-----------|----------|-------------|-----------------|
| T-tua-01 | D | `create_project`, `q` | medium | mitigate | limits for every step, a limited wait after the kill, no pipe that a leftover process could hold (Task 1) |
| T-tua-02 | D | kill of the tree | high | mitigate | only the child's group and groups of its descendants; the child is not reaped yet, so its number cannot be reused; the app's own group is taken out; `signal_group` refuses 0 (Task 1) |
| T-tua-03 | I | log file | low | mitigate | the warning carries the limit, never the hook text (Task 1) |
| T-tua-04 | T | status line | low | mitigate | hook text and alias are escaped where the status line is drawn, as every status text is (Task 2) |
| T-tua-05 | D | detached process, Ctrl-C after `q` | low | accept | a real daemon cannot be found and holds nothing up; after Ctrl-C the hook runs on without the app; both are written down |
| T-tua-06 | E | `unsafe` calls on Windows | low | mitigate | three calls, one per block, handle owned by `OwnedHandle`, null and error results checked (Task 3) |
| T-tua-SC | T | `windows-sys` | high | mitigate | Microsoft's crate, already in the lock file and compiled for this target; the lock check of Task 3 proves that nothing new is fetched, so no approval is needed |
</threat_model>

<verification>
After the three tasks, once, with the debug binary in a private tmux server and scratch HOME, XDG
directories and `--config`, with `preferences.hooks.pre_create` set to `sleep 7321 & sleep 7321`:

1. Create a project with `n` and wait. After about 120 s the dashboard shows
   `Could not create …: Pre-create hook failed: still running after 120 s, so it was stopped`, and
   `rtk bypass pgrep -f 'sleep 7321'` finds nothing.
2. Create it again and press `q` at once. The process ends by itself after about 120 s with code 0,
   and again no `sleep 7321` is left.

Put the measured times into the SUMMARY. End with a clean `git status`.
</verification>

<success_criteria>
- No step of a project creation runs without a limit, and `q` waits at most for these limits.
- At the limit nothing of the command is left on Linux and macOS except a fully detached daemon; on
  Windows the job is ended.
- The reason is on the dashboard.
- Hanging hooks, with a background grandchild and with a child in its own session, are covered by
  tests that fail without the respective part of the kill.
</success_criteria>

<output>
Create `.planning/quick/261222-tua-bound-project-creation-project-creator-create-project-runs-g/261222-tua-SUMMARY.md`.
List under open items: everything else that reports through `ctx.error_message` while the dashboard or
the project view is open (for example refusals of the Driver tab in `src/app.rs`) is not drawn there
either. This plan fixes project creation only.
</output>

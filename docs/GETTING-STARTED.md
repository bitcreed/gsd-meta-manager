<!-- generated-by: gsd-doc-writer -->
# Getting Started

This guide walks a new user from a fresh checkout to a running `gsd-meta-manager`
TUI with at least one registered GSD project. For the full configuration surface
see [CONFIGURATION.md](CONFIGURATION.md); for system internals see
[ARCHITECTURE.md](ARCHITECTURE.md).

## Prerequisites

| Requirement | Version | Notes |
|-------------|---------|-------|
| Rust toolchain | `>=1.89` (stable) | Required to build the binary. Includes `cargo`. Install via [rustup](https://rustup.rs). The crate declares `rust-version = "1.89"`, which is the highest `rust-version` across the locked dependency graph (1.89.0, set by `uuid`). `resolver = "3"` keeps `cargo update` at versions that fit it, and CI's `msrv` job compiles on it before publishing. |
| (Linux only) A C compiler | any | The Linux-only TLS egress dependency (`rustls` with the `aws-lc-rs` provider) builds AWS-LC from C/asm sources. macOS and Windows builds need no C compiler. |
| Git | any recent; 2.27 or newer to land a one-off run in the checked-out branch | Needed to clone the repository. The Git tab, the driver and the one-off runs start it too. |
| A terminal | any | crossterm targets Linux, macOS, and Windows. A truecolor terminal is recommended for the dashboard colors. |
| (Optional) `tmux` or `herdr` | any | Required only for focusing an existing Claude session, or opening a launched one, inside the multiplexer you are running in. |
| (Optional) An editor on `$PATH` | — | Required only for opening files from the TUI. Fallback chain is `$VISUAL` → `$EDITOR` → `vi`. |
| (Optional) A gsd-core install | see the README's **GSD compatibility** note | Not needed to read status: the dashboard reads `.planning/` files directly. When one is installed (project-local `.claude/gsd-core` / `.codex/gsd-core`, or global `${CLAUDE_CONFIG_DIR:-~/.claude}/gsd-core` / `${CODEX_HOME:-~/.codex}/gsd-core`), its `VERSION` is only read and compared with the version this build is synced to. |
| (Optional) A terminal emulator on `$PATH` | — | Required only for launching new Claude sessions from the TUI. Probed in order: `$TERMINAL` → `kitty` → `alacritty` → `gnome-terminal` → `xterm`. |

The produced binary is statically linked against the Rust standard library and
has no runtime dependencies beyond a working terminal.

## Installation

### 1. Clone the repository

```bash
git clone git@github.com:bitcreed/gsd-meta-manager.git
cd gsd-meta-manager
```

(Use the HTTPS URL `https://github.com/bitcreed/gsd-meta-manager.git` if you do
not have SSH configured.)

### 2. Install the binary

The most ergonomic install is `cargo install` from the working tree, which
places `gsd-meta-manager` on your `$PATH` (typically `~/.cargo/bin/`):

```bash
cargo install --path .
```

Alternatively, build a release binary without installing it:

```bash
cargo build --release
# binary at target/release/gsd-meta-manager
```

Both routes produce the same artifact. Debug builds (`cargo build`) work too
but the release profile is noticeably snappier for the render tick.

## First run

### 1. Launch the TUI

With nothing registered yet, launch the binary directly:

```bash
gsd-meta-manager
```

On first launch:

- No config file exists yet — the binary loads an in-memory default config
  rather than erroring.
- The dashboard appears with an empty project list.
- A log file is created under `dirs::data_local_dir() + "gsd-meta-manager/"`
  (typically `~/.local/share/gsd-meta-manager/gsd-meta-manager.log.<date>`).
- Active `claude` sessions whose working directory is a GSD project are
  auto-registered. A GSD project here means its `.planning/` holds
  `STATE.md`, `ROADMAP.md`, `PROJECT.md` or `config.json`; an empty
  `.planning/`, or one holding only gsd-meta-manager's own
  `.planning/meta-manager/`, does not count. Folders under the system temp dir
  are never auto-registered, so test fixtures and scratch checkouts stay out of
  the list; `add` still registers them. Folders inside gsd-meta-manager's own data dir
  (`~/.local/share/gsd-meta-manager/` on Linux), such as the private clones one-off
  runs work in, are never auto-registered either. If you happen to have a Claude session running in a GSD
  project, it will appear immediately; otherwise the list stays empty until
  you register a project manually. A git linked worktree (such as an agent
  worktree under `.claude/worktrees/`) is never registered itself. A session
  running inside one, or in any subdirectory of it, resolves to its main
  worktree, and that main worktree is auto-registered instead when it is a GSD
  project and is not already registered, so many concurrent agent
  sessions of one project yield a single entry. `add` still refuses a linked
  worktree and names the main worktree to register instead, and stale worktree
  entries are pruned from the config on launch.

### 2. Register a GSD project

You can register a project from inside the TUI or via the CLI.

**From the TUI:** press `a`, type an alias (ASCII letters, digits, `.`, `_` and
`-`) and press `Enter`, then type the path to a directory that contains a
`.planning/` subfolder and press `Enter`. The path may start with `~`, and `Tab`
completes it. An entry that is refused stays in the field with the reason below
it; `Esc` cancels.

**From the CLI**, also while the TUI runs in another terminal:

```bash
gsd-meta-manager add /path/to/your/gsd-project
```

The alias defaults to the last path component (`gsd-project` in the example
above). Pass an explicit alias as the second positional argument if you want a
shorter or unambiguous name:

```bash
gsd-meta-manager add /home/me/projects/my-app my-app
```

The first `add` invocation creates the config file at:

```text
$XDG_CONFIG_HOME/gsd-meta-manager/config.json      # Linux (typically ~/.config/...)
~/Library/Application Support/gsd-meta-manager/config.json   # macOS
%APPDATA%\gsd-meta-manager\config.json             # Windows
```

The config file is JSON; see [CONFIGURATION.md](CONFIGURATION.md) for the schema.

### 3. Verify your registration

```bash
gsd-meta-manager list
```

Expected output:

```text
ALIAS                PATH                                               ADDED
------------------------------------------------------------------------------------------
my-app               /home/me/projects/my-app                           2026-05-12T...
```

### 4. Open the dashboard

A running TUI shows the project within about 5 seconds. Otherwise start it:

```bash
gsd-meta-manager
```

To open a registered project directly, pass its alias or path as the optional
launch target (`gsd-meta-manager my-app`). A target cannot be combined with a
subcommand; to open a project whose alias is a subcommand name (for example
`list`), pass its path (`./list`).

You should see your registered project in the dashboard. Useful first
keystrokes:

- `j` / `k` (or `↓` / `↑`) — move the selection down / up
- `Enter` — drill into the project detail view (8 tabs: Roadmap, Phases,
  Backlog, Git, Queue, Sessions, Config, Docs)
- In the detail view, `1`-`8` or `←` / `→` switch tabs; `↓` / `Enter` enter a
  tab from the tab bar, and `↑` on the first row goes back up to it. Inside the
  Sessions and Docs tabs, `←` / `→` switch sub-tabs (Sessions / Agents,
  Files / Milestones) instead of tabs
- `Esc` — go back one level (close a pane, then the tab bar, then the
  dashboard); `q` — go straight back to the dashboard
- `Tab` — switch the terminal to the project's running Claude / Codex session
  (it does not cycle tabs)
- On the Phases tab, `→` or `Enter` focuses the **Waves pane** (see below);
  `←` / `Esc` go back to the phase list
- `/` — filter projects: `Enter` keeps the filter, `Esc` clears it
- `c` — create a new project (name, path, confirm)
- The mouse works too: click a tab, a sub-tab or a row on any tab, double-click
  a row to open it (the same as `Enter`; on a Roadmap milestone band it folds
  or unfolds the band, as does a click on its `▸` / `▾`), and use the wheel over
  a pane to scroll it or move its selection. On the Config tab a click on the
  selected row's value opens it. A Queue double-click does nothing — `Enter`
  there marks the action done. `M` turns the mouse off and on; while it is on,
  use Shift+drag to select text (terminal-dependent)
- `?` — show the help overlay (a key pressed there highlights the rows that list it)
- `q` — quit (on the dashboard)

### Reading the Waves pane

The Phases tab shows the selected phase's name, its stage ladder and a
two-line stage summary. The summary's `Checks` line shows
`(N open, M deferred)` beside `✓Code Review` when gsd-core 1.15's
`NN-REVIEW-DISPOSITION.md` findings ledger is present. When the phase's
verification report is present but not passed, one more `Verify:` line names
its state and what to run next: `/gsd-execute-phase N` for a stale report
(it re-runs the verifier), `/gsd-verify-work N` for `human_needed`,
`/gsd-plan-phase N --gaps` for `gaps_found`, and, for an `unparseable`
VERIFICATION.md, fixing the YAML frontmatter in the report itself. Below the
summary is the **Waves pane**: one row per plan, grouped by
the `wave:` each PLAN.md declares. Every row shows a glyph and a state word —
`✓ done`, `ǁ halted` (the plan's SUMMARY says `status: halted`, a designed
stop that is not an ordinary finish), `► running`, `∆ unmerged` (finished in a
worktree, not merged yet), `! stalled`, `◌ blocked` (waits on a halted plan
upstream through `depends_on`, or its own SUMMARY says `status: blocked`),
`∙ queued`, `◦ planned` (a phase that is not the active one) —
then the plan id, its PLAN.md title and `act/est` tokens. The state comes
from the running-agents scan for the active phase, and from the phase's own
SUMMARY files otherwise; nothing is read from disk while the screen draws.
The title counts halted plans apart from done ones (`plans 3/5 done · 1 halted`),
and a phase's `Executing 2/3` fraction carries `ǁ1` when one of those plans
halted, because a halted plan still counts as summarized.

A yellow line above the ladder says why a phase is not ready to run. The Roadmap
tab shows the same words as the phase's stage:

- `Ambiguous: N directories`: N directories under `.planning/phases/` hold this
  phase's number, so none of them is read. GSD refuses the number too, until you
  rename or remove all but one.
- `Discussion draft`: the phase has an `NN-CONTEXT-DRAFT.md` and no CONTEXT.md, so
  its discussion was never finished, whatever research or plans are there. Finish
  it with `/gsd-discuss-phase N`.

Finished waves fold into one row, and consecutive ones merge
(`w1–w10 ✓ 28/28 done`). The current wave is marked `▸`, drawn bold and
expanded along with the next one; later waves show as header rows.
`Enter` or `Space` on a header or merged row folds or unfolds it, and
`↑ +N more` / `↓ +N more` say what is scrolled out of view. Four phase shapes have their own display:
a phase not started yet (`not started`, every wave open), a completed phase
(one merged row), plans with no `wave:` metadata (a flat
`Plans (no wave metadata)` list) and no plans at all
(`No plans yet — /gsd-plan-phase N`; a phase that only a worktree holds names
that worktree instead of a command). Below 100 columns, focusing the pane
widens it to the full width under a one-line breadcrumb.

### What the counts mean

- **Phases done.** The dashboard's `k/n phases` and the Roadmap header's
  `k of n phases done` count the current milestone's phases. A phase is done once
  its implementation is finished (executed on disk, or ticked in ROADMAP.md when it
  has no phase directory); verification state is shown separately.
- **Paused.** A project is paused when it has a current GSD handoff file: the
  legacy `HANDOFF.json` / `HANDOFF.md`, or a per-session handoff gsd-core 1.24.0
  writes (`HANDOFF.<session_id>.json`, `HANDOFF.latest.<role_id>.json`,
  `HANDOFF.claimed.<role_id>.<session_id>.json`; counted only when it holds a JSON
  object, at most 64 read), whichever session wrote it. The newest current
  handoff gives the pause text. A handoff is ignored as stale when its phase is
  behind STATE.md's `current_phase`, or when STATE.md's `last_updated` is more
  than an hour newer than the handoff's `timestamp` (the file's mtime when it has
  none); when every handoff is stale the detail view shows a dimmed "Stale
  HANDOFF ignored" hint instead of a pause badge.
- **Worktree-only phases.** A phase that main's roadmap does not list but a linked
  git worktree holds is on the Roadmap and the Phases tab with an `@<ref>` mark.
  It opens like any other phase, with its plans from the worktree and every wave
  open. `e` on it does not queue a command until it is merged, because a queued
  command runs in main; `e` on one of its plans opens the worktree's file.
  A whole workstream that only a linked worktree has is listed after the project's
  own workstreams, named by its directory, with its phases marked the same way. Both
  kinds count as `N wt phases` in the dashboard's Status cell. Such a workstream
  leaves this list once main has it or has archived it.
- **Worktree-only plans.** Plans that exist only in a linked git worktree (main's
  phase directory is empty or absent) still show in the Waves pane, titled
  `plans in worktree <name> (<branch>)`, and count on the Roadmap with an `@<ref>`
  badge. Main's plans always win; among several worktrees, the newest PLAN wins
  (` +N more` names the rest).
- **Release map.** On Docs › Milestones, an archived milestone closed with
  per-repository tagging (`git.repo_tagging: per_repo`) shows
  `release map: N repos, M tagged`: N repositories in its
  `<version>-RELEASE-MAP.json`, M of them tagged (`created` or `already_tagged`).
  `release map unreadable` means the file is there but cannot be read.

### Acting on owner work

`i` on the dashboard opens the inbox: everything that waits on you, across every
registered project. The same rows appear for one project in the Owner block at
the top of its Phases tab. On either screen the footer lists the keys that work
on the selected row, and `Enter` on a group opens an **action menu** with the
command or target behind each key, and the reason when an action cannot run
right now. Press the action's letter, or `j` / `k` and `Enter`, to run it; `Esc`
closes the menu. `Space` or `→` expands a group to its checks and source file,
and `Enter` on a check or file line opens that file read-only at that place.
`x` (settle) and `A` (acknowledge) always show a default-No confirmation before
anything runs. `A` only hides a file until it changes (nothing is recorded and the phase
stays open); `x` records checks as skipped (won't do, deferred permanently or moved to phase M)
so the phase can close. `x` always launches GSD in a new session, next to any session
already running in the project. A row still settling offers `x` stop waiting, which
clears its badge after a confirmation. [OWNER-INBOX.md](OWNER-INBOX.md) explains the lanes and
what each action runs; press `?` on either screen for its keys.

## Common setup issues

### "command not found: gsd-meta-manager"

`cargo install --path .` puts the binary in `~/.cargo/bin/`. If that directory
is not on your `$PATH`, either add it (e.g., `export PATH="$HOME/.cargo/bin:$PATH"`
in your shell profile) or invoke the binary by its full path
(`target/release/gsd-meta-manager` after `cargo build --release`).

### "error: package requires rustc 1.89 or newer"

Your Rust toolchain is too old. Update with `rustup update stable` and confirm
with `rustc --version`. Nothing in this project picks that number by hand: the
MSRV is simply the highest `rust-version` declared across the locked
dependency graph, currently 1.89.0 from `uuid`. `resolver = "3"` keeps
`cargo update` at versions that fit it. Because a crate can declare no
`rust-version`, or one that is too low, CI's `msrv` job still compiles every
target on the declared floor before a release is published. To see the current
value yourself:

```bash
cargo metadata --format-version 1 --locked \
  | jq -r '.packages[].rust_version | select(. != null)' | sort -V | tail -1
```

### Empty dashboard after `add`

A running TUI picks up a project that was added from another shell within about
5 seconds; no restart is needed. If nothing appears, check that
`gsd-meta-manager list` shows the project, and that the TUI and the `add` command
use the same config file (`--config`, `$XDG_CONFIG_HOME`).

The `add` command also requires the target path to exist and to hold a
`.planning/` directory; otherwise it registers nothing and says why. The path is
canonicalized on registration. For a folder without `.planning/`, run
`/gsd-new-project` in it first, or press `c` on the dashboard to create a new
project and register it in one step.

### "Error: alias '...' already exists"

Provide an explicit alias as the second argument to `add`:

```bash
gsd-meta-manager add /home/me/projects/another-app my-app-2
```

Or remove the existing entry first:

```bash
gsd-meta-manager remove my-app
```

### "GSD ... is newer than synced gsd-core ..."

The startup status line, the Config tab's top border, or the dashboard's border
says the gsd-core you have installed is newer than the version this build was
synced against (the README's **GSD compatibility** note names it). The app keeps
working: everything it already understands is still read. What a newer
gsd-core added -- new config keys, new `.planning/` formats -- may not be shown
or may be read as unknown. Check for a newer `gsd-meta-manager` release. The
message is informational only; nothing is blocked, and the app never runs GSD
to find out -- it reads the install's `VERSION` file.

### Logs are silent

`tracing` writes to a file, not the terminal — ratatui owns the terminal. Tail
the daily log under `~/.local/share/gsd-meta-manager/` (Linux):

```bash
tail -f ~/.local/share/gsd-meta-manager/gsd-meta-manager.log.$(date -u +%F)
```

If `dirs::data_local_dir()` returns nothing on your platform, the binary falls
back to `/tmp/gsd-meta-manager.log.<date>`.

### Custom config location for testing

Use `--config` to point at an alternate registry without touching the default
file:

```bash
gsd-meta-manager --config /tmp/test-registry.json add /home/me/projects/scratch
gsd-meta-manager --config /tmp/test-registry.json
```

## Next steps

- **Configuration reference** — every field, env var, and CLI flag is
  documented in [CONFIGURATION.md](CONFIGURATION.md).
- **Architecture overview** — see [ARCHITECTURE.md](ARCHITECTURE.md) for the
  event loop, module layout, and how `.planning/` files are parsed.
- **Owner inbox** — lanes, acknowledge and settle in
  [OWNER-INBOX.md](OWNER-INBOX.md).
- **Scripting** — the `status`, `next` and `inbox` JSON for scripts and agents
  in [SCRIPTING.md](SCRIPTING.md).
- **Key bindings** — press `?` in the TUI; it lists the keys of the screen you
  are on.

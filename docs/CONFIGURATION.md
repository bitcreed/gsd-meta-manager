<!-- generated-by: gsd-doc-writer -->
# Configuration

GSD Meta Manager is configured through three mechanisms:

1. A user-level JSON config file (project registry + preferences)
2. CLI flags passed at launch
3. Environment variables consulted at runtime for editor and terminal integration

There are no `.env` files and no `dotenv`-style loading — configuration is either a JSON file managed by the binary itself or environment variables already exported in the user's shell.

## Config file location

By default the config file is resolved through the platform `dirs::config_dir()` lookup and the `gsd-meta-manager/config.json` suffix:

```
$XDG_CONFIG_HOME/gsd-meta-manager/config.json   # Linux (typically ~/.config/gsd-meta-manager/config.json)
~/Library/Application Support/gsd-meta-manager/config.json   # macOS
%APPDATA%\gsd-meta-manager\config.json   # Windows
```

The resolution logic lives in `src/config.rs` (`Config::default_path`). If `dirs::config_dir()` returns `None`, the binary falls back to a relative `.config/gsd-meta-manager/config.json` path.

The file is created on first write (e.g., the first `gsd-meta-manager add <path>` invocation). If the file does not exist, the binary loads an empty default config instead of erroring (see `load_config` in `src/config.rs`).

> Note: the config file is **JSON** (`config.json`), not TOML.

## Config file format

The file is JSON. The top-level shape mirrors the `Config` struct in `src/config.rs`:

```json
{
  "version": 2,
  "projects": {
    "my-app": {
      "path": "/home/me/projects/my-app",
      "added": "2026-05-12T10:00:00Z"
    }
  },
  "preferences": {
    "hooks": {
      "pre_create": null,
      "post_create": null
    },
    "gsd_integration": false,
    "mouse": true
  }
}
```

### Top-level keys

| Key | Type | Required | Description |
|-----|------|----------|-------------|
| `version` | integer | Yes (written by binary) | Schema version. Currently `2`. Set automatically when the config is created. |
| `projects` | object | Yes (may be empty) | Map of `alias` → `RegisteredProject`. Managed via the `add` / `remove` CLI subcommands or the `a` / `d` keys in the TUI. |
| `preferences` | object | Optional | User preferences. Defaults to an empty `Preferences` if absent (uses `#[serde(default)]`). |

### `projects.<alias>`

| Field | Type | Description |
|-------|------|-------------|
| `path` | string | Absolute path to the project root. The binary canonicalizes paths when adding via CLI. |
| `added` | string | Timestamp recorded when the project was added (free-form string field). |
| `driver.egress.presets` | array of strings | Optional. Named package and git host sets the sandboxed driver's CONNECT proxy may reach for this project. Each name expands as: `rust` = `index.crates.io`, `static.crates.io`, `crates.io`; `github-read` = `github.com`, `codeload.github.com`, `objects.githubusercontent.com`; `npm` = `registry.npmjs.org`; `python` = `pypi.org`, `files.pythonhosted.org`. An unknown name is refused when the launch reads the config. |
| `driver.egress.hosts` | array of strings | Optional. Extra hosts to allow, written as plain DNS names (`example.org`): no scheme, port, path, wildcard or IP literal, at least two labels. Lowercased; the first occurrence wins when a host repeats a preset's. `api.anthropic.com` is refused: the inference host is reached only through the inference proxy. |

The default for `driver.egress` is **empty, which means no CONNECT egress at all**: no preset is implied. The active list is recorded on the run as `egress_allow` in `state.json` and the `DIRECTION.md` frontmatter. A malformed entry is refused with a message naming it, never silently dropped. Example:

```json
"driver": { "egress": { "presets": ["rust", "github-read"], "hosts": ["example.org"] } }
```

### `preferences`

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `hooks.pre_create` | string \| null | `null` | Shell command run before `create_project` creates a new project directory. Receives `GSD_PROJECT_NAME`, `GSD_PROJECT_PATH`, and `GSD_PROJECT_ALIAS` in its environment. Executed via `sh -c <cmd>`, without input and with its output dropped. Limited to 120 s, see below. |
| `hooks.post_create` | string \| null | `null` | Shell command run after `git init` succeeds in the new project directory. Same env vars and the same limit as `pre_create`. |
| `gsd_integration` | boolean | `false` | When true, the detail view renders extra verified/inferred badges for GSD-integrated projects (see `src/ui/screens/detail.rs`). |
| `mouse` | boolean | `true` | Whether the TUI starts with terminal mouse capture on (click tabs, sub-tabs and rows, double-click to open, wheel to scroll). An absent key means `true`. `M` toggles capture at runtime on the dashboard and in the detail view; the toggle is not saved back here. While capture is on, most terminals select text with Shift+drag. |
| `owner.stale_days` | integer | `30` | Days after which the inbox marks an owner item as stale. Clamped to `1` to `3650`; anything but an integer reads as the default. |
| `owner.fold_days` | integer | `90` | Days after which the inbox folds an entry into its `Stale` line, counted from the entry's newest part. Folded entries stay in every count. Clamped to `1` to `3650`; anything but an integer reads as the default. |
| `driver.open_pr` | boolean | `false` | Whether the push at the end of a driver run may open a pull request on GitHub, when the run has none yet. Only a JSON `true` turns it on. |

The Preferences screen (`G`) shows `mouse`, `owner.*` and `driver.open_pr` with the values in effect; edit them in this file. A dotted name is a nested key: `"owner": { "stale_days": 45 }`.

Older configs may also carry `preferences.default_runtime`, `preferences.driver_max_concurrent` and a per-project `runtime` key. They are kept and written back unchanged, so an old `config.json` loads, but they now select no agent and cap nothing: the Preferences screen (`G`) no longer offers them. A key this version does not know is kept in the same way on every level, so a config that a newer version wrote survives a save.

A creation goes on only when a hook exits `0`. Otherwise it ends there, the project is not registered, and the dashboard shows which step failed, why, and the hook. When `git init` fails, it shows the last line git wrote; the output of a hook is never shown, because it may hold a secret. A folder that is already registered is refused before the first hook.

A hook has 120 s (`git init` has 30 s). If it runs longer, it is killed with everything it started, and the creation has failed. `q` waits for a running creation, so it also waits no longer than these limits. Ctrl-C in the terminal ends that wait at once and stops the running step the same way. A process that a hook leaves in the background (`command &`) when it ends in time keeps running and nothing waits for it, so longer work can go there. On Linux and macOS, a process that detached itself completely (its own session, and its parent has ended) is not found and keeps running after the limit too.

## CLI flags

CLI flag definitions live in `src/cli.rs`.

| Flag / Argument | Scope | Default | Description |
|-----------------|-------|---------|-------------|
| `--config <PATH>` | Global (works with all subcommands and TUI mode) | Result of `Config::default_path()` | Override the config file location. Useful for testing or sandboxing multiple registries. |
| `--help` / `-h` | Global | — | Print clap-generated help. |
| `--version` / `-V` | Global | — | Print the crate version from `Cargo.toml` (`version = "2.1.0"` at the time of writing). |

### Subcommands

| Subcommand | Arguments | Behavior |
|------------|-----------|----------|
| `add <path> [alias]` | `path` required, `alias` optional | Canonicalize the path, derive an alias from the directory basename if not provided, and write the entry into `projects`. Fails (exit 1) if the alias already exists or the folder is already registered, also under another alias. |
| `remove <alias>` | `alias` required | Remove a registered project by alias. |
| `list` | (none) | Print the registered projects table to stdout. |
| `config set <key> <value>` | `--all` or one or more aliases or paths; `--dry-run` | Set one GSD setting in the `.planning/config.json` of each project, through your gsd-tools. One line per project: the current value, the new one and the outcome (`changed`, `already set`, `failed: <reason>`), then the counts. A failing project does not stop the others. `--dry-run` says `would change` and changes nothing. Exit code 0, 1 when a project failed (or would) or the command was refused, 2 for a usage error, such as neither `--all` nor a project. See "One value for every project" below. |
| `config unset <key>` | the same | Remove the key, so that GSD's default applies. A `null` in the file counts as a value and is removed too. A key that is not in the file and that gsd-core does not know is a failure; `--dry-run` starts no gsd-core and does not notice it. |
| `task ...` | See "One-off tasks" below | Run, inspect, stop, resume and land one-off agent sessions. |
| _(no subcommand)_ `[target]` | optional alias or path of a registered project | Launch the TUI, opening the given project directly. A target cannot be combined with a subcommand; to open a project whose alias is a subcommand name (for example `list`), pass its path (`./list`). |

## Environment variables

The binary itself does not require any environment variables to start. It does, however, consult several at runtime for integrations:

| Variable | Required | Consumer | Purpose |
|----------|----------|----------|---------|
| `VISUAL` | Optional | `src/main.rs` (TUI editor launch) | Preferred editor command when opening a file from the TUI. Checked first. |
| `EDITOR` | Optional | `src/main.rs` (TUI editor launch) | Fallback editor if `$VISUAL` is unset. |
| `TERMINAL` | Optional | `src/multiplexer/mod.rs` (`plan_launch`), `src/multiplexer/gui.rs` | Preferred GUI terminal emulator for launching Claude sessions. Inside a multiplexer (tmux with `$TMUX` set, or herdr with `$HERDR_ENV=1` and a reachable socket) a new window or tab in the innermost one is tried first; otherwise `$TERMINAL` is used, then `xdg-terminal-exec`, `x-terminal-emulator`, and finally the first installed of `kitty`, `alacritty`, `ptyxis`, `gnome-terminal`, `xterm` (`FALLBACK_TERMINAL_CANDIDATES` in `src/ui/screens/detail.rs`). |
| `TMUX` | Optional | `src/multiplexer/tmux.rs` | Presence of `$TMUX` indicates the binary is running inside tmux; required for the "switch to existing Claude session" feature under tmux. Absent and no other multiplexer detected → tab-switching returns a clear error. |
| `TMUX_PANE` | Optional | `src/multiplexer/tmux.rs` | The pane the binary runs in, set by tmux. It tells which terminal is the user's: the one that shows this pane. Switching to a session of another tmux session on the same server moves that terminal there, and no other one. Unset, no terminal is moved. |
| `HERDR_ENV` | Optional | `src/multiplexer/herdr.rs` | Must equal exactly `1` for the binary to treat itself as running inside herdr. Any other value (including `0` and `true`) is ignored. herdr sets it in every pane. |
| `HERDR_SOCKET_PATH` | Optional | `src/multiplexer/herdr.rs` | The herdr server socket. Launching opens a tab with one `layout.apply` request on it, and the herdr CLI calls used for focus (`pane list`, `pane process-info`, `agent focus`, `tab focus`) get it passed explicitly. Inside herdr but without it, herdr is reported as not reachable and the launch falls through to a GUI terminal. |
| `HERDR_WORKSPACE_ID` | Optional | `src/multiplexer/herdr.rs` | The herdr workspace a launched tab opens in. Unset or empty: herdr uses its focused workspace. |
| `GSD_HOME` | Optional | `src/state_reader/config_json.rs` (`resolve_gsd_home_from`, `user_defaults_path`) and `src/launcher/host_dirs.rs` (`HostDirs::resolve`) | Root of the GSD-owned store. GSD user defaults are read from, and gsd-tools writes the Config tab's global saves to, `$GSD_HOME/.gsd/defaults.json`. Unset or empty falls back to `$HOME`, matching gsd-core's own `GSD_HOME \|\| homedir()` rule. Any other value is used as given. The driver and one-off sandboxes bind `$GSD_HOME/.gsd` and `$GSD_HOME/.gsd-capabilities.json` read-only next to the `~/` defaults when `GSD_HOME` is absolute (see `docs/DRIVER-SANDBOX.md`, "Relocated host directories"). |
| `CLAUDE_CONFIG_DIR` | Optional | `src/launcher/host_dirs.rs` (`HostDirs::resolve`), also `src/state_reader/` and `src/agents/adapters/claude.rs` | The Claude root. A non-empty absolute value wins; blank or relative counts as unset and `~/.claude` is used. The driver and one-off launchers read the host token from `$CLAUDE_CONFIG_DIR/.credentials.json`, seed the per-run config from it, and bind and mask it in the sandbox (see `docs/DRIVER-SANDBOX.md`, "Relocated host directories"). |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR` | Optional | `src/launcher/host_dirs.rs` (`HostDirs::resolve`) | As the launcher uses them: where the gh, gcloud, glab-cli, git and keyring credential stores, the rtk config and data, the cache and the runtime socket directory live, for the sandbox's binds and masks. Same rule as above: absolute and non-empty, else the `$HOME` default. |
| `HOME` | Optional | `src/state_reader/config_json.rs` (`user_defaults_path`) | Fallback root for `$GSD_HOME/.gsd/defaults.json` (the GSD user defaults overlay) when `GSD_HOME` is unset or empty. If neither is set, the defaults file is simply not loaded. |
| `GSDMM_EXPERIMENTAL_FEATURES` | Optional | `src/experimental.rs` (read once at startup by `App::from_config`) | Turns on the experimental surfaces, which today means the **Driver** tab and everything that leads to it, one-off tasks (`t` / `T`, and `t` on the Backlog tab) included. **Default is OFF.** Accepted truthy values are `1`, `true`, `yes` and `on`, ASCII-case-insensitive with surrounding whitespace trimmed; unset, empty, `0`, `false`, `no`, `off` and any unrecognised value are OFF. |
| `GSD_MM_ENVELOPE_ROOT` | Optional | `src/envelope/mod.rs` (`envelope_root`) | Overrides the root directory of the per-alias envelope ledger, which otherwise lives under `dirs::data_local_dir()/gsd-meta-manager/`. Intended for tests; it only moves where the ledger is read and written. Unset or empty uses the default. |
| `GSDMM_PROC_DIR` | Tests only | `src/session_detector.rs` (`pids_of`) | Linux: a folder that is listed instead of `/proc` to find running `claude` and `codex` programs, so a test does not see those of its user. What is known about a PID still comes from `/proc`. Unset or empty uses `/proc`. |
| `GSDMM_ONEOFF_REPORT_DIR` | Never set by users | `src/taskctl_cli.rs` (`taskctl report`) | Set by the one-off launcher inside the sandbox (and pinned by the run's `gsd-meta-manager` shim): the directory `taskctl report` writes `report.json` to. Unset, relative or missing makes `taskctl report` exit 1. |
| `GSDMM_ONEOFF_SOFT_CAP_GRACE_SECS` | Tests only | `src/oneoff/session.rs` (`grace_from_env`) | Shortens the one-off soft cap's grace (integer 1-600 seconds; default 300). Read once by the launcher daemon at session start. |
| `GSDMM_ONEOFF_IDLE_SETTLE_SECS` | Tests only | `src/oneoff/session.rs` (`idle_settle_from_env`) | Shortens how long a one-off session may stay quiet, with nothing outstanding and no agent report, before the launcher closes the agent's input (integer 1-600 seconds; default 120). Read once by the launcher daemon at session start. |
| `GSDMM_ONEOFF_STOP_GRACE_SECS` | Tests only | `src/oneoff/cancel.rs` (`stop_grace_from_env`) | Shortens the one-off hard cut's grace between SIGTERM and SIGKILL (integer 1-600 seconds; default 10). Read by the launcher daemon (and a landing) at session start. |
| `GSDMM_ONEOFF_PAUSE_GRACE_SECS` | Tests only | `src/oneoff/cancel.rs` (`pause_grace_from_env`) | Shortens how long a one-off pause may take before the launcher cuts the run hard (integer 1-600 seconds; default 300). Read at session start. |
| `GSDMM_SCOPE_STOP_SECS` | Tests only | `src/launcher/scope.rs` (`end`) | Shortens how long the launcher waits for the systemd scope of a run that ended to go away, before it refuses to run git on the run's checkout or clone (integer 1-600 seconds; default 30). Read when a session ends. |

Editor fallback chain: `$VISUAL` → `$EDITOR` → `vi`.

### `GSDMM_EXPERIMENTAL_FEATURES` in detail

The driver launcher runs a real agent against a real repository (inside a
sandbox), so its surface is hidden rather than merely disabled: with the variable
unset the TUI has **eight** tabs, no `Shift+D`, no `D` in the detail-view tab
hint, no Driver section in the help screen, no Backlog-tab `t` (the key is inert and
its help row is hidden), and none of the launcher's dashboard
markers (the driven badge, the attention ranking and the `h` filter that read
them). A user who never asked for a driver cannot discover one by pressing a
key.

With the variable set, the full surface returns and is labelled: the Driver
pane's title and the help screen's Driver section heading both read
`— EXPERIMENTAL`.

Two things are deliberately **not** affected by it:

- **The flag is a discovery gate, not an authorisation boundary.** Anyone able
  to set an environment variable for this process can also run
  `gsd-meta-manager driver …` directly: that command line is not gated, and
  neither is the sandbox the launcher runs a run in.
- **`driver_opt_in` is not a launch gate.** The record, written from the Driver
  tab's `o` key, carries the per-project PR caps the push step reads
  (`launcher::push::policy_for`). A `branch_namespace` key in it is accepted
  but not used: every run pushes to `refs/heads/gsd-auto/<alias>/<run-id>`.
  A `credential` key is accepted but not used either: a push runs outside the
  sandbox with your own git credentials.
  A project without a record pushes under the defaults; nothing refuses a launch
  for lacking it. There is no manager-wide concurrency cap either.

The legacy `drive` subcommand and the dashboard's `r` / `x` / `o` keys that
started and stopped it were removed, together with the startup
reconciliation of its run records. Run directories it left under
`.planning/meta-manager/runs/` are still on disk but are never read.

It is read exactly once, at startup. Changing it requires restarting the TUI.

#### One-off tasks

A one-off runs ONE headless agent session (`claude -p`) on a project: `/gsd-quick
<task>` or `/gsd-fast <task>`, in the driver launcher's sandbox, with no driver
run, `DIRECTION.md` or terminal. It reports through a strict CLI and you land its
work when you choose.

**Keys (Driver tab).** `t` opens a picker of the project's pending todos
(`.planning/todos/pending/*.md`) plus `type a task...`; `q` picks /gsd-quick, `f`
picks /gsd-fast, Esc cancels. A confirm popup then shows the model, the spend
ceiling and the wall clock; `m` switches between opus and sonnet and Enter
launches (detached, off the render thread). `t` starts another run even while others
are live. The tab shows a one-line count of the project's listed runs, for example
`one-offs: 2 running, 1 to land (T)` (parts that are zero are left out; `landing` counts
runs whose merge landing is in progress, and `N finished` stands in when nothing else
is left to say).

`T` opens the **run list**: the newest 20 runs and every older one that still has a
clone, newest first, live and finished, one
row each with its id, state, mode, outcome (the report status, else the host's
outcome word), landing (`ff`, `merge`, `resolved`, `pushed`, `landing` while one runs,
`land failed`, or `-`), `[clone kept]` while a run that has ended still has its clone, and
headline. Run folders whose record is missing or cannot be read stand below the list, each
with the reason and the command that removes it. `j`/`k` or the arrow keys select (the selection
follows the run, not the row, when the list refreshes) and every action key acts on
the SELECTED run: Enter shows its summary (status, headline, changed items,
verifications, follow-ups, the SUMMARY path, spend, tracked branch and why a clone was
kept, labelled agent-reported versus host facts; Esc goes back to the list, and Esc in the list
closes it; `j`/`k` and PgUp/PgDn scroll a summary or a question that is taller than
the popup), `e` opens its SUMMARY.md from the clone in `$EDITOR`, `m` merges it, `p`
pushes it, `D` discards it (a capital D: `d` is the merge diff now), `x` stops it
(SIGTERM, then SIGKILL after 10 s), `X` kills it at once and `z` pauses it (a live run);
each of those asks first, and a merge is refused while a landing of the same run is
already in progress. When a discard was refused because of processes that cannot be looked at, a
second `D` on that run names each of them, and `y` then declares that none of them has anything
to do with it. The same three keys work in the run's summary and in both live
views (the run's and its resolver's); on a run that is not live but whose landing is
running they act on the landing's conflict resolver instead, and the confirmation says
so. When the state of a run could not be read, they say that instead of asking. `u` resumes a paused, stopped or killed run (it asks `b` to start from its branch
or `M` to merge the checkout's branch in first; Esc cancels), or, on a run whose landing
was paused, asks the merge question again to retry it. While the live view's message or
soft-cap input is open these keys are typed text. A run an agent resolved a merge for is marked
`resolved by agent` with its conflicted files and attempt dirs; a landing that
failed shows `land failed: <reason>` with the files and the attempt dirs kept.
`d` opens the landed merge's diff (`git diff <merge>^1 <merge>`, hardened git, no
external diff or textconv) in a scrollable full-screen view headed by the conflicted
files: `j`/`k`, PgUp/PgDn, `g`/`G`, `o` for the whole diff in `$EDITOR`, Esc back. It
is read off the render thread, bounded as "The merge diff" below says, and exists only
for a run landed by a `merge` or `resolved` landing (a fast-forward has no merge
commit; `task status` prints the range it landed). `r`
opens the live view on the run's newest conflict-resolver session (read-only: no
message or soft cap; its header says `resolver land/<n>`), and says so when the run
has none.

**Key (Backlog tab).** `t` on the selected backlog item, in the list or with its
content pane open, starts a `/gsd-quick` one-off at once: no picker, no typing, no
confirm popup, and another run starts even while others are live. It uses the confirm
popup's default model and the default spend ceiling and wall clock. The task's first
line is `Implement backlog item 999.N: <title>`, with the title the tab lists: that of the
item's ROADMAP.md heading without `(BACKLOG)`, else the first `# ` heading of the item
directory's first `.md` file, else the directory name. Then comes the item's ROADMAP.md
section (its `### Phase 999.N:` heading down to the next same-or-higher heading or
thematic break), or the item directory's `.md` files when ROADMAP.md has no section for
it (only regular files of at most 1 MiB are read, never links), inlined as data between BEGIN/END markers, with control and invisible formatting
characters removed and capped at 48 KiB behind a visible truncation note. The agent is
told to delete the `### Phase 999.N:` section from the `## Backlog` section of
ROADMAP.md, and the `.planning/phases/999.N-*` directory if there is one, if and only
if it reports `done`; that removal reaches your checkout only when you land the run.
The entry is read from your working tree at the keypress, while the run's clone is made
from the last commit. A refusal (no item selected, an item with no entry, an
unsupported platform) is a status-line message, never a dialog. Experimental only: with
`GSDMM_EXPERIMENTAL_FEATURES` off the key does nothing and the help screen has no row for
it.

**CLI.** `gsd-meta-manager task run <alias|path> (--todo <file> | --text <task> | --backlog <999.N>)
[--mode quick|fast] [--model opus] [--max-budget-usd 10] [--cap-minutes 60]
[--unsandboxed] [--foreground]`; `task status <project> [--run-id <id>] [--json]`;
`task list <project> [--json]`; `task stop <project> [--run-id <id>] [--wait-secs
60] [--kill | --pause] [--resolver]`; `task resume <project> [--run-id <id>] [--from
branch|master] [--budget <usd>] [--detach] [--unsandboxed]`; `task send <project> <text> [--run-id <id>] [--wait-secs 10]`;
`task budget <project> (--soft <usd> | --clear) [--run-id <id>] [--wait-secs 10]`;
`task attach <project> [--run-id <id>] [--no-input]` (prints the same rendered lines as the live
view, follows until the run is finished and drained, and turns each line you type
into a message; `--no-input` only follows); `task land merge|push|discard <project>
<run-id>`, with `[--unrelated-process <process>]...` for `discard`.
The defaults are the ones shown above (the same as `driver launch`). `task` is not
gated by this variable: the flag is a discovery gate, as it is for `driver`.

**Stop, kill and pause.** Three ways to end a run (or its conflict resolver) early, from
`task stop` and from `x`, `X` and `z`. **Stop** (the default of `task stop`) sends
SIGTERM to the run's scope (its process group with `--unsandboxed`) and SIGKILL after 10
seconds if anything is left: the run ends `stopped`, or `killed` when it needed the
SIGKILL. **Kill** (`--kill`, `X`) sends SIGKILL at once: `killed`. **Pause** (`--pause`,
`z`) injects ONE message through the agent's stdin (recorded in `injections.jsonl` as
`pause`) asking it to commit its work in progress, call `taskctl report --status
partial` and end. The host, not the agent, decides the outcome `paused`: a DELIVERED
pause, a clean exit and a `partial` report. A `done` report wins (the run ends
`finished`), and a missing or `blocked`/`failed` report falls back to the normal
outcome. The branch is tracked exactly as for any finished run, so a paused run
is `gsd-oneoff/<run-id>` at its head. A pause the agent ignores is cut hard after 5
minutes and ends `killed` with `escalated: true`. The launcher daemon, which owns the
scope, does all of the signalling: the CLI and the TUI only write a request file
(`<run-dir>/stop.request`, host-only, never mounted, at most 4 KiB, the stronger of two
requests wins) and, for stop and kill, SIGTERM the daemon so an older daemon and a
terminal's Ctrl-C still work. `run.json` keeps `stop {kind, requested_at, ended_at,
escalated, by, refused}`; `by` is `tui`, `cli` or `signal`, and `ended_at` stays empty while the
run is still stopping (the summary says `Stopping...` or `Pausing...`). Without a live
daemon (an orphaned scope) `task stop` stops, or with `--kill` kills, the leftover scope
itself, and a pause is refused. `task stop --pause` waits up to `--wait-secs` for the
launcher's own record of the pause in `injections.jsonl` and exits 0 only when the pause
was delivered (a run still winding down is then cut by its own launcher after the
grace). It exits 1 when the launcher refused the pause, for example because the session
is already ending after the agent reported (`the pause could not be delivered to <run>
(<reason>)`, with the hint to use `task stop` without `--pause`), and 1 with `not
confirmed` wording when no answer appeared in time. A refused pause is withdrawn: no
grace cut follows it, `run.json` keeps the reason as `stop.refused`, and `task status`
and the TUI summary say `pause refused` instead of `pausing`. `z` in the TUI waits up to
10 seconds and shows a refusal as an error (`pause refused: ...`).

The same three apply to a **landing** (the resolver agent of a `resolved` merge):
`task stop --resolver`, or no flag when the run is not live but its `land.lock` is held
(the command says which it chose), and `x`/`X`/`z` on such a run. The landing's own
request file is `<run-dir>/land/stop.request`; the process doing the landing reads it
(`task land merge`, or the TUI), and the lock holder's pid is never signalled, because
the holder of a TUI landing is the TUI itself. Stop and kill end the resolver and
`X` also kills its scope by name. Pause lets the current attempt finish (up to the
pause grace) and then lands NOTHING and starts no further attempt. All three leave the
run unlanded with its branch, keep the attempt dirs, and record `land_failure` with the
reason `stopped by user`, `killed by user` or `paused` and `stop` set to `hard`, `kill`
or `pause`. A request that arrives after the landing's last check changes nothing: the
work lands, and `task stop` says so and names the branch (exit 0). When the landing has not
ended within `--wait-secs`, stop and kill exit 1; a pause exits 0, because it only leaves
the request. `task land merge` (or
`u` in the TUI) tries again; a stale request is cleared when a landing takes its lock. A
push holds the same lock but cannot be stopped: a stop, kill or pause aimed at it is
refused, says so and writes no request. The two graces are read by the daemon at start
and can be shortened for tests with `GSDMM_ONEOFF_STOP_GRACE_SECS` and
`GSDMM_ONEOFF_PAUSE_GRACE_SECS` (integers 1-600).

**Resume.** `task resume <project> --from branch|master` (TUI `u`) continues a run whose
outcome is `paused`, `stopped` or `killed` and which has a head, as a NEW run: a new id,
run dir, lock, stream and budget. The old record gets `resumed_by` and the new one
`resumed_from`; the old run stops counting as "to land" and its tracked branch and clone
stay until a run later in its resume chain lands, or until its own `discard`. When the new
run lands (`task land merge`, or the next scan for a landing made earlier), every
predecessor whose head is in the branch it landed in is recorded `already-landed`, its
`gsd-oneoff/<id>` is deleted and its clone is removed; each such predecessor is named in the
landing's output. If the new run is discarded, fails its resume merge or is only pushed,
the old run keeps its clone and branch and can be resumed again. Nothing is reopened: the new run
is a fresh sandboxed session, primed with the old task, the old report's headline and
follow-ups, the `git log` of the commits already on the branch and a note that it is a
continuation (the agent's own session is not resumed, because its transcript lives inside
the old sandbox and cannot be relied on). `--from branch` makes the new clone's work
branch start at the old head, which becomes the new run's `base`. `--from master` first
merges the checkout's current branch (it refuses a detached HEAD) into the old head in
the new run's own clone, with parents `[old head, checkout tip]`: a clean merge becomes a
host-made commit `Merge <branch> into one-off <old-id> (resume <new-id>)`; conflicts go
to ONE sandboxed resolver attempt under the new run's `land/1/`, whose result the host
re-checks exactly as for a landing. The merge commit is the new `base`, and
`resume_merge {how, merge_sha, conflicted, attempts, failure}` records it. The resolver's
spend counts against the new run's budget, the agent session gets the remainder, and
when that spend leaves less than $0.25 the run ends `failed`. A failed merge ends the new run `failed` before the
agent starts and never strands the old one: a run whose successor failed its resume merge
(or whose dir is gone) can be resumed again. A successor that ended without a recorded
head, for example because the clone failed or no budget was left, does not block either; one
that is still starting does. The new budget is `--budget`, else what the
old run had left (refused below $0.25 with "no budget left to resume; pass --budget");
mode, model, task and wall clock are the old run's, and `--unsandboxed` is never
inherited. `task resume` stays in the terminal unless `--detach`; the TUI always detaches.
It refuses a live run, a landed run, a run that finished on its own (land it instead), a
run with commits whose branch is not tracked in the project (its work is not there), a run whose
systemd scope is still up or cannot be asked about, a project whose git data is not its own
(see [DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)), and
a second resume of the same run (checked and recorded under the old run's `land.lock`, so
two resumes cannot interleave). For a run whose landing was paused, `task resume` takes no
`--from`: it retries `task land merge`. `task status` shows `resumed:` and `resume:`
lines, and `task list` ends the row with `resumed as <id>`.

**Files in Git LFS in a resumed run.** When your git configuration has the LFS filter, the new
clone has the contents of LFS files, as a first run has them. Without the filter, or with one that
was installed to skip contents (`git lfs install --skip-smudge`, or `GIT_LFS_SKIP_SMUDGE`), it has
their pointers, and gets the objects that only an earlier clone has. The contents come from the
clones of the runs it continues and from the project, each checked by size and sha256. git-lfs is
not started for the old run's commits, and nothing is fetched from a remote. An object that is
nowhere is named with its file in a `warning:` line of `task status`; the file stays a pointer, and
the run goes on. Only a file that is a pointer gets a content. The contents are written last, so the
merge of `--from master` and its resolver work on the pointers of files that the commits change.

**Live view and messages.** `v` in the `T` run list opens a full-screen view of the
selected run (live or finished): it replays `stream.jsonl` from the start and then follows
it, off the render thread, keeping at most the last 10,000 rendered lines. Each
event is one or a few lines: assistant text, `* Tool: <short argument>`, a
truncated tool result (`= <first line> (N lines)`), `[sub]` for subagent events,
`prompt:` for the first message and `you:` for yours; a refused message shows as
`! refused ...`. PgUp/PgDn and `j`/`k` scroll, `f` toggles following, `G` jumps to
the end and follows, `i` sends a message to the running agent (Enter sends, Esc
cancels) and Esc or `q` closes the view and stops its tail. A finished run is
read-only. Every string from the stream is drawn escaped.

The agent reads stream-json on its stdin: the prompt is its first message and each
message you send is the next one. A turn ending is not the end of the session: the
agent may have background subagents running, and each one's notification starts a
new turn. The launcher closes the agent's stdin (which ends the session) only when
a turn has ended since the last turn start, every message you sent was read back,
no background task is outstanding, no turn is queued, and either the agent's report
(`report/report.json`) exists (closed at once) or the stream has been quiet for 120
seconds with no report (closed anyway, recorded as the `run.json` warning `closed
the agent's input after 120s idle with no report`). Messages, a pause and the soft
cap's wrap-up are delivered during background work; a message you send mid-turn is
read when that turn ends and starts another. The wall-clock limit, `--max-budget-usd`,
the soft-cap grace stop and a stop or kill still end a session at any time.
`gsd-meta-manager task send <project> <text> [--wait-secs 10]` does the same from
the CLI and exits non-zero when the run is not live, or still being prepared. A message is 1 to 4000
characters, at most 200 per run, and is put in `<run-dir>/inbox/` (0700, host-only,
never mounted into the sandbox: only you can inject, never the agent). The inbox is removed
when the session ends, so a message sent while the run is still being finalized is refused
at once, and one that was still queued is recorded as refused, with its text.
`<run-dir>/injections.jsonl` (0600) records every message, delivered or refused,
BEFORE it is written to the agent.

**Spend meter.** While the run may be live the view's header shows `spend ≥ $X.XX
(lower bound) / soft ... / hard $Z (notional)`, and `spend $X.XX / ...` once the figure
is exact, that is right after a turn's `result` reported the session's cumulative cost.
The figure is that reported cost plus the token usage seen since, priced from a built-in
table of first-party list prices (dated 2026-12-23), with 1-hour cache writes at 2 x the
input price (5-minute and unsplit writes at 1.25 x). Subagent usage IS included: their
messages are forwarded in the stream and folded, and the reported cumulative cost covers
them. The live part undercounts, because the streamed output-token counts are the
message-start snapshot and the agent's thinking is not visible: each message's output is
estimated as the larger of the reported count and the visible text plus tool input
divided by four, and a message already folded into a reported total is not counted
again. It is a lower bound that each result snaps to the exact figure: a reported total
replaces the estimate, also when it is lower. It is an estimate, not an invoice: subscription tokens are not billed per token. `--max-budget-usd` stays
the real hard ceiling, fixed at launch. The latest rate-limit event of the stream is
shown next to it (status, window, the window's utilization and the reset time in local
time).

`task status` of a live run folds the same stream: `spend:     ≥ $X so far of $Y (live
estimate, lower bound; exact at the end)`, a `soft cap:` line when one is set and a
`rate:` line when a rate-limit event was seen. `task status --json` adds
`live_spend_usd`, `live_spend_is_lower_bound: true` and `rate_limit` (`status`, `kind`,
`utilization`, `resets_at`) for a live run only. A finished run keeps its recorded,
exact `spend:` line.

**Soft cap.** Off by default. `b` in the live view (while the run is live) or `task
budget <project> --soft <usd>` sets or changes it, `--clear` (or an empty `b` input)
removes it; it must be above 0 and below `--max-budget-usd`. When the estimate
reaches it the launcher sends ONE wrap-up message ("Budget reached: commit your work
now, call `gsd-meta-manager taskctl report` with your status, then stop."), recorded
in `injections.jsonl` as `wrap_up`, and starts a 5-minute grace. If the session is
still alive when the grace ends it is stopped and recorded as `over_budget`. Raising
or clearing the cap during the grace cancels the stop (the wrap-up stays sent), and a
second crossing restarts the grace without a second message. `run.json` records
`soft_cap_usd` and `soft_cap_hit_at`. The cap is judged against the highest value the
estimate above has reached, so a lower reported total does not undo a cap that was hit. It
is a lower bound, so the cap can fire late, by roughly the unseen output and thinking of
the current turn; each result snaps the estimate to the exact cumulative figure. `--max-budget-usd` is enforced by the
agent itself and is exact: it stays the real limit.

**Where runs live.** `<data dir>/gsd-meta-manager/oneoff/<hash8 of the
project path>/<run-id>/` (`~/.local/share/...` on Linux): `run.lock` (the run's own
lock, see "Several at once"), `run.json` (the host's record), `stream.jsonl` (the agent's stream-json output, credential-redacted),
`launch.log`, `injections.jsonl` and `inbox/` (host-only, see above), `project-hooks.json` (the
hooks your project had when the run was started, see "Hooks at a landing"), `report/report.json`, `land/<n>/` (the attempts of a merge landing, see "Landing") with `land.lock`, the per-run config dir and `work/`, a
`git clone --no-hardlinks` of the project on branch `gsd-oneoff/<run-id>`. Beside `work/`, here and in
each `land/<n>/`, `own-git.json` says what may lead out of the clone's git data, and `own-shallow`,
only when the project's history is cut, where the clone's is; both go with the clone (see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)). The
clone copies the whole object store, except one the project itself takes from elsewhere
(`objects/info/alternates`), which the clone then shares. So each run costs about the repository's
size on disk until it lands (a merge landing or a push) or is discarded: a successful
landing then removes the clone and the resolver clones, when nothing in them is lost (see
"What is never deleted unasked"), the per-run config dir and every
other bulky or temporary file, and keeps a small record (under 1 MB) so `task list` and
the TUI still show the run. The record keeps `run.json` (with `pruned {at, note}` and
the spend folded in), `project-hooks.json`, `report/report.json`, `injections.jsonl`, a copy of the run's
SUMMARY.md as `summary.md` (the TUI's SUMMARY view opens it), the last 256 KiB of
`stream.jsonl` cut at a line boundary behind a `{"type":"gsdmm_truncated",...}` marker
line, the last 64 KiB of `launch.log`, and the small files of the resolver attempts the
landing names. A cleanup that fails is a warning line, never a failed landing.
**Uncommitted changes in the project are not included**: the clone starts at the
project's last commit, and a todo must be committed to be picked.

**Sandbox.** The driver launcher's posture is reused: bwrap under a
`systemd-run --user` scope, the egress proxy holding the token, the managed deny
list, `--setting-sources user`. Inside, only the clone, `report/` and the per-run
config dir are writable; there is no driverctl and no gate hook. A host that
cannot sandbox is refused; `--unsandboxed` (CLI only, never the TUI) runs it
degraded and records that. The wall clock is enforced from outside the sandbox,
plus systemd's `RuntimeMaxSec`; the spend ceiling is the agent's `--max-budget-usd`.
The sandbox mounts the host root read-only and masks only `/tmp` and `$HOME`, so
when `XDG_DATA_HOME` or `XDG_CONFIG_HOME` puts `gsd-meta-manager`'s data or config
directory outside both (the run dirs with their host-only inbox, the stored run
token), an empty tmpfs hides that directory inside the sandbox, and only the run's
own clone, `report/` and config dir are bound back on top. This applies to the
driver's sandbox as well. A relocated Claude root (`CLAUDE_CONFIG_DIR`) outside both
becomes an empty tmpfs with only its GSD entries bound back read-only, its credential
files are masked, and the credential stores of a relocated `XDG_CONFIG_HOME` /
`XDG_DATA_HOME` (gh, gcloud, glab-cli, git, keyrings) outside both are hidden the same
way; the host token is read from `$CLAUDE_CONFIG_DIR`. With the default layout
(everything under `$HOME`) the sandbox is unchanged.

**The report contract.** The agent ends with `gsd-meta-manager taskctl report
--status done|partial|blocked|failed --headline <one line, max 120>
[--changed <item>]... [--verified "<command>: <result>"]... [--followup <item>]...`
(each list at most 5 items of at most 200 characters, one line each, no control
or invisible formatting characters). A bad call exits 2 and writes nothing; the
last good call wins. The host re-validates the file and never trusts it; the
commit range, the commit count and the SUMMARY path are read from git on the
host. A run without a valid report gets one synthesized from its outcome.

**Landing.** `merge` lands the run's head in the branch `HEAD` pointed at when the run
was dispatched (`dispatch_branch` in `run.json`, with `dispatch_tip` and
`dispatch_detached`; a resume inherits them), not in whatever is checked out now.
`task land merge ... --into <branch>` lands into another existing local branch
instead. A name that is a symbolic ref (`master` for `main`) counts as the branch it ends at:
that branch is checked, moved and recorded, and the output says which one it is. A symbolic
ref that ends at a tag or a remote branch is refused, and so is a branch below `gsd-oneoff/`,
named or recorded or checked out: those are the runs' own, and they go once their work is in
another branch. When that branch is the one your checkout has checked out, the checkout must
be clean (a detached HEAD, a dirty tree, a file of yours, ignored or not, where the landing
would add one, a live run, no head, no commits or a clone that cannot be read, see "Tracked
branches" below, each refuse and change nothing). Clean means what plain `git status` says, with one
difference: changed files inside a submodule do not count. A submodule at another commit does, unless
you have git ignore it wholly (`ignore = all`). Landing in the checked-out branch needs git 2.27 or newer. Every landing
refuses while the git data of your project or of the clone is not its own (see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)). What the planted-file check finds in the clone
(see [DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#planted-file-guard)) is no reason to refuse: the output
lists it, a line among the `warnings` in `run.json` names it, and nothing the landing runs in or
against the clone starts it. When the branch is NOT
checked out, your working tree, your index and your checked-out branch are never touched and
a dirty tree is no obstacle: a
fast-forward is `git update-ref --no-deref refs/heads/<branch> <new> <old>` with the expected old
value, and a merge commit is made in the private land clone and then moved the same
way. It refuses, changing nothing, when the run was dispatched on a detached HEAD and
no `--into` is given, when the recorded branch was deleted since (the message says to
pass `--into`), when the branch is checked out in another linked worktree of the
project (`git worktree list` names it), when a rebase or a bisect in any worktree has yet
to put the branch back (finish or abort it first), and when the branch's tip changed during
the landing. A landing is recorded only once the branch was read back at the new commit.
When git updated a branch that is not checked out and only reading it back failed, the message
says that the branch has the run's work and why it could not be read; landing the run again
records it. When git gives no
answer to one of these questions, the landing refuses with git's reason. A `run.json` written before the target was recorded (a legacy record) lands
into the checked-out branch exactly as before. `task list` shows the target as `→
<branch>`, `→ detached @<sha7>` or `→ checked-out branch (legacy)`, `task status` as a
`target:` line, and the TUI as a `Target:` line and in the merge question. There are
three ways it lands, recorded as `how` in `run.json` and shown by `task status`:

- `ff`: your branch is behind the head, so your own `git merge --ff-only` runs, with the
  hooks your project had when the run was started (see "Hooks at a landing" and "While the
  checkout is updated" below). The message counts the commits your branch advanced by, which exceeds the
  agent's count for a `--from master` resume (the host's merge commit is the only commit
  the agent did not make). The agent's count spans the whole resume chain, because the runs
  the landed run continued were the agent's too, and the message names it when the two
  differ: `landed 3 commit(s) of <run> on <branch> (2 by the agent; now at <sha>)`.
- `merge`: your branch moved on. The launcher makes a fresh `--no-hardlinks` clone of
  your branch's tip in `<run-dir>/land/<n>/work`, fetches the run's branch into it and
  runs `git merge --no-ff` there with hooks off and your global git config off, using
  the project's own `user.name`/`user.email` (no identity is a refusal). No filter of your git
  config runs in that clone, so a file in Git LFS is its pointer there, for a resolver too. A clean merge
  is committed as `Merge one-off <run-id> (<headline>)`; no agent is involved.
- `resolved`: the merge conflicts. ONE sandboxed agent session, the same sandbox profile
  and agent seam a run uses, resolves them in that clone. It is told the conflicted
  files, both sides, to keep both sides' intent (`.planning/STATE.md` tables: the union
  of rows), to never rebase, to run the project's tests (`workflow.test_command` of
  `.planning/config.json` when it is a short clean string, otherwise it finds the
  command and names it), to commit the merge and to report through the same
  `taskctl report` call with `--status done` and a `--verified` item. Its budget is the
  run's remaining budget (`max_budget_usd` minus the recorded spend), and a landing
  with less than $0.25 left refuses with "no budget left to resolve conflicts"; its
  wall clock is 15 minutes; its stream, `launch.log` and report live in
  `<run-dir>/land/<n>/`, and its spend is added to the run's `spend_usd`. A conflicted
  landing needs the sandbox: the resolver never runs unsandboxed.

The launcher never trusts the resolver's report alone. It lands the merge only when the report is a valid `done` with a
`--verified` item, the merge commit names exactly your branch's tip and the
run's head as its parents, the tree is clean and no conflict marker (`<<<<<<<` or `>>>>>>>` at the
start of a line) is left in the conflicted files. What the planted-file check finds in the land
clone is listed. An untracked file or repository in it is still a reason to refuse, because the tree
is not clean then. Then it fetches the merge commit into
your project by its id and reads the parents there once more. Both times they are taken from the text of
the commit itself, so no replace ref, graft or commit-graph changes them. While your checkout is still
clean, on the same branch and at the same tip, the launcher then runs your own `git merge --ff-only` on it, with the same hooks as for `ff`: your
tree changes only at that last step. If the branch moved in the meantime the whole merge is redone on the new tip
in a new attempt dir, at most 3 attempts in total, then it refuses with "the target kept
moving". When the checkout is dirty at the last step, the landing refuses and keeps the resolved
merge in its attempt dir. On any failure nothing lands, the tracked branch stays, every attempt dir
is kept, and `run.json` `land_failure` (reason, conflicted files, attempts) says why; a
later success clears it. A stop that arrives before the last step ends the landing there;
one that arrives later changes nothing any more (a second Ctrl-C is described below). A landing is never a rebase. One landing of a run runs at a
time (`<run-dir>/land.lock`), and a push or a `discard` takes the same lock: while one of them
runs, any other, a slim and a resume of that run refuse. A push holds it until the push is
recorded, a `discard` until the run dir is gone.
`land.lock` exists only while a landing, a push, a discard, a slim or a scan holds it: the holder unlinks it
when it releases it, and a probe never creates it. A `merge` of a run whose head is
already in the target branch (you merged or fast-forwarded it yourself) changes nothing in
your checkout: it records a landing of kind `already-landed` (the target branch, the
commit that brought the head in, the target's tip when it was found), clears
`land_failure`, deletes the tracked branch and slims the run like any landing. A second
`merge` of that run refuses, saying where the work is. Binaries older than this change
cannot read an `already-landed` record in `run.json`.

**Hooks at a landing.** The final `git merge --ff-only` starts a hook of your project only when
it is the one the project had when the run was started. `project-hooks.json` in the run dir has
what is compared: the folder git takes hooks from (`.git/hooks` or `core.hooksPath`), each hook's
content, its executable bit and the place a link leads to, and the same for the other files in
that folder, because a hook may use them. When the folder is named `_`, as husky's is, the folder
above it is compared too. A hook does not run

- when it is new or changed since then, or the planted-file check had an open finding for it at
  that time, because a driver run of the project or of one around it left it so,
- when the landed commits add, change or remove it, a link it is reached by, or a file its folder
  has besides hooks,
- when its text names another hook that does not run, or
- when one cannot tell: the run has no usable record (a run started before there was one), the
  record of what driver runs left open could not be read or written when the run was started, the
  folder is another one, a git config is changed by the landed commits or had an open finding, or
  the folder has more than 1000 files or 128 MiB.

The landing goes on without it. Its message, `hooks_not_run` in `run.json` and `task status` name
each hook that a fast-forward starts and that did not run (`post-merge`, `post-index-change`,
`reference-transaction`, `pre-auto-gc`), with the reason. Look at it, and run it yourself if you
want what it does. A hook that a driver run left behind starts again after you accepted it with
`gsd-meta-manager driver push <alias> <run-id> --ack-planted`, with any finished driver run of the
project, or of the project around it when that one left it; that counts for one-off runs started afterwards (see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#planted-file-guard)). The other hooks run: git then gets a
folder in the run dir with one small script for each of them that starts the original by its own path. The folder is removed after the
merge, or an hour later when a hook was left running.

The same holds for hooks that your git config defines (`hook.<name>.command`, git 2.54 and later):
one starts when its settings and the files its command names are as they were, and the landed
commits change none of these files. That goes for the final merge and for every other git command
with which the launcher writes to your project for a run (the fetch of its commits, making the run's
branch, moving a branch that is not checked out, renaming and deleting the run's branch). Those start no
hook of the hooks folder.

A hook that runs at the merge sees the settings of that merge: no replace refs, no grafts, no
commit-graph, no maintenance, and `submodule.recurse=false`.

**While the checkout is updated.** The `git merge --ff-only` that updates your checkout stashes nothing
and does not check out submodules, whatever your settings say. After a landing that moves a submodule to
another commit, run `git submodule update`; until then the checkout counts as changed for the next
landing. The merge ignores replace refs and grafts, and starts no maintenance: the next git command you
type does that. So a project whose own graft hides missing objects cannot be landed into, and one that
replaces its own HEAD commit can look changed. The merge runs
to its end: it has a process group of its own, so Ctrl-C does not reach it, and no time limit
ends it. Its hooks and filters cannot read from the terminal. A second Ctrl-C ends
`task land merge` and leaves git to finish alone; the next `task list` or landing then records
the run as already landed. When your branch has the work and a hook still runs after five
minutes, the landing is recorded with a warning and the hook runs on. When git ends before it
moved your branch (a filter failed, or something killed it), the checkout can be half updated.
The landing then changes nothing more. Its message and `land_failure` say which files differ
and print the commands that undo it: delete git's lock files if no other git is at work in the
project, `git stash push --include-untracked`, and `rm` for the files the landing added that a
`.gitignore` covers. The stash has what you edited meanwhile, except in those ignored files; look
at them before you delete them if you did. To finish the landing, undo it, land the run again, and drop the stash once you have seen that nothing of
yours is in it. A name with control or invisible characters is counted and left out of the commands.

**Files in Git LFS.** Before your branch moves, whichever way the run lands, the project gets the LFS
objects that the landed commits name and that it does not have. They come from `.git/lfs/objects` of
the run's clone, of the clones of the runs it continues and of the land clone, and go to
`lfs/objects` of the project's git directory. git-lfs is not started for this and need not be
installed. Only an object that a pointer file in the landed commits names is taken, and only when it
is a regular file that no symbolic link leads to, with the size and the sha256 of the pointer.
Nothing in the project is replaced: an object that is there with other bytes is left alone and named.
What could not be put into the project is said in the message and is no reason to refuse. When your
checkout then needs an object that is not there, your git-lfs may still fetch it from the remote; if
it cannot, git's merge fails, and the message names the missing object and its file. All objects of
one landing together have ten minutes. When `lfs.storage` is set, the project keeps its objects
elsewhere, and the landing writes nothing there.

**Files in Git LFS at a push.** A `push` sends the LFS objects that its commits name before it moves the
branch on the remote, so whoever checks the branch out gets the files. It looks at every pointer file
among what the push adds, whatever `.gitattributes` says. Each object is taken from `.git/lfs/objects` of
the run's clone, of the clones of the runs it continues, and else from `lfs/objects` of the project's git
directory, and only as a regular file that no symbolic link leads to, with the size and the sha256 of the
pointer. A project that keeps its objects elsewhere (`lfs.storage`) is not looked at there. Your git-lfs
then sends what the remote lacks. It has to be on the `PATH` only for that: a push without LFS files does not
need it. It runs in a repository made for this one push. Your global git configuration applies there
(credential helper, proxy, `insteadOf`, a custom transfer), and neither the project's nor the clone's
does.

The objects go to the address that the push mirror has recorded (see below), and without one to the address
that git-lfs derives from the push URL. A `.lfsconfig` is never followed. When the git config that git reads
for your project, your global one included (`lfs.pushurl`, `lfs.url`, `remote.origin.lfspushurl`,
`remote.origin.lfsurl`), or the `.lfsconfig` of the commit the run started from, names an address and none
is recorded, the push is refused, and the message
names the address and the command that records one. A `.lfsconfig` that only the run added or changed is
ignored.

The push is refused, and no branch moves, when git-lfs is missing, when the remote lacks an object that is
in neither place, when the remote refuses an object or has no LFS, when a second `insteadOf` rule of yours
would lead on from the address of the remote, and when the copying or the sending takes more than ten
minutes. The message names the files, the reason and the way out. What arrived stays on the
remote, so the next push goes on from there. An object that is in neither place can be uploaded by
hand with `git lfs push --object-id <remote> <id>` from where it is; the next push finds it on the remote. A
remote that is a folder (`file://` or a path) cannot be asked, so there the object has to be in one of the
two places.

`task land merge` blocks until it ends and Ctrl-C stops a resolver; the TUI runs it off
the render thread. Changed paths under `.claude/`, `.github/`, `.husky/` or named
`.gitattributes`, `.gitmodules`, `.envrc`, `.mcp.json`, `.vscode/tasks.json`, `AGENTS.md`
or `CLAUDE.md` (in any directory) are listed as a warning. After a landing the warning
covers everything the landing changed on the target branch, the runs a resumed run
continues and a resolver's edits included; the TUI's merge question covers the recorded
files of the run and of the runs it continues. A `resolved` landing also prints
`review it: git diff <merge>^1 <merge>`. `push` sends the head
only to `refs/heads/gsd-auto/<alias>/<run-id>` from the launcher's pinned mirror after
the credential scan; no pull request is opened. Findings of the planted-file check are listed and the
push goes on. It refuses a live run, a run without a recorded head or commits, a clone that cannot be
read, git data of the project or the clone that is not its own (see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)), a project without a pinned push URL, LFS objects
that cannot be sent and a
credential. When it takes the work from your project's own branch, it also refuses while a driver run is
or may be at work there or in a project around it, and prints the command to repeat. The scan covers the files of the head and every commit the remote does not have yet, your own
included, so a credential that a later commit removed still refuses the push, until the
run's branch is rewritten. The LFS objects a push sends are scanned as well, with the same limits. The
remote is asked for its branches and tags first; when it
does not answer, nothing is pushed. Objects over 1 MiB and what comes after 64 MiB are not
read; the output then has a `not scanned: ...` line with the counts.

The mirror (`<data dir>/gsd-meta-manager/driver/<hash>/mirror.git`, where the data dir is
`$XDG_DATA_HOME` or `~/.local/share` on Linux) is made at the project's first launch,
driver or one-off, and shared by both. It pins the URL to push to at that moment:
`remote.origin.pushurl` of your checkout when it is set, else `remote.origin.url`. A
pushurl that is set but not usable pins nothing. The pin is never refreshed, because an
agent may have changed the checkout since. So after a change of remote, or when a push is
refused with `no push URL was pinned`, set the remote, delete that directory and launch
again. The next launch reads the URL from the checkout, so look at `git remote -v` first. The address for
LFS objects is recorded at the same moment and by the same rule, as
`gsdmm.lfsUrl` in the mirror: the first that is set of `lfs.pushurl`, `lfs.url`,
`remote.origin.lfspushurl` and `remote.origin.lfsurl` in your project's git config. To record or change it
later, run `git --git-dir <mirror> config gsdmm.lfsUrl <address>`.
A `driver push` of a run that was launched before the change then lists the edited `.git/config`
and goes on. If you made the change while a driver run was open, it counts as left by that run, and no
hook of the project starts at a landing until you accept it (see "Hooks at a landing").

After a push the run's clone is removed when `gsd-oneoff/<run-id>` (or any branch of the
project) holds its commits and nothing else in it is lost;
a push-only run with no such branch keeps its clone and the output says so. A slimmed
run still lands and pushes: with its clone gone, `merge` (the fast-forward and the
resolver path alike) and a repeated `push` take the work from `gsd-oneoff/<run-id>` in
the project once it points at the recorded head. That is your own repository, so no clone is
looked at. When the project is a partial clone, objects of the run may be missing, and git fetches none
while it serves a push. The push then fails and names the command that completes the project,
`git fetch --refetch --no-filter <remote>`. That fetch uses the project's own settings, so look at what the
planted-file check found there first. Then push again: when the run's clone still lacks the objects, the
push goes once more from `gsd-oneoff/<run-id>` in the project. A `push` of a run that a merge landing already slimmed is
refused with "the run's clone was removed after it landed in <branch>; its work is in
<branch>". `discard` deletes the run dir once the run is not live, with every commit and
file in it, and the run's tracked branch
(see below) while it still points at the run's recorded head. While that branch is checked
out in the project or in a linked worktree, or a rebase or a bisect has yet to put it back,
`discard` refuses, names the path and changes
nothing. The same goes while the run may still be at work: when its systemd scope is active or
does not answer, or when a process works in one of its clones, `discard` says which scope or
which process (`sleep (pid 4711) works in the run's clone`) and that nothing was discarded; end
it and discard again. A process that cannot be looked at may work there as well, unless it was
started before the run or the run had a scope that is gone. When only such processes are in the
way, `discard` names up to three of them, says how many more there are, and prints a command with
`--unrelated-process '<name> (pid <n>)'` for each one. With that flag you declare that the process
has nothing to do with the run. It covers exactly the processes it names: `discard` still refuses
because of a scope, a process that certainly works in a clone, a look at the processes that is not
whole, or a process that cannot be looked at and is not named. The folder is set aside (see "Cleanup and recovery") before the branch
goes, so a discard that cannot begin leaves both. It also removes a run dir whose record is missing or cannot be read, once no lock
in it is held and its run id is more than two minutes old; a `gsd-oneoff/<run-id>` branch
then stays, because its head was not recorded, and the output names the command that deletes
it. While the project's git data is not its own (see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)), the run dir goes and the branch stays, and the output
says why. A discard that was cut short is finished by the next one or the next scan. A landing that succeeds
deletes the tracked branch, whatever is checked out, once it has checked that the branch
the run landed in is not below `gsd-oneoff/` and contains the run's head: the work is then
reachable from there. A branch
that a worktree has checked out, or that a rebase or a bisect has yet to put back, stays.

Every landing records the git range it advanced your branch over, as `range` in
`run.json`: `<your HEAD before>..<head>` for `ff` (with `merge_sha` equal to the head)
and `<your branch's tip>..<merge commit>` for `merge` and `resolved`. Once the landing
has deleted `gsd-oneoff/<run-id>`, `tracked_branch` is cleared and `tracking_note` reads
`deleted after landing`. When the branch could not be deleted, `tracked_branch` stays,
`tracking_note` says why, and a later scan tries again. A `discard` that deletes the
branch clears the field too, before it removes the run dir (`deleted by discard`), so a removal that fails half-way never
leaves `run.json` naming a branch that is gone. A `run.json` written before this (a
merged landing with `tracked_branch` still set, no `range`) is still read: every
display shows it as landed with no live branch. `task status` prints the landed range
and, for a merge or resolved landing, the exact command to see what the merge brought,
`git -C <project> diff <merge>^1 <merge>`.

**The merge diff.** `d` on a run with a merge landing shows its diff against the
merge's first parent without ever holding all of git's output: the TUI reads the totals
(`git diff --shortstat`), a per-file summary (`--numstat`, at most 2000 files, then
`... N more files`) and the hunks (at most 5000 lines and 512 KiB, after which git is
killed; a drawn line is cut at 1000 characters). A submodule is shown as its two commit ids. The view is the `conflicted:` header, the summary, the hunks and, when the
hunks were cut, a last line `truncated — N more file(s), ~M more line(s)` counted from
the totals. `o` streams the complete diff straight from git into
`<run-dir>/land/merge-<sha12>.diff` (mode 0600, a symlink at that path is refused) and
opens it in `$EDITOR`.

**Several at once.** Any number of one-offs may run on a project at the same time,
each with its own wall clock and spend ceiling; `task run` and the TUI's `t` no longer
refuse (and `task run` no longer exits 3) while another run is live. Liveness comes from a lock file inside
each run dir, `<run-dir>/run.lock`, which the launcher takes before `run.json`
exists; when the run ends and the record is final, the launcher removes the file while
still holding the lock and then releases it. It is host-only and never mounted into the
sandbox. A run
dir made before this change has no `run.lock` and is judged by the old per-project
`oneoff.lock`, exactly as before. Two runs started in the same second get distinct
ids (`oneoff-YYYYMMDD-HHMMSS`, then `-2`, `-3`...). Every verb that acts on one run
takes `--run-id <id>`: `task status`, `stop`, `send`, `budget` and `attach` act on
the newest run when it is omitted, except that when more than one run may be live
they refuse (exit 1) and list the live ids instead of guessing; exactly one live run
is picked even when a newer run has finished. `task land` always names its run.
`task list <project> [--json]` prints every run, newest first: its id, live state,
mode, report status, commit count, the land target (`→ <branch>`), whether a tracked
branch exists, its last landing and `clone removed` once it was slimmed. Below a run that
has ended and still has a clone it prints where the clone is, why it is there (a run that
did not land yet, or what in it would be lost) and the two commands that show and remove it,
every time. A run dir whose record is missing or cannot be read is listed too, with the
reason and the command that removes it. `--json` has the clones as `clones`
(`path`, `reason`) on each run, and such a dir as `{"record": null, "id", "path", "reason"}`
at the end of the array. `task status` prints the same about one run; for a run whose record
cannot be read it exits 1 and says where the run dir is. Parallel `/gsd-quick` runs can mint the same quick id; nothing prevents
that, and a later merge of their STATE.md rows is yours to resolve.

**Tracked branches.** When a run finishes with commits, the
launcher fetches the recorded head by its commit id from the clone into your project (hardened git, no
tags, no submodule recursion), checks that it came with its whole history, makes the branch
`refs/heads/gsd-oneoff/<run-id>` there, and records it as `tracked_branch` in
`run.json`; `git branch --no-merged` then lists unmerged one-off work. A branch of
that name that points elsewhere is never overwritten: nothing is fetched and
`tracking_note` says so. A run with no commits or no head gets no
branch and a `tracking_note` saying why. A run with findings of the planted-file check is settled and
tracked like any other, and a line among its `warnings` names them. None of them starts: git in
the clone takes its settings from a folder of the launcher's, does not go into submodules or nested
repositories, and has no transport.

The launcher runs no git in a clone while the systemd scope of its run is up or cannot be asked about, nor
in one whose git data is not its own (`.git` is not a real directory or names another one, or something in it
leads elsewhere: a list of alternates, a link, a symbolic ref; see
[DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)), whose list of
submodules (`.gitmodules`) git cannot read, or whose git settings it cannot take over (a `config`,
`shallow` or `info/` file that is not a regular file or is over 1 MiB, or an unknown repository
extension). Such a run stays unsettled with the reason, as described below, and is not landed or pushed.
A tracking failure never fails the run, and
the next scan tries again.

"No commits" and "the work branch is gone" are recorded only when git said so. When git fails or
runs out of time while the run is settled, the head, the commit count and the changed files stay
as they were, `unsettled` in `run.json` has the reason, and `task status` prints it as `branch:
none (git gave no answer: <why>; the next `task list` asks again)`. Every scan asks again until
there is an answer. Until then the run is not landed, pushed, resumed, slimmed or aged out, and
each of these gives the reason. A run whose commits nobody counted is shown with `commits not
counted`. A record that has no head or no count is settled the same way while its clone is
there; when the clone is gone, the mark goes too and `tracking_note` says so.
`task status` prints `branch: gsd-oneoff/<run-id> @ <sha12>` while the branch is
tracked, with the reason behind it when a landing could not delete it, and `branch: none
(<why>)` once a landing, a later scan or a discard removed it.

**Cleanup and recovery.** A scan puts a project's run directories in order: on TUI start
(experimental flag on, off the render thread, one status line when it did something),
on `task list` and on `task run` (a summary on stderr; stdout and `--json` are
unchanged). It is cheap by default (a directory listing and lock probes; git only for a
run that needs it) and does the following.

- *Dead runs.* A record that says `preparing` or `running` whose `run.lock` is free, whose
  `land.lock` is free and whose systemd scope unit (when one is recorded, and equals the
  name rebuilt from the run id and the project) is not active is finished as `crashed`
  (outcome `crashed`, a synthesized `failed` report unless the agent left a valid one, a
  warning). Its commits beyond the base are tracked as `gsd-oneoff/<run-id>` as at a normal
  finish, also with findings of the planted-file check, and only then is its clone
  removed, when nothing else in it is lost. A refused tracking or a git that
  gives no answer keeps the clone and records the reason in `tracking_note`. Findings keep the
  clone too, because it cannot be checked while they are there. A crashed run's
  kept clone is judged again at every scan and goes as soon as nothing in it would be lost, unless another run continues the crashed one: then a landing in that chain
  decides. A clone that cannot be looked at is not taken for a missing one: the run is left
  alone, with a warning. A lock that cannot be probed, a held land lock, an active or
  unprobeable scope, or a process that works in the clone each mean the run is not touched at
  all; the scan warns about the scope and names the process, and a later scan recovers the run
  once they have ended. A crashed run can be
  resumed (`task resume`, `u`).
- *Landed runs from before.* A finished run with a recorded merge or push that still has
  its clone (a leftover from before the slim existed) is slimmed. A slim that was cut
  short is finished by the next scan wherever it stopped, for a recovered crashed run too.
  A clone goes in three steps: it is renamed to `work.aside`, then it is checked there, and
  only when it may go is it renamed to `work.removing` and deleted. What is written to `work`
  after the first step was not checked, so it stays, and is listed with a reason. A clone that
  has to stay gets its name back, also when the program was killed in between: the next landing,
  discard or scan sees to that before anything else, and it never replaces a `work` that holds
  something. A `work.removing` is deleted without another look. A run directory goes the same
  way, as `<run-id>.aside` and `<run-id>.removing`, and a run's branch is renamed to
  `gsd-oneoff/<run-id>.aside` before it is checked and deleted. A finished run that did not crash and that nothing landed keeps its clone: that is the
  unmerged work, and a resumed run is not slimmed before a run in its chain lands. A free `run.lock` of
  every finished run is removed first, whatever else happens to the run. Stale `.tmp*`
  files, stop requests and `inbox/` of finished runs are removed, and the resolver clone of an unlanded run's failed attempt is removed only
  when nothing in it is lost. The tracked branch of a
  landed run that is still there is deleted under the same conditions as after a landing.
- *Runs already in their target.* A finished, not-paused run that made commits, whose
  recorded dispatch branch still exists and has the run's head among its ancestors (a
  manual merge or fast-forward), is recorded as `already-landed`, its tracked branch is
  deleted and it is slimmed, exactly as `task land merge` does. While a rebase or a bisect
  has yet to put the branch back, that is no proof and nothing is recorded. The same goes for a run
  that a successor continued, paused or not and with or without commits of its own, once a
  run later in its resume chain has landed (merged or already-landed, not pushed) in a
  branch that holds its head; every link of the chain must be confirmed from both sides
  (`resumed_by` and `resumed_from`) and a walk follows at most 32 links. The scan takes the
  land lock without waiting and skips a run whose lock is held. A plain run with a
  detached or legacy target, a target branch that is gone or a run's own, or no commits is
  left alone, and
  so are a paused run that no landed successor continues and a run whose successors have
  not landed (discarded, failed or only pushed).
- *Orphans.* A directory named like a run id with no `run.json`, with no lock held (its own
  `run.lock` and `land.lock`, and without a `run.lock` also the project's `oneoff.lock`, which
  older versions used)
  and untouched for more than an hour (the daemon creates its directory before its lock)
  has its clone's commits preserved as `gsd-oneoff/<dirname>` first, also with findings (a branch of
  the clone that git cannot read keeps the directory and warns, and so do a scope of the run that is
  up and git data of the clone or the project that is not its own), and is then
  removed when nothing else in it is lost. With findings the directory stays, with a warning. A
  directory whose `run.json` is there but cannot be read (damaged, or written by a newer version) is not an orphan: it
  stays until you discard it, with a warning that names the file. Other entries are never
  touched.
- *Retention.* Finished records age out after 30 days or beyond the newest 50 per
  project, and only when they are terminal and clean: no clone and no
  `gsd-oneoff/<run-id>` branch. When git cannot say whether that branch exists, the record
  stays. The limits are constants; the config file has no one-off
  section.

**What is never deleted unasked.** Only an explicit `task land discard` (or `D`) deletes work
that exists nowhere else. Everything else, a landing, a push, the scan, a crash recovery,
deletes a clone, a resolver clone or a run dir only when all of this holds:

- No scope of the run is active, each one that was recorded answers, and no process of yours
  works in the clone, runs from it or has a file in it open. A process that is gone within two
  seconds is waited for. This is asked before the clone is set aside and once more after that.
  A process that cannot be looked at and may be of the run counts as one that works in the
  clone. Only an explicit discard can carry your word that it has nothing to do with the run.
- The git data of the project and of the clone is its own (see
  [DRIVER-SANDBOX.md](DRIVER-SANDBOX.md#own-git-data)): otherwise neither proves anything.
- The planted-file check finds nothing in the clone that git could act on and saw all of it, and no
  other git repository and no worktree outside the clone hangs on it. Only this removal depends on the
  check: a run with findings lands, and its clone stays until they are gone or you discard the
  run. A hook of the clone that the project has under the same name with the same bytes is no
  such finding here, as the hooks are that git-lfs writes into both.
- The clone's `.git`, and that of each worktree in it, has no file but what git, git-lfs and
  the tools the planted-file check knows write there themselves. A lock file, an object in
  `lost-found` and a patch that was being edited keep the clone as well.
- No directory that git takes for a submodule has a file in it: git lists none of those.
- Every commit in the clone is in a branch or tag of the project: those of every branch, tag,
  detached HEAD, linked worktree and stash, and also those only a reflog still names, such
  as an amended commit. The refs that belong to one worktree alone count for every worktree of
  the clone, also for one whose folder is gone: `refs/worktree`, `refs/bisect` and
  `refs/rewritten`. A project branch that a rebase or a bisect has yet to put back does
  not count.
- The project has every tag of the clone, under the same name and at the same object.
- Every LFS object of the clone is in `lfs/objects` of the project's git directory, with the
  same bytes. A landing brings those that its commits name (see "Files in Git LFS" above), so an
  object keeps the clone only when it could not be brought or when no landed commit names it.
- Nothing is uncommitted: no changed, staged or untracked file, in the clone and in each
  worktree in it, whatever its name is. A file in Git LFS that holds the content of the object
  its pointer names is not changed by that; the next point decides about it.
- Every tracked file has the bytes that the project can give back: what git writes for the
  commit, the committed blob itself, or an LFS object the project has. The time and size by
  which git calls a file clean are not enough.
- No ignored file is under a `.planning/` folder. Planning files are a run's work whatever
  ignores them, so in a project that ignores `.planning/` a run that wrote there keeps its
  clone. Other files that a committed `.gitignore` ignores (build output, caches) do not keep
  a clone: the project declares them reproducible. What only the clone's
  `.git/info/exclude` or a `.gitignore` that is not committed ignores counts as untracked,
  with one limit: an untracked directory that a tool marked as its cache does not keep a
  clone. Such a directory has a `.gitignore` with the one pattern `*` (comments may stand
  beside it) and a `CACHEDIR.TAG` with the
  [standard signature](https://bford.info/cachedir/), both regular files, and no tracked file.

A question that git or the disk does not answer counts as a no. A clone that is kept says so
with the reason, the number of files and some of their names, in the output of what kept it
and from then on in `task list`, `task status` and the TUI. Work a landing already put on
your branch stays there either way.

The binary additionally reads `dirs::data_local_dir()` (typically `~/.local/share` on Linux) to choose the log directory `gsd-meta-manager/`. If `dirs::data_local_dir()` returns `None`, logs are written to `/tmp` (see `src/main.rs`). `RUST_LOG` controls the log filter. When it is unset or empty the filter is `error,gsd_meta_manager=warn`: errors of every crate and the warnings of this one, among them each update or draw that took more than 100 ms and the loss of the terminal.

## Required vs optional settings

Nothing is strictly required for the binary to start. Specifically:

- The config file is **optional** — a missing file produces an in-memory default `Config { version: 2, projects: {}, preferences: Default::default() }` (`load_config` in `src/config.rs`).
- All `preferences` fields default through `#[serde(default)]`.
- All env vars listed above are optional — each has a fallback.

Settings that are required only for specific features:

| Setting | Required for |
|---------|--------------|
| `preferences.hooks.pre_create` / `post_create` | Running custom commands around `gsd-meta-manager`'s "create new project" flow (TUI `c` key). |
| `$TMUX` | Switching to an existing Claude session pane (tab-switching) and opening a launched session in a tmux window. With `$TMUX_PANE`, switching also moves the user's own terminal to another tmux session of the same server. |
| `$HERDR_ENV` (equal to `1`) with `$HERDR_SOCKET_PATH` | Switching to an existing Claude session pane inside herdr, and opening a launched session in a herdr tab. |
| `$TERMINAL` or one of `kitty`/`alacritty`/`gnome-terminal`/`xterm` on `$PATH` | Launching a new terminal window for a Claude session from the TUI. |
| `$VISUAL` or `$EDITOR` or `vi` on `$PATH` | Opening files in an external editor from the TUI. |

## Defaults

The defaults declared in source (`src/config.rs`):

| Setting | Default | Source |
|---------|---------|--------|
| `version` | `2` | `Config::new` |
| `projects` | `{}` (empty map) | `Config::new` |
| `preferences.hooks.pre_create` | `None` | `HooksConfig::default` |
| `preferences.hooks.post_create` | `None` | `HooksConfig::default` |
| `preferences.gsd_integration` | `false` | `Preferences::default` |
| Config path | `dirs::config_dir() + "gsd-meta-manager/config.json"` | `Config::default_path` |
| Log directory | `dirs::data_local_dir() + "gsd-meta-manager/"` (one file per day, at most the newest 14 are kept) | `src/main.rs` |
| Log filename pattern | `gsd-meta-manager.log.<YYYY-MM-DD>` (only files that begin with `gsd-meta-manager.log` are ever deleted) | `src/main.rs` |
| Session poll interval (TUI) | ~5s (auto-registration of Claude sessions) | `src/main.rs` |
| Render tick interval | 250 ms | `event_bus.spawn_tick(250)` in `src/main.rs` |
| Editor fallback chain | `$VISUAL` → `$EDITOR` → `vi` | `src/main.rs` |
| Terminal fallback chain | the innermost multiplexer's new window or tab (tmux or herdr, when inside one) → `$TERMINAL` → `xdg-terminal-exec` → `x-terminal-emulator` → `kitty` → `alacritty` → `ptyxis` → `gnome-terminal` → `xterm` | `src/multiplexer/mod.rs` (`plan_launch`), `src/multiplexer/gui.rs` (`rank_gui`), `src/ui/screens/detail.rs` (`FALLBACK_TERMINAL_CANDIDATES`) |

## Per-environment overrides

There is no first-class notion of development/staging/production environments in this binary — it is a single-user TUI. The supported overrides are:

- **Per-invocation config override**: pass `--config /alternate/path/config.json` to use a different registry without modifying the default file. Useful for keeping work and personal projects separate, or for integration tests.
- **Per-platform paths**: the defaults adapt automatically because they are derived from the `dirs` crate (`config_dir` and `data_local_dir`), so the same binary picks `XDG`-style paths on Linux, `Application Support` on macOS, and `%APPDATA%` / `%LOCALAPPDATA%` on Windows without configuration.
- **Atomic writes**: `save_config` uses `tempfile::NamedTempFile` plus `persist` (rename) to update the config file atomically, so a partial write cannot corrupt the registry. A symlinked `config.json` stays a link, and the file it points to is updated. Every registry write re-reads `config.json` and applies only its own change, so an entry another process added or removed is kept: the TUI does it through `update_config`, and the CLI `add` and `remove` load the file immediately before they save. The TUI also adopts edits other processes make, within one session poll (about 5 seconds). Writers are not locked against each other, so two writes landing within the same few milliseconds can still lose one. A `config.json` that does not parse is never overwritten.

## Unsetting a value (Config tab)

`x` unsets the selected row: it removes the key from `.planning/config.json`, or from `$GSD_HOME/.gsd/defaults.json` in the global scope. Leave a key unset when you want it to follow GSD: the project then uses GSD's default, also after a GSD update changes that default. For the keys GSD merges from `$GSD_HOME/.gsd/defaults.json` (such as `model_profile` and `granularity`), the project uses that file's value when it has one.

The status line then names what applies, where the row knows it:

| Status | Meaning |
|---|---|
| `mode is unset; GSD default applies: interactive` | GSD's built-in or derived default |
| `model_profile is unset; global value applies: budget` | the value of `$GSD_HOME/.gsd/defaults.json` |
| `commit_docs is unset; .planning/ is gitignored, so GSD uses: false` | GSD's rule for a gitignored `.planning/` |
| `<key> is not confirmed unset: …` | gsd-tools reported success, but the file still shows a value or could not be read again; press `r` |

Some rows refuse, change nothing and say `<key> stays set: <reason>`:

| Row | Scope | Reason |
|---|---|---|
| `capabilities.strict_known_registries` | both | Without it, capabilities install from any source, so one keypress must not lift it. Use `gsd-tools config-set` (`config-save-defaults` for the global file). |
| `sub_repos` | project | `gsd-tools config-set` does not accept the key. GSD moves it to `planning.sub_repos` on its next run; unset it there. |
| `sub_repos` | global | `gsd-tools config-save-defaults` does not accept the key. Delete it from `$GSD_HOME/.gsd/defaults.json` by hand. |
| the nine search-provider keys | global | GSD keeps no API keys as global defaults and leaves a stored one alone. Delete it from `$GSD_HOME/.gsd/defaults.json` by hand. |
| `review.reviewer_instances` | project | gsd-tools can only remove an instance's fields, and `/gsd-review` rejects the empty instance that leaves. Delete it in `.planning/config.json`. |
| `review.reviewer_instances` | global | Only when gsd-tools cannot remove what it holds: an instance without a field, one with a field other than `cli`, `model` and `agent`, or a name gsd-tools does not accept. Edit `$GSD_HOME/.gsd/defaults.json`. |
| `agent_skills` | project | Only when it is not an object, or an agent type is not made of ASCII letters, digits, `_` and `-` (or starts with `-`): gsd-tools cannot address such an entry. Edit `.planning/config.json`. |
| `agent_skills` | global | The same, but a type may start with `-`. Edit `$GSD_HOME/.gsd/defaults.json`. |
| `parallelization.<member>` | both | Only when the `parallelization` value is malformed. Unset the `parallelization` row instead. |
| `Not modelled` rows | both | This build does not know the key. Use `gsd-tools config-set` (`config-save-defaults` for the global file) or edit the file. |

## Secret values in GSD project config (Config tab)

A GSD project's `.planning/config.json` (and `$GSD_HOME/.gsd/defaults.json`) can hold API keys. The Config tab (`7:Cfg`) never draws one — not in a row, not in the edit prompt, not in a status message, and not in the log file. Assume anything the TUI draws ends up in a screenshot or a screen share.

**Which keys are secret.**

- Nine keys by name, all gsd-core search providers: `brave_search`, `firecrawl`, `exa_search`, `tavily_search`, `ref_search`, `perplexity`, `jina`, `serply_search`, `keenable_search`. Each holds the provider's API key, or `true` / `false` to override gsd-core's auto-detection of `<X>_API_KEY` / `$GSD_HOME/.gsd/<x>_api_key`. A path counts by its first segment, so `keenable_search.value` is secret and `agent_skills.jina` is not.
- Any key this build does not model (a `Not modelled` row, or a member nested inside a read-only JSON value such as `review.reviewer_instances`) whose full dotted path contains, case-insensitively, `api_key`, `apikey`, `api-key`, `token`, `secret`, `password` or `passwd`.
- Six gsd-core keys match those markers but hold budgets, numbers or file paths, not secrets, and are shown normally: `review.max_prompt_tokens`, `review.max_prompt_tokens_per_reviewer` (and its `.<slug>` entries), `statusline.show_context_tokens`, `workflow.smart_zone_tokens`, `hooks.secret_read_exempt` (repo-relative paths of committed files) and `review.context_window_tokens` (and its `.<slug>` entries).

Detection is by key name only. A secret stored under an innocent name, or embedded in another value (for example inside `workflow.test_command`), is displayed like any other value.

**What is displayed.**

| Stored value | Shown as |
|---|---|
| a key (any non-empty string, or any number, list or object) | `∙∙∙∙∙∙∙∙ (set)` |
| `true` / `false` | `true` / `false` (the auto-detection override carries no secret) |
| `null`, missing, or `""` | `(unset)` |

The mask is always exactly eight bullets. Unlike gsd-core's own `****<last-4>`, it shows no trailing characters and no length: the last four characters leak part of the key, and the length reveals the provider's key format. Nothing in the TUI needs to tell two keys apart.

**Editing a secret row.** Only in the project scope: in the global scope the nine search-provider rows are read-only, because GSD keeps no API keys as global defaults. For a key that all projects share, set `<X>_API_KEY` or write it to `$GSD_HOME/.gsd/<x>_api_key`.

- `Enter` opens an EMPTY prompt — the stored key is never pre-filled. Each typed character is shown as one `∙`.
- `Enter` again stores what you typed (surrounding whitespace is trimmed). Typing exactly `true` or `false` stores that override as a boolean; anything else is stored as the key.
- An empty `Enter` keeps the current value and says `<key> unchanged`. It never clears a key.
- `x` unsets the value, as on any other row.
- A project save refuses, naming the key and never the value, a key gsd-tools would store as another type: all digits (a number), `null`, a leading `[`/`{` that is valid JSON, or a leading `-` (gsd-tools would read it as a flag). `true`/`false` stay the override, as above.

**Storage.** The key is still written in plaintext to `.planning/config.json` — masking is a display rule. As gsd-core itself states, that file is the security boundary, so its permissions are yours to set.

A project save hands the key to `gsd-tools config-set` as a command-line argument, because gsd-tools has no stdin form. While that child runs (about 150 ms), other local processes of any user can read it from `/proc/<pid>/cmdline` on Linux unless `/proc` is mounted with `hidepid`. GSD's own /gsd-settings flow passes keys the same way. A gsd-core before 1.26.0 echoes some keys in plaintext, so gsd-tools' output is redacted before it reaches the status line or the log. A global save never carries an API key.

**How a save works.** The Config tab writes neither `.planning/config.json` nor `$GSD_HOME/.gsd/defaults.json` itself. It applies your edit to a fresh read of the file, diffs the two, and lets your own gsd-tools make the change (`${CLAUDE_CONFIG_DIR:-~/.claude}/gsd-core`, then `${CODEX_HOME:-~/.codex}/gsd-core`, then an absolute `PATH` entry; never one the project ships). Afterwards it reads the file again. An edit may take 3 s; a save is refused before anything runs when no gsd-tools is installed, `node` is not on `PATH`, or the file no longer parses.

*A project edit* is one call per changed key: `config-set <key.path> <value>`, `config-set <key.path> null` to unset it (`agent_skills` takes one such call per agent type), `config-set-model-profile <profile>` for `model_profile`. The children run in the project root with the GSD workstream/session variables removed. The save is also refused when `.planning/active-workstream` names a workstream or a value would be retyped (above). A gsd-tools error is shown as `Config NOT saved: <its last stderr line>`, or `Config partly saved (k of n changes): …` when earlier keys already landed. Keys gsd-core does not know (at 1.26.0, for example `context_profile`) fail this way, in both scopes.

*A global edit* (`g` switches the scope) is one `config-save-defaults <JSON patch>` with only what changed, and `null` for a key to remove. It needs GSD 1.26.0 or newer; with an older one the status line says to update GSD, and nothing is written. gsd-core merges the patch into the file, so all other keys stay, and values keep their type (the text `12` stays text). The child gets the home of the file the tab loaded as `GSD_HOME` and runs in that folder, so an active workstream of the project does not matter. A save that did not happen says `Defaults NOT saved: <reason>`, also when gsd-core skipped a key. On a timeout, a GSD install or another save may hold gsd-core's lock. `Defaults saved, but: <warning>` means the file was written and gsd-core reported a problem after that.

**One value for every project.** `gsd-meta-manager config set <key> <value> --all`, `config unset <key> --all` and `a` on the Config tab give every registered project the same value, or remove the key. `a` takes the selected row as the tab shows it, in the project or the global scope; it first looks at the projects and asks, with the number of projects that will change (not if you have moved on to something else by then), then works in the background and reports how many changed, had the value and failed. Both use the same code, and each change is the `config-set` call of a normal save, with 15 s per project.

- A project counts as changed only after gsd-tools succeeded and the file, read again, holds the value. A missing or unreadable folder or `config.json` is a failure; the file is never created.
- The value is read as gsd-tools reads it, and it is refused before any project is touched when the key takes another type (`workflow.auto_prune_state yes`).
- API keys are refused for more than one project, for setting and for unsetting.
- Nothing is committed in the projects.
- `parallelization` is saved as a whole, so its other members are kept. `agent_skills` is unset one agent type after the other. gsd-core refuses whole sections (`workflow`) and families such as `effort`: set their members one by one.
- `a` does not unset `capabilities.strict_known_registries`, because that would allow capabilities from any source in every project. The command does.

**Logs.** When a `config.json` or the global `defaults.json` fails to parse, the log line and the Config tab name only the error category and its line and column, never the offending value.

## Related files in the repository

- `src/config.rs` — `Config`, `RegisteredProject`, `Preferences`, `HooksConfig` types; `default_path`, `load_config`, `save_config`, `update_config`.
- `src/cli.rs` — `clap` definitions for `--config`, `add`, `remove`, `list`, `config`.
- `src/config_apply.rs` — one GSD config value for many projects, behind `config set`, `config unset` and `a` on the Config tab.
- `src/main.rs` — log directory setup, editor launch, TUI bootstrap.
- `src/project_creator.rs` — `pre_create` / `post_create` hook execution and `GSD_PROJECT_*` env vars.
- `src/state_reader/config_json.rs` — separate concern: parses each registered project's own `.planning/config.json` (GSD project config), not the meta-manager's config. `$GSD_HOME/.gsd/defaults.json` is also read here.
- `src/state_reader/config_set.rs` — plans the gsd-tools calls that save an edit, for a project and for the global defaults.
- `src/state_reader/config_secrets.rs` — which GSD config keys are secret (the explicit list, the name heuristic and its exemptions) and the masking the Config tab applies to them.
- `Cargo.toml` — declares the `version` printed by `--version`.

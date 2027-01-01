# Driver sandbox

The experimental driver runs an unattended `claude` session against one of your registered
projects. This page describes how the launcher contains that session on Linux, what the TUI tells
you when a protection is missing, and which risks stay open by design.

The sandbox narrows what a driven agent can reach. It is **not a complete isolation boundary**: read
[Driver sandbox: residual risks](#driver-sandbox-residual-risks) before you point a driver at a
project you do not control.

## What the sandbox does

A sandboxed launch (`bwrap` inside a `systemd-run --user --scope` unit) gives the agent:

- **A network namespace with no network.** The only way out is a small in-sandbox bridge
  (`gsd-meta-manager bridge`) that carries TCP to two proxies the launcher serves on unix sockets:
  an inference proxy for `api.anthropic.com` and a CONNECT proxy for the egress allowlist
  (see [Egress allowlist](#egress-allowlist)).
- **Its credential outside the sandbox.** The run token stays in the launcher. The agent sees a
  fixed dummy value; the inference proxy drops any `authorization` or `x-api-key` the agent sends
  and injects the real token itself. The proxy forwards only `POST /v1/messages` and
  `/v1/messages/count_tokens`; every other path answers `403`, and a request that carries
  `mcp_servers` or a server-side tool other than `web_search` is refused.
- **A replaced `/run`, `/tmp`, `$XDG_RUNTIME_DIR` and `$HOME`.** Each is a tmpfs. `$HOME` gets a
  read-only allowlist re-bound on top of it (the `claude` install, `node`, the Rust toolchain, the
  GSD and rtk files, the `gsd-meta-manager` binary); everything else in your home directory,
  including dotfile credential stores, is simply absent. A symlink in an allowlisted directory that
  points out of the allowlist is not followed and dangles inside. A tool that is itself a symlink
  (an `npm` upgraded into a user prefix, for example) stays one when its target is visible inside.
  A tool that `PATH` finds below `/run`, `/tmp` or the runtime directory (the per-shell directories
  of `fnm`) is reached through its real directory, which the launch adds to the agent's `PATH` when
  the sandbox shows it; otherwise the launch prints the tool's name. A per-run `~/.gitconfig`
  carries only your `user.name` and `user.email`.
- **Gate policy it cannot turn off.** The gate hooks and the deny rules for the agent-to-agent tools
  (`Cron*`, `RemoteTrigger`, `SendMessage`, `ListAgents`, `ScheduleWakeup`, `DesignSync`,
  `mcp__claude_ai_*`) live in a managed settings file bound read-only at `/etc/claude-code`, so a
  nested `claude` with another config directory still fires them. The run's folder takes the place
  of the host's own `/etc/claude-code`, whose policy is carried over. `managed-settings.json` and
  the files in `managed-settings.d` are merged as Claude Code merges them; the one exception is a
  host `hooks` or `permissions` value of the wrong shape (a value that is not an object, a hook
  event that is not a list, a malformed matcher entry, a permission list that is not a list of
  strings, or a permission setting that is neither a string nor a boolean), which is dropped so it
  can never displace the gate hooks or the deny rules; well-formed entries beside it still merge.
  `CLAUDE.md` and `managed-mcp.json` are copied, so a restriction on MCP servers holds inside as
  well. The copy leaves out the `env` and `headers` of every server, because they can hold
  credentials the agent could read; a server that needs them does not work inside. Every other field
  is copied as written, so a credential in `args` or in a URL is readable inside. Any other file in
  the host's folder does not reach the sandbox. When your own settings set `disableAllHooks`, your
  hooks stay off in a run and the gate stays on.
- **Read-only planted-file paths** inside the project (see [Planted-file guard](#planted-file-guard)).

A launch on a host that cannot do this is refused unless you pick **Launch UNSANDBOXED** (or pass
`--unsandboxed`), which asks a second time and lists what the run would lack. A project whose git
directory lies outside its folder, such as a submodule checkout, is refused as well: the sandbox
shows the agent only the project folder, so it could not commit. Launch from a normal clone.

## Relocated host directories

`CLAUDE_CONFIG_DIR` and the XDG base-directory variables move where Claude Code and the host's
tools keep their files. The launcher follows them with one rule: a value counts only when it is
**non-empty and absolute**; a blank or relative value (and a literal `~/x`) is treated as unset, as
Claude Code itself does, and the default under `$HOME` is used. It applies to `CLAUDE_CONFIG_DIR`
(default `~/.claude`), `XDG_CONFIG_HOME` (`~/.config`), `XDG_DATA_HOME` (`~/.local/share`),
`XDG_CACHE_HOME` (`~/.cache`) and `XDG_RUNTIME_DIR`.

`GSD_HOME` follows gsd-core's own rule instead: unset or empty means `$HOME`, and any other value is
used as given, by the same resolver the Config tab uses for `$GSD_HOME/.gsd/defaults.json`. GSD keeps its
store at `$GSD_HOME/.gsd` and its global capability ledger at `$GSD_HOME/.gsd-capabilities.json`, both
directly in the GSD home. The driver inherits `GSD_HOME`, so both entries are bound read-only next to
`~/.gsd` and `~/.gsd-capabilities.json`. A relative value adds no bind.

What follows `CLAUDE_CONFIG_DIR`: the host-token fallback (`${CLAUDE_CONFIG_DIR:-~/.claude}/.credentials.json`,
read at launch, on every auth relaunch and by the egress server, and reported by `driver auth status`),
and the links and settings the per-run config directory is seeded from. When the variable is set there
is no fallback to `~/.claude`: the launch uses that profile's account or none.

**Binds and masks are the union of the default and the relocated location**, so nothing that was bound
or masked before is dropped:

- the GSD entries (`agents`, `commands`, `skills`, `gsd-core`, `get-shit-done`, `hooks`, `scripts`,
  `.gsd-profile`) of both the configured Claude root and `~/.claude`, and the rtk config of both
  `~/.config/rtk` and `$XDG_CONFIG_HOME/rtk`, are bound read-only (a hook that names `~/.claude/hooks/...`
  keeps working on a profile host);
- `.gsd` and `.gsd-capabilities.json` of both `$HOME` and an absolute `$GSD_HOME` are bound read-only;
- the per-run tmpfs for the cache and the rtk data exist at both the default and the relocated paths;
- a relocated XDG directory, every Claude root and a relocated GSD home are never bound as a whole (a tool installed under one
  gets only its own file bound), and their credential stores join the no-overlap rule;
- the stored run token is masked wherever its resolver puts it, and the default `~/...` credential masks stay.

Where a relocated path lies decides what happens to it:

| What | Where | Treatment |
|------|-------|-----------|
| A Claude root | under `$HOME` | Its GSD entries are bound read-only like any `$HOME` entry. |
| A Claude root | under `/tmp` | Its GSD entries are re-bound read-only; `/tmp` is already an empty tmpfs. |
| A Claude root | elsewhere (and not `/`, not an ancestor of `$HOME`, `/tmp`, a toolchain or this binary) | An empty 1 MiB tmpfs hides it; only its GSD entries that exist are re-bound read-only. |
| A Claude root | `/` or an ancestor of `$HOME`, `/tmp`, a toolchain or this binary | Nothing: a tmpfs there would hide the sandbox's own footing. |
| Its `.credentials.json` and `.claude.json` | outside `$HOME` and `/tmp` | Masked with `/dev/null` whenever they exist. |
| Relocated `gh`, `gcloud`, `glab-cli`, `git` and `keyrings` directories | outside `$HOME` and `/tmp`, existing | An empty tmpfs hides each. Masking `git` also keeps the host git config (aliases, includes, `credential.helper`) away from the driver. |
| Relocated cache and rtk data | under `$HOME`, or elsewhere and existing | A per-run tmpfs. |
| `.gsd` and `.gsd-capabilities.json` of `$GSD_HOME` | under `$HOME` | Bound read-only like any `$HOME` entry. |
| `.gsd` and `.gsd-capabilities.json` of `$GSD_HOME` | elsewhere (`/tmp` or outside both), existing | Re-bound read-only, so the `/tmp` tmpfs or a Claude-root tmpfs cannot hide them. `GSD_HOME` itself never gets a tmpfs, because it may hold the project. When `GSD_HOME` is the project root, its `.gsd` is read-only inside the sandbox too. |

Under `$HOME` nothing needs masking: the `$HOME` tmpfs already hides every path that is not bound.

## Protections and `protections_absent`

Every launch records `protections_absent` in its run files: the protections that launch did not
have, in the fixed order below. The Driver tab shows it on the posture row (`absent: ...`), the
launch form shows it on the sandbox line, and the unsandboxed confirm repeats the full list.

`protections_absent` is kept apart from `sandbox_missing`. `sandbox_missing` names missing host
tools (`bwrap`, `systemd-run`, `user-systemd`), the causes; `protections_absent` names the effects.
A key that is absent from the run means "not recorded" (a run older than this feature); an empty
list means "lacked nothing".

| Word | What is missing when it is listed |
|------|-----------------------------------|
| `net-isolation` | The agent shares the host network namespace; nothing stops it reaching localhost or LAN services. |
| `egress-proxy` | No launcher-side CONNECT proxy: the egress allowlist is not enforced and the agent can reach any host the machine can. |
| `token-injection` | The run token is in the agent's environment (readable from `/proc/<pid>/environ`) instead of staying in the launcher, and the inference path filter does not apply. |
| `home-allowlist` | `$HOME` is not replaced by a tmpfs with an allowlist: the agent can read your home directory, including credential files. |
| `run-tmpfs` | `/run`, `/tmp` and the runtime directory are the host's: sockets such as the Docker socket, D-Bus and agent sockets are reachable. |
| `planted-file-ro` | The project's git config, hooks and `.claude` settings paths are writable. Detection after the run still happens (it is host-side). |
| `managed-settings` | The gate policy is not bound at `/etc/claude-code`, so a nested `claude` can run without the gate hooks. |
| `registry-overlay` | The cargo registry and git caches are bound read-only instead of as a throwaway overlay, so a build inside the sandbox that needs to write there fails. |

Which words appear:

- A **degraded** (`--unsandboxed`) launch lists **all eight**.
- A sandboxed launch on a full host lists none.
- A sandboxed launch on an **old bubblewrap** lists only `registry-overlay`. Overlay mounts need
  bubblewrap 0.11.0 or newer plus a working dry probe; the launcher feature-detects both. Every
  other protection works on older versions, including 0.9.0 (Ubuntu 24.04).
  `managed-settings` is therefore never listed for a sandboxed launch.

## Egress allowlist

The default is **empty: no CONNECT egress at all**. A project opts in through
`driver.egress` in the manager config, using named presets and extra hosts:

| Preset | Hosts |
|--------|-------|
| `rust` | `index.crates.io`, `static.crates.io`, `crates.io` |
| `github-read` | `github.com`, `codeload.github.com`, `objects.githubusercontent.com` |
| `npm` | `registry.npmjs.org` |
| `python` | `pypi.org`, `files.pythonhosted.org` |

The key shape, validation rules and an example are in
[CONFIGURATION.md](CONFIGURATION.md); they are not repeated here. The active list is recorded on
the run as `egress_allow` and the Driver tab shows its size (`egress <n> hosts`).

How the CONNECT proxy decides:

- Port 443 only, and only hosts on the run's list.
- A name that resolves to a loopback, link-local, private or reserved address is refused (DNS
  rebinding).
- `api.anthropic.com` is **never** reachable through CONNECT, whatever the list says. All inference
  goes through the inference proxy, which is the one place the token is added.
- Every request is logged; headers are not. The log (`egress.log`) is capped at 8 MiB and rotated
  once to `egress.log.1`, so it holds at least the most recent 8 MiB. Refused requests take at most
  a quarter of each file; later ones are counted in a line before the next carried-out request, so a
  flood of junk requests cannot hide an allowed `CONNECT` or an inference call.

## Auth posture

A launch authenticates the agent one of two ways, recorded as `auth` on the run and shown on the
posture row:

- **`setup-token`**: a long-lived token you stored with `gsd-meta-manager driver auth setup`. It is
  minted for inference only (`user:inference`).
- **`host-token`**: the login token your own Claude Code install holds. It carries a wider
  server-side scope (sessions, connectors, plugins, profile and more).

The host-token fallback reads `${CLAUDE_CONFIG_DIR:-~/.claude}/.credentials.json` (see
[Relocated host directories](#relocated-host-directories)). It is kept so a launch works before you run
setup, but the Driver tab then
shows `auth host-token  run driver auth setup`. Run `driver auth setup` once to narrow the
server-side scope of the credential the launcher holds.

Either way the token never enters the sandbox (see above) and the inference proxy's path filter
applies, so even the host token can only reach `/v1/messages`. The setup-token is defence in depth
for the credential itself: if the launcher's token ever leaked, its scope would be inference only.

## Planted-file guard

A driven agent can write files that a later host-side tool will trust: a `.git/config` with a
`core.fsmonitor`, a git hook, a `.envrc`, `.vscode/tasks.json`, `.mcp.json`, a worktree pointer.
The guard works in two halves.

**Inside the sandbox**, where the path already exists, the launcher binds it read-only (and binds
its parent so it cannot be renamed away): `.git/config`, `.git/hooks/`, `.claude/settings.json`,
`.claude/settings.local.json` and `.claude/{hooks,agents,commands}/`. Paths GSD itself writes
during normal work (`.planning/`, `CLAUDE.md`, `.claude/skills/`) stay writable.

**After every launch**, the launcher compares the checkout with what it recorded before the launch.

- **Git directories, in full:** the project's own, those of its linked worktrees and submodules, and
  every other folder in the project that git would take for a repository, whatever its name and at any
  depth: a nested repository, a bare one, or one kept as a test fixture. They are all judged by one
  rule. Everything new or changed there is a finding unless it is **plain data**: what git, git-lfs, GSD and
  Claude Code write in the course of ordinary work, each at its own place, a regular file or folder of
  the expected type, and with content that fits. Examples are objects, refs, logs, the index, `HEAD`,
  `packed-refs`, `FETCH_HEAD`, lock and temporary files, git-lfs's objects, the ids `git subtree split`
  keeps, and GSD's notes. The files git-lfs keeps for a while may have any name, but not an execute
  bit. A `config`, a hook, a pointer that leads out of the repository it belongs to, a link, an entry
  that cannot be read and any name the launcher does not know are findings. A link is compared by its
  target. A git config that is a link is compared by its content as well, with everything that includes.
- **A new submodule or worktree:** the `config` git writes for a submodule, and the `config.worktree` of
  a linked worktree, are findings only for a key that is not known to be harmless, or when the file
  cannot be read in full. `core.worktree` is accepted only when it names the submodule's own folder in
  the project, reached without links.
  The remotes and branches in such a config may name a server or a path outside the project. An address
  that leads into the project, or that cannot be resolved, is a finding, unless the project's own
  `.git/config` has the same one as the address of a submodule.
- **A worktree that was moved** lists only its old `.git` file, as removed, when its git directory names
  the new one in the project and that one leads back to it. Any other change of that pointer is a finding.
- **The rest of the checkout:** new repositories, new or changed nested `.git` entries, a folder that can
  no longer be listed, and the files named above that lie outside the git directories. When the
  project's own folder is laid out as a repository, its entries that belong to one are compared like
  those of any other; the rest of it is the project's own files. Changed files in a folder that
  `core.hooksPath` names inside the project are listed only, because such hooks are often tracked files.
- **Keys that run programs:** every git config that is new or changed is searched for keys that execute
  programs (`fsmonitor`, `hooksPath`, `sshCommand`, `pager`, `editor`, `alias`, `filter.`, `textconv`,
  `credential`, `include` and the like).

The comparison reads files only and never runs git. **Findings are a notice:** they are recorded on the
run as `planted`, logged, and shown on the Driver tab as `PLANTED <n>` in the warning style. No launch,
push or landing waits for them. Only an entry that leads git out of the repository stops a push or a
landing, see [Own git data](#own-git-data). Some findings **git could act on**: what is new or changed in
a git directory and not plain data, a new repository or pointer, a config key that runs a program, the
`.gitattributes` at the top of the project, a folder that can no longer be listed, and a checkout that
became too large to look at in full. Only these decide anything: a push names them and gives the git in the project no transport
(see below), and a hook among them does not start when a one-off run is landed. The other findings, among
them everything that is only gone, are for you to read.

**Repositories that belong to the project** list nothing. How the launcher knows them:

- One that was there at launch has the same entries as before the launch. Test fixtures that are bare
  repositories, for example, stay quiet until something in them changes that is not plain data.
- One that git checked out in a new linked worktree of the project, because the project tracks its files,
  has the same entries as the one at the same place of the project's folder before the launch, and no key
  that runs a program. One with anything else in it is new.
- Without earlier records to compare with, its age is unknown and is not asked for. Every config is
  searched for keys that run programs, and a pointer that leads out of the repository it belongs to is
  a finding, as for the project's own git directory. An ordinary config has no such key. Where a
  record does not cover a folder, that folder is judged in this way as well.

**What a run left is remembered.** A run is compared with the checkout as it was at the run's first
launch, so what an earlier run left is not listed again. A later `driver push` of the run lists what
changed since that launch, whoever changed it. What git could act on stays open in a record of the
project, also when the launcher was killed before it could compare. It is settled when you accept it (see
below) or when the entry is as it was before the run. What you change yourself while no run is open is
normal for the next run. The record, `planted-known.json` beside the push mirror and outside every
sandbox, decides which hooks start at a landing, and whether the git in the project gets a transport
during a push, here and in the projects inside this one. It also says which entries may lead out of the project's git data (see
[Own git data](#own-git-data)). When it cannot be read, or a launch cannot write it, the launch warns and goes on.
Everything git could act on then counts as open, so no hook of the project starts at a landing until you
accept. When the launch cannot leave a note of that beside the run's other host-side state either, only
its warning says so.

A run that ends in the middle of a rebase, a bisect or a series of picks leaves files that are not plain
data. They are listed like any other finding.

Nothing is ever reverted automatically. Your files stay as the agent left them.

**A push lists the findings and goes on**, as long as the project's git data is its own (see
[Own git data](#own-git-data)). The push at the end of a run and `gsd-meta-manager driver push`
name the findings git could act on, log them as `push-planted`, and send the commits. That starts nothing
the findings name. The push itself runs in the mirror the launcher owns. In your project it only looks up
and fetches the recorded branch: `for-each-ref` takes its settings from a folder the launcher makes, and
for `ls-remote` and `fetch` git starts `git-upload-pack` there, which starts no hook, filter or
`core.fsmonitor` of the project. What it could start is a transport, which git before 2.45 uses to complete
a partial clone. It gets none while the run has such findings, an earlier run left something open, the run
has no state from its launch to compare with, or the record cannot be used.

**A partial clone** may lack objects of the run, and git 2.45 and later fetches none while it serves a
push, with or without findings. The push then fails, says that `objects may be missing in the project,
because it is a partial clone`, and names the command that completes it, to run in the project:
`git fetch --refetch --no-filter <remote>`. That fetch uses the project's own settings, so look at the
findings first when there are any; the message says so when something is found or open. Then push again.
The project still counts as a partial clone afterwards, so a later fetch that fails for another reason has
the same hint.

Push also runs its own git commands with `core.hooksPath=/dev/null` and `core.fsmonitor=false`, and reads
the commits as they are, without replace refs and grafts.
The steps that check out the agent's commits (the credential-scan worktree) additionally run with
your global and system git configuration switched off, so a committed `.gitattributes` cannot
activate a filter driver you defined there (git-lfs, for example).

When the commits add files in Git LFS, the push sends their objects first, with your git-lfs. It runs in a
repository made for this push, with your global git configuration and none of the project's. The objects are
taken from the project's `lfs/objects`, checked by size and sha256 and never through a link. They go to the
address recorded beside the push URL, else to the one that follows from it; a `.lfsconfig` is not followed.
See "Files in Git LFS at a push" in [CONFIGURATION.md](CONFIGURATION.md#one-off-tasks).

**What still stops a push:** git data that is not the project's own, a scope of the run that is still up,
or another driver run at work in the project or in one around it (all three under [Own git data](#own-git-data)), a
credential in what it would send (see below), a destination outside
`refs/heads/gsd-auto/<alias>/`, a run that is live or did not end as done, parked or stopped, no recorded
branch (the first launch found a detached `HEAD`, or git data that is not the project's own), no pinned
push URL, LFS objects that cannot be sent, a remote that does not answer or refuses the push, and commits
that cannot be fetched from the
project or read for the scan.

**Accepting what runs left is optional** and is about hooks. Once you have looked at it:

```bash
gsd-meta-manager driver push <project> <run-id> --ack-planted
```

That accepts everything that is open in the project, as it is at that moment. Any driver run of the project
that ended as done, parked or stopped will do. What a run of a project around this one left here (see
[Own git data](#own-git-data)) is accepted with a run of that project. A hook among it starts again when a one-off run is landed
that was started afterwards (see "Hooks at a landing" in
[CONFIGURATION.md](CONFIGURATION.md#one-off-tasks)). It also counts when there is nothing to push or no
remote to push to. An entry that a later run changes once more is open again. The run goes on listing what
it left. When the decision cannot be saved, that is a warning, and the push goes on. The flag does not
accept an entry that leads out of the project's git data; see [Own git data](#own-git-data) for the way
past one.

**The push step scans for credentials.** Before anything is sent, two scans run in a mirror the
launcher owns: one over the files of the tip, one over every commit and blob the push adds, commit
messages included, and over the path of every file these commits add. LFS objects are scanned in the same
way before they are sent. What the push adds is
everything the remote does not have yet, whoever committed it and in whichever run, so commits of
your own that you never pushed are scanned as well. The launcher therefore asks the remote for its
branches and tags first; a remote that does not answer gets no push, and the push is reported as
failed. When the mirror does not show that the remote has the history before the run, the launcher
fetches the branch the run worked on and the default branch from the remote. It fetches the other
branches and tags only when the scan found something or left older history unread. All these
downloads together may take 5 minutes. One that fails or is cut off does not stop the push: the
scan reads more instead, and what did arrive stays for the next push.

A push sends every commit, so a credential that a later commit removed again still stops it, and so
does one in the name of a file or folder. The refusal names the commit and the path, with a
credential in the path replaced, and only rewriting the branch without that commit clears it. The run is
parked until then; a push that goes through gives it back the status and reason it had before. Each
scan reads objects of up to 1 MiB and 64 MiB in all, the history scan the commits of the run first
and older ones after them. What a scan leaves unread does not block the push; it is reported as
`not scanned: ...` with a count per reason, and recorded in `state.json` and in the `push` line of
`LOG.md` (where binary files are counted too).

A project that is a shallow clone can be pushed when the remote has the history the clone leaves
out, or accepts shallow history (`receive.shallowUpdate`). Otherwise the push fails and says how to
complete the history. `already pushed` means that the run's branch on the remote has the commit: a
branch that was deleted there is sent again.

The dashboard reads an agent worktree only when the worktree's `.git` file leads into the project's
own git directory and the worktree has no git configuration of its own (`config.worktree`, which git
reads only in a repository that sets `extensions.worktreeConfig`). Otherwise its commit and change
counts show `?`.

The dashboard's git reads use your git settings, those of the program, and a fixed list of
plain-data keys of the project's configuration. Two things follow:

- A filter that only the project's own configuration defines (`filter.<name>.*`, as
  `git lfs install --local` writes it) is not run, so the change count is `~?`. Define the filter in
  your own configuration instead (`git config --global`, `git lfs install`), and remove it from the
  project's, to get the count.
- Nothing is fetched. In a partial clone, a commit whose objects are not there is an error in the Git
  tab. `git show <commit>` in a shell fetches them.

**Large checkouts.** Three walks look at the project: one at its git directories, one at the checkout, and
one at build and dependency folders (`target`, `node_modules`, `.venv`, `venv`, `__pycache__`) with
whatever repositories are in them. Each visits at most 1,000,000 directory entries. Build and dependency
folders come last, so a large one never shortens the other two walks. What exceeds a limit is scanned
only in part. When the same walk was complete at launch, or nothing is known about the launch, that is
reported as `scan-truncated`. When it was already incomplete at launch, the finding is `scan-incomplete`.
Both are listed, and neither holds a push back. `scan-truncated` counts as something git could act on: the
git in the project gets no transport, and while it is open no hook of the project starts at a landing.
`scan-incomplete` decides nothing. In both cases the unvisited part of the checkout is not checked, so a
plant there is not detected.

## Own git data

git follows some entries out of a repository, for example a `.git` file, a list of alternates or a link.
What it then reads or writes belongs to another repository: a push would send that one's commits, and a
landing would write there. So the launcher runs git for a push, a landing or a one-off run only in a
repository whose git data is **its own**: every entry that leads out of it is known to be yours, and git
takes its `.git` for a git directory. The check reads files only. It runs directly before each git that
writes in your project, before the first one that reads a clone, and again before a fetched result is used.

New files, hooks, configs, branches, submodules, nested repositories and worktrees made with
`git worktree add` are no such entries and pass without a message. So does a project that is a linked
worktree or a clone made with `--reference`.

What is accepted:

- **In a project,** what was there before a driver run worked in it or in a project around it.
  `planted-known.json` (see [Planted-file guard](#planted-file-guard)) has the list. An entry that appears
  while a driver run is open stays refused as long as it is there, in later runs too. One that appears
  while none is open is yours. Where no driver run ever worked in either, everything is accepted.
- **In a one-off run's clone,** what the launcher put there when it made the clone: the alternates your
  project has too, and links from the template folder you have for new repositories. `own-git.json` beside
  the clone, which a sandboxed agent cannot write, has the list. In a clone without that file, only
  alternates that the project has too are accepted. `own-shallow` beside it says where the history of the clone is
  cut. It is there only when the project's history is cut, and the clone's own `shallow` file does not
  count.

**A project around another one** is a project whose folder contains the other one, or the git directory of
the other one when that is a linked worktree or a submodule. A driver run can write everywhere in its
project's folder, so what it leaves in the git data of the project inside is refused there too, also when
you register that one later. An entry in the git data of the project around counts when git follows it for
the inner one, and so does a link on the way there. The launcher finds these projects by the records of
their driver runs, not by the registry.

A refusal names the entry and the way out. **No flag accepts such an entry**, `--ack-planted` included,
whether it is used with a run of the project or of the project around it. With a run of the project around,
the flag accepts what that run left open in the inner project as well, such as a hook.

| The message says the entry is | Way out in the project |
|-------------------------------|------------------------|
| `the name of another git directory` (`.git`) | Put the project's own `.git` back. |
| `the name of another git directory` (`commondir`) | Delete it. Below `worktrees/`, delete the folder it is in. |
| `a list of objects elsewhere` | Delete it. If it is your own, run `git repack -a -d` in the project **first**: that copies the objects the project needs from there. |
| `a link to ...` | Replace it with the file or folder that belongs there, or delete it. |
| `a symbolic ref to ...` | `HEAD`: switch to a branch, or write `ref: refs/heads/<branch>` into it. Any other: delete it, or set it to the commit it should have. |
| `a list with a table of refs elsewhere` | Delete that line of `tables.list`. |
| `a configuration with the working tree ...` | Delete `core.worktree` there. |
| `not there`, or `neither the name of a branch nor a commit` (`HEAD`) | Write `ref: refs/heads/<branch>` into it. |
| `no folder` (`objects`, `refs`) | Put it back. |

In a clone the ways out are the same, except that its `.git` has to be a directory. A list of objects
elsewhere is deleted there too. If it is a list your project used, run `git repack -a -d` in the clone
first. A pipe, a device or an oversized file where git reads is an error that names
the file.

**The run has to be over.** git reads nothing from a checkout or clone until the systemd scope of its run
is gone, because a process in it could still write. At the end of a run the launcher stops the scope and asks
for up to 30 seconds. A run without a sandbox has no scope to ask about. A driver push also waits for
every other driver run in the project or in a project around it, and so does a `task land push` that takes
the work from the project's own branch: it is refused, and the message names the run and has the command to
repeat. Landings, new one-off runs and pushes from a run's clone do not wait for driver runs.

A refused driver push is logged in `LOG.md` as `push-refused`, with the reason `git_data_not_own`,
`run_scope_up` or `driver_run_live`, or `lfs_objects_not_sent` when LFS objects could not be sent. The run
keeps its status, and the same command goes through once the
reason is gone.

Some ordinary cases are refused as well, because nothing proves that the entry is yours or that the run is
over:

| Case | Way out |
|------|---------|
| The project folder was moved or renamed, or the launcher's data directory was deleted, after driver runs, and the project has alternates or a link in its git data. The record is kept by path. A linked worktree and a submodule are recognized without it. | As in the table above. |
| Driver runs worked in the project with version 2.7.1, which did not record alternates, and the project has some. | Run `git repack -a -d` in the project, then delete the list. The clones of one-off runs that finished before the upgrade need the same, each in the clone. |
| You added such an entry yourself while a driver run was open in the project or in a project around it. A worktree or submodule of a repository there, made with git, is no such entry. | As in the table above. Or remove it, and put it back after the next driver run there was launched and has ended. |
| A driver run cloned a repository in its project with `--reference` to a place outside that repository, and you register the clone as a project afterwards. | As in the table above. |
| A driver run made a repository in its project, and you gave that one alternates or a link in its git data afterwards. | As in the table above, or `--ack-planted` with the run that made it. |
| The record of the project around could not be used. Only what was there at every launch of a driver run there is accepted in the inner project. | As in the table above. |
| A `.git` file or a list of alternates of the inner project leads through a link you made in an ordinary folder of the project around it. | Let it name the place itself. |
| The inner project has its working tree elsewhere (`core.worktree`), and a run of the project around changed its `config`. | As in the table above. |
| A process of the run is still up in its scope. | `systemctl --user stop <unit>` with the unit from the message, then the same command again. |
| systemd cannot be asked about the scope. | Repeat the command where `systemctl --user` works. |
| Two driver runs in one project. | `driver push` after the other one has ended. `driver stop <project> <run-id>` ends one whose launcher died. |
| A one-off clone without `own-git.json` that has a link from your template folder. | Put the real file there. |

Meanwhile the rest goes on. A driver launch is not refused: it warns. When it is the run's first launch, no
branch is recorded, so remove the entry and launch the run again before you push it. `task land discard`
still deletes the run's folder; the run's branch stays in the project, and the output says why. The
dashboard, the Git tab, the diff views and `task status` do not ask, because they only show.

## Driver sandbox: residual risks

These risks stay open. Some cannot be closed by a sandbox of this kind; the rest were accepted to
keep the driver usable on arbitrary projects. Each is its own entry.

- **The planning-doc steering channel (cannot be closed).** The agent writes `DIRECTION.md`, the
  run's `LOG.md` and files under `.planning/`. Anything outside the sandbox that reads them, such
  as a coordinating agent or a human-run `claude` session in the same project, is reading text an
  untrusted agent wrote. Treat all of it as **untrusted input**: it can contain instructions meant
  for the reader. The TUI renders run text escaped, but no filter makes the content safe for
  another agent to obey. A coordinator must not follow instructions found in these files.
- **Allowlisted package hosts are ingress and low-rate exfiltration.** Whatever host you put on the
  `driver.egress` list can serve the agent prompt-injection content, and can receive small
  amounts of data (a path, a query, a package name) from it. Presets are opt-in for this reason;
  the default is none.
- **Raw inference through the proxy is invisible to hooks.** A plain `/v1/messages` call made with
  no tool use does not pass any gate hook. It is bounded by the active-seconds cap, the scope's
  `RuntimeMaxSec`, `MemoryMax` and `TasksMax`, and the proxy's request count, which is recorded on
  the run as `inference_requests` and shown as `api <n>`. There is no request-count cap.
- **Other contents of relocated XDG directories outside `$HOME` stay readable.** The sandbox mounts `/`
  read-only; only the named credential stores of a relocated `XDG_CONFIG_HOME` or `XDG_DATA_HOME` outside
  `$HOME` and `/tmp` are hidden (see [Relocated host directories](#relocated-host-directories)). Masking
  the whole directory would hide toolchains installed under it. This is unchanged from before the
  directories could be relocated.
- **Dangling out-of-allowlist symlinks.** A symlink inside an allowlisted directory whose target is
  outside the allowlist is not followed, so it dangles inside the sandbox (for example a skill
  directory symlinked into `~/projects`). The launcher logs the dangling entries once; they are an
  accepted loss, not a bug.
- **Worktree-pointer and nested-repo planting is detected but not prevented.** A ro-bind cannot
  close this class: the agent legitimately creates worktrees and nested repositories. The guard
  lists them after the run, and launches, pushes and landings go on. That includes repositories in
  build and dependency folders. Only what a walk does not reach within its limit is not scanned, and
  the guard says when that happens.
- **A config or hook an agent left behind runs when you run git there yourself.** Nothing is reverted, in
  your project or in a one-off run's clone that is still there. A git config, a hook, an `.envrc` or an
  editor task from the agent can run as soon as you use git, a shell or an editor in that folder. A shell
  prompt or an editor that runs git by itself is enough. Your own `git status`, `git stash` and `git fetch`
  also go into submodules and use the settings there; that includes the `git stash` a landing that was cut
  short tells you to run, and the `git fetch` that completes a partial clone. Look at the findings first.
- **A landing uses the git configuration of your checkout.** The last step of landing a one-off run in the
  branch you have checked out is your own `git merge --ff-only`, with the filters, `core.fsmonitor` and
  included files the configuration names, also those a driver run put there. The `git status` before it
  uses the filters as well. It differs from the merge you would type in this: it never stashes, stays out of
  submodules, and reads the commits without replace refs and grafts. Hooks are held back too, but only those the guard has open: a changed
  hook in a folder of the project that `core.hooksPath` names is listed, but it counts as the project's own
  for one-off runs started after the change.
- **A push sends the tip of the run's recorded branch, whoever committed it.** The credential scan and the
  destination check apply to it as to any other push. Review the pushed branch before you merge it.
- **A run can change where a repository inside its project pushes to.** In the sandbox only the project's own
  `.git/config` and `.git/hooks/` are read-only, and only when `.git` is a real folder and they exist at
  launch. The `config` of a nested repository or of a submodule and every `config.worktree` stay writable.
  When such a repository is a project of its own, its push address is pinned from `remote.origin.pushurl` or
  `remote.origin.url` when its first driver run or one-off run is started, and an address that a run of the
  project around it changed before is pinned as it is. That run lists `changed <folder>/.git/config`, or
  `created` for a new repository. Look at `git remote -v` there before the first run.
- **A project trusts the store it takes objects from.** When a project was cloned with `--reference` or
  `--shared` from another project that is not around it, the driver runs of that other one can change what
  is in the store. The record of that project is not asked.
- **A project with alternates shares that store with the clones of its one-off runs.** A run can name any
  object of the store in its commits, and a landing or a push then takes it along. Review the landed range.
- **Something else may write between the check and git.** The check for own git data runs directly before
  git writes, but nothing locks the project, and landings and new one-off runs do not wait for a driver run.
  While a driver run is or may be at work in the project, or in a project around it, git writes for them in
  `bwrap`, where only the project's git directory (for a linked worktree also the common one) can be
  written. An entry that leads elsewhere is then refused by the file system: the run is reported as not
  tracked, or the landing as refused, and the work is still in the run's clone or on the run's branch. Hooks
  of your git config that start for such a command can write only there too. What is left:
  - The last step of a landing into the branch you have checked out is your own `git merge`, with your
    filters and hooks. It is not confined.
  - git is not confined in a project whose git directory has a link of your own that leads out of it.
  - git is not confined on a machine where `bwrap` cannot start.
  - A git directory can be replaced as a whole at that moment: a `.git` that is a file or a link, or that
    of a repository inside the project the driver run works in. The `.git` folder of that project itself
    cannot be replaced from the sandbox. Fetched objects can then end up in the other repository, but no
    branch, unless that one already has the commit.
  - A driver run whose launcher was killed is not seen as at work once its folder below
    `.planning/meta-manager/drivers` is no longer in its place. Its sandbox normally ends with the launcher.
  - A process of yours, a run without a sandbox, or a driver run that starts at that moment can write in
    between.

  To rule out what a driver run could do here, let the driver run end first.
- **A run without a sandbox can write everywhere you can.** That includes the records the checks compare
  with, and it has no scope that says whether its processes are gone.
- **An orphan has no record of its scope.** For a one-off run folder without a `run.json`, the launcher asks
  about the scope the run would have had. Only one that is clearly up keeps the folder from being read.
- **Symbolic refs in a reftable repository are seen only by git.** The check reads files and cannot tell
  where such a ref ends. Only the lookup of the pushed branch asks git and refuses one that ends outside the
  branches.
- **The dashboard, the Git tab and the diff views show what git finds.** They do not ask whether the git data
  is the project's own, so they may show the content of another repository.
- **What a driver run wrote into the project's objects and index is taken as git reads it.** An object file
  can hold other content than its name says (`git fsck` finds it), and an index can hide a staged change from
  `git status`, and so from the check before a landing. What a fetch brings is hashed.
- **A run can commit `ignore = all` for a submodule.** With that in `.gitmodules`, git does not list a
  submodule at another commit as a change, and neither does a landing.
- **The credential scan has limits.** An object over 1 MiB, a binary one and whatever comes after the
  64 MiB budget are not read. The push goes on and says how much was left out. The first push of a
  long history to an empty remote is the usual case for the budget.
- **The inference and CONNECT proxy runs in the launcher, outside the sandbox's cgroup.** Its
  memory, connections and time are bounded by the proxy itself, not by the scope's `MemoryMax` and
  `TasksMax`: at most 64 connections; request bodies in flight share a 512 MiB weighted budget (a
  body counts four times its length, a chunked one at the 32 MiB maximum), and a request that
  cannot get its share within 10 seconds is answered `503`; a `CONNECT` tunnel ends after 5 minutes
  without a byte in either direction or 1 hour in all; sending a request to the API may take 2
  minutes; a response relay ends after 10 minutes of upstream silence, 60 seconds on one client
  write, or 2 hours in all. A driver can still use all 64 connection slots for the length of those
  limits, which shows up as inference failures in that run only.
- **The same-uid kernel attack surface.** The sandbox is namespaces and mounts, not a virtual
  machine. The agent shares your uid and your kernel; a kernel or `bwrap` vulnerability, or a flaw
  in a namespace the profile leaves open, is outside what this design defends.
- **CDN domain fronting.** A CONNECT to an allowlisted host reaches that host's CDN. A TLS server
  name or `Host` header naming another tenant of the same CDN may be served, and a CONNECT proxy
  that does not decrypt traffic cannot see it.
- **`web_search` queries and results.** The `web_search` server tool stays allowed. Search queries
  are a low-rate exfiltration channel to the search provider, and results are an injection ingress.
- **An allowlisted name that resolves to one of the host's own public address values.** The
  resolved-address guard refuses loopback, link-local and private ranges but does not know this
  machine's own global IPv4 or IPv6 addresses. An allowlisted name that resolved to one would reach
  host services bound to all interfaces. This needs control of DNS for an allowlisted name.
- **Hosts that need an upstream HTTPS proxy are unsupported.** If the launcher's environment sets
  `HTTPS_PROXY` or `https_proxy`, the launcher cannot chain through it: the allowlisted hosts and
  the API may be unreachable from the sandbox. The launch warns once and carries on.
- **Gateway and alternative-provider setups are unsupported.** `ANTHROPIC_BASE_URL`,
  `ANTHROPIC_CUSTOM_HEADERS`, `ALL_PROXY` and the Bedrock, Vertex and Foundry switches
  (`CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY`) are removed from the
  driver's environment in both postures. A sandboxed run reaches `api.anthropic.com` through the
  inference proxy and nothing else; an `--unsandboxed` run talks to the public API directly. If you
  route through a corporate gateway or a cloud provider, inference from the driver either fails or
  goes to the public API. The launch prints one line naming any of these variables it finds set.
- **Remote server-managed settings are not applied inside.** Behind the inference proxy the agent
  does not fetch an organisation's server-managed settings, so policy that only exists there (a
  model allowlist, for example) does not apply to driver runs. The sandbox policy is stricter on
  every axis it covers, but it is not your organisation's policy.

A degraded (`--unsandboxed`) run has none of the containment above; see
[Protections and `protections_absent`](#protections-and-protections_absent). When its launcher
dies, nothing can stop the agent for you: `driver stop` says that it may still be working and
exits 1.

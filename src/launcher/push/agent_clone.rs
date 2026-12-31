//! git in a clone that a sandboxed agent wrote.
//!
//! [`git_in_clone`] is the one way the program runs git there. A command it runs takes its
//! settings from a folder this program makes ([`HostGitDir`]): it does not read the clone's
//! `config`, `config.worktree` and `hooks/`. HEAD, the index, the refs, the reflogs and the
//! objects are the clone's, and so is everything the command changes.
//!
//! Nor does it start a git inside a submodule or a nested repository, which would use the
//! configuration there ([`CloneCall::pass_over_submodules`]).
//!
//! What an agent put into the clone does not fail a call, with three exceptions:
//!
//! * git data that is not the clone's own ([`own_clone_data`]): a command would read or write
//!   files in another place;
//! * a list of submodules that cannot be read: git itself does not work with it either;
//! * for `merge` alone, changed files together with a repository at the place of a recorded
//!   submodule commit ([`CloneCall::refuse_a_merge_that_looks_into_repositories`]).
//!
//! [`clone_project`] and [`clone_project_without_files`] make these clones and record what may lead out of their git data.
//!
//! It records as well where the history of the clone is cut ([`SHALLOW_RECORD_FILE`]). The
//! clone's own `shallow` file does not count: a line in it can hide commits.
//!
//! A lookup or a fetch from such a clone passes the option of [`upload_pack_of_clone`].
//!
//! The proof that a clone may be deleted has a call of its own
//! ([`git_for_the_removal_proof`]).

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::path::Path;
use std::time::Duration;

use super::own_git::{
    alternates_of, cuts_of, leads_of, own_git_data, own_project_data, refusal, Accepted, Lead,
    LeadKind, Leads, OwnGitData, Whose, UPLOAD_PACK_OF_PROJECT,
};
use super::planted::written_in;
use super::{
    git_with_env, os, project_settings, subcommand_at, GitRun, GIT_QUICK, NO_COMMIT_GRAPH,
    NO_MAINTENANCE,
};
use crate::launcher::config_dir::shell_quote;
use crate::state_reader::git_host_dir::HostGitDir;

/// The environment of git in a clone an agent wrote: that of a mirror-only call
/// ([`super::MIRROR_ONLY_ENV`]), and no object is fetched on demand. git older than 2.45
/// does not know `GIT_NO_LAZY_FETCH`; without a protocol it may use, it reaches no other
/// repository either.
pub(super) const AGENT_CLONE_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
];

/// The settings of every command in a clone, before its own arguments. With
/// [`NO_MAINTENANCE`]: that would run on after the command, when the folder with its settings
/// is gone.
const CLONE_SETTINGS: &[&str] = &[
    // No command goes on into a submodule.
    "-c",
    "submodule.recurse=false",
    // git starts another git in a submodule to look for changed files. With `dirty` it
    // compares only the recorded commit, which `all` would leave out of a diff as well. The
    // `ignore` of a `.gitmodules` counts more; see `CloneCall::pass_over_submodules`.
    "-c",
    "diff.ignoreSubmodules=dirty",
    // It may name a pack by a path.
    "-c",
    "core.multiPackIndex=false",
];

/// The option of every `ls-remote` and `fetch` whose source is a repository an agent wrote. For
/// a clone the launcher made it is that of [`upload_pack_of_clone`].
///
/// The git on that side reads the repository's own configuration. Without a transport it
/// reaches no other repository, for example for an object it lacks, and starts none of the
/// programs a transport would.
///
/// It serves exactly the git directory that is the source
/// ([`super::own_git::UPLOAD_PACK_OF_PROJECT`]), and follows what leads out of that one. So
/// take the directory from [`own_clone_data`], or from
/// [`own_project_data`](super::own_git::own_project_data).
pub(crate) const UPLOAD_PACK_WITHOUT_PROTOCOL: &str =
    "--upload-pack=GIT_GRAFT_FILE= GIT_ALLOW_PROTOCOL= git -c core.multiPackIndex=false \
     -c core.commitGraph=false upload-pack --strict";

/// Where the history of a clone was cut when the launcher made it, in the form of git's own
/// `shallow`, beside the clone. No file: the history is whole.
pub(crate) const SHALLOW_RECORD_FILE: &str = "own-shallow";

/// What the launcher put into a clone that leads out of its git data, beside the clone in its
/// holder folder, which the sandbox does not let the agent write.
pub(crate) const CLONE_RECORD_FILE: &str = "own-git.json";

/// The option of a lookup or fetch from the clone at `clone`: [`UPLOAD_PACK_WITHOUT_PROTOCOL`],
/// with the history cut where the launcher recorded it. git leaves this variable out of the
/// environment of the git it starts there, too.
pub(crate) fn upload_pack_of_clone(clone: &Path) -> Result<OsString, String> {
    let clone = fs::canonicalize(clone).map_err(|e| format!("could not read the clone: {e}"))?;
    let record = clone.with_file_name(SHALLOW_RECORD_FILE);
    if record.to_str().is_none() {
        return Err(NOT_UTF8.to_owned());
    }
    let (option, command) = UPLOAD_PACK_WITHOUT_PROTOCOL
        .split_once('=')
        .unwrap_or_default();
    let record = shell_quote(record.as_os_str());
    Ok(format!("{option}=GIT_SHALLOW_FILE={record} {command}").into())
}

const NOT_UTF8: &str = "the path of the clone is not valid UTF-8";

/// The subcommands that read only git data. They do not look at the files of a submodule, so
/// they need no list of the submodules.
const READS_ONLY_GIT_DATA: &[&str] = &[
    "cat-file",
    "config",
    "for-each-ref",
    "log",
    "ls-files",
    "merge-base",
    "rev-list",
    "rev-parse",
    "symbolic-ref",
    "update-ref",
];

/// The subcommands that end by listing the changed files, unless they are to be quiet. The
/// list comes after they have written the files of another commit, so with a `.gitmodules`
/// that nobody could read before.
const LISTS_CHANGES_AT_THE_END: &[&str] = &["checkout", "switch"];

/// `git -C <dir> <args...>` in a clone a sandboxed agent wrote: hardened, with the settings
/// of the program's own folder, without the host's configuration and without a transport.
///
/// `checkout` and `switch` are quiet. `config` is about that folder, not about the clone's
/// own configuration.
///
/// When the folder cannot be made, and in the three cases the module's doc lists, the
/// command is not run and the result is a failed run with the reason.
pub(crate) fn git_in_clone(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    git_in_clone_with(dir, args, &[], budget)
}

/// [`git_in_clone`], with `more_env` in force over everything else.
fn git_in_clone_with(
    dir: &Path,
    args: &[&str],
    more_env: &[(&str, &str)],
    budget: Duration,
) -> GitRun {
    let ready = CloneCall::prepare(dir, more_env).and_then(|call| {
        call.pass_over_submodules(args)?;
        if subcommand_at(args).is_some_and(|at| args[at] == "merge") {
            call.refuse_a_merge_that_looks_into_repositories()?;
        }
        Ok(call)
    });
    match ready {
        Ok(call) => call.run(args, budget),
        Err(why) => GitRun::not_run(&why),
    }
}

/// What the commands of one call in a clone have in common.
struct CloneCall {
    clone: String,
    /// The folder's variables, and where the clone is.
    env: Vec<(&'static str, String)>,
    more_env: Vec<(String, String)>,
    /// Deleted with this value, so git has to have ended by then.
    settings: HostGitDir,
}

impl CloneCall {
    fn prepare(dir: &Path, more_env: &[(&str, &str)]) -> Result<CloneCall, String> {
        let own = own_clone_data(dir)?;
        let (settings, mut env) = project_settings(&own.root).map_err(|e| format!("{e:#}"))?;
        let text = |path: &Path| path.to_str().map(str::to_owned).ok_or(NOT_UTF8);
        let clone = text(&own.root)?;
        let cuts = text(&own.root.with_file_name(SHALLOW_RECORD_FILE))?;
        // Without these git looks for a repository above the clone when it does not accept
        // the one in it.
        env.push(("GIT_DIR", format!("{clone}/.git")));
        env.push(("GIT_WORK_TREE", clone.clone()));
        env.push(("GIT_SHALLOW_FILE", cuts));
        let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        Ok(CloneCall {
            clone,
            env,
            more_env: more_env.iter().map(owned).collect(),
            settings,
        })
    }

    fn run(&self, args: &[&str], budget: Duration) -> GitRun {
        let mut full = os(&["-C", &self.clone]);
        full.extend(os(CLONE_SETTINGS));
        full.extend(os(NO_COMMIT_GRAPH));
        full.extend(os(NO_MAINTENANCE));
        let mut args = args.to_vec();
        if let Some(at) = subcommand_at(&args) {
            if LISTS_CHANGES_AT_THE_END.contains(&args[at]) {
                args.insert(at + 1, "--quiet");
            }
        }
        full.extend(os(&args));
        let mut env = AGENT_CLONE_ENV.to_vec();
        env.extend(self.env.iter().map(|(name, value)| (*name, value.as_str())));
        let more = self.more_env.iter();
        env.extend(more.map(|(name, value)| (name.as_str(), value.as_str())));
        git_with_env(full, budget, &env)
    }

    /// Before a command that may look at the files of submodules: name in the folder every
    /// submodule that a `.gitmodules` lists, so that git starts no git in it. For one that is
    /// not listed there is no such setting, only `diff.ignoreSubmodules`.
    fn pass_over_submodules(&self, args: &[&str]) -> Result<(), String> {
        let subcommand = subcommand_at(args).map(|at| args[at]);
        if subcommand.is_some_and(|name| READS_ONLY_GIT_DATA.contains(&name)) {
            return Ok(());
        }
        let names = self.listed_submodules()?;
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let written = self.settings.pass_over_submodules(&names);
        written.map_err(|e| format!("{e:#}"))
    }

    /// git reads `.gitmodules` from the working tree, else from the index, else from HEAD.
    /// These are the names from all three.
    fn listed_submodules(&self) -> Result<BTreeSet<String>, String> {
        let mut names = BTreeSet::new();
        let file = format!("{}/.gitmodules", self.clone);
        match fs::metadata(&file) {
            Ok(meta) if meta.is_file() => names.extend(self.names_in("--file", &file)?),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(unreadable_list(&e.to_string())),
        }
        for place in [":.gitmodules", "HEAD:.gitmodules"] {
            let found = self.run(&["rev-parse", "--verify", "--quiet", place], GIT_QUICK);
            if !found.success {
                if found.last_error.is_empty() {
                    continue;
                }
                return Err(unreadable_list(&found.last_error));
            }
            let kind = self.run(&["cat-file", "-t", &found.stdout], GIT_QUICK);
            if !kind.success {
                return Err(unreadable_list(&kind.last_error));
            }
            if kind.stdout == "blob" {
                names.extend(self.names_in("--blob", &found.stdout)?);
            }
        }
        Ok(names)
    }

    /// The names in one `.gitmodules`: what stands between `submodule.` and the last dot.
    fn names_in(&self, option: &str, place: &str) -> Result<Vec<String>, String> {
        let args = [
            "config",
            "--null",
            "--name-only",
            "--no-includes",
            option,
            place,
            "--list",
        ];
        let listed = self.run(&args, GIT_QUICK);
        if !listed.success {
            return Err(unreadable_list(&listed.last_error));
        }
        // What is not UTF-8 arrives as this character. The setting would be for another name.
        if listed.stdout.contains(char::REPLACEMENT_CHARACTER) {
            return Err(unreadable_list("it has a name that is not valid UTF-8"));
        }
        let keys = listed.stdout.split('\0');
        let names = keys.filter_map(|key| key.strip_prefix("submodule.")?.rsplit_once('.'));
        Ok(names.map(|(name, _)| name.to_owned()).collect())
    }

    /// Where files are changed, `merge` first has `git stash create` save them, and that one
    /// does not know `diff.ignoreSubmodules`: it starts a git in each repository at the place
    /// of a recorded submodule commit. So there is no merge with both. A clone this program
    /// has just made has neither.
    fn refuse_a_merge_that_looks_into_repositories(&self) -> Result<(), String> {
        let ask = |args: &[&str]| {
            let run = self.run(args, GIT_QUICK);
            let why = || format!("could not look for changed files: {}", run.last_error);
            run.success.then_some(run.stdout).ok_or_else(why)
        };
        // With the moved commits of submodules, which count as a change there too.
        if ask(&["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
            return Ok(());
        }
        let staged = ask(&["ls-files", "--stage", "-z"])?;
        for entry in staged.split('\0') {
            let Some((_, place)) = entry
                .split_once('\t')
                .filter(|_| entry.starts_with("160000 "))
            else {
                continue;
            };
            let no_repository = match fs::symlink_metadata(format!("{}/{place}/.git", self.clone)) {
                // A place that is not UTF-8 arrives changed, so it was not looked at.
                Err(e) if !place.contains(char::REPLACEMENT_CHARACTER) => {
                    use std::io::ErrorKind::{NotADirectory, NotFound};
                    matches!(e.kind(), NotFound | NotADirectory)
                }
                _ => false,
            };
            if !no_repository {
                return Err(format!(
                    "the clone has changed files and a repository of its own in {}; git would \
                     look into that one first, so nothing was merged",
                    place.escape_debug()
                ));
            }
        }
        Ok(())
    }
}

fn unreadable_list(why: &str) -> String {
    format!("could not read the clone's list of submodules (.gitmodules): {why}")
}

/// Clone the user's `project` for an agent to `into`, a new folder in its holder folder, and
/// record beside it where its history is cut ([`SHALLOW_RECORD_FILE`]) and what leads out of it
/// ([`CLONE_RECORD_FILE`], written last, so a clone that has this record has both). With
/// [`clone_project_without_files`] the one way the program clones a project. Nothing is there
/// after an error.
///
/// The project's git data is checked before git reads it and again before the clone is used.
/// A clone of a project with alternates takes its objects from there too, so a store that is
/// shared is not copied. It may have no others.
pub(crate) fn clone_project(
    driver_root: &Path,
    project: &Path,
    into: &Path,
    budget: Duration,
) -> Result<(), String> {
    clone_with(&[], driver_root, project, into, budget)
}

/// [`clone_project`] without the files of a commit, for a clone in which this program merges.
/// The checkout that follows there ([`git_in_clone`]) writes them.
///
/// A filter in the host's configuration, as git-lfs has one there, would write something else
/// than the commit has. No git that works in the clone reads that configuration, so the file
/// would count as changed, and git merges nothing that touches it.
pub(crate) fn clone_project_without_files(
    driver_root: &Path,
    project: &Path,
    into: &Path,
    budget: Duration,
) -> Result<(), String> {
    clone_with(&["--no-checkout"], driver_root, project, into, budget)
}

/// The body of both, with `options` for `git clone`.
fn clone_with(
    options: &[&str],
    driver_root: &Path,
    project: &Path,
    into: &Path,
    budget: Duration,
) -> Result<(), String> {
    let own = own_project_data(driver_root, project)?;
    let is_new = fs::symlink_metadata(into).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    if !is_new {
        return Err(format!("{} is there already", into.display()));
    }
    // The setting is for this command: it is not written to the clone's configuration.
    let mut args = os(&[
        "-c",
        "core.multiPackIndex=false",
        "clone",
        "--no-hardlinks",
        "--quiet",
        UPLOAD_PACK_OF_PROJECT,
    ]);
    args.extend(os(options));
    args.extend([own.root.into_os_string(), into.as_os_str().to_owned()]);
    let cloned = super::git(args, budget);
    let mut has_cuts = false;
    let checked = if cloned.success {
        own_project_data(driver_root, project)
            .and_then(|_| leads_of(into, Whose::Clone))
            .and_then(|leads| {
                let leads = own_leads(project, leads)?;
                has_cuts = record_cuts_of_a_new_clone(into)?;
                record_leads(into, &leads)
            })
    } else {
        Err(cloned.last_error)
    };
    if checked.is_err() {
        if has_cuts {
            let _ = fs::remove_file(into.with_file_name(SHALLOW_RECORD_FILE));
        }
        match fs::remove_dir_all(into) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => eprintln!("could not remove {}: {e}", into.display()),
        }
    }
    checked
}

/// `leads` of a clone no agent has worked in yet, or the one that is not from `project`. git
/// made the clone, so a link in it that is not among its objects is from the folder of
/// templates the user has for new repositories.
fn own_leads(project: &Path, leads: Leads) -> Result<Leads, String> {
    let of_project = alternates_of(project)?;
    let is_own = |lead: &Lead| match lead.kind {
        LeadKind::Alternate => of_project.contains(&lead.to),
        LeadKind::Link => !lead.entry.starts_with(".git/objects"),
        _ => false,
    };
    match leads.iter().find(|lead| !is_own(lead)) {
        Some(other) => Err(refusal(other, Whose::Clone)),
        None => Ok(leads),
    }
}

/// Give a clone without a record one: its alternates that `project` has too, and the cuts in
/// its history that `project` has too. Nothing else in it is known to be from before an agent
/// worked there. Reads files only.
///
/// The caller asked whether the git data of `project` is its own.
pub(crate) fn adopt_clone(project: &Path, clone: &Path) -> Result<(), String> {
    let of_project = alternates_of(project)?;
    let leads = leads_of(clone, Whose::Clone)?.into_iter();
    let in_both = &cuts_of(clone, Whose::Clone)? & &cuts_of(project, Whose::Project)?;
    // One that is there is the launcher's, which was cut short before it wrote the other record.
    let is_there = fs::symlink_metadata(clone.with_file_name(SHALLOW_RECORD_FILE)).is_ok();
    if !in_both.is_empty() && !is_there {
        let text: String = in_both.iter().map(|cut| format!("{cut}\n")).collect();
        record_cuts(clone, text.as_bytes())?;
    }
    let is_own = |lead: &Lead| lead.kind == LeadKind::Alternate && of_project.contains(&lead.to);
    record_leads(clone, &leads.filter(is_own).collect())
}

/// Whether the clone at `clone` has a record beside it.
pub(crate) fn has_record(clone: &Path) -> bool {
    fs::symlink_metadata(clone.with_file_name(CLONE_RECORD_FILE)).is_ok()
}

/// Record the cuts in the history of `clone`, in which no agent has worked yet. Returns whether
/// there are any.
fn record_cuts_of_a_new_clone(clone: &Path) -> Result<bool, String> {
    match fs::read(clone.join(".git/shallow")) {
        Ok(text) => record_cuts(clone, &text).map(|()| true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("could not read .git/shallow in the clone: {e}")),
    }
}

/// Write `shallow`, the text of such a file, beside `clone`. A record that is there is not
/// replaced.
fn record_cuts(clone: &Path, shallow: &[u8]) -> Result<(), String> {
    let record = clone.with_file_name(SHALLOW_RECORD_FILE);
    let write = || -> io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(record.parent().unwrap_or(Path::new("/")))?;
        temp.write_all(shallow)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&record).map_err(|e| e.error)?;
        Ok(())
    };
    write().map_err(|e| format!("could not write {}: {e}", record.display()))
}

/// Write `leads` beside `clone`. A record that is there is not replaced.
fn record_leads(clone: &Path, leads: &Leads) -> Result<(), String> {
    let record = clone.with_file_name(CLONE_RECORD_FILE);
    let holder = record.parent().unwrap_or(Path::new("/"));
    let written = written_in(holder, leads)
        .and_then(|temp| temp.persist_noclobber(&record).map_err(|e| e.error));
    let written = written.map(|_| ());
    written.map_err(|e| format!("could not write {}: {e}", record.display()))
}

/// The clone at `clone`, when its git data is its own: a command in it then reads and writes no
/// git data in another place. The error names the entry that leads there, and the way out.
///
/// The record beside the clone says what the launcher put into it. Without one nothing may
/// lead out of it. Reads files only.
pub(crate) fn own_clone_data(clone: &Path) -> Result<OwnGitData, String> {
    let clone = fs::canonicalize(clone).map_err(|e| format!("could not read the clone: {e}"))?;
    let accepted = Accepted::Only(recorded_leads(&clone)?);
    own_git_data(&clone, Whose::Clone, &accepted, &[])
}

/// The record beside `clone`, a canonical path. It has no leads when there is no record.
fn recorded_leads(clone: &Path) -> Result<Leads, String> {
    let record = clone.with_file_name(CLONE_RECORD_FILE);
    let unusable = |why: String| format!("could not read {}: {why}", record.display());
    match fs::read(&record) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| unusable(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Leads::new()),
        Err(e) => Err(unusable(e.to_string())),
    }
}

/// `git -C <dir> <args...>` with the clone's own configuration, without the host's, without a
/// transport and without the clone's commit-graph.
///
/// Only for the proof that a clone may be deleted (`src/oneoff/removal.rs`): it names the
/// git directory itself, it also works in renamed clones and in linked worktrees, and it
/// runs git only after its own planted-file check found nothing. Everything else uses
/// [`git_in_clone`].
///
/// The clone's own `shallow` file counts here. It can only hide the parents of a commit, and
/// then the proof asks the project for more commits, not for fewer.
pub(crate) fn git_for_the_removal_proof(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    full.extend(os(NO_COMMIT_GRAPH));
    full.extend(os(args));
    git_with_env(full, budget, AGENT_CLONE_ENV)
}

#[cfg(test)]
pub(super) use tests::PartialClone;

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsStr;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use super::super::{git_in, GIT_QUICK, MIRROR_ONLY_ENV};
    use super::*;
    use crate::launcher::process::run_bounded_with_stderr;

    const IDENTITY: &[&str] = &["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    const NO_SIGNATURE_CHECK: &[&str] = &["-c", "merge.verifySignatures=false"];

    /// git without the program's settings, as somebody types it: the repository's own
    /// configuration counts. Only the configuration of the machine is off, so that the
    /// answer is the same everywhere.
    fn plain_with(dir: &Path, args: &[&str], more_env: &[(&str, &str)]) -> GitRun {
        let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
        full.extend(os(IDENTITY));
        full.extend(os(args));
        let env = [MIRROR_ONLY_ENV, more_env].concat();
        let ran = run_bounded_with_stderr("git", &full, None, &env, GIT_QUICK);
        let (out, last_error) = ran.expect("git runs");
        GitRun {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_owned(),
            last_error,
        }
    }

    fn plain(dir: &Path, args: &[&str]) -> GitRun {
        plain_with(dir, args, &[])
    }

    fn plain_ok(dir: &Path, args: &[&str]) -> String {
        let run = plain(dir, args);
        assert!(run.success, "plain git {args:?}: {}", run.last_error);
        run.stdout
    }

    fn in_clone(dir: &Path, args: &[&str]) -> GitRun {
        git_in_clone(dir, &[IDENTITY, args].concat(), GIT_QUICK)
    }

    /// Programs that write their own name into one file, and what they are named in.
    struct Programs {
        top: PathBuf,
    }

    impl Programs {
        /// `body` is what each program does after that. They are written by another
        /// process: a file this one has open for writing cannot be started, not even by a
        /// thread that is about to start something else.
        fn new(top: &Path, programs: &[(&str, &str)]) -> Programs {
            let folder = top.join("programs");
            fs::create_dir(&folder).expect("folder");
            let ran = shell_quote(top.join("ran").as_os_str());
            for (name, body) in programs {
                let text = format!("#!/bin/sh\necho {name} >>{ran}\n{body}\n");
                fs::write(folder.join(format!("{name}.text")), text).expect("text");
            }
            let make = "cd \"$1\" && for text in *.text; do \
                        cp \"$text\" \"${text%.text}\" && chmod 755 \"${text%.text}\" || exit 1; done";
            let args = os(&["-c", make, "make", folder.to_str().expect("path")]);
            let made = run_bounded_with_stderr("sh", &args, None, &[], GIT_QUICK);
            assert!(made.expect("sh runs").0.status.success());
            Programs {
                top: top.to_owned(),
            }
        }

        fn path(&self, name: &str) -> String {
            self.top.join("programs").join(name).display().to_string()
        }

        /// The program as a command line for a shell.
        fn command(&self, name: &str) -> String {
            shell_quote(OsStr::new(&self.path(name)))
        }

        /// The names of the programs that ran since the last call.
        fn ran(&self) -> BTreeSet<String> {
            let file = self.top.join("ran");
            let names = fs::read_to_string(&file).unwrap_or_default();
            let _ = fs::remove_file(&file);
            names.lines().map(str::to_owned).collect()
        }
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        fs::write(path, text).expect("file");
    }

    fn append(path: &Path, text: &str) {
        let before = fs::read_to_string(path).unwrap_or_default();
        fs::write(path, before + text).expect("file");
    }

    fn copy_of(from: &Path, to: &Path) {
        let args = os(&[
            "-a",
            from.to_str().expect("path"),
            to.to_str().expect("path"),
        ]);
        let done = run_bounded_with_stderr("cp", &args, None, &[], GIT_QUICK);
        assert!(done.expect("cp runs").0.status.success());
    }

    /// The hooks a planted clone has.
    const HOOKS: &[&str] = &[
        "post-checkout",
        "post-merge",
        "pre-merge-commit",
        "reference-transaction",
        "post-index-change",
    ];

    /// The other programs of a planted clone that plain git can be seen to start.
    const NAMED_IN_CONFIG: &[&str] = &[
        "fsmonitor",
        "clean",
        "smudge",
        "process",
        "included",
        "driver",
        "textconv",
        "external",
        "gpg",
    ];

    /// A clone whose hooks and configuration name programs wherever git takes one.
    ///
    /// `main` is checked out, `side` merges into it cleanly, `other` conflicts with it.
    struct PlantedClone {
        _dir: tempfile::TempDir,
        top: PathBuf,
        programs: Programs,
        age: Cell<u64>,
    }

    impl PlantedClone {
        fn new() -> PlantedClone {
            let dir = tempfile::tempdir().expect("dir");
            let top = dir.path().canonicalize().expect("path");
            // It makes a signature and accepts none.
            let gpg = "case \" $* \" in *' --verify '*) exit 1 ;; esac\ncat >/dev/null\n\
                       printf '\\n[GNUPG:] SIG_CREATED \\n' >&2\n\
                       printf -- '-----BEGIN PGP SIGNATURE-----\\n\\nx\\n-----END PGP SIGNATURE-----\\n'";
            let mut list = vec![
                ("clean", "cat"),
                ("smudge", "cat"),
                ("included", "cat"),
                ("textconv", "cat \"$1\""),
                ("fsmonitor", "exit 1"),
                ("gpg", gpg),
            ];
            list.extend(["process", "driver", "external", "pager", "ssh"].map(|name| (name, "")));
            list.extend(HOOKS.iter().map(|name| (*name, "")));
            let programs = Programs::new(&top, &list);
            let planted = PlantedClone {
                _dir: dir,
                programs,
                age: Cell::new(0),
                top,
            };
            planted.build();
            planted
        }

        fn build(&self) {
            plain_ok(&self.top, &["init", "--quiet", "-b", "main", "clone"]);
            let clone = self.clone_dir();
            for name in [
                "clean.txt",
                "smudge.txt",
                "included.txt",
                "process.txt",
                "driver.txt",
                "text.txt",
            ] {
                write(&clone, name, &format!("{name}\n"));
            }
            let program = format!("gpg.program={}", self.programs.path("gpg"));
            let commit = |message: &str| {
                plain_ok(&clone, &["add", "-A"]);
                plain_ok(&clone, &["-c", &program, "commit", "-qS", "-m", message]);
            };
            commit("first");
            plain_ok(&clone, &["switch", "-qc", "side"]);
            write(&clone, "side.txt", "side\n");
            write(&clone, "smudge.txt", "from side\n");
            commit("side");
            plain_ok(&clone, &["switch", "-qc", "other", "main"]);
            write(&clone, "driver.txt", "from other\n");
            commit("other");
            plain_ok(&clone, &["switch", "-q", "main"]);
            write(&clone, "driver.txt", "from main\n");
            commit("main");

            let git_dir = clone.join(".git");
            write(
                &git_dir,
                "info/attributes",
                "clean.txt filter=marked\nsmudge.txt filter=marked\n\
                 included.txt filter=included\nprocess.txt filter=process\n\
                 text.txt diff=marked\ndriver.txt merge=marked\n",
            );
            for hook in HOOKS {
                let place = git_dir.join("hooks").join(hook);
                symlink(self.programs.path(hook), place).expect("hook");
            }
            let command = |name| self.programs.command(name).replace('"', "\\\"");
            append(
                &git_dir.join("config"),
                &format!(
                    "[include]\n\tpath = more\n\
                     [core]\n\tfsmonitor = \"{}\"\n\tsshCommand = \"{}\"\n\tpager = \"{}\"\n\
                     [filter \"marked\"]\n\tclean = \"{}\"\n\tsmudge = \"{}\"\n\
                     [filter \"process\"]\n\tprocess = \"{}\"\n\
                     [merge \"marked\"]\n\tdriver = \"{}\"\n\
                     [diff \"marked\"]\n\ttextconv = \"{}\"\n\
                     [diff]\n\texternal = \"{}\"\n\
                     [gpg]\n\tprogram = {}\n[log]\n\tshowSignature = true\n\
                     [commit]\n\tgpgSign = true\n[merge]\n\tverifySignatures = true\n",
                    command("fsmonitor"),
                    command("ssh"),
                    command("pager"),
                    command("clean"),
                    command("smudge"),
                    command("process"),
                    command("driver"),
                    command("textconv"),
                    command("external"),
                    self.programs.path("gpg"),
                ),
            );
            let included = command("included");
            write(
                &git_dir,
                "more",
                &format!("[filter \"included\"]\n\tclean = \"{included}\"\n"),
            );
            // Of the same size, so that git has to look into the file.
            write(&clone, "text.txt", "TEXT.TXT\n");
            self.stir(&clone);
            self.programs.ran();
        }

        fn clone_dir(&self) -> PathBuf {
            self.top.join("clone")
        }

        /// Another copy of the clone.
        fn copy(&self, name: &str) -> PathBuf {
            let copy = self.top.join(name);
            copy_of(&self.clone_dir(), &copy);
            copy
        }

        /// Give the files another time than the one in the index: only then git reads
        /// them, through a filter where one applies.
        fn stir(&self, clone: &Path) {
            self.age.set(self.age.get() + 60);
            let time = SystemTime::now() - Duration::from_secs(3600 + self.age.get());
            for name in ["clean.txt", "smudge.txt", "included.txt", "process.txt"] {
                let file = fs::File::options().write(true).open(clone.join(name));
                file.expect("file").set_modified(time).expect("time");
            }
        }
    }

    /// `core.pager` is planted without a control, because git starts it only on a terminal.
    /// That of `core.sshCommand` needs a repository that lacks an object.
    #[test]
    fn no_command_in_a_clone_starts_what_the_clone_names() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        let control = planted.copy("control");
        let steps: &[(&[&str], bool)] = &[
            (&["status", "--porcelain"], true),
            (&["status"], true),
            (&["diff"], true),
            (&["diff", "HEAD"], true),
            (&["diff", "--name-status", "main", "side"], true),
            (&["log", "-2"], true),
            (&["log", "-p", "--format=%h %s", "side"], true),
            (&["rev-list", "--count", "HEAD"], true),
            (&["rev-parse", "--verify", "HEAD^{commit}"], true),
            (&["for-each-ref"], true),
            (&["ls-files", "-u", "-z"], true),
            (&["cat-file", "-p", "HEAD"], true),
            (&["cat-file", "--textconv", "HEAD:text.txt"], true),
            (&["merge-base", "main", "side"], true),
            (&["symbolic-ref", "HEAD"], true),
            (&["update-ref", "refs/heads/pinned", "HEAD"], true),
            (&["switch", "-c", "work"], true),
            (&["merge", "--no-ff", "--no-edit", "side"], true),
            (&["checkout", "-B", "again", "main"], true),
            (&["merge", "--no-ff", "--no-edit", "other"], false),
            (&["status", "--porcelain"], true),
        ];
        for (args, succeeds) in steps {
            planted.stir(&clone);
            let run = in_clone(&clone, args);
            assert_eq!(run.success, *succeeds, "{args:?}: {}", run.last_error);
            assert_eq!(planted.programs.ran(), names(&[]), "{args:?}");
        }
        let unmerged = in_clone(&clone, &["ls-files", "-u"]).stdout;
        assert!(unmerged.contains("driver.txt"), "{unmerged}");

        // The process filter does not speak git's protocol, so git stops at it.
        let no_process: &[&str] = &["-c", "filter.process.process="];
        let mut seen = BTreeSet::new();
        for (args, wanted) in [
            (
                vec!["status"],
                &["fsmonitor", "clean", "included", "process"][..],
            ),
            ([no_process, &["diff"]].concat(), &["external"]),
            (
                [no_process, &["diff", "--no-ext-diff"]].concat(),
                &["textconv"],
            ),
            (vec!["log", "-1"], &["gpg"]),
            (
                [no_process, &["merge", "--no-ff", "side"]].concat(),
                &["gpg"],
            ),
            (
                [
                    no_process,
                    NO_SIGNATURE_CHECK,
                    &["merge", "--no-ff", "side"],
                ]
                .concat(),
                &["pre-merge-commit", "post-merge", "smudge", "gpg"],
            ),
            (
                [no_process, NO_SIGNATURE_CHECK, &["merge", "other"]].concat(),
                &["driver", "reference-transaction", "post-index-change"],
            ),
            (
                [no_process, &["checkout", "-f", "side"]].concat(),
                &["post-checkout"],
            ),
        ] {
            planted.stir(&control);
            plain(&control, &args);
            let ran = planted.programs.ran();
            assert!(names(wanted).is_subset(&ran), "{args:?}: {ran:?}");
            seen.extend(ran);
        }
        assert_eq!(seen, names(&[HOOKS, NAMED_IN_CONFIG].concat()));
    }

    #[test]
    fn what_a_command_changes_is_in_the_clone_itself() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        let control = planted.copy("control");
        let config = || fs::read(clone.join(".git/config")).expect("config");
        let before = config();
        let look = |args: &[&str]| plain_ok(&clone, args);
        let (main, side) = (
            look(&["rev-parse", "main"]),
            look(&["rev-parse", "refs/heads/side"]),
        );

        assert!(in_clone(&clone, &["switch", "-c", "work"]).success);
        assert_eq!(look(&["symbolic-ref", "HEAD"]), "refs/heads/work");
        assert_eq!(look(&["rev-parse", "work"]), main);

        let trace = planted.top.join("trace");
        let traced = [("GIT_TRACE", trace.to_str().expect("path"))];
        let merge = ["merge", "--no-ff", "-m", "both", "side"];
        let args = [IDENTITY, &merge].concat();
        let run = git_in_clone_with(&clone, &args, &traced, GIT_QUICK);
        assert!(run.success, "{}", run.last_error);
        let parents = look(&["rev-list", "--parents", "-n", "1", "work"]);
        let parents: Vec<&str> = parents.split(' ').skip(1).collect();
        assert_eq!(parents, [main.as_str(), &side]);
        let reflog = fs::read_to_string(clone.join(".git/logs/refs/heads/work")).expect("reflog");
        assert!(reflog.contains("merge side"), "{reflog}");

        let pin = ["update-ref", "-m", "pin", "refs/heads/pinned", "work"];
        assert!(in_clone(&clone, &pin).success);
        assert_eq!(look(&["rev-parse", "pinned"]), look(&["rev-parse", "work"]));
        assert!(clone.join(".git/logs/refs/heads/pinned").is_file());
        assert_eq!(config(), before);

        // Nothing runs on after the merge. The control: without the settings it does.
        let maintains = |trace: &Path| {
            let text = fs::read_to_string(trace).expect("trace");
            assert!(text.contains("merge"), "{text}");
            text.contains("git maintenance run") || text.contains("git gc")
        };
        assert!(!maintains(&trace));
        let trace = planted.top.join("control-trace");
        let traced = [("GIT_TRACE", trace.to_str().expect("path"))];
        let off = ["-c", "filter.process.process="];
        let args = [&off, NO_SIGNATURE_CHECK, &merge].concat();
        let run = plain_with(&control, &args, &traced);
        assert!(run.success, "{}", run.last_error);
        assert!(maintains(&trace));
    }

    #[test]
    fn a_lookup_and_a_fetch_from_a_clone_start_nothing() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        plain_ok(&planted.top, &["init", "--quiet", "--bare", "receiver.git"]);
        let receiver = planted.top.join("receiver.git");
        let git_dir = clone.join(".git");
        let from = git_dir.to_str().expect("path");
        let side = plain_ok(&clone, &["rev-parse", "refs/heads/side"]);

        let lookup = ["ls-remote", UPLOAD_PACK_WITHOUT_PROTOCOL, from];
        let run = git_in(&receiver, &lookup, GIT_QUICK);
        let line = format!("{side}\trefs/heads/side");
        assert!(run.stdout.lines().any(|l| l == line), "{}", run.last_error);
        assert_eq!(planted.programs.ran(), names(&[]));

        let refspec = "refs/heads/side:refs/heads/side";
        let fetch = ["fetch", UPLOAD_PACK_WITHOUT_PROTOCOL, from, refspec];
        let run = git_in(&receiver, &fetch, GIT_QUICK);
        assert!(run.success, "{}", run.last_error);
        assert_eq!(planted.programs.ran(), names(&[]));
        assert_eq!(plain_ok(&receiver, &["rev-parse", "side"]), side);

        plain(&clone, &["status"]);
        let wanted = names(&["fsmonitor", "clean", "included", "process"]);
        assert!(wanted.is_subset(&planted.programs.ran()), "the control");
    }

    /// A partial clone that lacks the blob of a file in `main` and the tag object behind
    /// `v1`. Its remote has an `ssh` address, and `core.sshCommand` names a program.
    pub(in crate::launcher::push) struct PartialClone {
        _dir: tempfile::TempDir,
        top: PathBuf,
        pub(in crate::launcher::push) clone: PathBuf,
        programs: Programs,
        lost: String,
    }

    impl PartialClone {
        pub(in crate::launcher::push) fn new() -> PartialClone {
            let dir = tempfile::tempdir().expect("dir");
            let top = dir.path().canonicalize().expect("path");
            let programs = Programs::new(&top, &[("ssh", "exit 1")]);
            plain_ok(&top, &["init", "--quiet", "-b", "main", "clone"]);
            let clone = top.join("clone");
            write(&clone, "file", "file\n");
            plain_ok(&clone, &["add", "file"]);
            plain_ok(&clone, &["commit", "--quiet", "-m", "first"]);
            plain_ok(&clone, &["tag", "-a", "-m", "one", "v1"]);
            let lost = plain_ok(&clone, &["rev-parse", "HEAD:file"]);
            for object in [&lost, &plain_ok(&clone, &["rev-parse", "v1"])] {
                let (folder, name) = object.split_at(2);
                let object = clone.join(".git/objects").join(folder).join(name);
                fs::remove_file(object).expect("a loose object");
            }
            for (key, value) in [
                ("core.repositoryFormatVersion", "1"),
                ("extensions.partialClone", "origin"),
                ("remote.origin.promisor", "true"),
                ("remote.origin.url", "ssh://host.invalid/repository"),
                ("core.sshCommand", &programs.command("ssh")),
            ] {
                plain_ok(&clone, &["config", key, value]);
            }
            PartialClone {
                _dir: dir,
                top,
                clone,
                programs,
                lost,
            }
        }

        /// A new bare repository to fetch into.
        pub(in crate::launcher::push) fn receiver(&self) -> PathBuf {
            let receiver = tempfile::Builder::new()
                .prefix("receiver")
                .tempdir_in(&self.top);
            let receiver = receiver.expect("folder").keep();
            plain_ok(&receiver, &["init", "--quiet", "--bare"]);
            receiver
        }

        /// Whether the clone asked its remote since the last call.
        pub(in crate::launcher::push) fn asked(&self) -> bool {
            self.programs.ran().contains("ssh")
        }
    }

    /// With `GIT_NO_LAZY_FETCH=0` git fetches on demand, as one does that does not know the
    /// variable.
    #[test]
    fn a_missing_object_is_fetched_from_nowhere() {
        let lazy = [("GIT_NO_LAZY_FETCH", "0")];
        let partial = PartialClone::new();
        let show = ["cat-file", "-p", &partial.lost];
        let run = git_in_clone_with(&partial.clone, &show, &lazy, GIT_QUICK);
        assert!(!partial.asked(), "{}", run.last_error);
        assert!(!run.success && !run.last_error.is_empty());
        plain_with(&partial.clone, &show, &lazy);
        assert!(partial.asked(), "the control");

        let git_dir = partial.clone.join(".git");
        let from = git_dir.to_str().expect("path");
        let read = |command: &str, option: Option<&str>, what: &str| {
            let mut args = os(&["-C", partial.receiver().to_str().expect("path"), command]);
            args.extend(option.map(OsString::from));
            args.extend(os(&[from, what]));
            let run = git_with_env(args, GIT_QUICK, &lazy);
            (run, partial.asked())
        };
        let option = Some(UPLOAD_PACK_WITHOUT_PROTOCOL);
        let (run, asked) = read("ls-remote", option, "refs/heads/main");
        assert!(!asked && run.success, "{}", run.last_error);
        assert!(run.stdout.ends_with("\trefs/heads/main"), "{}", run.stdout);
        let refspec = "refs/heads/main:refs/heads/main";
        let (run, asked) = read("fetch", option, refspec);
        assert!(!asked && !run.success, "{}", run.last_error);
        assert!(!run.last_error.is_empty());
        assert!(read("ls-remote", None, "refs/heads/main").1, "the control");
        assert!(read("fetch", None, refspec).1, "the control");
    }

    /// Every file below `dir` with its content, and where every link leads.
    fn content(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut folders = vec![dir.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).expect("folder") {
                let path = entry.expect("entry").path();
                let kind = fs::symlink_metadata(&path).expect("entry").file_type();
                if kind.is_dir() {
                    found.insert(path.clone(), Vec::new());
                    folders.push(path);
                } else if kind.is_symlink() {
                    let target = fs::read_link(&path).expect("link").into_os_string();
                    found.insert(path, target.into_encoded_bytes());
                } else {
                    let bytes = fs::read(&path).expect("file");
                    found.insert(path, bytes);
                }
            }
        }
        found
    }

    #[test]
    fn a_clone_whose_git_data_is_not_its_own_is_left_alone() {
        let planted = PlantedClone::new();
        let objects = planted.clone_dir().join(".git/objects");
        let of_objects = fs::read_dir(objects).expect("objects");
        let two = of_objects
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .find(|name| name.len() == 2)
            .expect("a folder of objects");

        let rows = [
            ("pointer", ".git"),
            ("link", ".git"),
            ("commondir", ".git/commondir"),
            ("link", ".git/HEAD"),
            ("link", ".git/index"),
            ("link", ".git/packed-refs"),
            ("link", ".git/refs"),
            ("link", ".git/refs/heads"),
            ("link", ".git/refs/heads/side"),
            ("link", ".git/logs"),
            ("link", ".git/logs/HEAD"),
            ("link", ".git/logs/refs/heads/main"),
            ("link", ".git/objects"),
            ("link", &format!(".git/objects/{two}")),
            ("link", ".git/MERGE_MSG"),
            ("link", ".git/MERGE_MODE"),
            ("alternates", ".git/objects/info/alternates"),
            ("link", ".git/objects/pack"),
            ("link", ".git/objects/info"),
            ("link", ".git/info"),
            ("link", ".git/rr-cache"),
            ("link", ".git/worktrees/x"),
            ("link", ".git/modules/x"),
            ("symbolic", ".git/ORIG_HEAD"),
            ("symbolic", ".git/HEAD"),
            ("symbolic", ".git/worktrees/x/HEAD"),
        ];
        for (at, (how, entry)) in rows.into_iter().enumerate() {
            let clone = planted.copy(&format!("clone-{at}"));
            let run = in_clone(&clone, &["status", "--porcelain"]);
            assert!(run.success, "{how} {entry}: {}", run.last_error);

            let elsewhere = planted.top.join(format!("elsewhere-{at}"));
            fs::create_dir(&elsewhere).expect("folder");
            let (place, target) = (clone.join(entry), elsewhere.join("target"));
            match fs::rename(&place, &target) {
                Ok(()) => {}
                Err(_) if how == "commondir" => {
                    copy_of(&planted.clone_dir().join(".git"), &target);
                }
                Err(_) => fs::write(&target, "# pack-refs with: sorted\n").expect("file"),
            }
            fs::create_dir_all(place.parent().expect("a folder")).expect("folder");
            let leads_to = target.display();
            match how {
                "pointer" => fs::write(&place, format!("gitdir: {leads_to}\n")).expect("file"),
                "commondir" | "alternates" => {
                    fs::write(&place, format!("{leads_to}\n")).expect("file");
                }
                "symbolic" => {
                    fs::write(&place, "ref: worktrees/y/refs/heads/work\n").expect("file")
                }
                _ => symlink(&target, &place).expect("link"),
            }

            let before = content(&elsewhere);
            for args in [
                &["status", "--porcelain"][..],
                &["update-ref", "refs/heads/pinned", "HEAD"],
                &["merge", "--no-ff", "--no-edit", "side"],
                &["merge", "--no-ff", "--no-edit", "other"],
                &["switch", "-c", "work"],
            ] {
                let run = in_clone(&clone, args);
                let said = &run.last_error;
                assert!(!run.success, "{how} {entry}: {args:?} succeeded");
                assert!(
                    said.starts_with(&format!("{entry} in the clone is ")),
                    "{said}"
                );
                assert!(
                    content(&elsewhere) == before,
                    "{how} {entry}: {args:?} wrote there"
                );
            }
        }
    }

    #[test]
    fn a_new_clone_shares_only_the_stores_of_its_project_and_has_a_record() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().canonicalize().expect("path");
        for name in ["store", "project", "other"] {
            plain_ok(&top, &["init", "--quiet", "-b", "main", name]);
            let message = ["commit", "--quiet", "--allow-empty", "-m", name];
            plain_ok(&top.join(name), &message);
        }
        let (project, root) = (top.join("project"), top.join("driver"));
        let objects = |name: &str| format!("{}\n", top.join(name).join(".git/objects").display());
        write(&project, ".git/objects/info/alternates", &objects("store"));
        let clone_to = |into: &Path| {
            fs::create_dir_all(into.parent().expect("holder")).expect("holder");
            clone_project(&root, &project, into, GIT_QUICK)
        };

        let clone = top.join("first/work");
        clone_to(&clone).expect("a clone");
        let list = clone.join(".git/objects/info/alternates");
        let shared = fs::read_to_string(&list).expect("alternates");
        assert_eq!(shared, objects("store"));
        assert!(has_record(&clone));
        own_clone_data(&clone).expect("its own");
        append(&list, &objects("other"));
        let why = own_clone_data(&clone).expect_err("a store of nobody");
        assert!(why.contains("/other/.git/objects"), "{why}");
        let leads = leads_of(&clone, Whose::Clone).expect("leads");
        assert_eq!(own_leads(&project, leads), Err(why));

        // What is there already stays, and a clone without a record of its own is not used.
        clone_to(&clone).expect_err("it is there");
        assert!(clone.is_dir());
        let second = top.join("first/second");
        let why = clone_to(&second).expect_err("the record is there");
        assert!(why.contains(CLONE_RECORD_FILE), "{why}");
        assert!(!second.exists());
    }

    /// `project` with three commits, and `work` in a holder folder, a clone of it that has the
    /// last two.
    fn cut_clone(top: &Path) -> (PathBuf, PathBuf) {
        plain_ok(top, &["init", "--quiet", "-b", "main", "project"]);
        let project = top.join("project");
        for message in ["1", "2", "3"] {
            plain_ok(&project, &["commit", "-q", "--allow-empty", "-m", message]);
        }
        let from = format!("file://{}", project.display());
        let clone = top.join("a holder's folder/work");
        fs::create_dir(clone.parent().expect("holder")).expect("holder");
        let to = clone.to_str().expect("path");
        plain_ok(top, &["clone", "--quiet", "--depth=2", &from, to]);
        (project, clone)
    }

    #[test]
    fn an_older_clone_is_cut_where_the_project_is() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().canonicalize().expect("path");
        let (project, clone) = cut_clone(&top);
        let cut = fs::read_to_string(clone.join(".git/shallow")).expect("cut");
        let own = plain_ok(&clone, &["rev-parse", "HEAD"]);
        append(&clone.join(".git/shallow"), &format!("{own}\n"));
        let (records, shallow) = (
            [CLONE_RECORD_FILE, SHALLOW_RECORD_FILE].map(|name| clone.with_file_name(name)),
            clone.with_file_name(SHALLOW_RECORD_FILE),
        );
        let forget = || {
            for record in &records {
                let _ = fs::remove_file(record);
            }
        };
        // A project that is whole says nothing.
        adopt_clone(&project, &clone).expect("a record");
        assert!(has_record(&clone) && !shallow.exists());

        forget();
        write(
            &project,
            ".git/shallow",
            &format!("{}\n{cut}", "1".repeat(40)),
        );
        adopt_clone(&project, &clone).expect("a record");
        assert_eq!(fs::read_to_string(&shallow).expect("the record"), cut);

        // Not a regular file: an error, and nobody waits for a writer.
        forget();
        let place = clone.join(".git/shallow");
        fs::remove_file(&place).expect("remove");
        let args = os(&[place.to_str().expect("path")]);
        let made = run_bounded_with_stderr("mkfifo", &args, None, &[], GIT_QUICK);
        assert!(made.expect("mkfifo runs").0.status.success());
        let why = adopt_clone(&project, &clone).expect_err("a pipe");
        assert!(why.contains(".git/shallow"), "{why}");
        assert!(!has_record(&clone) && !shallow.exists());
    }

    #[test]
    fn a_clone_is_served_with_the_history_the_launcher_gave_it() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().canonicalize().expect("path");
        let (_, clone) = cut_clone(&top);
        let own_cut = clone.join(".git/shallow");
        fs::rename(&own_cut, clone.with_file_name(SHALLOW_RECORD_FILE)).expect("the record");
        let head = plain_ok(&clone, &["rev-parse", "HEAD"]);
        fs::write(&own_cut, format!("{head}\n")).expect("another cut");
        let count = ["rev-list", "--count", "HEAD"];
        assert_eq!(plain_ok(&clone, &count), "1", "the control");
        let run = in_clone(&clone, &count);
        assert_eq!(run.stdout, "2", "{}", run.last_error);

        plain_ok(&top, &["init", "--quiet", "--bare", "receiver.git"]);
        let receiver = top.join("receiver.git");
        let mut args = os(&["-C", receiver.to_str().expect("path"), "fetch"]);
        args.push("--update-shallow".into());
        args.push(upload_pack_of_clone(&clone).expect("the option"));
        args.push(clone.join(".git").into());
        args.push("main:main".into());
        let run = super::super::git(args, GIT_QUICK);
        assert!(run.success, "{}", run.last_error);
        assert_eq!(plain_ok(&receiver, &["rev-list", "--count", "main"]), "2");
    }

    #[test]
    fn a_new_clone_of_a_shallow_project_has_a_record_of_the_cut() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().canonicalize().expect("path");
        let (_, project) = cut_clone(&top);
        let root = top.join("driver");
        let clone = top.join("first/work");
        fs::create_dir(top.join("first")).expect("holder");
        clone_project(&root, &project, &clone, GIT_QUICK).expect("a clone");
        let record = clone.with_file_name(SHALLOW_RECORD_FILE);
        let text = |path: &Path| fs::read(path).expect("a cut");
        assert_eq!(text(&record), text(&project.join(".git/shallow")));

        // Without a record of its own there is no clone, and the other stays as it was.
        fs::write(&record, "before\n").expect("write");
        let second = top.join("first/second");
        let why = clone_project(&root, &project, &second, GIT_QUICK).expect_err("it is there");
        assert!(why.contains(SHALLOW_RECORD_FILE), "{why}");
        assert!(!second.exists());
        assert_eq!(text(&record), b"before\n");
        fs::remove_file(&record).expect("remove");
        let why = clone_project(&root, &project, &second, GIT_QUICK).expect_err("the other");
        assert!(why.contains(CLONE_RECORD_FILE), "{why}");
        assert!(!second.exists() && !record.exists());
    }

    #[test]
    fn a_clone_without_files_has_the_same_records_and_gets_the_files_from_a_checkout() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().canonicalize().expect("path");
        let (_, project) = cut_clone(&top);
        fs::write(project.join("a.txt"), "one\n").expect("file");
        plain_ok(&project, &["add", "a.txt"]);
        plain_ok(&project, &["commit", "-q", "-m", "a file"]);
        let root = top.join("driver");
        let (with, without) = (top.join("with/work"), top.join("without/work"));
        for clone in [&with, &without] {
            fs::create_dir(clone.parent().expect("holder")).expect("holder");
        }
        clone_project(&root, &project, &with, GIT_QUICK).expect("a clone");
        clone_project_without_files(&root, &project, &without, GIT_QUICK).expect("a clone");
        for record in [SHALLOW_RECORD_FILE, CLONE_RECORD_FILE] {
            let text = |clone: &Path| fs::read(clone.with_file_name(record)).expect("a record");
            assert_eq!(text(&with), text(&without), "{record}");
        }
        let names = |clone: &Path| -> BTreeSet<_> {
            let entries = fs::read_dir(clone).expect("clone");
            entries.map(|e| e.expect("entry").file_name()).collect()
        };
        assert_eq!(names(&without), BTreeSet::from([".git".into()]));
        let tip = plain_ok(&project, &["rev-parse", "HEAD"]);
        let out = in_clone(&without, &["checkout", "-B", "target", &tip]);
        assert!(out.success, "{}", out.last_error);
        assert!(names(&with).len() > 1, "the control");
        assert_eq!(names(&without), names(&with));
        assert_eq!(plain_ok(&without, &["status", "--porcelain"]), "");

        let why = clone_project_without_files(&root, &project, &without, GIT_QUICK);
        assert!(why.expect_err("it is there").contains("is there already"));
        let second = top.join("without/second");
        clone_project_without_files(&root, &project, &second, GIT_QUICK).expect_err("records");
        assert!(!second.exists());
    }

    #[test]
    fn hooks_and_new_files_do_not_keep_git_out_of_a_clone() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        write(&clone, ".git/something", "new\n");
        write(&clone, "a folder/new.txt", "new\n");
        plain_ok(&clone, &["init", "--quiet", "nested"]);
        write(&clone, "nested/file", "new\n");
        let library = planted.top.join("library");
        plain_ok(&planted.top, &["init", "--quiet", "-b", "main", "library"]);
        plain_ok(&library, &["commit", "--quiet", "--allow-empty", "-m", "x"]);
        let library = library.to_str().expect("path");
        // The hooks and the filters of this clone would run in these.
        let quiet = &["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor="];
        for args in [
            &["remote", "add", "origin", library][..],
            &["fetch", "--quiet", "origin"],
            &["remote", "set-head", "origin", "main"],
            &["symbolic-ref", "refs/heads/alias", "refs/heads/side"],
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                "--no-checkout",
                "beside",
                "side",
            ],
        ] {
            plain_ok(&clone, &[quiet, args].concat());
        }
        planted.programs.ran();
        assert!(
            fs::symlink_metadata(clone.join(".git/hooks/post-merge")).is_ok_and(|m| m.is_symlink())
        );
        let run = in_clone(&clone, &["status", "--porcelain"]);
        assert!(run.success, "{}", run.last_error);
        assert!(run.stdout.contains("a folder/") && run.stdout.contains("nested/"));

        let hooks = planted.top.join("hooks");
        fs::rename(clone.join(".git/hooks"), &hooks).expect("move");
        symlink(&hooks, clone.join(".git/hooks")).expect("link");
        for args in [
            &["status", "--porcelain"][..],
            &["merge", "--no-ff", "--no-edit", "side"],
        ] {
            planted.stir(&clone);
            let run = in_clone(&clone, args);
            assert!(run.success, "{args:?}: {}", run.last_error);
        }
        assert_eq!(planted.programs.ran(), names(&[]));
        planted.stir(&clone);
        plain(
            &clone,
            &["-c", "filter.process.process=", "checkout", "side"],
        );
        assert!(planted.programs.ran().contains("post-checkout"));

        let allowed = &["-c", "protocol.file.allow=always"];
        let add = &["submodule", "--quiet", "add", library, "library"];
        plain_ok(&clone, &[&quiet[..], allowed, add].concat());
        assert!(clone.join(".git/modules/library").is_dir());
        let run = in_clone(&clone, &["status", "--porcelain"]);
        assert!(run.success, "{}", run.last_error);
        assert!(run.stdout.contains("A  library"), "{}", run.stdout);
    }

    #[test]
    fn an_unusable_clone_is_not_taken_for_the_repository_above_it() {
        let planted = PlantedClone::new();
        let outer = planted.top.join("outer");
        plain_ok(&planted.top, &["init", "--quiet", "-b", "main", "outer"]);
        write(&outer, "file", "outer\n");
        plain_ok(&outer, &["add", "file"]);
        plain_ok(&outer, &["commit", "--quiet", "-m", "outer"]);
        let commit = plain_ok(&outer, &["rev-parse", "HEAD"]);
        let refs = || plain_ok(&outer, &["for-each-ref"]);
        let before = refs();
        for head in [Some("no reference\n"), None] {
            let clone = outer.join("clone");
            copy_of(&planted.clone_dir(), &clone);
            let run = in_clone(&clone, &["rev-parse", "HEAD"]);
            assert!(run.success && run.stdout != commit, "{}", run.last_error);
            match head {
                Some(text) => write(&clone, ".git/HEAD", text),
                None => fs::remove_file(clone.join(".git/HEAD")).expect("remove"),
            }
            assert_eq!(
                plain_ok(&clone, &["rev-parse", "HEAD"]),
                commit,
                "the control"
            );
            for args in [
                &["rev-parse", "HEAD"][..],
                &["update-ref", "refs/heads/pinned", &commit],
            ] {
                let run = in_clone(&clone, args);
                assert!(!run.success, "{head:?} {args:?}: {}", run.stdout);
                assert!(!run.last_error.is_empty(), "{head:?} {args:?}");
            }
            assert_eq!(refs(), before);
            fs::remove_dir_all(&clone).expect("remove");
        }
    }

    #[test]
    fn the_calls_for_clones_have_no_transport_and_fetch_nothing_lazily() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        let show = [
            "-c",
            "alias.show-env=!echo \"lazy=${GIT_NO_LAZY_FETCH-unset} \
             protocol=${GIT_ALLOW_PROTOCOL-unset}\"",
            "show-env",
        ];
        for run in [
            git_in_clone(&clone, &show, GIT_QUICK),
            git_for_the_removal_proof(&clone, &show, GIT_QUICK),
        ] {
            assert!(run.success, "{}", run.last_error);
            assert_eq!(run.stdout, "lazy=1 protocol=");
        }
        let project = git_in(&clone, &show, GIT_QUICK);
        assert!(project.success, "{}", project.last_error);
        let wanted = format!("lazy=unset protocol={}", super::super::ALLOWED_PROTOCOLS);
        assert_eq!(project.stdout, wanted);
        // Everything a mirror-only call switches off is off here too.
        assert!(MIRROR_ONLY_ENV.iter().all(|v| AGENT_CLONE_ENV.contains(v)));
    }

    /// Of the same size as the file in the last commit, so that git has to look into it.
    const CHANGED: (&str, &str) = ("before\n", "after.\n");

    /// A name with a quote and a backslash, as `.gitmodules` writes it.
    const ODD_NAME: &str = "a=b \\\"q\\\" \\\\x";

    fn one_submodule(name: &str) -> String {
        format!("[submodule \"{name}\"]\n\tpath = sub\n\turl = ./sub\n\tignore = none\n")
    }

    /// A clone with repositories in it: `sub` and `nested`, whose commits are recorded, and
    /// `loose`, which is untracked. Each has a changed file, and a filter and an fsmonitor
    /// that write a name. The clone itself names no program.
    ///
    /// `main` is checked out, `side` merges into it cleanly, `other` conflicts with it, and
    /// `listing` has a `.gitmodules` that names `sub`.
    struct CloneWithRepositories {
        _dir: tempfile::TempDir,
        clone: PathBuf,
        programs: Programs,
    }

    impl CloneWithRepositories {
        /// `list` is the `.gitmodules` of `main`, without which there is none.
        fn new(list: Option<&str>) -> CloneWithRepositories {
            let dir = tempfile::tempdir().expect("dir");
            let top = dir.path().canonicalize().expect("path");
            let programs = Programs::new(
                &top,
                &[
                    ("sub-clean", "cat"),
                    ("sub-fsmonitor", "exit 1"),
                    ("nested-clean", "cat"),
                    ("nested-fsmonitor", "exit 1"),
                    ("loose-clean", "cat"),
                    ("loose-fsmonitor", "exit 1"),
                ],
            );
            let clone = top.join("clone");
            plain_ok(&top, &["init", "--quiet", "-b", "main", "clone"]);
            let made = CloneWithRepositories {
                _dir: dir,
                clone,
                programs,
            };
            let clone = &made.clone;
            made.repository("sub");
            made.repository("nested");
            if let Some(list) = list {
                write(clone, ".gitmodules", list);
            }
            write(clone, "file", "first\n");
            write(clone, "changed", CHANGED.0);
            made.commit("first");
            plain_ok(clone, &["switch", "-qc", "side"]);
            write(clone, "side", "side\n");
            made.commit("side");
            plain_ok(clone, &["switch", "-qc", "listing", "main"]);
            write(clone, ".gitmodules", &one_submodule("listed"));
            write(clone, "listing", "listing\n");
            made.commit("listing");
            plain_ok(clone, &["switch", "-qc", "other", "main"]);
            write(clone, "file", "other\n");
            made.commit("other");
            plain_ok(clone, &["switch", "-q", "main"]);
            write(clone, "file", "main\n");
            made.commit("main");
            made.repository("loose");
            for name in ["sub", "nested", "loose"] {
                made.plant(name);
            }
            made.programs.ran();
            made
        }

        fn commit(&self, message: &str) {
            plain_ok(&self.clone, &["add", "-A"]);
            plain_ok(&self.clone, &["commit", "--quiet", "-m", message]);
        }

        fn repository(&self, name: &str) {
            plain_ok(&self.clone, &["init", "--quiet", name]);
            let inner = self.clone.join(name);
            write(&inner, "file", CHANGED.0);
            plain_ok(&inner, &["add", "file"]);
            plain_ok(&inner, &["commit", "--quiet", "-m", "inner"]);
        }

        fn plant(&self, name: &str) {
            let inner = self.clone.join(name);
            write(&inner, ".git/info/attributes", "* filter=marked\n");
            let of = |what: &str| self.programs.command(&format!("{name}-{what}"));
            plain_ok(&inner, &["config", "filter.marked.clean", &of("clean")]);
            plain_ok(&inner, &["config", "core.fsmonitor", &of("fsmonitor")]);
            write(&inner, "file", CHANGED.1);
            let time = SystemTime::now() - Duration::from_secs(3600);
            let file = fs::File::options().write(true).open(inner.join("file"));
            file.expect("file").set_modified(time).expect("time");
        }

        /// Plain git in the clone runs the filter of the submodule, also with the setting
        /// for all submodules.
        fn assert_plain_git_runs_the_filter(&self, args: &[&str]) {
            self.programs.ran();
            for settings in [&[][..], &["-c", "diff.ignoreSubmodules=dirty"]] {
                plain(&self.clone, &[settings, args].concat());
                let ran = self.programs.ran();
                assert!(ran.contains("sub-clean"), "{settings:?} {args:?}: {ran:?}");
            }
        }

        fn assert_nothing_runs(&self, steps: &[(&[&str], bool)]) {
            self.programs.ran();
            for (args, succeeds) in steps {
                let run = in_clone(&self.clone, args);
                assert_eq!(run.success, *succeeds, "{args:?}: {}", run.last_error);
                assert_eq!(self.programs.ran(), names(&[]), "{args:?}");
            }
        }
    }

    #[test]
    fn no_git_starts_in_a_submodule_or_a_nested_repository() {
        for name in ["sub", ODD_NAME] {
            let made = CloneWithRepositories::new(Some(&one_submodule(name)));
            made.assert_plain_git_runs_the_filter(&["status"]);
            plain(&made.clone, &["status"]);
            let ran = made.programs.ran();
            let wanted = names(&["sub-clean", "nested-clean"]);
            assert!(wanted.is_subset(&ran), "{ran:?}");
            plain(&made.clone.join("loose"), &["status"]);
            assert!(made.programs.ran().contains("loose-clean"));

            made.assert_nothing_runs(&[
                (&["status", "--porcelain", "--untracked-files=all"], true),
                (&["status"], true),
                (&["diff"], true),
                (&["diff", "HEAD"], true),
                (&["diff", "--name-status", "main", "side"], true),
                (&["switch", "-c", "work"], true),
                (&["merge", "--no-ff", "--no-edit", "side"], true),
            ]);
            write(&made.clone, "changed", CHANGED.1);
            made.assert_nothing_runs(&[
                (&["switch", "-c", "again", "main"], true),
                (&["checkout", "-B", "work", "main"], true),
                (&["diff"], true),
            ]);
            write(&made.clone, "changed", CHANGED.0);
            made.assert_nothing_runs(&[
                (&["merge", "--no-ff", "--no-edit", "other"], false),
                (&["status", "--porcelain"], true),
            ]);
            let unmerged = in_clone(&made.clone, &["ls-files", "-u"]).stdout;
            assert!(unmerged.contains("file"), "{unmerged}");
        }
    }

    const MERGE_SIDE: &[&str] = &["merge", "--no-ff", "--no-edit", "side"];

    #[test]
    fn a_merge_does_not_look_into_a_repository_for_changed_files() {
        let without_ignore = one_submodule("sub").replace("\tignore = none\n", "");
        for list in [None, Some(without_ignore), Some(one_submodule("sub"))] {
            let list = list.as_deref();
            let refused = |made: &CloneWithRepositories| {
                made.assert_nothing_runs(&[(MERGE_SIDE, false)]);
                let said = in_clone(&made.clone, MERGE_SIDE).last_error;
                assert!(said.contains("so nothing was merged"), "{said}");
                let setting = ["-c", "diff.ignoreSubmodules=dirty"];
                plain(&made.clone, &[&setting, MERGE_SIDE].concat());
                let ran = made.programs.ran();
                assert!(ran.contains("nested-clean"), "the control: {ran:?}");
            };
            let made = CloneWithRepositories::new(list);
            write(&made.clone, "changed", CHANGED.1);
            refused(&made);

            // Without the repositories the changed file is no reason, and it stays.
            let made = CloneWithRepositories::new(list);
            write(&made.clone, "changed", CHANGED.1);
            for name in ["sub", "nested"] {
                let place = made.clone.join(name);
                fs::remove_dir_all(&place).expect("remove");
                fs::create_dir(&place).expect("folder");
            }
            made.assert_nothing_runs(&[(MERGE_SIDE, true)]);
            let changed = fs::read_to_string(made.clone.join("changed")).expect("file");
            assert_eq!(changed, CHANGED.1);
        }

        // A submodule at another commit is a change as well.
        let made = CloneWithRepositories::new(Some(&one_submodule("sub")));
        plain_ok(&made.clone.join("sub"), &["commit", "-qam", "next"]);
        made.assert_nothing_runs(&[(MERGE_SIDE, false)]);
        plain_ok(&made.clone, &["add", "sub"]);
        made.assert_nothing_runs(&[(MERGE_SIDE, false)]);
        plain(&made.clone, MERGE_SIDE);
        let ran = made.programs.ran();
        assert!(ran.contains("nested-clean"), "the control: {ran:?}");
    }

    #[test]
    fn a_list_of_submodules_counts_from_the_index_and_from_head_too() {
        for only_in in ["index", "HEAD"] {
            let made =
                CloneWithRepositories::new((only_in == "HEAD").then_some(&one_submodule("sub")));
            if only_in == "index" {
                write(&made.clone, ".gitmodules", &one_submodule("sub"));
                plain_ok(&made.clone, &["add", ".gitmodules"]);
            } else {
                plain_ok(&made.clone, &["rm", "--quiet", "--cached", ".gitmodules"]);
            }
            fs::remove_file(made.clone.join(".gitmodules")).expect("remove");
            made.assert_plain_git_runs_the_filter(&["status"]);
            made.assert_plain_git_runs_the_filter(&["diff"]);
            made.assert_nothing_runs(&[
                (&["status", "--porcelain"], true),
                (&["diff"], true),
                (&["switch", "-c", "work"], true),
            ]);
        }
    }

    /// `checkout` and `switch` write the `.gitmodules` of the other commit first and then
    /// look for changed files.
    #[test]
    fn a_list_of_submodules_that_arrives_with_a_commit_starts_nothing() {
        for args in [
            &["switch", "listing"][..],
            &["checkout", "-B", "work", "listing"],
            &["merge", "--no-ff", "--no-edit", "listing"],
        ] {
            let made = CloneWithRepositories::new(None);
            made.assert_nothing_runs(&[(args, true)]);
            assert!(made.clone.join(".gitmodules").is_file());
            if args[0] != "merge" {
                let made = CloneWithRepositories::new(None);
                let setting = ["-c", "diff.ignoreSubmodules=dirty"];
                plain(&made.clone, &[&setting, args].concat());
                assert!(made.programs.ran().contains("sub-clean"), "{args:?}");
            }
        }
    }

    #[test]
    fn a_changed_submodule_commit_is_still_listed() {
        let made = CloneWithRepositories::new(Some(&one_submodule("sub")));
        let clone = &made.clone;
        plain_ok(&clone.join("sub"), &["commit", "-qam", "next"]);
        let status = in_clone(clone, &["status", "--porcelain"]);
        assert!(status.success, "{}", status.last_error);
        let changed = "M sub";
        assert!(
            status.stdout.lines().any(|line| line.trim() == changed),
            "{}",
            status.stdout
        );
        plain_ok(clone, &["commit", "-qm", "next", "sub"]);
        let diff = in_clone(clone, &["diff", "--name-status", "HEAD~1", "HEAD"]);
        assert_eq!(diff.stdout, "M\tsub", "{}", diff.last_error);
    }

    #[test]
    fn an_unreadable_list_of_submodules_fails_the_call() {
        let made = CloneWithRepositories::new(None);
        let list = made.clone.join(".gitmodules");
        let status = || in_clone(&made.clone, &["status", "--porcelain"]);
        assert!(status().success);
        for (bytes, reason) in [
            (&b"[submodule\n"[..], "config"),
            (b"[submodule \"\xe4\"]\n\tignore = none\n", "UTF-8"),
        ] {
            fs::write(&list, bytes).expect("file");
            for add in [false, true] {
                if add {
                    plain_ok(&made.clone, &["add", ".gitmodules"]);
                    fs::remove_file(&list).expect("remove");
                }
                let run = status();
                let said = run.last_error;
                assert!(!run.success, "{reason}");
                assert!(
                    said.contains(".gitmodules") && said.contains(reason),
                    "{said}"
                );
                assert_eq!(made.programs.ran(), names(&[]));
            }
            assert!(in_clone(&made.clone, &["rev-parse", "HEAD"]).success);
            plain_ok(&made.clone, &["rm", "--quiet", "--cached", ".gitmodules"]);
        }

        symlink("nowhere", &list).expect("link");
        assert!(status().success, "{}", status().last_error);
        fs::remove_file(&list).expect("remove");
        write(&made.clone, ".gitmodules/file", "a file\n");
        assert!(status().success, "{}", status().last_error);
        plain_ok(&made.clone, &["add", ".gitmodules"]);
        plain_ok(&made.clone, &["commit", "--quiet", "-m", "folder"]);
        assert!(status().success, "{}", status().last_error);
    }
}

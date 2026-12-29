//! git in a clone that a sandboxed agent wrote.
//!
//! [`git_in_clone`] is the one way the program runs git there. A command it runs takes its
//! settings from a folder this program makes ([`HostGitDir`]): it does not read the clone's
//! `config`, `config.worktree` and `hooks/`. HEAD, the index, the refs, the reflogs and the
//! objects are the clone's, and so is everything the command changes.
//!
//! What an agent put into the clone does not fail a call, with one exception: git data that
//! is not the clone's own ([`own_git_data`]). A command would then read or write files in
//! another place.
//!
//! The proof that a clone may be deleted has a call of its own
//! ([`git_for_the_removal_proof`]).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{git_with_env, os, project_settings, GitRun};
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

/// The settings of every command in a clone, before its own arguments.
const CLONE_SETTINGS: &[&str] = &[
    // No command goes on into a submodule.
    "-c",
    "submodule.recurse=false",
    // git starts another git in a submodule to look for changed files. With `dirty` it
    // compares only the recorded commit, which `all` would leave out of a diff as well.
    "-c",
    "diff.ignoreSubmodules=dirty",
    // Maintenance runs on after the command, when the folder with its settings is gone.
    "-c",
    "maintenance.auto=false",
    "-c",
    "gc.auto=0",
];

/// `git -C <dir> <args...>` in a clone a sandboxed agent wrote: hardened, with the settings
/// of the program's own folder, without the host's configuration and without a transport.
///
/// When the clone's git data is not its own ([`own_git_data`]), or the folder cannot be
/// made, git is not run and the result is a failed run with the reason.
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
    match CloneCall::prepare(dir, more_env) {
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
    _settings: HostGitDir,
}

impl CloneCall {
    fn prepare(dir: &Path, more_env: &[(&str, &str)]) -> Result<CloneCall, String> {
        let clone = own_git_data(dir)?;
        let (settings, mut env) = project_settings(&clone).map_err(|e| format!("{e:#}"))?;
        let clone = clone
            .to_str()
            .ok_or("the path of the clone is not valid UTF-8")?
            .to_owned();
        // Without these git looks for a repository above the clone when it does not accept
        // the one in it.
        env.push(("GIT_DIR", format!("{clone}/.git")));
        env.push(("GIT_WORK_TREE", clone.clone()));
        let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        Ok(CloneCall {
            clone,
            env,
            more_env: more_env.iter().map(owned).collect(),
            _settings: settings,
        })
    }

    fn run(&self, args: &[&str], budget: Duration) -> GitRun {
        let mut full = os(&["-C", &self.clone]);
        full.extend(os(CLONE_SETTINGS));
        full.extend(os(args));
        let mut env = AGENT_CLONE_ENV.to_vec();
        env.extend(self.env.iter().map(|(name, value)| (*name, value.as_str())));
        let more = self.more_env.iter();
        env.extend(more.map(|(name, value)| (name.as_str(), value.as_str())));
        git_with_env(full, budget, &env)
    }
}

/// The canonical path of the clone at `dir`, when its git data is its own: a command in it
/// then reads and writes no git data in another place. The error names what is not.
///
/// `.git` is a real directory without a `commondir`, and HEAD a file in it. Nothing directly
/// in `.git` is a link, because a command writes files there under many names and git writes
/// some of them through a link; `hooks` may be one, no command uses it. Nothing below `refs`,
/// `logs` and `reftable` is a link, and no folder directly in `objects`.
///
/// Reads files only. What cannot be looked at is an error.
pub(crate) fn own_git_data(dir: &Path) -> Result<PathBuf, String> {
    let clone = fs::canonicalize(dir).map_err(|e| format!("could not read the clone: {e}"))?;
    // The agent chose the names.
    let shown = |path: &Path| {
        let path = path.strip_prefix(&clone).unwrap_or(path);
        path.to_string_lossy().escape_debug().to_string()
    };
    let unreadable = |path: &Path, e: std::io::Error| {
        format!("could not look at {} in the clone: {e}", shown(path))
    };
    let not_own = |path: &Path, is: &str| {
        Err(format!(
            "{} in the clone is {is}, so its git data is not its own and git is not run there",
            shown(path)
        ))
    };
    let kind_of = |path: &Path| {
        let found = fs::symlink_metadata(path).map_err(|e| unreadable(path, e))?;
        Ok::<_, String>(found.file_type())
    };

    let git_dir = clone.join(".git");
    if !kind_of(&git_dir)?.is_dir() {
        return not_own(&git_dir, "not a directory");
    }
    let commondir = git_dir.join("commondir");
    match fs::symlink_metadata(&commondir) {
        Ok(_) => return not_own(&commondir, "the name of another git directory"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(unreadable(&commondir, e)),
    }

    let mut folders = vec![git_dir.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).map_err(|e| unreadable(&folder, e))? {
            let entry = entry.map_err(|e| unreadable(&folder, e))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| unreadable(&path, e))?;
            let name = entry.file_name();
            let on_top = folder == git_dir;
            if kind.is_symlink() && !(on_top && name == "hooks") {
                return not_own(&path, "a link");
            }
            let to_walk = ["refs", "logs", "reftable", "objects"];
            let walked = if on_top {
                to_walk.iter().any(|walk| name.eq_ignore_ascii_case(walk))
            } else {
                let inside = folder.strip_prefix(&git_dir).unwrap_or(&folder);
                !inside.as_os_str().eq_ignore_ascii_case("objects")
            };
            if walked && kind.is_dir() {
                folders.push(path);
            }
        }
    }
    let head = git_dir.join("HEAD");
    if !kind_of(&head)?.is_file() {
        return not_own(&head, "not a file");
    }
    Ok(clone)
}

/// `git -C <dir> <args...>` with the clone's own configuration, without the host's and
/// without a transport.
///
/// Only for the proof that a clone may be deleted (`src/oneoff/removal.rs`): it names the
/// git directory itself, it also works in renamed clones and in linked worktrees, and it
/// runs git only after its own planted-file check found nothing. Everything else uses
/// [`git_in_clone`].
pub(crate) fn git_for_the_removal_proof(dir: &Path, args: &[&str], budget: Duration) -> GitRun {
    let mut full = vec![OsString::from("-C"), dir.as_os_str().to_owned()];
    full.extend(os(args));
    git_with_env(full, budget, AGENT_CLONE_ENV)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::ffi::OsStr;
    use std::os::unix::fs::symlink;
    use std::time::SystemTime;

    use super::super::{git_in, GIT_QUICK, MIRROR_ONLY_ENV};
    use super::*;
    use crate::launcher::config_dir::shell_quote;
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
            let leads_to = target.display();
            match how {
                "pointer" => fs::write(&place, format!("gitdir: {leads_to}\n")).expect("file"),
                "commondir" => fs::write(&place, format!("{leads_to}\n")).expect("file"),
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
    fn hooks_and_new_files_do_not_keep_git_out_of_a_clone() {
        let planted = PlantedClone::new();
        let clone = planted.clone_dir();
        write(&clone, ".git/something", "new\n");
        write(&clone, "a folder/new.txt", "new\n");
        plain_ok(&clone, &["init", "--quiet", "nested"]);
        write(&clone, "nested/file", "new\n");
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
}

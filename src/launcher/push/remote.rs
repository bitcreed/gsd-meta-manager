//! What the push destination has already: the answer to the question ([`Remote::ask`]) and
//! the refs that are fetched from it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::history::{lines_file, run_into_temp};
use super::{
    git_mirror, git_with_env, is_hex_sha, os, plausible_branch, plausible_url, GitRun, GIT_FETCH,
    GIT_PUSH, GIT_QUICK,
};

/// Where the mirror keeps the branches and tags the push destination named, below
/// `heads/` and `tags/`. They stay there between pushes, so only new objects are fetched.
pub(super) const REMOTE_REFS: &str = "refs/gsdmm-remote";

/// The remote of the mirror that is asked, and the key of its URL.
const REMOTE_NAME: &str = "gsdmm";
const REMOTE_URL_KEY: &str = "remote.gsdmm.url";

/// Carries the resolved push URL into git's configuration.
const DESTINATION_ENV: &str = "GSDMM_PUSH_DESTINATION";

/// The refs of a remote that count.
const NAMESPACES: [&str; 2] = ["refs/heads/", "refs/tags/"];

/// One branch or tag of the remote.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    /// The full name.
    name: String,
    /// What it leads to: for an annotated tag the commit, not the tag.
    id: String,
    /// Whether the mirror holds `id`.
    held: bool,
}

/// The push destination and what it named when it was asked.
#[derive(Debug)]
pub(super) struct Remote {
    mirror: PathBuf,
    /// Where `git push <url>` goes.
    destination: String,
    listed: Vec<Listed>,
}

impl Remote {
    /// Ask the push destination of `url` for its branches and tags. An `Err` means that
    /// what it has is not known, so nothing may be pushed. It names the failed step and
    /// git's last line, both without URL userinfo.
    ///
    /// The destination is the one `git push <url>` resolves to: the host's `pushInsteadOf`
    /// and `insteadOf` rules apply to it, once. git reads those for a configured remote
    /// only, so the pinned URL is written into the mirror's own configuration for the
    /// question; the push itself still names the pinned URL.
    pub(super) fn ask(mirror: &Path, url: &str) -> Result<Remote, String> {
        let quick = |step: &str, args: &[&str]| done(step, git_mirror(mirror, args, GIT_QUICK));
        let recorded = quick(
            "read the recorded remote",
            &[
                "config",
                "--local",
                "--default",
                "",
                "--get",
                REMOTE_URL_KEY,
            ],
        )?;
        if recorded != url {
            // What another remote has says nothing about this one. Gone before the new URL is
            // on record, so an interruption between the two is made up for by the next push.
            let refs = quick(
                "list the refs of the remote that was asked last",
                &["for-each-ref", "--format=%(refname)", REMOTE_REFS],
            )?;
            for name in refs.lines() {
                quick(
                    "drop a ref of the remote that was asked last",
                    &["update-ref", "--no-deref", "-d", name],
                )?;
            }
            quick(
                "record the remote",
                &["config", "--local", "--replace-all", REMOTE_URL_KEY, url],
            )?;
        }
        let destination = quick(
            "resolve the push URL",
            &["remote", "get-url", "--push", REMOTE_NAME],
        )?;
        if !plausible_url(&destination) {
            return Err("the push URL does not resolve to a usable one".to_owned());
        }
        let mut remote = Remote {
            mirror: mirror.to_owned(),
            destination,
            listed: Vec::new(),
        };
        // The rule that keeps the destination loses against another one for exactly this URL.
        let read_from = done(
            "resolve the URL to read from",
            remote.git(&["ls-remote", "--get-url", &remote.destination], GIT_QUICK),
        )?;
        if read_from != remote.destination {
            return Err("git reads from another repository than it pushes to".to_owned());
        }
        let answer = done(
            "list its branches and tags",
            remote.git(
                &[
                    "ls-remote",
                    &remote.destination,
                    "refs/heads/*",
                    "refs/tags/*",
                ],
                GIT_FETCH,
            ),
        )?;
        remote.listed = parse_answer(&answer)?;
        Ok(remote)
    }

    /// Mark which of the listed ids the mirror holds. On an `Err` the marks stay as they
    /// were.
    pub(super) fn look_up(&mut self, temp_dir: &Path) -> Result<(), String> {
        const STEP: &str = "look up what the remote has";
        if self.listed.is_empty() {
            return Ok(());
        }
        let ids = lines_file(temp_dir, self.listed.iter().map(|r| r.id.as_str()))?;
        let mut found = run_into_temp(
            &self.mirror,
            &["cat-file", "--batch-check=%(objectname)"],
            Some(ids),
            temp_dir,
            STEP,
        )?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut found, &mut text).map_err(|e| format!("{STEP}: {e}"))?;
        let held = parse_held(&text, &self.listed).map_err(|e| format!("{STEP}: {e}"))?;
        for (listed, held) in self.listed.iter_mut().zip(held) {
            listed.held = held;
        }
        Ok(())
    }

    /// The id the remote named for the ref with the full name `name`.
    pub(super) fn id_of(&self, name: &str) -> Option<&str> {
        self.get(name).map(|listed| listed.id.as_str())
    }

    fn get(&self, name: &str) -> Option<&Listed> {
        self.listed.iter().find(|listed| listed.name == name)
    }

    /// Fetch the ref `name` when the remote has it and the mirror lacks it.
    /// A fetch that fails leaves it missing.
    pub(super) fn fetch_one(&mut self, name: &str, temp_dir: &Path) -> Result<(), String> {
        let lacking = self.get(name).is_some_and(|listed| !listed.held);
        let short = NAMESPACES.iter().find_map(|ns| name.strip_prefix(ns));
        if !lacking || !short.is_some_and(plausible_branch) {
            return Ok(());
        }
        let kept = name.replacen("refs", REMOTE_REFS, 1);
        self.fetch(&[&format!("+{name}:{kept}")], GIT_PUSH);
        self.look_up(temp_dir)
    }

    /// Copy the branches and tags of the remote into [`REMOTE_REFS`], replacing what an
    /// earlier push found there.
    pub(super) fn fetch_all(&self) -> Result<(), String> {
        let fetched = self.fetch(
            &[
                "--prune",
                &format!("+refs/heads/*:{REMOTE_REFS}/heads/*"),
                &format!("+refs/tags/*:{REMOTE_REFS}/tags/*"),
            ],
            GIT_PUSH,
        );
        done("fetch its branches and tags", fetched).map(drop)
    }

    /// One `git fetch` from the destination: `args` are options and refspecs.
    fn fetch(&self, args: &[&str], budget: Duration) -> GitRun {
        let (options, refspecs): (Vec<&str>, Vec<&str>) =
            args.iter().partition(|arg| arg.starts_with('-'));
        let mut full = vec!["fetch", "--quiet", "--no-tags", "--no-recurse-submodules"];
        full.extend(options);
        full.push(&self.destination);
        full.extend(refspecs);
        self.git(&full, budget)
    }

    /// `git --git-dir <mirror> <args...>` that reads from the destination when `args` name
    /// it. The rewrite rules have been applied to it, and reading would apply the
    /// `insteadOf` ones once more. The longest match wins, so a rule for the whole URL
    /// that changes nothing keeps it.
    fn git(&self, args: &[&str], budget: Duration) -> GitRun {
        let keep = format!(
            "--config-env=url.{}.insteadOf={DESTINATION_ENV}",
            self.destination
        );
        let mut full: Vec<OsString> = os(&[&keep, "--git-dir"]);
        full.push(self.mirror.as_os_str().to_owned());
        full.extend(os(args));
        git_with_env(full, budget, &[(DESTINATION_ENV, &self.destination)])
    }
}

fn done(step: &str, run: GitRun) -> Result<String, String> {
    if run.success {
        Ok(run.stdout)
    } else {
        Err(format!("{step}: {}", run.last_error))
    }
}

/// The branches and tags in the output of `git ls-remote`.
fn parse_answer(answer: &str) -> Result<Vec<Listed>, String> {
    let unknown = || "its list of branches and tags has an unknown line".to_owned();
    let mut listed: Vec<Listed> = Vec::new();
    for line in answer.lines() {
        let (value, name) = line.split_once('\t').ok_or_else(unknown)?;
        if !is_hex_sha(value) || name.is_empty() {
            return Err(unknown());
        }
        // What an annotated tag leads to follows the tag's own line.
        if let Some(tag) = name.strip_suffix("^{}") {
            match listed.last_mut() {
                Some(last) if last.name == tag => last.id = value.to_owned(),
                _ if NAMESPACES.iter().any(|ns| tag.starts_with(ns)) => return Err(unknown()),
                _ => {}
            }
        } else if NAMESPACES.iter().any(|ns| name.starts_with(ns)) {
            listed.push(Listed {
                name: name.to_owned(),
                id: value.to_owned(),
                held: false,
            });
        }
    }
    Ok(listed)
}

/// For each of `listed` whether git found its id, from the output of `git cat-file
/// --batch-check=%(objectname)` for those ids.
fn parse_held(found: &str, listed: &[Listed]) -> Result<Vec<bool>, String> {
    let mut lines = found.lines();
    let mut held = Vec::with_capacity(listed.len());
    for Listed { id, .. } in listed {
        let line = lines.next().ok_or("a line is missing")?;
        if line.eq_ignore_ascii_case(id) {
            held.push(true);
        } else if line.strip_suffix(" missing") == Some(id) {
            held.push(false);
        } else {
            return Err("git answered with an unknown line".to_owned());
        }
    }
    if lines.next().is_some() {
        return Err("git answered with a line too many".to_owned());
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use super::super::git_in;
    use super::*;
    use std::fs;

    fn git(dir: &Path, args: &[&str]) -> String {
        let run = git_in(dir, args, GIT_QUICK);
        assert!(run.success, "git {args:?}: {}", run.last_error);
        run.stdout
    }

    /// A bare remote, a repository to push to it from, and a bare mirror.
    struct Setup(tempfile::TempDir);

    impl Setup {
        fn new() -> Setup {
            let setup = Setup(tempfile::tempdir().expect("dir"));
            let root = setup.0.path();
            git(root, &["init", "--quiet", "--bare", "remote.git"]);
            git(root, &["init", "--quiet", "--bare", "mirror.git"]);
            git(root, &["init", "--quiet", "-b", "main", "source"]);
            let source = setup.path("source");
            git(&source, &["config", "user.name", "t"]);
            git(&source, &["config", "user.email", "t@example.invalid"]);
            git(&source, &["config", "commit.gpgsign", "false"]);
            setup
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn url(&self) -> String {
            format!("file://{}", self.path("remote.git").display())
        }

        /// Commit to a new branch `name` without a parent and push it. Returns the commit.
        fn branch(&self, name: &str) -> String {
            let source = self.path("source");
            git(&source, &["checkout", "--quiet", "--orphan", name]);
            git(&source, &["commit", "--quiet", "--allow-empty", "-m", name]);
            git(&source, &["push", "--quiet", &self.url(), name]);
            git(&source, &["rev-parse", "HEAD"])
        }

        /// Ask and look up.
        fn ask(&self) -> Remote {
            let mut remote = Remote::ask(&self.path("mirror.git"), &self.url()).expect("ask");
            remote.look_up(self.0.path()).expect("look up");
            remote
        }
    }

    #[test]
    fn an_annotated_tag_is_known_by_its_commit() {
        let setup = Setup::new();
        let source = setup.path("source");
        let commit = setup.branch("main");
        git(&source, &["tag", "-a", "-m", "release", "v1"]);
        let tag = git(&source, &["rev-parse", "refs/tags/v1"]);
        git(&source, &["push", "--quiet", &setup.url(), "v1"]);

        let mut remote = setup.ask();
        assert_eq!(remote.listed.len(), 2, "a branch and a tag");
        assert!(remote.listed.iter().all(|listed| !listed.held));
        remote
            .fetch_one("refs/heads/main", setup.0.path())
            .expect("fetch");
        let mirror = setup.path("mirror.git");
        assert!(!git_mirror(&mirror, &["cat-file", "-e", &tag], GIT_QUICK).success);
        assert!(
            remote.listed.iter().all(|listed| listed.held),
            "the tag's commit is there"
        );
        assert_eq!(remote.id_of("refs/tags/v1"), Some(commit.as_str()));
        assert_eq!(remote.id_of("refs/heads/v1"), None);
    }

    #[test]
    fn an_empty_remote_has_nothing_and_one_that_is_gone_is_an_error() {
        let setup = Setup::new();
        assert!(setup.ask().listed.is_empty());

        fs::remove_dir_all(setup.path("remote.git")).expect("remove the remote");
        let err = Remote::ask(&setup.path("mirror.git"), &setup.url()).expect_err("gone");
        assert!(err.starts_with("list its branches and tags: "), "{err}");
    }

    #[test]
    fn the_answer_is_read_strictly() {
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let answer = format!(
            "{a}\tHEAD\n{a}\trefs/heads/main\n\
             {a}\trefs/other/refs/heads/x\n{b}\trefs/tags/v1\n{c}\trefs/tags/v1^{{}}"
        );
        let listed = parse_answer(&answer).expect("an answer");
        let names: Vec<(&str, &str)> = listed
            .iter()
            .map(|r| (r.name.as_str(), r.id.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("refs/heads/main", a.as_str()),
                ("refs/tags/v1", c.as_str())
            ]
        );
        for bad in [
            "warning: something".to_owned(),
            "refs/heads/main".to_owned(),
            format!("{a} refs/heads/main"),
            format!("{}\trefs/heads/main", &a[..39]),
            format!("{a}\t"),
            format!("{a}\trefs/heads/main\n\n{a}\trefs/heads/x"),
            format!("{c}\trefs/tags/v1^{{}}"),
        ] {
            assert!(parse_answer(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_lookup_with_a_line_missing_or_unknown_is_an_error() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let listed: Vec<Listed> = [&a, &b]
            .map(|id| Listed {
                name: "refs/heads/x".to_owned(),
                id: id.clone(),
                held: false,
            })
            .into();
        assert_eq!(
            parse_held(&format!("{a}\n{b} missing\n"), &listed),
            Ok(vec![true, false])
        );
        for bad in [
            format!("{a}\n"),
            String::new(),
            format!("{b} missing\n{a}\n"),
            format!("{a}\n{b} ambiguous\n"),
            format!("{a}\n{b}\n{b}\n"),
        ] {
            assert!(parse_held(&bad, &listed).is_err(), "{bad:?}");
        }
    }
}

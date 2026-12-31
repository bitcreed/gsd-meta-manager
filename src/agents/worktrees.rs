//! The runtime-agnostic core of the agent observer: which git worktrees belong to agents.
//! Read-only: every git call goes through `git_ops` with no optional locks, as a live agent owns
//! these worktrees and an index refresh would perturb it. Runtime facts come from
//! [`crate::agents::adapters`].
//! Branch names and lock reasons are attacker-controllable (hostile clone): they leave as
//! [`Untrusted`] and no branch name reaches git's argv.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::state_reader::git_ops;
use crate::text::{is_identity_char, Untrusted};

/// One block of `git worktree list --porcelain`; plain strings, wrapped before anything leaves the
/// module.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawWorktree {
    /// The worktree's path, verbatim (C-unquoted in the non-`-z` fallback).
    pub path: PathBuf,
    /// `None` for a bare main.
    pub head: Option<String>,
    /// The checked-out branch with `refs/heads/` stripped; `None` when detached.
    pub branch: Option<String>,
    pub detached: bool,
    /// `None` = not locked; `Some(None)` = locked without a reason;
    /// `Some(Some(r))` = locked with reason `r`.
    pub locked: Option<Option<String>>,
    pub prunable: bool,
    pub bare: bool,
}

/// From a Codex-style branch, `worktree-agent-p{plan}-{unix_ts}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BranchPlan {
    /// The plan id, e.g. `13-13` or `07.1-02`.
    pub plan: String,
    /// The Unix timestamp the branch name carries.
    pub spawned_unix: u64,
}

/// One non-main worktree. Read-only to adapters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoreWorktree {
    pub path: PathBuf,
    /// Wrapped because a hostile clone chooses it.
    pub branch: Option<Untrusted>,
    /// `None` = not locked; `Some(None)` = locked without a reason;
    /// `Some(Some(r))` = locked with reason `r`.
    pub locked: Option<Option<Untrusted>>,
    /// A prunable worktree keeps its row and is never pruned from here.
    pub prunable: bool,
    /// Under `<project>/.claude/worktrees/`, or on a branch of GSD's agent families; see
    /// [`is_agent_worktree`].
    pub agent_pattern: bool,
    /// From the path (`agent-<id>`) or branch, kept only if [`valid_agent_id`].
    pub agent_id: Option<String>,
    /// From a Codex-style branch name.
    pub branch_plan: Option<BranchPlan>,
    /// Names of GSD's `gsd-plan-head-before-<name>` files in the worktree's admin dir, sorted;
    /// confirmation only, usually empty.
    pub ledger_plans: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoreScan {
    /// The main worktree's path, from the first porcelain block.
    pub main_worktree: Option<PathBuf>,
    /// The main worktree's HEAD, kept only when it is a full lowercase hex sha.
    pub base_sha: Option<String>,
    pub worktrees: Vec<CoreWorktree>,
    /// The project's folder inside its checkout: empty when it is the checkout, `app`
    /// for a project in that subdirectory of the repository. Always relative.
    pub project_rel: PathBuf,
}

impl CoreScan {
    /// The directory `rel` of this project (`.planning`) in `checkout`, the main
    /// worktree or a linked one.
    pub fn in_checkout(&self, checkout: &Path, rel: &Path) -> PathBuf {
        checkout.join(&self.project_rel).join(rel)
    }
}

/// `project`'s path inside the deepest of `checkouts` that contains it; empty when none
/// does. The deepest, because a linked worktree often lies below the main one and is a
/// checkout of its own. Both sides are made canonical: the registered path may go
/// through a symlink.
fn path_in_checkout<'a>(project: &Path, checkouts: impl Iterator<Item = &'a Path>) -> PathBuf {
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let project = canonical(project);
    checkouts
        .filter_map(|checkout| Some(project.strip_prefix(canonical(checkout)).ok()?.to_owned()))
        .min_by_key(|rel| rel.components().count())
        .unwrap_or_default()
}

/// Unknown keys are ignored, so a newer git does not break the parse.
fn apply_record(current: &mut RawWorktree, record: &str) {
    let (key, value) = match record.split_once(' ') {
        Some((key, value)) => (key, Some(value)),
        None => (record, None),
    };
    match key {
        "HEAD" => current.head = value.map(str::to_string),
        "branch" => {
            current.branch = value.map(|v| v.strip_prefix("refs/heads/").unwrap_or(v).to_string())
        }
        "detached" => current.detached = true,
        "locked" => current.locked = Some(value.filter(|v| !v.is_empty()).map(str::to_string)),
        "prunable" => current.prunable = true,
        "bare" => current.bare = true,
        _ => {}
    }
}

/// A `worktree <path>` record opens a block, an empty one closes it; the first is the main
/// worktree.
fn parse_records<'a>(
    records: impl Iterator<Item = &'a str>,
    unquote: fn(&str) -> String,
) -> Vec<RawWorktree> {
    let mut out = Vec::new();
    let mut current: Option<RawWorktree> = None;
    for record in records {
        if record.is_empty() {
            if let Some(done) = current.take() {
                out.push(done);
            }
            continue;
        }
        if let Some(path) = record.strip_prefix("worktree ") {
            if let Some(done) = current.take() {
                out.push(done);
            }
            current = Some(RawWorktree {
                path: PathBuf::from(unquote(path)),
                ..RawWorktree::default()
            });
            continue;
        }
        if let Some(block) = current.as_mut() {
            apply_record(block, record);
        }
    }
    if let Some(done) = current.take() {
        out.push(done);
    }
    out
}

/// `--porcelain -z` output: the first block is the main worktree, paths arrive verbatim.
pub fn parse_porcelain_z(raw: &str) -> Vec<RawWorktree> {
    parse_records(raw.split('\0'), str::to_string)
}

/// For git before 2.36 (no `-z`): git C-quotes unusual paths. Those are undone; a path that cannot
/// be unescaped stays raw, never a failed scan.
pub fn parse_porcelain_lines(raw: &str) -> Vec<RawWorktree> {
    parse_records(raw.lines(), unquote_c_style)
}

/// Undo git's C-style path quoting, or return the input unchanged.
fn unquote_c_style(quoted: &str) -> String {
    try_unquote_c_style(quoted).unwrap_or_else(|| quoted.to_string())
}

/// `None` when `quoted` is not quoted, or carries an escape this cannot undo.
fn try_unquote_c_style(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b != b'\\' {
            out.push(b);
            i += 1;
            continue;
        }
        let next = *bytes.get(i + 1)?;
        match next {
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b't' => out.push(b'\t'),
            b'n' => out.push(b'\n'),
            b'0'..=b'3' => {
                let digits = bytes.get(i + 1..i + 4)?;
                if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
                    return None;
                }
                let value = digits
                    .iter()
                    .fold(0u16, |acc, d| acc * 8 + u16::from(d - b'0'));
                out.push(u8::try_from(value).ok()?);
                i += 4;
                continue;
            }
            _ => return None,
        }
        i += 2;
    }
    String::from_utf8(out).ok()
}

/// GSD's own agent-branch regex, `WORKTREE_AGENT_BRANCH_RE` in
/// `gsd-core/bin/lib/worktree-safety.cjs`.
fn agent_branch_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^((worktree-)?agent-|worktree-wf_)[A-Za-z0-9._/-]+$").unwrap())
}

/// A Codex-style branch: `(worktree-)agent-p{plan}-{unix_ts}`.
fn plan_branch_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(?:worktree-)?agent-p(?P<plan>[0-9][0-9A-Za-z.]*(?:-[0-9]+)?)-(?P<ts>[0-9]{9,11})$",
        )
        .unwrap()
    })
}

/// The phase part is gsd-core 1.15.0's token `\d+[A-Z]?(?:\.\d+)*` (gsd-core #2128 / #4830).
/// Anchored, so the id never holds `/` or `..`.
fn plan_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9]+[A-Z]?(\.[0-9]+)*(-[0-9]+)?$").unwrap())
}

/// Whether `id` is a plan id (`^[0-9]+[A-Z]?(\.[0-9]+)*(-[0-9]+)?$`).
pub(crate) fn valid_plan_id(id: &str) -> bool {
    plan_id_re().is_match(id)
}

fn under_claude_worktrees(root: &Path, raw: &RawWorktree) -> bool {
    path_under_claude_worktrees(root, &raw.path)
}

/// Shared with the registry's auto-discovery skip and stale-entry prune.
pub(crate) fn path_under_claude_worktrees(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root.join(".claude").join("worktrees"))
        .is_ok_and(|rest| rest.components().next().is_some())
}

/// Three consecutive components `.claude`, `worktrees`, `agent-*`, under whatever project.
pub(crate) fn has_claude_agent_worktree_segment(path: &Path) -> bool {
    claude_agent_worktree_prefix(path).is_some()
}

/// The path before the outermost `.claude/worktrees/agent-*` window (it may be empty when
/// relative): a session cwd there belongs to that project even when git does not know the worktree.
pub(crate) fn claude_agent_worktree_prefix(path: &Path) -> Option<PathBuf> {
    let comps: Vec<_> = path.components().collect();
    let start = comps.windows(3).position(|w| {
        w[0].as_os_str() == ".claude"
            && w[1].as_os_str() == "worktrees"
            && w[2]
                .as_os_str()
                .to_str()
                .is_some_and(|s| s.starts_with("agent-"))
    })?;
    Some(comps[..start].iter().collect())
}

/// Path under `<project_root>/.claude/worktrees/`, or branch matching
/// `^((worktree-)?agent-|worktree-wf_)[A-Za-z0-9._/-]+$`; `.claude` elsewhere does not qualify.
pub fn is_agent_worktree(project_root: &Path, raw: &RawWorktree) -> bool {
    under_claude_worktrees(project_root, raw)
        || raw
            .branch
            .as_deref()
            .is_some_and(|branch| agent_branch_re().is_match(branch))
}

/// The branch shape counts, not who created it. Claude's `agent-a<16 hex>` ids never parse, as a
/// plan starts with a digit.
pub fn parse_agent_branch(branch: &str) -> Option<BranchPlan> {
    let caps = plan_branch_re().captures(branch)?;
    let plan = caps.name("plan")?.as_str();
    if !valid_plan_id(plan) {
        return None;
    }
    let spawned_unix = caps.name("ts")?.as_str().parse::<u64>().ok()?;
    Some(BranchPlan {
        plan: plan.to_string(),
        spawned_unix,
    })
}

/// May later be a path component: `^[A-Za-z0-9_-]{1,64}$`, no separator, dot or traversal.
pub fn valid_agent_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// From `.claude/worktrees/agent-<id>`, else branch `(worktree-)agent-<id>`; kept only if
/// [`valid_agent_id`].
fn agent_id_of(roots: &[&Path], raw: &RawWorktree) -> Option<String> {
    let from_path = roots.iter().find_map(|root| {
        let rest = raw
            .path
            .strip_prefix(root.join(".claude").join("worktrees"))
            .ok()?;
        let first = rest.components().next()?.as_os_str().to_str()?;
        first.strip_prefix("agent-").map(str::to_string)
    });
    let from_branch = || {
        let branch = raw.branch.as_deref()?;
        branch
            .strip_prefix("worktree-agent-")
            .or_else(|| branch.strip_prefix("agent-"))
            .map(str::to_string)
    };
    from_path
        .filter(|id| valid_agent_id(id))
        .or_else(|| from_branch().filter(|id| valid_agent_id(id)))
}

/// GSD's executor writes `gsd-plan-head-before-<phase>-<plan>` into the worktree's admin dir.
const LEDGER_PREFIX: &str = "gsd-plan-head-before-";

const LEDGER_NAME_MAX: usize = 64;

/// The file is one `gitdir: <path>` line; a larger one is not a worktree pointer.
const DOT_GIT_FILE_CAP: u64 = 4096;

/// Usually absent, which is normal. `.git` must be a file naming an existing admin dir; names are
/// never turned into paths.
fn read_ledger_plans(worktree: &Path) -> Vec<String> {
    ledger_names(worktree).unwrap_or_default()
}

fn ledger_names(worktree: &Path) -> Option<Vec<String>> {
    use std::io::Read;

    let dot_git = worktree.join(".git");
    if !std::fs::symlink_metadata(&dot_git).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(&dot_git)
        .ok()?
        .take(DOT_GIT_FILE_CAP)
        .read_to_string(&mut text)
        .ok()?;
    // An absolute path replaces the worktree here.
    let admin = worktree.join(text.lines().next()?.strip_prefix("gitdir: ")?.trim());
    if !admin.is_dir() {
        return None;
    }
    let mut ids: Vec<String> = std::fs::read_dir(&admin)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_prefix(LEDGER_PREFIX)?;
            let kept =
                (1..=LEDGER_NAME_MAX).contains(&id.len()) && id.chars().all(is_identity_char);
            kept.then(|| id.to_string())
        })
        .collect();
    ids.sort();
    Some(ids)
}

/// The base is the main HEAD, only if a full lowercase hex sha. Any failure gives an empty
/// [`CoreScan`].
/// With `<project_root>/.git` a directory without `worktrees/`, git is not run at all.
pub fn scan_worktrees(project_root: &Path) -> CoreScan {
    let dot_git = project_root.join(".git");
    if dot_git.is_dir() && !dot_git.join("worktrees").exists() {
        return CoreScan {
            main_worktree: Some(project_root.to_path_buf()),
            base_sha: None,
            worktrees: Vec::new(),
            project_rel: PathBuf::new(),
        };
    }
    let Some(listing) = git_ops::worktree_list_porcelain(project_root) else {
        return CoreScan::default();
    };
    let blocks = if listing.nul_separated {
        parse_porcelain_z(&listing.raw)
    } else {
        parse_porcelain_lines(&listing.raw)
    };
    let mut blocks = blocks.into_iter();
    let Some(main) = blocks.next() else {
        return CoreScan::default();
    };
    let base_sha = main
        .head
        .clone()
        .filter(|sha| git_ops::is_full_hex_sha(sha));

    // Git reports canonical paths; the registered root may be spelled
    // differently (a symlink, a trailing component), so both are tried.
    let main_path = main.path.clone();
    let roots: [&Path; 2] = [project_root, main_path.as_path()];

    let worktrees: Vec<CoreWorktree> = blocks
        .map(|raw| {
            let agent_pattern = roots.iter().any(|root| is_agent_worktree(root, &raw));
            CoreWorktree {
                agent_id: agent_id_of(&roots, &raw),
                branch_plan: raw.branch.as_deref().and_then(parse_agent_branch),
                branch: raw.branch.clone().map(Untrusted::from_untrusted_source),
                locked: raw
                    .locked
                    .clone()
                    .map(|reason| reason.map(Untrusted::from_untrusted_source)),
                prunable: raw.prunable,
                agent_pattern,
                ledger_plans: read_ledger_plans(&raw.path),
                path: raw.path,
            }
        })
        .collect();
    let linked = worktrees.iter().map(|wt| wt.path.as_path());
    let project_rel = path_in_checkout(project_root, linked.chain([main_path.as_path()]));

    CoreScan {
        main_worktree: Some(main_path),
        base_sha,
        worktrees,
        project_rel,
    }
}

/// Both `None` for a `prunable` worktree or one that is not `project_root`'s own, which git is
/// never run in.
pub(crate) fn worktree_counts(
    project_root: &Path,
    worktree: &CoreWorktree,
    base_sha: Option<&str>,
) -> (Option<u32>, Option<u32>) {
    if worktree.prunable {
        return (None, None);
    }
    let ahead =
        base_sha.and_then(|base| git_ops::commits_ahead(project_root, &worktree.path, base));
    let dirty = git_ops::dirty_count(project_root, &worktree.path);
    (ahead, dirty)
}

/// How many of a worktree's own commit subjects the commit-scope tier reads.
const COMMIT_SCOPE_SUBJECTS: u32 = 50;

/// Newest first, for the commit-scope attribution tier. `None` for a prunable or foreign worktree,
/// a base that is not a full hex sha (never reaches argv), or a git failure.
pub(crate) fn commit_subjects(
    project_root: &Path,
    worktree: &CoreWorktree,
    base_sha: &str,
) -> Option<Vec<String>> {
    if worktree.prunable {
        return None;
    }
    git_ops::worktree_log_subjects(
        project_root,
        &worktree.path,
        &format!("{base_sha}..HEAD"),
        COMMIT_SCOPE_SUBJECTS,
    )
}

// Pure tests only: this directory is not on the spawn allowlist.
#[cfg(test)]
mod tests {
    use super::*;

    const SHA_A: &str = "1111111111111111111111111111111111111111";
    const SHA_B: &str = "2222222222222222222222222222222222222222";

    fn raw(path: &str, branch: Option<&str>) -> RawWorktree {
        RawWorktree {
            path: PathBuf::from(path),
            branch: branch.map(str::to_string),
            ..RawWorktree::default()
        }
    }

    #[test]
    fn path_under_claude_worktrees_needs_a_child_of_the_root_worktrees_dir() {
        let root = Path::new("/repo");
        assert!(path_under_claude_worktrees(
            root,
            Path::new("/repo/.claude/worktrees/agent-x")
        ));
        assert!(path_under_claude_worktrees(
            root,
            Path::new("/repo/.claude/worktrees/feature/sub")
        ));
        assert!(!path_under_claude_worktrees(
            root,
            Path::new("/repo/.claude/worktrees")
        ));
        assert!(!path_under_claude_worktrees(
            root,
            Path::new("/other/.claude/worktrees/agent-x")
        ));
        assert!(!path_under_claude_worktrees(
            root,
            Path::new("/repo/claude/worktrees/agent-x")
        ));
    }

    #[test]
    fn claude_agent_worktree_segment_needs_all_three_components() {
        assert!(has_claude_agent_worktree_segment(Path::new(
            "/x/p/.claude/worktrees/agent-ad8ab6d33e06a2f84"
        )));
        assert!(has_claude_agent_worktree_segment(Path::new(
            "/x/p/.claude/worktrees/agent-y/src"
        )));
        assert!(!has_claude_agent_worktree_segment(Path::new(
            "/x/p/.claude/worktrees/feature"
        )));
        assert!(!has_claude_agent_worktree_segment(Path::new(
            "/x/p/claude/worktrees/agent-y"
        )));
        assert!(!has_claude_agent_worktree_segment(Path::new(
            "/x/p/.claude/agent-y"
        )));
    }

    #[test]
    fn claude_agent_worktree_prefix_is_the_path_before_the_outermost_triple() {
        assert_eq!(
            claude_agent_worktree_prefix(Path::new("/x/p/.claude/worktrees/agent-a/src")),
            Some(PathBuf::from("/x/p"))
        );
        assert_eq!(
            claude_agent_worktree_prefix(Path::new(
                "/x/p/.claude/worktrees/agent-a/.claude/worktrees/agent-b"
            )),
            Some(PathBuf::from("/x/p")),
            "a nested worktree belongs to the outer repository"
        );
        assert_eq!(
            claude_agent_worktree_prefix(Path::new("/x/p/.claude/worktrees/feature")),
            None
        );
        assert_eq!(
            claude_agent_worktree_prefix(Path::new("/x/p/claude/worktrees/agent-a")),
            None
        );
    }

    #[test]
    fn porcelain_z_main_first_locked_with_and_without_reason() {
        let listing = format!(
            "worktree /repo\0HEAD {SHA_A}\0branch refs/heads/main\0\0\
             worktree /repo/.claude/worktrees/agent-x\0HEAD {SHA_B}\0branch refs/heads/worktree-agent-x\0locked\0\0\
             worktree /repo/wt2\0HEAD {SHA_B}\0branch refs/heads/b2\0locked claude agent agent-x (pid 1 start 2)\0\0"
        );
        let blocks = parse_porcelain_z(&listing);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].path, PathBuf::from("/repo"), "main comes first");
        assert_eq!(blocks[0].head.as_deref(), Some(SHA_A));
        assert_eq!(
            blocks[0].branch.as_deref(),
            Some("main"),
            "refs/heads/ stripped"
        );
        assert_eq!(blocks[0].locked, None);
        assert_eq!(blocks[1].locked, Some(None), "locked without a reason");
        assert_eq!(
            blocks[2].locked,
            Some(Some("claude agent agent-x (pid 1 start 2)".to_string())),
            "locked with a reason"
        );
    }

    #[test]
    fn porcelain_z_prunable_detached_bare_and_spaces() {
        let listing = format!(
            "worktree /repo\0bare\0\0\
             worktree /tmp/my dir/wt\0HEAD {SHA_B}\0detached\0prunable gitdir file points to non-existent location\0frobnicate yes\0\0"
        );
        let blocks = parse_porcelain_z(&listing);
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].bare, "bare main");
        assert_eq!(blocks[0].head, None, "a bare main has no HEAD record");
        assert_eq!(
            blocks[1].path,
            PathBuf::from("/tmp/my dir/wt"),
            "spaces verbatim"
        );
        assert!(blocks[1].detached);
        assert_eq!(blocks[1].branch, None);
        assert!(blocks[1].prunable);
        assert!(!blocks[1].bare, "the unknown `frobnicate` key is ignored");
        assert!(parse_porcelain_z("").is_empty(), "empty input");
    }

    #[test]
    fn porcelain_lines_fallback_unquotes_c_style_paths() {
        let listing = format!(
            "worktree /repo\nHEAD {SHA_A}\nbranch refs/heads/main\n\n\
             worktree \"/tmp/a\\tb\"\nHEAD {SHA_B}\ndetached\n\n\
             worktree \"/tmp/a\\\"b\"\nHEAD {SHA_B}\nbranch refs/heads/x\n\n\
             worktree \"/tmp/a\\\\b\"\nHEAD {SHA_B}\nlocked\n\n\
             worktree \"/tmp/a\\nb\"\nHEAD {SHA_B}\n\n\
             worktree \"/tmp/caf\\303\\251\"\nHEAD {SHA_B}\n\n\
             worktree \"/tmp/bad\\q\"\nHEAD {SHA_B}\n\n"
        );
        let blocks = parse_porcelain_lines(&listing);
        assert_eq!(blocks.len(), 7);
        assert_eq!(blocks[0].path, PathBuf::from("/repo"));
        assert_eq!(blocks[0].branch.as_deref(), Some("main"));
        assert_eq!(blocks[1].path, PathBuf::from("/tmp/a\tb"), "\\t");
        assert!(blocks[1].detached);
        assert_eq!(blocks[2].path, PathBuf::from("/tmp/a\"b"), "\\\"");
        assert_eq!(blocks[3].path, PathBuf::from("/tmp/a\\b"), "\\\\");
        assert_eq!(blocks[3].locked, Some(None));
        assert_eq!(blocks[4].path, PathBuf::from("/tmp/a\nb"), "\\n");
        assert_eq!(
            blocks[5].path,
            PathBuf::from("/tmp/café"),
            "octal UTF-8 bytes"
        );
        assert_eq!(
            blocks[6].path,
            PathBuf::from("\"/tmp/bad\\q\""),
            "an escape it cannot undo keeps the raw string"
        );
    }

    #[test]
    fn agent_branch_grammar_accepts_dashed_bare_and_decimal_plans() {
        let plan = |plan: &str| {
            Some(BranchPlan {
                plan: plan.to_string(),
                spawned_unix: 1_790_386_422,
            })
        };
        assert_eq!(
            parse_agent_branch("worktree-agent-p13-13-1790386422"),
            plan("13-13")
        );
        assert_eq!(parse_agent_branch("agent-p22-1790386422"), plan("22"));
        assert_eq!(
            parse_agent_branch("worktree-agent-p07.1-02-1790386422"),
            plan("07.1-02")
        );
    }

    /// gsd-core's phase token (gsd-core #2128 / #4830) reaches Codex branches and ledger ids.
    #[test]
    fn letter_suffixed_plan_ids_parse_from_agent_branches() {
        let plan = |plan: &str| {
            Some(BranchPlan {
                plan: plan.to_string(),
                spawned_unix: 1_790_386_422,
            })
        };
        assert_eq!(
            parse_agent_branch("worktree-agent-p12A-01-1790386422"),
            plan("12A-01")
        );
        assert_eq!(
            parse_agent_branch("agent-p23A.1.2-03-1790386422"),
            plan("23A.1.2-03")
        );
        assert_eq!(
            parse_agent_branch("agent-p07.1.2-1790386422"),
            plan("07.1.2")
        );

        for hostile in [
            "agent-p13x-1790386422",
            "agent-p12a-01-1790386422",
            "agent-p12AB-01-1790386422",
            "agent-pA12-01-1790386422",
            "agent-p12A..1-01-1790386422",
            "agent-p../x-1790386422",
        ] {
            assert_eq!(
                parse_agent_branch(hostile),
                None,
                "lowercase, double-letter, leading-letter and dot-traversal \
                 shapes stay rejected: {hostile}"
            );
        }

        for id in ["12A", "12A-01", "23A.1.2-03", "07.1-02", "13"] {
            assert!(valid_plan_id(id), "{id} is a plan id");
        }
        for id in ["12a-01", "A12-01", "12A.", "12A..1", "12A-01-slug"] {
            assert!(!valid_plan_id(id), "{id} is not a plan id");
        }
    }

    #[test]
    fn agent_branch_grammar_rejects_claude_hex_ids_and_hostile_values() {
        assert_eq!(parse_agent_branch("worktree-agent-a0123456789abcdef"), None);
        assert_eq!(parse_agent_branch("agent-p13-13"), None);
        assert_eq!(parse_agent_branch("agent-p13-13-12345678"), None);
        assert_eq!(parse_agent_branch("agent-p../x-1790386422"), None);
        assert_eq!(parse_agent_branch("agent-p13x-1790386422"), None);
        assert_eq!(parse_agent_branch("feature-p13-1790386422"), None);
        assert_eq!(parse_agent_branch(""), None);
    }

    #[test]
    fn agent_id_validation_refuses_traversal_and_separators() {
        assert!(valid_agent_id("a0123456789abcdef"));
        assert!(valid_agent_id("p13-13-1790386422"));
        assert!(valid_agent_id(&"a".repeat(64)));
        assert!(!valid_agent_id(""));
        assert!(!valid_agent_id(".."));
        assert!(!valid_agent_id("a/b"));
        assert!(!valid_agent_id("a.b"));
        assert!(!valid_agent_id(&"a".repeat(65)));
        assert!(!valid_agent_id(" a0123"));
    }

    #[test]
    fn agent_predicate_matches_gsd_branch_families() {
        let root = Path::new("/repo");
        assert!(is_agent_worktree(
            root,
            &raw("/repo/.claude/worktrees/x", None)
        ));
        assert!(is_agent_worktree(
            root,
            &raw("/elsewhere/a", Some("agent-abc"))
        ));
        assert!(is_agent_worktree(
            root,
            &raw("/elsewhere/b", Some("worktree-agent-abc"))
        ));
        assert!(is_agent_worktree(
            root,
            &raw("/elsewhere/c", Some("worktree-wf_abc"))
        ));
        assert!(!is_agent_worktree(root, &raw("/repo/side", Some("main"))));
        assert!(!is_agent_worktree(
            root,
            &raw("/repo/side", Some("feature/x"))
        ));
        assert!(!is_agent_worktree(
            root,
            &raw("/repo/sub/.claude/worktrees/x", Some("main"))
        ));
        assert!(!is_agent_worktree(
            root,
            &raw("/other/.claude/worktrees/x", None)
        ));
        assert!(!is_agent_worktree(
            root,
            &raw("/repo/.claude/worktrees", None)
        ));
    }
}

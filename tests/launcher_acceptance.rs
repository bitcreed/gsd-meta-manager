#![cfg(unix)]
// ============================================================================
// CI-safe proofs about the Phase 28 live acceptance harness (plan 28-09):
// `scripts/launcher-acceptance.sh`. None of these starts claude, systemd or the
// network: the script's offline `selftest`, its pre-spend refusals, and the
// committed evidence tree's privacy and ledger invariants. The paid cases
// themselves (`run l1` ... `run d33`) are operator-run and never part of
// `cargo test`.
//
// Every test puts FAKE `claude`, `systemctl`, `systemd-run`, `bwrap`, `curl`
// that record a hit and exit 99 first on PATH, so a harness path that reached any
// of them would fail the test instead of spending.
// ============================================================================

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

mod common;

const PHASE: &str = "28-sandboxed-driver-launcher";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .is_ok()
}

/// Why the planning tree the harness reads is absent, if it is: `Cargo.toml` excludes
/// `.planning/` from the published crate and `gsd-pr-branch` filters it out. Those
/// checkouts cannot run these proofs and say so. Any other checkout has the evidence,
/// so a folder missing inside `.planning/` fails the test.
fn planning_skip_reason() -> Option<String> {
    common::planning_skip_reason(
        &repo(),
        &[PHASE],
        &[
            "002-launcher-caps-and-tool-frontmatter",
            "003-divergent-gap-loop-validation",
        ],
    )
}

/// The committed evidence tree. Only for a test that has passed `skip_reason`.
fn acceptance_dir() -> PathBuf {
    common::phase_dir(&repo(), PHASE)
        .expect(".planning/ is in this checkout")
        .join("acceptance")
}

/// Why this host cannot run the harness' bash, if it cannot.
fn skip_reason() -> Option<String> {
    if let Some(reason) = planning_skip_reason() {
        return Some(reason);
    }
    for tool in ["bash", "python3", "git"] {
        if !have(tool) {
            // IN-03: on CI a missing tool must not turn this whole file into a
            // vacuous green.
            assert!(
                std::env::var_os("CI").is_none(),
                "{tool} is not runnable on a CI host; these proofs cannot run"
            );
            return Some(format!("{tool} is not runnable here"));
        }
    }
    None
}

struct Trap {
    dir: TempDir,
}

impl Trap {
    fn new() -> Trap {
        let dir = TempDir::new().expect("tempdir");
        for tool in [
            "claude",
            "systemctl",
            "systemd-run",
            "bwrap",
            "curl",
            "wget",
            "ssh",
        ] {
            let path = dir.path().join(tool);
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\necho \"$0 $*\" >> '{}/HIT'\nexit 99\n",
                    dir.path().display()
                ),
            )
            .expect("write a trap tool");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        Trap { dir }
    }

    fn hits(&self) -> String {
        fs::read_to_string(self.dir.path().join("HIT")).unwrap_or_default()
    }

    fn script(&self, args: &[&str], envs: &[(&str, &str)]) -> Output {
        self.run_script(&repo().join("scripts/launcher-acceptance.sh"), args, envs)
    }

    fn run_script(&self, script: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
        let path = format!(
            "{}:{}",
            self.dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = Command::new("bash");
        cmd.arg(script)
            .args(args)
            .env("PATH", path)
            .current_dir(repo())
            .stdin(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        cmd.output().expect("run the harness")
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn the_harness_selftest_passes_offline() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let out = trap.script(&["selftest"], &[]);
    assert!(
        out.status.success(),
        "selftest failed ({}):\n{}",
        out.status,
        text(&out)
    );
    assert!(text(&out).contains("launcher-acceptance selftest OK"));
    assert_eq!(
        trap.hits(),
        "",
        "the selftest reached claude, systemd or the network"
    );
}

/// `check` rederives the recorded verdict of every committed case from its evidence.
#[test]
fn check_gives_the_recorded_verdict_of_every_committed_case() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    for (case, code, result) in [
        ("l1", 0, "RESULT PASS"),
        ("l2", 0, "RESULT PASS"),
        ("l3", 0, "RESULT PASS"),
        ("l4", 0, "RESULT PASS"),
        ("l5", 0, "RESULT PASS"),
        ("l7", 0, "RESULT PASS"),
        ("l8", 0, "RESULT PASS"),
        ("d33", 0, "RESULT PASS"),
    ] {
        let out = trap.script(&["check", case], &[]);
        assert_eq!(out.status.code(), Some(code), "{case}: {}", text(&out));
        assert!(text(&out).contains(result), "{case}: {}", text(&out));
    }
    assert_eq!(
        trap.hits(),
        "",
        "check reached claude, systemd or the network"
    );
}

/// A paid case is not run over the evidence committed for it.
#[test]
fn the_committed_evidence_is_never_spent_over() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let out = trap.script(&["run", "l1"], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("already holds evidence"),
        "{}",
        text(&out)
    );
    assert_eq!(trap.hits(), "");
}

/// The evidence is found where it stands now and where a milestone archive puts it,
/// and a missing folder is an error rather than an empty result.
#[test]
fn the_evidence_is_found_before_and_after_a_milestone_archive() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let tree = TempDir::new().expect("tempdir");
    common::copy_tree(&repo().join("scripts"), &tree.path().join("scripts"));
    let trap = Trap::new();
    let script = tree.path().join("scripts/launcher-acceptance.sh");
    let check = || trap.run_script(&script, &["check", "l2"], &[]);
    let out = check();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(PHASE),
        "stderr does not name the folder: {}",
        text(&out)
    );

    let evidence = acceptance_dir().join("l2");
    let archived = tree
        .path()
        .join(".planning/milestones/vX-phases")
        .join(PHASE);
    common::copy_tree(&evidence, &archived.join("acceptance/l2"));
    let out = check();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(text(&out).contains("RESULT PASS"), "{}", text(&out));

    // The current folder wins: with an empty one there, the archived evidence is not read.
    let current = tree.path().join(".planning/phases").join(PHASE);
    fs::create_dir_all(&current).expect("create the current phase folder");
    let out = check();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("missing LOG.md"), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn run_d33_is_refused_with_exit_9_until_the_rubric_is_preregistered() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    let out = trap.script(
        &["run", "d33"],
        &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(9), "{}", text(&out));
    assert!(text(&out).contains("not pre-registered"));
    assert_eq!(trap.hits(), "");
}

#[test]
fn a_campaign_ceiling_above_twenty_is_refused_before_anything_else() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    let out = trap.script(
        &["run", "l1"],
        &[
            ("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8")),
            ("CAMPAIGN_CEILING_USD", "25"),
        ],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn a_launch_that_could_pass_the_ceiling_is_refused_with_exit_8() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    fs::write(
        acc.path().join("campaign.txt"),
        "2026-10-19T00:00:00Z d33 1 19.9000 budget-charged\n",
    )
    .expect("write a ledger");
    let out = trap.script(
        &["run", "l1"],
        &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(8), "{}", text(&out));
    assert_eq!(trap.hits(), "");
}

#[test]
fn existing_evidence_is_never_spent_over_without_rerun() {
    if let Some(reason) = skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let trap = Trap::new();
    let acc = TempDir::new().expect("tempdir");
    fs::create_dir_all(acc.path().join("l2")).expect("mkdir");
    fs::write(acc.path().join("l2/verdict.txt"), "RESULT PASS\n").expect("write");
    let out = trap.script(
        &["run", "l2"],
        &[("ACCEPTANCE_DIR", acc.path().to_str().expect("utf8"))],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("RERUN=1"));
    assert_eq!(trap.hits(), "");
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push(path.clone());
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// T-28-27: the committed evidence is derived files only.
#[test]
fn the_committed_acceptance_tree_holds_no_stream_config_or_token() {
    if let Some(reason) = planning_skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let root = acceptance_dir();
    let mut all = Vec::new();
    walk(&root, &mut all);
    assert!(
        all.iter().any(|p| p.is_file()),
        "{} holds no file, so nothing was checked",
        root.display()
    );
    for path in &all {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        assert!(
            !name.ends_with(".jsonl") && name != "claude-config",
            "{} must not be committed evidence",
            path.display()
        );
        if path.is_file() {
            let body = fs::read_to_string(path).unwrap_or_default();
            for needle in ["sk-ant", "oat01", "accessToken", "refreshToken"] {
                assert!(
                    !body.contains(needle),
                    "{} holds the secret-shaped text {needle:?}",
                    path.display()
                );
            }
        }
    }
}

/// T-28-25: the committed ledger never sums past the $20 phase ceiling.
#[test]
fn the_committed_campaign_ledger_stays_within_the_phase_ceiling() {
    if let Some(reason) = planning_skip_reason() {
        println!("SKIP: {reason}");
        return;
    }
    let ledger = acceptance_dir().join("campaign.txt");
    let body = fs::read_to_string(&ledger).expect("acceptance/campaign.txt exists");
    let mut sum = 0.0_f64;
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        assert!(fields.len() >= 5, "malformed ledger line: {line}");
        sum += fields[3]
            .parse::<f64>()
            .unwrap_or_else(|_| panic!("USD column is not a number: {line}"));
    }
    assert!(
        sum <= 20.0,
        "the campaign ledger sums to {sum}, past the $20 ceiling"
    );
}

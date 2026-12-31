//! [`detect`] probes the host; [`decide`] picks the [`Posture`] or refuses. A `which` is not a
//! probe (a blocked `bwrap` is on `PATH` but cannot create a namespace), so each tool must actually
//! run, within a budget.

use std::ffi::OsString;
use std::time::Duration;

use super::process::{run_bounded, try_run_bounded_with_stderr_env};
use super::LauncherError;
use crate::bounded_output::BoundedFailure;

/// The first with the hook `onFailure` field the gate relies on.
pub const MIN_CLAUDE_VERSION: (u32, u32, u32) = (2, 1, 295);

/// The first with `--overlay-src` / `--tmp-overlay`.
pub const BWRAP_OVERLAY_MIN: (u32, u32, u32) = (0, 11, 0);

const PROBE_BUDGET: Duration = Duration::from_secs(5);

/// Longer than the other probes: a cold start on a busy machine needs it, and without an answer
/// nothing launches.
pub(crate) const CLAUDE_BUDGET: Duration = Duration::from_secs(20);

/// Worst case of [`detect`]: every probe, one after another.
pub(crate) const DETECT_BUDGET: Duration =
    PROBE_BUDGET.saturating_mul(5).saturating_add(CLAUDE_BUDGET);

/// The names [`HostCaps::missing`] uses.
pub const MISSING_BWRAP: &str = "bwrap";
pub const MISSING_SYSTEMD_RUN: &str = "systemd-run";
pub const MISSING_USER_MANAGER: &str = "user-systemd";

// Defined in the ungated `launcher` root so the TUI, which also builds on Windows, can use it.
pub use super::{
    ABSENT_EGRESS_PROXY, ABSENT_HOME_ALLOWLIST, ABSENT_MANAGED_SETTINGS, ABSENT_NET_ISOLATION,
    ABSENT_PLANTED_FILE_RO, ABSENT_REGISTRY_OVERLAY, ABSENT_RUN_TMPFS, ABSENT_TOKEN_INJECTION,
    PROTECTIONS,
};

/// Off Linux nothing is probed and every sandbox piece is missing (a `bwrap` shim could be on
/// `PATH`), so [`Posture::BwrapScope`] is unreachable. A const, so both arms compile on Linux.
pub const SANDBOX_SUPPORTED: bool = cfg!(target_os = "linux");

/// In probe order.
pub fn off_platform_missing() -> Vec<String> {
    vec![
        MISSING_BWRAP.to_owned(),
        MISSING_SYSTEMD_RUN.to_owned(),
        MISSING_USER_MANAGER.to_owned(),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCaps {
    /// The sandbox pieces that do not work, in probe order.
    pub missing: Vec<String>,
    pub claude_version: Option<(u32, u32, u32)>,
    /// Why there is no `claude_version`, for the refusal.
    pub claude_problem: Option<String>,
    /// Needs [`BWRAP_OVERLAY_MIN`] and a working dry probe; `false` off-platform or without
    /// `bwrap`.
    pub overlay: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Posture {
    /// `systemd-run --user --scope` around `bwrap` (the default).
    BwrapScope,
    /// `--unsandboxed`: a supervised process group, no `bwrap` or scope.
    Degraded { missing: Vec<String> },
}

impl Posture {
    /// Recorded as `sandbox:` in state.json and the frontmatter, and as the launcher connection's
    /// mode.
    pub fn as_str(&self) -> &'static str {
        match self {
            Posture::BwrapScope => "bwrap-scope",
            Posture::Degraded { .. } => "degraded",
        }
    }

    /// Empty unless degraded.
    pub fn missing(&self) -> &[String] {
        match self {
            Posture::BwrapScope => &[],
            Posture::Degraded { missing } => missing,
        }
    }
}

/// First trimmed line `running` or `degraded`. The exit code is deliberately ignored: `degraded`
/// exits 1.
pub fn parse_user_manager(stdout: &str) -> bool {
    matches!(
        stdout.lines().next().map(str::trim),
        Some("running" | "degraded")
    )
}

/// The first `N.N.N` (`2.1.303 (Claude Code)`).
pub fn parse_claude_version(stdout: &str) -> Option<(u32, u32, u32)> {
    first_dotted_triple(stdout)
}

/// The first `N.N.N` (`bubblewrap 0.11.1`).
pub fn parse_bwrap_version(stdout: &str) -> Option<(u32, u32, u32)> {
    first_dotted_triple(stdout)
}

fn first_dotted_triple(stdout: &str) -> Option<(u32, u32, u32)> {
    stdout.split_whitespace().find_map(|word| {
        let mut parts = word.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        parts.next().is_none().then_some((major, minor, patch))
    })
}

fn run_probe(program: &str, args: &[&str]) -> Option<(bool, String)> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    run_bounded(program, &args, None, &[], PROBE_BUDGET).map(|out| {
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    })
}

/// Carries the namespaces the profile unshares, so a host that forbids them refuses the launch up
/// front.
const BWRAP_PROBE_ARGS: [&str; 11] = [
    "--unshare-pid",
    "--unshare-net",
    "--unshare-ipc",
    "--unshare-uts",
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--",
    "true",
];

/// The same two overlay options the profile uses, on a directory every host has.
const BWRAP_OVERLAY_PROBE_ARGS: [&str; 10] = [
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--overlay-src",
    "/usr",
    "--tmp-overlay",
    "/usr",
    "--",
];

fn probe_overlay() -> bool {
    let version_ok = run_probe("bwrap", &["--version"])
        .filter(|(ok, _)| *ok)
        .and_then(|(_, stdout)| parse_bwrap_version(&stdout))
        .is_some_and(|found| found >= BWRAP_OVERLAY_MIN);
    if !version_ok {
        return false;
    }
    let mut args: Vec<&str> = BWRAP_OVERLAY_PROBE_ARGS.to_vec();
    args.push("true");
    run_probe("bwrap", &args).is_some_and(|(ok, _)| ok)
}

pub(crate) fn bwrap_works() -> bool {
    SANDBOX_SUPPORTED && run_probe("bwrap", &BWRAP_PROBE_ARGS).is_some_and(|(ok, _)| ok)
}

fn probe_sandbox_pieces() -> (Vec<String>, bool) {
    let mut missing = Vec::new();
    let bwrap_runs = bwrap_works();
    if !bwrap_runs {
        missing.push(MISSING_BWRAP.to_owned());
    }
    let overlay = bwrap_runs && probe_overlay();
    if !run_probe("systemd-run", &["--version"]).is_some_and(|(ok, _)| ok) {
        missing.push(MISSING_SYSTEMD_RUN.to_owned());
    }
    let manager_usable = run_probe("systemctl", &["--user", "is-system-running"])
        .is_some_and(|(_, stdout)| parse_user_manager(&stdout));
    if !manager_usable {
        missing.push(MISSING_USER_MANAGER.to_owned());
    }
    (missing, overlay)
}

/// The version in the answer to `claude --version` (its success and stdout), or why
/// there is none.
fn claude_answer(
    answer: Result<(bool, String), BoundedFailure>,
) -> Result<(u32, u32, u32), String> {
    match answer {
        Ok((true, stdout)) => parse_claude_version(&stdout)
            .ok_or_else(|| "`claude --version` gave no readable version".to_owned()),
        Ok((false, _)) => Err("`claude --version` exited with an error".to_owned()),
        Err(BoundedFailure::Spawn(std::io::ErrorKind::NotFound)) => {
            Err("`claude` was not found on PATH".to_owned())
        }
        Err(BoundedFailure::Spawn(kind)) => Err(format!("`claude` could not be started ({kind})")),
        Err(BoundedFailure::TimedOut) => Err(format!(
            "`claude --version` did not answer within {} s",
            CLAUDE_BUDGET.as_secs()
        )),
        Err(BoundedFailure::Io(kind) | BoundedFailure::Sink(kind)) => {
            Err(format!("`claude --version` could not be read ({kind})"))
        }
    }
}

fn probe_claude() -> Result<(u32, u32, u32), String> {
    claude_answer(
        try_run_bounded_with_stderr_env(
            "claude",
            &["--version".into()],
            None,
            &[],
            &[],
            CLAUDE_BUDGET,
        )
        .map(|(out, _)| {
            (
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            )
        }),
    )
}

/// Writes nothing. Off Linux only `claude --version` runs.
pub fn detect() -> HostCaps {
    let (missing, overlay) = if SANDBOX_SUPPORTED {
        probe_sandbox_pieces()
    } else {
        (off_platform_missing(), false)
    };
    let claude = probe_claude();
    HostCaps {
        missing,
        claude_version: claude.as_ref().ok().copied(),
        claude_problem: claude.err(),
        overlay,
    }
}

/// From the posture and the MEASURED `overlay`, never an assumed default. Degraded lacks all;
/// bwrap-scope only `registry-overlay`, when `overlay` is false. Kept apart from `sandbox_missing`,
/// the causes.
pub fn protections_absent(posture: &Posture, overlay: bool) -> Vec<&'static str> {
    match posture {
        Posture::Degraded { .. } => PROTECTIONS.to_vec(),
        Posture::BwrapScope => PROTECTIONS
            .iter()
            .copied()
            .filter(|word| *word == ABSENT_REGISTRY_OVERLAY && !overlay)
            .collect(),
    }
}

fn version_text((major, minor, patch): (u32, u32, u32)) -> String {
    format!("{major}.{minor}.{patch}")
}

/// Refuses a bad `claude` in both modes, and anything missing unless `--unsandboxed`, the only way
/// to a degraded run (no default or fallback).
pub fn decide(caps: &HostCaps, unsandboxed: bool) -> Result<Posture, LauncherError> {
    let minimum = version_text(MIN_CLAUDE_VERSION);
    match caps.claude_version {
        None => {
            return Err(LauncherError::ClaudeVersion {
                detail: format!(
                    "{}; Claude Code {minimum} or newer is required (the hook `onFailure` field)",
                    caps.claude_problem
                        .as_deref()
                        .unwrap_or("`claude --version` gave no readable version")
                ),
            })
        }
        Some(found) if found < MIN_CLAUDE_VERSION => {
            return Err(LauncherError::ClaudeVersion {
                detail: format!(
                    "Claude Code {} is older than {minimum}, the first version with the hook \
                     `onFailure` field the gate relies on",
                    version_text(found)
                ),
            })
        }
        Some(_) => {}
    }
    if unsandboxed {
        return Ok(Posture::Degraded {
            missing: caps.missing.clone(),
        });
    }
    if caps.missing.is_empty() {
        Ok(Posture::BwrapScope)
    } else {
        Err(LauncherError::SandboxUnavailable {
            missing: caps.missing.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_and_degraded_are_usable_user_managers() {
        assert!(parse_user_manager("running\n"));
        assert!(parse_user_manager("degraded\n"));
        assert!(parse_user_manager("  degraded  \nextra"));
    }

    #[test]
    fn anything_else_is_not_a_usable_user_manager() {
        for stdout in [
            "offline\n",
            "starting\n",
            "stopping\n",
            "maintenance\n",
            "",
            "\n",
            "Failed to connect to bus: No medium found\n",
            "not running\n",
        ] {
            assert!(!parse_user_manager(stdout), "{stdout:?}");
        }
    }

    #[test]
    fn claude_versions_parse_from_the_first_dotted_triple() {
        assert_eq!(
            parse_claude_version("2.1.303 (Claude Code)\n"),
            Some((2, 1, 303))
        );
        assert_eq!(parse_claude_version("2.1.294"), Some((2, 1, 294)));
        assert_eq!(parse_claude_version("claude 10.20.30"), Some((10, 20, 30)));
        for garbage in ["garbage", "", "2.1", "2.1.x", "1.2.3.4", "v2.1.303"] {
            assert_eq!(parse_claude_version(garbage), None, "{garbage:?}");
        }
    }

    #[test]
    fn the_minimum_is_the_on_failure_version() {
        assert_eq!(MIN_CLAUDE_VERSION, (2, 1, 295));
        assert!((2, 1, 294) < MIN_CLAUDE_VERSION);
        assert!((2, 1, 295) >= MIN_CLAUDE_VERSION);
        assert!((2, 2, 0) >= MIN_CLAUDE_VERSION);
        assert!((3, 0, 0) >= MIN_CLAUDE_VERSION);
    }

    fn caps(missing: &[&str], claude: Option<(u32, u32, u32)>) -> HostCaps {
        HostCaps {
            missing: missing.iter().map(|m| (*m).to_owned()).collect(),
            claude_version: claude,
            claude_problem: None,
            overlay: missing.is_empty(),
        }
    }

    #[test]
    fn a_complete_host_is_sandboxed_and_the_flag_still_degrades_it() {
        let host = caps(&[], Some((2, 1, 303)));
        assert_eq!(decide(&host, false), Ok(Posture::BwrapScope));
        assert_eq!(
            decide(&host, true),
            Ok(Posture::Degraded { missing: vec![] })
        );
    }

    #[test]
    fn a_missing_piece_refuses_without_the_flag_and_degrades_with_it() {
        let host = caps(&["bwrap", "user-systemd"], Some((2, 1, 303)));
        let refusal = decide(&host, false).unwrap_err();
        assert_eq!(
            refusal,
            LauncherError::SandboxUnavailable {
                missing: vec!["bwrap".to_owned(), "user-systemd".to_owned()]
            }
        );
        let text = refusal.to_string();
        assert!(text.contains("bwrap, user-systemd"), "{text}");
        assert!(text.contains("--unsandboxed"), "{text}");
        assert_eq!(refusal.exit_code(), 1);
        let degraded = decide(&host, true).unwrap();
        assert_eq!(degraded.as_str(), "degraded");
        assert_eq!(degraded.missing(), ["bwrap", "user-systemd"]);
    }

    #[test]
    fn an_old_or_unreadable_claude_is_refused_in_both_modes() {
        for claude in [Some((2, 1, 294)), Some((1, 9, 999)), None] {
            for unsandboxed in [false, true] {
                let error = decide(&caps(&[], claude), unsandboxed).unwrap_err();
                assert!(
                    matches!(error, LauncherError::ClaudeVersion { .. }),
                    "{claude:?} {unsandboxed}: {error}"
                );
                assert!(error.to_string().contains("2.1.295"), "{error}");
                assert_eq!(error.exit_code(), 1);
            }
        }
    }

    #[test]
    fn the_refusal_names_why_claude_gave_no_version() {
        use std::io::ErrorKind;
        for (answer, why) in [
            (
                Err(BoundedFailure::Spawn(ErrorKind::NotFound)),
                "`claude` was not found on PATH",
            ),
            (
                Err(BoundedFailure::Spawn(ErrorKind::PermissionDenied)),
                "could not be started",
            ),
            (Err(BoundedFailure::TimedOut), "did not answer within 20 s"),
            (Ok((false, String::new())), "exited with an error"),
            (Ok((true, "garbage".to_owned())), "no readable version"),
        ] {
            let problem = claude_answer(answer).unwrap_err();
            let host = HostCaps {
                claude_problem: Some(problem),
                ..caps(&[], None)
            };
            for unsandboxed in [false, true] {
                let text = decide(&host, unsandboxed).unwrap_err().to_string();
                assert!(text.contains(why), "{why}: {text}");
                assert!(text.contains("2.1.295"), "{text}");
            }
        }
        assert_eq!(
            claude_answer(Ok((true, "2.1.303 (Claude Code)".to_owned()))),
            Ok((2, 1, 303))
        );
    }

    #[test]
    fn the_version_refusal_wins_over_the_sandbox_refusal() {
        let error = decide(&caps(&["bwrap"], Some((2, 1, 200))), false).unwrap_err();
        assert!(
            matches!(error, LauncherError::ClaudeVersion { .. }),
            "{error}"
        );
    }

    #[test]
    fn the_sandbox_is_supported_on_linux_only() {
        assert_eq!(SANDBOX_SUPPORTED, cfg!(target_os = "linux"));
    }

    #[test]
    fn off_platform_the_sandbox_is_refused_by_default_naming_bwrap_and_systemd_run() {
        let host = HostCaps {
            missing: off_platform_missing(),
            claude_version: Some(MIN_CLAUDE_VERSION),
            claude_problem: None,
            overlay: false,
        };
        let refusal = decide(&host, false).unwrap_err();
        let LauncherError::SandboxUnavailable { missing } = &refusal else {
            panic!("expected SandboxUnavailable, got {refusal}");
        };
        assert!(missing.iter().any(|m| m == "bwrap"), "{missing:?}");
        assert!(missing.iter().any(|m| m == "systemd-run"), "{missing:?}");
    }

    #[test]
    fn off_platform_the_flag_runs_the_degraded_posture() {
        let host = HostCaps {
            missing: off_platform_missing(),
            claude_version: Some(MIN_CLAUDE_VERSION),
            claude_problem: None,
            overlay: false,
        };
        let posture = decide(&host, true).unwrap();
        assert!(matches!(posture, Posture::Degraded { .. }), "{posture:?}");
        assert_eq!(posture.as_str(), "degraded");
    }

    #[test]
    fn the_off_platform_list_is_the_three_pieces_in_probe_order() {
        assert_eq!(
            off_platform_missing(),
            [MISSING_BWRAP, MISSING_SYSTEMD_RUN, MISSING_USER_MANAGER]
        );
    }

    #[test]
    fn bwrap_versions_parse_from_the_first_dotted_triple() {
        assert_eq!(parse_bwrap_version("bubblewrap 0.11.1\n"), Some((0, 11, 1)));
        assert_eq!(parse_bwrap_version("bubblewrap 0.9.0"), Some((0, 9, 0)));
        for garbage in ["", "bubblewrap", "bubblewrap 0.9", "bubblewrap x.y.z"] {
            assert_eq!(parse_bwrap_version(garbage), None, "{garbage:?}");
        }
        assert!((0, 9, 0) < BWRAP_OVERLAY_MIN);
        assert!((0, 10, 0) < BWRAP_OVERLAY_MIN);
        assert!((0, 11, 0) >= BWRAP_OVERLAY_MIN);
    }

    #[test]
    fn the_bwrap_probe_unshares_the_namespaces_the_profile_does() {
        for ns in ["pid", "net", "ipc", "uts"] {
            let flag = format!("--unshare-{ns}");
            assert!(BWRAP_PROBE_ARGS.contains(&flag.as_str()), "{flag}");
        }
        assert_eq!(BWRAP_PROBE_ARGS.last(), Some(&"true"));
    }

    #[test]
    fn a_bwrap_scope_run_lacks_only_the_registry_overlay_and_only_without_overlay() {
        assert!(protections_absent(&Posture::BwrapScope, true).is_empty());
        assert_eq!(
            protections_absent(&Posture::BwrapScope, false),
            ["registry-overlay"]
        );
        assert!(!protections_absent(&Posture::BwrapScope, false).contains(&"managed-settings"));
    }

    #[test]
    fn a_degraded_run_lacks_all_eight_in_vocabulary_order() {
        let degraded = Posture::Degraded {
            missing: vec!["bwrap".to_owned()],
        };
        for overlay in [true, false] {
            assert_eq!(
                protections_absent(&degraded, overlay),
                [
                    "net-isolation",
                    "egress-proxy",
                    "token-injection",
                    "home-allowlist",
                    "run-tmpfs",
                    "planted-file-ro",
                    "managed-settings",
                    "registry-overlay"
                ]
            );
        }
    }

    #[test]
    fn every_posture_accounts_for_every_protection() {
        let postures = [
            Posture::BwrapScope,
            Posture::Degraded { missing: vec![] },
            Posture::Degraded {
                missing: vec!["bwrap".to_owned(), "systemd-run".to_owned()],
            },
        ];
        for posture in &postures {
            for overlay in [true, false] {
                let absent = protections_absent(posture, overlay);
                // Each absent word is a known protection, listed once, in order.
                let positions: Vec<usize> = absent
                    .iter()
                    .map(|w| PROTECTIONS.iter().position(|p| p == w).expect("known word"))
                    .collect();
                assert!(
                    positions.windows(2).all(|p| p[0] < p[1]),
                    "{posture:?}/{overlay}: {absent:?}"
                );
                // Every protection is either absent or provided by the posture.
                let provided: Vec<&str> = PROTECTIONS
                    .iter()
                    .copied()
                    .filter(|p| !absent.contains(p))
                    .collect();
                assert_eq!(provided.len() + absent.len(), PROTECTIONS.len());
                if matches!(posture, Posture::BwrapScope) {
                    // A contained run provides all but (maybe) the overlay.
                    assert!(provided.contains(&"net-isolation"));
                    assert!(provided.contains(&"managed-settings"));
                } else {
                    assert!(provided.is_empty(), "{provided:?}");
                }
            }
        }
    }

    #[test]
    fn postures_record_the_words_the_frontmatter_carries() {
        assert_eq!(Posture::BwrapScope.as_str(), "bwrap-scope");
        assert!(Posture::BwrapScope.missing().is_empty());
    }
}

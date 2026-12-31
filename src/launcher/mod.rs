//! The sandboxed driver launcher: one headless `claude -p` in `bwrap` under `systemd-run --user
//! --scope`, owned by a host process that keeps what the model must not have.
//! Synchronous (never call it from an `async fn`). Every process starts through [`process`]. No pid
//! file: the run lock is the launcher's identity, taken first and released last. No sandbox, no run
//! without `--unsandboxed`.

pub mod home;
pub mod host_dirs;
pub mod prompt;
pub mod sandbox;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod auth;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod bridge;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod config_dir;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod egress;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod gate;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod host;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod outcome;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod process;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod push;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod run;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod scope;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod stop;

/// Each names an effect of the sandbox profile, not a host tool (`sandbox_missing` names those).
pub const ABSENT_NET_ISOLATION: &str = "net-isolation";
pub const ABSENT_EGRESS_PROXY: &str = "egress-proxy";
pub const ABSENT_TOKEN_INJECTION: &str = "token-injection";
pub const ABSENT_HOME_ALLOWLIST: &str = "home-allowlist";
pub const ABSENT_RUN_TMPFS: &str = "run-tmpfs";
pub const ABSENT_PLANTED_FILE_RO: &str = "planted-file-ro";
pub const ABSENT_MANAGED_SETTINGS: &str = "managed-settings";
pub const ABSENT_REGISTRY_OVERLAY: &str = "registry-overlay";

/// In the order `host::protections_absent` returns them.
pub const PROTECTIONS: [&str; 8] = [
    ABSENT_NET_ISOLATION,
    ABSENT_EGRESS_PROXY,
    ABSENT_TOKEN_INJECTION,
    ABSENT_HOME_ALLOWLIST,
    ABSENT_RUN_TMPFS,
    ABSENT_PLANTED_FILE_RO,
    ABSENT_MANAGED_SETTINGS,
    ABSENT_REGISTRY_OVERLAY,
];

/// A cap a run can have used up before a launch starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpentCap {
    /// The dispatches the gate has allowed.
    Dispatches,
    /// The active wall-clock minutes.
    Minutes,
}

impl SpentCap {
    /// The `driver launch` flag that raises the cap.
    pub fn flag(self) -> &'static str {
        match self {
            SpentCap::Dispatches => "--cap-dispatches",
            SpentCap::Minutes => "--cap-minutes",
        }
    }
}

/// Why a launch did not run or could not continue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherError {
    /// Bad run id or directory, or the project's git directory lies outside it, unusable to a
    /// sandboxed driver.
    InvalidRun {
        detail: String,
    },
    /// Another live launcher or `driverctl serve` holds the run lock.
    Locked {
        detail: String,
    },
    /// No usable OAuth token.
    Auth {
        detail: String,
    },
    Spawn {
        detail: String,
    },
    Io {
        detail: String,
    },
    Store {
        detail: String,
    },
    /// The launcher needs Linux or macOS (`flock`, `renameat2`, `bwrap`, `systemd-run`).
    UnsupportedPlatform,
    /// The detached launcher exited before holding the run lock. `code` is its exit code (`3`:
    /// already launched), `detail` its `launcher.log` text.
    DaemonExited {
        code: i32,
        detail: String,
    },
    /// Cannot sandbox and no `--unsandboxed`. `missing`: `bwrap`, `systemd-run`, `user-systemd`.
    SandboxUnavailable {
        missing: Vec<String>,
    },
    /// `claude` absent or older than the hook `onFailure` minimum; refused in both modes.
    ClaudeVersion {
        detail: String,
    },
    /// Nothing was written or started. `detail` leaves out how to raise the cap, since that depends
    /// on the caller; the command-line text adds the flag.
    CapExhausted {
        cap: SpentCap,
        detail: String,
    },
    /// Launch preflight failed (unfollowable plan, or paused or stopped by the human); nothing
    /// written. Entries are `DIRECTION.md:<line>: <message>`.
    DirectionInvalid {
        problems: Vec<String>,
    },
}

impl LauncherError {
    /// `3` for a held lock, the daemon's own code for [`DaemonExited`](Self::DaemonExited), else
    /// `1`.
    pub fn exit_code(&self) -> i32 {
        match self {
            LauncherError::Locked { .. } => 3,
            LauncherError::DaemonExited { code, .. } => *code,
            _ => 1,
        }
    }
}

impl std::fmt::Display for LauncherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LauncherError::InvalidRun { detail } => write!(f, "invalid run: {detail}"),
            LauncherError::Locked { detail } => write!(f, "run is already launched: {detail}"),
            LauncherError::Auth { detail } => write!(f, "auth: {detail}"),
            LauncherError::Spawn { detail } => write!(f, "could not start a process: {detail}"),
            LauncherError::Io { detail } => write!(f, "I/O failure: {detail}"),
            LauncherError::Store { detail } => write!(f, "run store: {detail}"),
            LauncherError::UnsupportedPlatform => {
                f.write_str("unsupported platform (the launcher needs Linux or macOS)")
            }
            LauncherError::SandboxUnavailable { missing } => write!(
                f,
                "sandbox unavailable: missing {}; rerun with --unsandboxed to launch without \
                 bwrap and a systemd scope (degraded)",
                missing.join(", ")
            ),
            LauncherError::ClaudeVersion { detail } => write!(f, "claude version: {detail}"),
            LauncherError::CapExhausted { cap, detail } => write!(
                f,
                "cap exhausted: {detail}; raise {} to continue it",
                cap.flag()
            ),
            // One `file:line: message` per line with no prefix, so editors can jump to it.
            LauncherError::DirectionInvalid { problems } => f.write_str(&problems.join("\n")),
            LauncherError::DaemonExited { code, detail } => {
                write!(
                    f,
                    "the detached launcher exited with code {code} before it held the run lock"
                )?;
                if !detail.is_empty() {
                    write!(f, ":\n{detail}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for LauncherError {}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl From<crate::driverctl::serve::DriverctlError> for LauncherError {
    fn from(err: crate::driverctl::serve::DriverctlError) -> Self {
        use crate::driverctl::serve::DriverctlError;

        match err {
            DriverctlError::InvalidRunDir { detail } => LauncherError::InvalidRun { detail },
            DriverctlError::Locked { detail } => LauncherError::Locked { detail },
            DriverctlError::SocketPath { detail } => LauncherError::Io {
                detail: format!("socket path: {detail}"),
            },
            DriverctlError::Io { detail } => LauncherError::Io { detail },
            DriverctlError::Store { detail } => LauncherError::Store { detail },
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl From<crate::driverctl::store::StoreError> for LauncherError {
    fn from(err: crate::driverctl::store::StoreError) -> Self {
        LauncherError::Store {
            detail: err.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_lock_exits_3_and_everything_else_exits_1() {
        assert_eq!(
            LauncherError::Locked {
                detail: "x".to_owned()
            }
            .exit_code(),
            3
        );
        for other in [
            LauncherError::InvalidRun {
                detail: "x".to_owned(),
            },
            LauncherError::Auth {
                detail: "x".to_owned(),
            },
            LauncherError::Spawn {
                detail: "x".to_owned(),
            },
            LauncherError::Io {
                detail: "x".to_owned(),
            },
            LauncherError::Store {
                detail: "x".to_owned(),
            },
            LauncherError::UnsupportedPlatform,
            LauncherError::SandboxUnavailable {
                missing: vec!["bwrap".to_owned()],
            },
            LauncherError::ClaudeVersion {
                detail: "x".to_owned(),
            },
            LauncherError::CapExhausted {
                cap: SpentCap::Dispatches,
                detail: "x".to_owned(),
            },
            LauncherError::DirectionInvalid {
                problems: vec!["DIRECTION.md:1: x".to_owned()],
            },
        ] {
            assert_eq!(other.exit_code(), 1, "{other}");
        }
    }

    #[test]
    fn an_invalid_direction_prints_one_problem_per_line_and_nothing_else() {
        let error = LauncherError::DirectionInvalid {
            problems: vec![
                "DIRECTION.md:9: I-01: missing `- done-when:`".to_owned(),
                "DIRECTION.md:14: I-02: missing `- budget:`".to_owned(),
            ],
        };
        assert_eq!(
            error.to_string(),
            "DIRECTION.md:9: I-01: missing `- done-when:`\n\
             DIRECTION.md:14: I-02: missing `- budget:`"
        );
    }

    #[test]
    fn a_used_up_cap_names_the_flag_that_raises_it() {
        for (cap, flag) in [
            (SpentCap::Dispatches, "--cap-dispatches"),
            (SpentCap::Minutes, "--cap-minutes"),
        ] {
            let error = LauncherError::CapExhausted {
                cap,
                detail: "the run has used it all".to_owned(),
            };
            assert_eq!(
                error.to_string(),
                format!("cap exhausted: the run has used it all; raise {flag} to continue it")
            );
        }
    }

    #[test]
    fn a_detached_launcher_that_exited_passes_its_own_code_through() {
        for code in [1, 3, 17] {
            let error = LauncherError::DaemonExited {
                code,
                detail: "boom".to_owned(),
            };
            assert_eq!(error.exit_code(), code);
            assert!(error.to_string().contains("boom"), "{error}");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn driverctl_errors_map_by_variant() {
        use crate::driverctl::serve::DriverctlError;

        let locked = LauncherError::from(DriverctlError::Locked {
            detail: "held".to_owned(),
        });
        assert_eq!(locked.exit_code(), 3);
        assert!(matches!(
            LauncherError::from(DriverctlError::InvalidRunDir {
                detail: "bad".to_owned()
            }),
            LauncherError::InvalidRun { .. }
        ));
        assert!(matches!(
            LauncherError::from(DriverctlError::SocketPath {
                detail: "long".to_owned()
            }),
            LauncherError::Io { .. }
        ));
        assert!(matches!(
            LauncherError::from(DriverctlError::Store {
                detail: "corrupt".to_owned()
            }),
            LauncherError::Store { .. }
        ));
    }
}

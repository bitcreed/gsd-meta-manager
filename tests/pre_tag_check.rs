#![cfg(target_os = "linux")]
//! `scripts/pre-tag-check.sh` on a fake container runtime: how a container run is
//! stopped, what it leaves behind and when it is refused. Nothing here builds an image,
//! starts a container or compiles.
//!
//! Each test runs a copy of the script beside copies of its Dockerfile and release.yml,
//! because the script finds both from its own location.

use std::fs::{self, File};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{kill_process, kill_process_group, Pid, Signal};
use tempfile::TempDir;

const CONTAINER: &str = "gsdmm-pretag-run";

/// Generous, for a loaded machine. The fake container lives longer than this, so a run
/// that waits for it does not pass as a stopped one.
const DEADLINE: Duration = Duration::from_secs(60);

/// Behaves like the docker client in the points the script depends on: it passes signals
/// on and lives as long as the container, the container is not its child's process group,
/// and `kill` fails while there is no container of that name.
///
/// `$FAKE_STATE` holds the call log and the switches of a test.
const FAKE_RUNTIME: &str = r#"#!/usr/bin/env bash
state=$FAKE_STATE
line="$*"
printf '%s\n' "${line//$'\n'/ }" >>"$state/calls"
case "$1 ${2:-}" in
"container inspect")
	[ -e "$state/exists" ] || [ -s "$state/running" ]
	exit
	;;
"volume inspect") exit 1 ;;
rm\ *)
	[ ! -e "$state/unkillable" ] || exit 1
	rm -f "$state/exists"
	exit
	;;
kill\ *)
	[ ! -e "$state/unkillable" ] && [ -s "$state/running" ] || exit 1
	kill -KILL "$(cat "$state/running")"
	exit
	;;
esac
[ "$1" = run ] || exit 0
# Only the gate run works in the repository.
case " $line " in *" -w /work "*) ;; *) exit 0 ;; esac
logs=
for arg in "$@"; do
	case "$arg" in PRE_TAG_LOG_DIR=*) logs=${arg#*=} ;; esac
done
if [ -e "$state/writes-log" ]; then
	[ -n "$logs" ] || exit 1
	echo "test result: FAILED" >"$logs/gate4-test.log"
	exit 1
fi
if [ -e "$state/cut-off" ]; then
	echo created >"$state/exists"
	sleep 120
fi
[ -e "$state/long" ] || exit 0
trap '' INT TERM HUP
[ ! -e "$state/slow-start" ] || sleep 1
setsid sleep 120 &
echo "$!" >"$state/container-pid"
cp "$state/container-pid" "$state/running"
wait "$!"
rm -f "$state/running"
exit 137
"#;

struct Bench {
    dir: TempDir,
}

struct Finished {
    status: ExitStatus,
    /// Standard output and standard error, in order.
    text: String,
}

impl Bench {
    fn new() -> Bench {
        let bench = Bench {
            dir: TempDir::new().expect("tempdir"),
        };
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        for file in [
            "scripts/pre-tag-check.sh",
            "scripts/pre-tag-check.Dockerfile",
            ".github/workflows/release.yml",
        ] {
            let to = bench.path("repo").join(file);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(repo.join(file), to).unwrap();
        }
        for dir in ["bin", "state", "tmp"] {
            fs::create_dir(bench.path(dir)).unwrap();
        }
        bench.tool("fake-runtime", FAKE_RUNTIME);
        bench
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Put an executable on the script's PATH. Another process writes it: a descriptor
    /// open for writing here could leak into a parallel test's fork and fail the exec.
    fn tool(&self, name: &str, body: &str) {
        let source = self.path("tool-source");
        fs::write(&source, body).unwrap();
        let done = Command::new("install")
            .args(["-m", "755"])
            .arg(&source)
            .arg(self.path("bin").join(name))
            .status()
            .expect("install runs");
        assert!(done.success(), "{name} was not installed");
    }

    fn switch(&self, name: &str) {
        File::create(self.path("state").join(name)).unwrap();
    }

    fn state(&self, name: &str) -> String {
        fs::read_to_string(self.path("state").join(name)).unwrap_or_default()
    }

    fn calls(&self) -> Vec<String> {
        self.state("calls").lines().map(String::from).collect()
    }

    fn called(&self, prefix: &str) -> bool {
        self.calls().iter().any(|call| call.starts_with(prefix))
    }

    /// The script in a process group of its own, with the signals a test sends at their
    /// default: bash cannot trap one that its starter ignores, as `nohup` does.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("env");
        command
            .args(["--default-signal=HUP,INT,TERM", "bash"])
            .arg(self.path("repo/scripts/pre-tag-check.sh"))
            .args(args)
            .current_dir(self.path("repo"))
            .stdin(Stdio::null())
            .process_group(0);
        // These tests also run inside the real container, which sets some of these.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("PRE_TAG_") {
                command.env_remove(name);
            }
        }
        let path = std::env::var("PATH").unwrap_or_default();
        command
            .env("PATH", format!("{}:{path}", self.path("bin").display()))
            .env("TMPDIR", self.path("tmp"))
            .env("FAKE_STATE", self.path("state"))
            .env("PRE_TAG_CONTAINER_RUNTIME", "fake-runtime");
        command
    }

    fn start(&self, args: &[&str]) -> Run<'_> {
        let out = File::create(self.path("out")).unwrap();
        let err = out.try_clone().unwrap();
        let child = self
            .command(args)
            .stdout(out)
            .stderr(err)
            .spawn()
            .expect("the script starts");
        Run { bench: self, child }
    }

    fn run(&self, args: &[&str]) -> Finished {
        self.start(args).finish()
    }

    /// The folders of gate logs that are left on the host.
    fn log_folders(&self) -> Vec<PathBuf> {
        fs::read_dir(self.path("tmp"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }

    fn container_is_running(&self) -> bool {
        let pid = self.state("container-pid");
        // A killed process that nobody has collected yet still has its folder.
        !pid.trim().is_empty()
            && fs::read_to_string(format!("/proc/{}/cmdline", pid.trim()))
                .is_ok_and(|cmdline| cmdline.contains("sleep"))
    }
}

/// A started script. Dropping it ends the script and the fake container.
struct Run<'a> {
    bench: &'a Bench,
    child: Child,
}

impl Run<'_> {
    fn pid(&self) -> Pid {
        Pid::from_child(&self.child)
    }

    /// Wait until the state file `name` contains `text`.
    fn wait_for(&mut self, name: &str, text: &str) {
        let end = Instant::now() + DEADLINE;
        while !self.bench.state(name).contains(text) {
            assert!(
                self.child.try_wait().unwrap().is_none() && Instant::now() < end,
                "`{text}` never came into {name}:\n{}",
                fs::read_to_string(self.bench.path("out")).unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn finish(mut self) -> Finished {
        let end = Instant::now() + DEADLINE;
        loop {
            let status = self.child.try_wait().unwrap();
            let text = fs::read_to_string(self.bench.path("out")).unwrap_or_default();
            if let Some(status) = status {
                return Finished { status, text };
            }
            assert!(Instant::now() < end, "the script did not end:\n{text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = kill_process_group(self.pid(), Signal::KILL);
            let _ = self.child.wait();
        }
        if self.bench.container_is_running() {
            let pid = self.bench.state("container-pid").trim().parse().ok();
            if let Some(pid) = pid.and_then(Pid::from_raw) {
                let _ = kill_process(pid, Signal::KILL);
            }
        }
    }
}

#[test]
fn stopping_a_container_run_stops_its_container() {
    // Ctrl-C and a closed terminal reach the whole process group, `kill` only the script.
    let cases = [
        (Signal::INT, true, 130, false),
        (Signal::INT, true, 130, true),
        (Signal::TERM, false, 143, false),
        (Signal::HUP, true, 129, false),
    ];
    for (signal, whole_group, code, before_the_container) in cases {
        let bench = Bench::new();
        bench.switch("long");
        if before_the_container {
            bench.switch("slow-start");
        }
        let mut run = bench.start(&["--container"]);
        if before_the_container {
            run.wait_for("calls", " -w /work ");
        } else {
            run.wait_for("running", "\n");
        }
        if whole_group {
            kill_process_group(run.pid(), signal).unwrap();
        } else {
            kill_process(run.pid(), signal).unwrap();
        }
        let ended = run.finish();

        let context = format!("{signal:?}, {:?}:\n{}", bench.calls(), ended.text);
        assert_eq!(ended.status.code(), Some(code), "{context}");
        assert!(bench.called(&format!("kill {CONTAINER}")), "{context}");
        assert!(!bench.container_is_running(), "{context}");
        assert!(ended.text.contains("CERTIFIED NOTHING"), "{context}");
        assert!(
            !bench
                .calls()
                .iter()
                .any(|c| c.contains("prep-script report")),
            "a stopped run measures nothing: {context}"
        );
        assert_eq!(bench.log_folders(), Vec::<PathBuf>::new(), "{context}");
    }
}

/// `pre-tag-check.sh --container | tee log`: Ctrl-C ends `tee` too, and the next line
/// the script prints meets a closed pipe.
#[test]
fn a_run_whose_output_is_closed_still_stops_its_container() {
    let bench = Bench::new();
    bench.switch("long");
    let child = bench
        .command(&["--container"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    File::create(bench.path("out")).unwrap();
    let mut run = Run {
        bench: &bench,
        child,
    };
    run.wait_for("running", "\n");
    drop(run.child.stdout.take());
    kill_process_group(run.pid(), Signal::INT).unwrap();

    let ended = run.finish();
    assert_eq!(
        ended.status.code(),
        Some(130),
        "{:?}",
        ended.status.signal()
    );
    assert!(!bench.container_is_running(), "{:?}", bench.calls());
}

/// bash forgets a SIGINT that comes while a short command runs and ends normally, unless
/// a trap is set by then.
#[test]
fn a_ctrl_c_just_before_the_container_starts_is_not_lost() {
    let bench = Bench::new();
    bench.tool(
        "mktemp",
        "#!/usr/bin/env bash\ntrap '' INT\nkill -INT 0\nPATH=${PATH#*:} exec mktemp \"$@\"\n",
    );
    let ended = bench.run(&["--container"]);

    let context = format!("{:?}:\n{}", bench.calls(), ended.text);
    assert_eq!(ended.status.code(), Some(130), "{context}");
    assert!(!bench.called("run --rm --name"), "{context}");
    assert_eq!(bench.log_folders(), Vec::<PathBuf>::new(), "{context}");
}

/// A client that ends between creating and starting the container leaves one that no
/// `kill` accepts, and that would refuse the next run.
#[test]
fn a_container_that_never_started_is_removed() {
    let bench = Bench::new();
    bench.switch("cut-off");
    let mut run = bench.start(&["--container"]);
    run.wait_for("exists", "created");
    kill_process_group(run.pid(), Signal::TERM).unwrap();
    let ended = run.finish();

    let context = format!("{:?}:\n{}", bench.calls(), ended.text);
    assert_eq!(ended.status.code(), Some(143), "{context}");
    assert!(!bench.path("state/exists").exists(), "{context}");
    assert!(!ended.text.contains("NOT be stopped"), "{context}");
}

#[test]
fn a_container_that_cannot_be_stopped_is_named() {
    let bench = Bench::new();
    bench.switch("long");
    bench.switch("unkillable");
    let mut run = bench.start(&["--container"]);
    run.wait_for("running", "\n");
    kill_process_group(run.pid(), Signal::INT).unwrap();

    let end = Instant::now() + DEADLINE;
    while run.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the script waits for the container");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(bench.container_is_running(), "the fake refuses every kill");
    let ended = run.finish();
    assert_eq!(ended.status.code(), Some(130), "{}", ended.text);
    let by_hand = format!("fake-runtime rm -f {CONTAINER}");
    assert!(ended.text.contains(&by_hand), "{}", ended.text);
}

#[test]
fn a_container_run_is_refused_while_another_one_is_there() {
    for args in [
        &["--container"][..],
        &["--clean"][..],
        &["--clean", "--container"][..],
    ] {
        let bench = Bench::new();
        bench.switch("exists");
        let ended = bench.run(args);

        let context = format!("{args:?}, {:?}:\n{}", bench.calls(), ended.text);
        assert_eq!(ended.status.code(), Some(1), "{context}");
        let by_hand = format!("fake-runtime rm -f {CONTAINER}");
        assert!(ended.text.contains(&by_hand), "{context}");
        for changing in ["build", "volume", "image", "run", "kill", "rm"] {
            assert!(!bench.called(changing), "{changing}: {context}");
        }
    }
}

#[test]
fn the_gate_logs_of_a_container_run_are_on_the_host() {
    let bench = Bench::new();
    bench.switch("writes-log");
    let ended = bench.run(&["--container"]);

    let context = format!("{:?}:\n{}", bench.calls(), ended.text);
    assert_eq!(ended.status.code(), Some(1), "{context}");
    let folders = bench.log_folders();
    assert_eq!(folders.len(), 1, "{context}");
    let folder = folders[0].display();
    assert!(folders[0].join("gate4-test.log").is_file(), "{context}");
    let printed = format!("gate logs: {folder}");
    assert!(ended.text.contains(&printed), "{context}");

    let calls = bench.calls();
    let gate_run = calls.iter().find(|c| c.contains(" -w /work ")).unwrap();
    assert!(
        gate_run.contains(&format!(" -v {folder}:{folder} ")),
        "{context}"
    );
    assert!(!gate_run.contains("TMPDIR"), "{context}");

    let silent = Bench::new();
    let ended = silent.run(&["--container"]);
    assert_eq!(ended.status.code(), Some(0), "{}", ended.text);
    assert!(ended.text.contains("gate logs: none"), "{}", ended.text);
    assert_eq!(silent.log_folders(), Vec::<PathBuf>::new());
}

#[test]
fn the_stable_toolchain_of_the_image_is_at_most_a_day_old() {
    let bench = Bench::new();
    bench.run(&["--container"]);
    let calls = bench.calls();
    let build = calls.iter().find(|c| c.starts_with("build ")).unwrap();
    let stamp = build
        .split_once("--build-arg RUST_STABLE_STAMP=")
        .and_then(|(_, rest)| rest.split(' ').next())
        .unwrap_or_else(|| panic!("no stamp in: {build}"));
    assert!(
        chrono::NaiveDate::parse_from_str(stamp, "%Y-%m-%d").is_ok(),
        "not a date: {stamp}"
    );

    // A new value rebuilds the RUN that uses it, and every layer after that.
    let dockerfile = fs::read_to_string(bench.path("repo/scripts/pre-tag-check.Dockerfile"));
    let dockerfile = dockerfile.unwrap();
    let mut instructions = vec![String::new()];
    for line in dockerfile.lines().filter(|l| !l.starts_with('#')) {
        instructions.last_mut().unwrap().push_str(line);
        if !line.ends_with('\\') {
            instructions.push(String::new());
        }
    }
    instructions.retain(|instruction| !instruction.is_empty());
    let install = instructions
        .iter()
        .position(|i| i.contains("--default-toolchain stable"))
        .expect("the image installs stable");
    assert_eq!(instructions[install - 1], "ARG RUST_STABLE_STAMP");
    assert!(instructions[install].contains("${RUST_STABLE_STAMP"));
}

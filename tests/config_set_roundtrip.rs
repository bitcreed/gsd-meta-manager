//! The Config tab's project save round trip against gsd-core's own writer
//! (quick 261116-kft, D-08).
//!
//! The product never writes `.planning/config.json` or the global
//! `$GSD_HOME/.gsd/defaults.json`; a project-scope save runs `gsd-tools config-set`
//! / `config-set-model-profile`, a global one `config-save-defaults`. This test plans
//! the calls with the **product's own** planners, runs each call's argv
//! through the real `gsd-tools` exactly as the product does (cwd = the project
//! root, every `ACK_ENV_REMOVE` variable removed), re-reads the file and asks
//! the product's own diff whether the intended config is now on disk. A second
//! test pins the Rust replica of gsd-core's argv value parser (`cli_parse`)
//! against `config-set --dry-run`.
//!
//! **Temp projects only.** Every run operates on a project under a `TempDir`,
//! never on the repository tree or on a registered project, and `GSD_HOME` is
//! pointed at a `TempDir` too.
//!
//! **The oracle is required** (the `owner_open_conformance` policy): with no
//! gsd-core install the tests fail, unless `GSD_META_MANAGER_ALLOW_MISSING_ORACLE`
//! holds a non-blank value. `scripts/pre-tag-check.sh --container` provisions it.

use std::path::{Path, PathBuf};
use std::process::Command;

use gsd_meta_manager::state_reader::config_json::{parse_gsd_config, ApiKeySetting, GsdConfig};
use gsd_meta_manager::state_reader::config_secrets::SECRET_CONFIG_KEYS;
use gsd_meta_manager::state_reader::config_set::{
    cli_parse, json_equal, plan_config_set, plan_save_defaults, ConfigSetCall, RefusalReason,
    SAVE_DEFAULTS,
};
use gsd_meta_manager::state_reader::gsd_install::{install_candidates, InstallRoots};
use gsd_meta_manager::ui::screens::owner_actions::ACK_ENV_REMOVE;
use serde_json::Value;
use tempfile::TempDir;

const ALLOW_MISSING_ORACLE: &str = "GSD_META_MANAGER_ALLOW_MISSING_ORACLE";
const FIXTURE: &str = r#"{"mode":"interactive","commit_docs":true,"phase_naming":"sequential"}"#;

/// A resolved way to run gsd-core's own `gsd-tools`.
struct Oracle {
    program: PathBuf,
    script: Option<PathBuf>,
    home: TempDir,
}

impl Oracle {
    /// The installed `gsd-tools`, or `None` when this environment has none and
    /// says so through [`ALLOW_MISSING_ORACLE`]; a missing oracle otherwise fails
    /// the test (the default is fail-loud).
    fn resolve() -> Option<Self> {
        let found = Self::find();
        if found.is_none() {
            let opt_out = std::env::var(ALLOW_MISSING_ORACLE).unwrap_or_default();
            assert!(
                !opt_out.trim().is_empty(),
                "the gsd-core oracle is not installed, so the config-set round trip cannot run; \
                 install it, or set {ALLOW_MISSING_ORACLE} to accept a run that checked nothing"
            );
            eprintln!("SKIP: no gsd-core oracle, and {ALLOW_MISSING_ORACLE} accepts that");
        }
        found
    }

    fn find() -> Option<Self> {
        let home = tempfile::tempdir().unwrap();
        let node_runs = Command::new("node").arg("--version").output().is_ok();
        for candidate in install_candidates(None, &InstallRoots::from_env()) {
            let script = candidate.gsd_core_dir.join("bin/gsd-tools.cjs");
            if script.is_file() && node_runs {
                return Some(Oracle {
                    program: PathBuf::from("node"),
                    script: Some(script),
                    home,
                });
            }
        }
        if Command::new("gsd-tools").arg("--version").output().is_ok() {
            return Some(Oracle {
                program: PathBuf::from("gsd-tools"),
                script: None,
                home,
            });
        }
        None
    }

    /// Run `args` as the product's save does: cwd = the project root, every
    /// selector variable removed. Returns success and stdout.
    fn run(&self, root: &Path, args: &[String]) -> (bool, String, String) {
        self.run_at_home(root, self.home.path(), args)
    }

    /// [`Oracle::run`] with `home` as the GSD home.
    fn run_at_home(&self, root: &Path, home: &Path, args: &[String]) -> (bool, String, String) {
        let mut command = Command::new(&self.program);
        if let Some(script) = &self.script {
            command.arg(script);
        }
        command.args(args).current_dir(root).env("GSD_HOME", home);
        for name in ACK_ENV_REMOVE {
            command.env_remove(name);
        }
        let output = command.output().expect("the oracle runs");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

fn temp_project() -> (TempDir, PathBuf) {
    temp_project_with(FIXTURE)
}

/// A temp project whose `.planning/config.json` holds `fixture`.
fn temp_project_with(fixture: &str) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join(".planning")).unwrap();
    std::fs::write(root.join(".planning/config.json"), fixture).unwrap();
    (dir, root)
}

fn on_disk(root: &Path) -> GsdConfig {
    parse_gsd_config(&std::fs::read_to_string(root.join(".planning/config.json")).unwrap())
        .expect("the saved file still parses")
}

/// Plan `before -> after`, run every call through the oracle, and assert that
/// the product's own diff sees `after` on disk.
fn apply(oracle: &Oracle, edit: impl FnOnce(&mut GsdConfig)) {
    apply_on(oracle, FIXTURE, edit);
}

/// [`apply`] on a project holding `fixture`. Returns the planned call keys and
/// the saved file as JSON, for the assertions a diff cannot make (a member that
/// must survive, the exact shape on disk).
fn apply_on(
    oracle: &Oracle,
    fixture: &str,
    edit: impl FnOnce(&mut GsdConfig),
) -> (Vec<String>, Value) {
    let (_dir, root) = temp_project_with(fixture);
    let before = on_disk(&root);
    let mut after = before.clone();
    edit(&mut after);
    let plan = plan_config_set(&before, &after).expect("the edit can be sent");
    assert!(!plan.is_empty(), "the edit changes something");
    for call in &plan {
        let (ok, _stdout, stderr) = oracle.run(&root, &call.args());
        assert!(ok, "{call:?} failed: {stderr}");
    }
    let saved = on_disk(&root);
    let left = plan_config_set(&after, &saved).expect("the diff plans");
    assert!(
        left.is_empty(),
        "disk differs from the intended edit: {left:?}"
    );
    let on_disk_json: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(".planning/config.json")).unwrap())
            .unwrap();
    (
        plan.iter().map(|c| c.key().to_owned()).collect(),
        on_disk_json,
    )
}

/// The documented object form of `parallelization` (CONFIGURATION.md:996-1006).
const PARALLELIZATION_OBJECT: &str = r#"{"mode":"interactive","parallelization":{"enabled":true,"plan_level":true,"task_level":false,"skip_checkpoints":true,"max_concurrent_agents":3,"min_plans_for_parallel":2}}"#;

#[test]
fn config_set_saves_every_edit_kind_exactly() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    apply(&oracle, |c| c.commit_docs = Some(false));
    apply(&oracle, |c| c.response_language = Some("Deutsch".into()));
    apply(&oracle, |c| c.commit_docs = None);
    apply(&oracle, |c| {
        c.workflow.get_or_insert_with(Default::default).plan_check = Some(true)
    });
    apply(&oracle, |c| c.context_window = Some(400_000));
    apply(&oracle, |c| c.model_profile = "quality".into());
    apply(&oracle, |c| {
        c.brave_search = Some(ApiKeySetting::Key("sk-test-brave".into()))
    });
    apply(&oracle, |c| {
        c.tavily_search = Some(ApiKeySetting::Key("sk-test-tavily".into()))
    });
    // gsd-core v1.24.0 (quick task 261130-mh5): the two keys that release added.
    apply(&oracle, |c| {
        c.workflow
            .get_or_insert_with(Default::default)
            .advisor_prefilter = Some(true)
    });
    apply(&oracle, |c| {
        c.serply_search = Some(ApiKeySetting::Key("sk-test-serply".into()))
    });
    // gsd-core v1.25.0 (quick task 261212-fpx): the ten keys that release added.
    apply(&oracle, |c| {
        c.git.get_or_insert_with(Default::default).commit_timeout_ms =
            Some(serde_json::Number::from(60_000))
    });
    apply(&oracle, |c| c.webrouter_search = Some(true));
    apply(&oracle, |c| {
        c.autopause.get_or_insert_with(Default::default).enabled = Some(true)
    });
    apply(&oracle, |c| {
        c.autopause
            .get_or_insert_with(Default::default)
            .threshold_used_pct = Some(serde_json::Number::from(80))
    });
    apply(&oracle, |c| {
        c.autopause
            .get_or_insert_with(Default::default)
            .request_interval_minutes = Some(serde_json::Number::from(45))
    });
    apply(&oracle, |c| {
        c.autopause
            .get_or_insert_with(Default::default)
            .pending_ttl_minutes = Some(serde_json::Number::from(45))
    });
    let gate = |value: Option<&'static str>| {
        move |c: &mut GsdConfig| {
            c.workflow
                .get_or_insert_with(Default::default)
                .post_merge_gate = value.map(str::to_owned)
        }
    };
    apply(&oracle, gate(Some("on_merge")));
    let (keys, saved) = apply_on(
        &oracle,
        r#"{"workflow":{"post_merge_gate":"on_merge","research":true}}"#,
        gate(None),
    );
    assert_eq!(keys, ["workflow.post_merge_gate"]);
    assert_eq!(saved["workflow"], serde_json::json!({"research": true}));
    let stored = r#"{"mode":"yolo","keenable_search":"sk-test-old"}"#;
    for setting in [
        Some(ApiKeySetting::Key("sk-test-keenable".into())),
        Some(ApiKeySetting::Flag(true)),
        None,
    ] {
        let expected = serde_json::to_value(&setting).unwrap();
        let (keys, saved) = apply_on(&oracle, stored, |c| c.keenable_search = setting);
        assert_eq!(keys, ["keenable_search"]);
        assert_eq!(
            saved.get("keenable_search").unwrap_or(&Value::Null),
            &expected
        );
    }
    // The cleanup save of an ignored project `*_command` (I-fpx-6): config-set
    // deletes the key and leaves an empty `autopause` section, which the
    // product's diff reads as equal to the edit.
    let (keys, saved) = apply_on(
        &oracle,
        r#"{"mode":"interactive","autopause":{"guard_command":"echo stale"}}"#,
        |c| {
            c.autopause
                .get_or_insert_with(Default::default)
                .guard_command = None
        },
    );
    assert_eq!(keys, vec!["autopause.guard_command".to_string()]);
    assert!(
        saved.pointer("/autopause/guard_command").is_none(),
        "the cleared command is still on disk: {saved}"
    );
    // Quick task 261201-89m: the flat review.* prompt-cap keys.
    apply(&oracle, |c| {
        c.review
            .get_or_insert_with(Default::default)
            .max_prompt_tokens = Some(serde_json::Number::from(120_000))
    });
    apply(&oracle, |c| {
        c.review
            .get_or_insert_with(Default::default)
            .max_prompt_tokens_per_reviewer = Some(serde_json::json!({"claude": 100_000}))
    });
    apply(&oracle, |c| {
        c.review
            .get_or_insert_with(Default::default)
            .default_reviewers = Some(serde_json::json!(["codex", "claude"]))
    });
    apply(&oracle, |c| {
        c.review.get_or_insert_with(Default::default).parallel_lanes = Some(true)
    });
    apply(&oracle, |c| {
        c.review.get_or_insert_with(Default::default).ollama_host =
            Some("http://192.168.1.10:11434".into())
    });
    apply(&oracle, |c| {
        c.review.get_or_insert_with(Default::default).lm_studio_host =
            Some("http://localhost:1235".into())
    });
    apply(&oracle, |c| {
        c.review.get_or_insert_with(Default::default).llama_cpp_host =
            Some("http://localhost:8081".into())
    });
    // Quick task 261201-89m: the refactor block, the injection scanner's
    // blocking switch and the community hooks.
    apply(&oracle, |c| {
        c.refactor
            .get_or_insert_with(Default::default)
            .trigger_enabled = Some(true)
    });
    apply(&oracle, |c| {
        c.refactor
            .get_or_insert_with(Default::default)
            .complexity_threshold = Some(20.into())
    });
    apply(&oracle, |c| {
        c.refactor
            .get_or_insert_with(Default::default)
            .complexity_jump_delta = Some(3.into())
    });
    apply(&oracle, |c| {
        c.refactor
            .get_or_insert_with(Default::default)
            .trigger_strict = Some(true)
    });
    apply(&oracle, |c| {
        c.security
            .get_or_insert_with(Default::default)
            .injection_blocking = Some(true)
    });
    apply(&oracle, |c| {
        c.hooks.get_or_insert_with(Default::default).community = Some(true)
    });
}

/// `gsd-meta-manager config set|unset` in two projects, with the installed gsd-tools.
#[test]
fn the_config_command_sets_and_unsets_through_the_installed_gsd_tools() {
    const KEY: &str = "workflow.auto_prune_state";
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let (_one, one) = temp_project();
    let (_two, two) = temp_project();
    let run = |args: &[&str]| {
        let home = oracle.home.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_gsd-meta-manager"));
        command
            .env("HOME", home)
            .env("GSD_HOME", home)
            .env("CODEX_HOME", home.join("codex"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            // `<Claude home>/gsd-core/bin/gsd-tools.cjs`, or none and then the PATH.
            .env(
                "CLAUDE_CONFIG_DIR",
                oracle
                    .script
                    .as_deref()
                    .and_then(|script| script.ancestors().nth(3))
                    .unwrap_or(&home.join("claude")),
            )
            .arg("--config")
            .arg(home.join("registry.json"))
            .arg("config")
            .args(args)
            .args([&one, &two]);
        let output = command.output().expect("the binary runs");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        stdout
    };
    let stored = |root: &Path| {
        on_disk(root)
            .workflow
            .and_then(|workflow| workflow.auto_prune_state)
    };
    for (args, summary, value) in [
        (
            &["set", KEY, "true"][..],
            "2 changed, 0 already set, 0 failed",
            Some(true),
        ),
        (
            &["set", KEY, "true"],
            "0 changed, 2 already set, 0 failed",
            Some(true),
        ),
        (
            &["unset", KEY],
            "2 changed, 0 already unset, 0 failed",
            None,
        ),
    ] {
        let stdout = run(args);
        assert_eq!(stdout.lines().last(), Some(summary), "{stdout}");
        assert_eq!((stored(&one), stored(&two)), (value, value));
        assert_eq!(on_disk(&one).mode, "interactive");
    }

    for key in ["model_profile", "workflow.research"] {
        for root in [&one, &two] {
            let nulls = r#"{"mode":"yolo","model_profile":null,"workflow":{"research":null}}"#;
            std::fs::write(root.join(".planning/config.json"), nulls).unwrap();
        }
        let stdout = run(&["unset", key]);
        assert_eq!(
            stdout.lines().last(),
            Some("2 changed, 0 already unset, 0 failed"),
            "{stdout}"
        );
        for root in [&one, &two] {
            let saved = std::fs::read_to_string(root.join(".planning/config.json")).unwrap();
            let saved: Value = serde_json::from_str(&saved).unwrap();
            let pointer = format!("/{}", key.replace('.', "/"));
            assert_eq!(saved.pointer(&pointer), None, "{saved}");
            assert_eq!(saved["mode"], "yolo");
        }
    }
}

/// The lanes of `review-lane plan --selected`: the ten first-party prompt-fed
/// ones this build replicates plus `coderabbit`, which has no prompt channel.
const REVIEW_LANES: &str =
    "antigravity,claude,codex,coderabbit,cursor,kimi-code,llama_cpp,lm_studio,ollama,opencode,qwen";

/// Quick task 261201-89m, I-89m-5: the Rust replica of upstream's prompt-cap
/// resolution (`review_lane_window_caps`, `review_effective_global_cap`) agrees
/// with `gsd-tools review-lane plan` on the planner's measured fixtures. If it
/// ever disagrees, fix the replica, never the expectation.
#[test]
fn review_prompt_cap_replica_agrees_with_review_lane_plan() {
    use gsd_meta_manager::state_reader::config_json::{
        review_effective_global_cap, review_lane_window_caps,
    };
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let fixtures = [
        "{}",
        r#"{"review":{"context_window_tokens":{"claude":1000000,"codex":0,"ollama":32768.9,"qwen":-5,"kimi-code":"big"}}}"#,
        r#"{"review":{"max_prompt_tokens":120000}}"#,
        r#"{"max_prompt_tokens":9000,"review":{"max_prompt_tokens":120000}}"#,
        r#"{"review":{"max_prompt_tokens":0}}"#,
    ];
    for fixture in fixtures {
        let (_dir, root) = temp_project_with(fixture);
        let config = on_disk(&root);
        let args: Vec<String> = ["review-lane", "plan", "--selected", REVIEW_LANES]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let (ok, stdout, stderr) = oracle.run(&root, &args);
        assert!(ok, "{fixture}: review-lane plan failed: {stderr}");
        let plan: Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("{fixture}: stdout is not JSON ({e}): {stdout}"));
        let lanes = plan.as_array().expect("a JSON array of lanes");
        assert_eq!(lanes.len(), 11, "{fixture}: {stdout}");
        let global = review_effective_global_cap(&config);
        let caps = review_lane_window_caps(config.review.as_ref());
        for lane in lanes {
            let slug = lane["slug"].as_str().unwrap();
            let source = lane["promptCapSource"].as_str().unwrap();
            let budget = lane["promptBudget"].as_f64();
            if slug == "coderabbit" {
                assert_eq!(source, "none", "{fixture}: coderabbit");
                continue;
            }
            if let Some((g, _)) = &global {
                assert_eq!(source, "global", "{fixture}: {slug}");
                assert_eq!(budget, g.as_f64(), "{fixture}: {slug}");
            } else if let Some((_, cap)) = caps.iter().find(|(s, _)| *s == slug) {
                assert_eq!(source, "context-window", "{fixture}: {slug}");
                assert_eq!(budget, Some(*cap as f64), "{fixture}: {slug}");
            } else {
                assert_eq!(source, "none", "{fixture}: {slug} has no cap here");
            }
        }
    }
}

#[test]
fn a_coercing_value_is_refused_and_nothing_runs() {
    let (_dir, root) = temp_project();
    let before = on_disk(&root);
    let mut after = before.clone();
    after.phase_naming = Some("12".into());
    let refusal = plan_config_set(&before, &after).unwrap_err();
    assert_eq!(refusal.key, "phase_naming");
    assert_eq!(
        refusal.reason,
        RefusalReason::Coerced {
            stored_as: "number"
        }
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".planning/config.json")).unwrap(),
        FIXTURE
    );
}

/// Quick task 261201-89m, T-89m-04: a host value that starts with `-` would be
/// read by `gsd-tools` as a flag, so the plan refuses it before anything runs.
#[test]
fn a_flag_shaped_host_is_refused_and_nothing_runs() {
    let (_dir, root) = temp_project();
    let before = on_disk(&root);
    let mut after = before.clone();
    after
        .review
        .get_or_insert_with(Default::default)
        .ollama_host = Some("--help".into());
    let refusal = plan_config_set(&before, &after).unwrap_err();
    assert_eq!(refusal.key, "review.ollama_host");
    assert_eq!(refusal.reason, RefusalReason::FlagShaped);
    assert_eq!(
        std::fs::read_to_string(root.join(".planning/config.json")).unwrap(),
        FIXTURE
    );
}

/// `response_language` has no per-key validator at gsd-core 1.21.0 (measured),
/// so its `--dry-run` shows the parser alone. If a later install adds one,
/// switch to another free-form key and say why here.
#[test]
fn cli_parse_agrees_with_config_set_dry_run() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let (_dir, root) = temp_project();
    let rows: &[(&str, &str)] = &[
        ("response_language", "true"),
        ("response_language", "false"),
        ("response_language", "null"),
        ("response_language", "TRUE"),
        ("response_language", "0"),
        ("response_language", "12"),
        ("response_language", "007"),
        ("response_language", "1.5"),
        ("response_language", ".5"),
        ("response_language", "1."),
        ("response_language", "+1"),
        ("response_language", "1e3"),
        ("response_language", "1E+3"),
        ("response_language", "1e400"),
        ("response_language", "Infinity"),
        ("response_language", "NaN"),
        ("response_language", "0x10"),
        ("response_language", "1_000"),
        ("response_language", " 12"),
        ("response_language", "12 "),
        ("response_language", "\u{661}\u{662}"),
        ("response_language", "[1,2]"),
        ("response_language", r#"{"a":1}"#),
        ("response_language", "[bad"),
        ("response_language", "{"),
        ("response_language", ""),
        ("response_language", "plain text"),
        ("project_code", "007"),
        ("project_code", "true"),
        ("project_code", "[1]"),
    ];
    let mut non_string = 0;
    for (key, arg) in rows {
        let args: Vec<String> = ["config-set", key, arg, "--dry-run"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let (ok, stdout, stderr) = oracle.run(&root, &args);
        assert!(ok, "{key} {arg:?}: {stderr}");
        let v: Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|_| panic!("{key} {arg:?}: not JSON: {stdout}"));
        let oracle_value = if v.get("would_unset") == Some(&Value::Bool(true)) {
            Value::Null
        } else {
            v.get("value").cloned().unwrap_or(Value::Null)
        };
        let ours = cli_parse(key, arg);
        assert!(
            json_equal(&ours, &oracle_value),
            "{key} {arg:?}: replica {ours} vs gsd-tools {oracle_value}"
        );
        if !ours.is_string() {
            non_string += 1;
        }
    }
    assert!(non_string > 0, "the table must exercise coercion");
    assert_eq!(
        std::fs::read_to_string(root.join(".planning/config.json")).unwrap(),
        FIXTURE,
        "--dry-run writes nothing"
    );
}

/// Quick task 261201-89l, I-89l-3: upstream's `config-set` refuses every
/// `parallelization.<member>` path and stores a boolean written over an object
/// as that boolean (dropping the members), so a shorthand toggle on the object
/// form is one whole-object call. The guard is that `max_concurrent_agents`
/// survives on disk.
#[test]
fn config_set_saves_parallelization_as_one_whole_value() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let (keys, saved) = apply_on(&oracle, PARALLELIZATION_OBJECT, |c| {
        assert!(c.set_parallelization_enabled(Some(false)));
    });
    assert_eq!(keys, vec!["parallelization".to_owned()]);
    assert_eq!(
        saved.pointer("/parallelization/max_concurrent_agents"),
        Some(&Value::from(3)),
        "a member was dropped: {saved}"
    );
    assert_eq!(
        saved.pointer("/parallelization/enabled"),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        saved.pointer("/parallelization/task_level"),
        Some(&Value::Bool(false))
    );

    // The default fixture has no key: the shorthand stays a boolean.
    let (keys, saved) = apply_on(&oracle, FIXTURE, |c| {
        assert!(c.set_parallelization_enabled(Some(false)));
    });
    assert_eq!(keys, vec!["parallelization".to_owned()]);
    assert_eq!(saved.pointer("/parallelization"), Some(&Value::Bool(false)));
}

/// Quick task 261201-89l, I-89l-2 / I-89l-3: member edits go through the same
/// whole-value call; setting one on a boolean converts it losslessly.
#[test]
fn config_set_saves_parallelization_members_through_the_whole_value() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    // (a) a member set on the six-member object.
    let (keys, saved) = apply_on(&oracle, PARALLELIZATION_OBJECT, |c| {
        c.parallelization_block_mut().unwrap().max_concurrent_agents = Some(5);
    });
    assert_eq!(keys, vec!["parallelization".to_owned()]);
    assert_eq!(
        saved.pointer("/parallelization/max_concurrent_agents"),
        Some(&Value::from(5))
    );
    assert_eq!(
        saved.pointer("/parallelization/min_plans_for_parallel"),
        Some(&Value::from(2)),
        "a sibling member was dropped: {saved}"
    );
    assert_eq!(
        saved.pointer("/parallelization/enabled"),
        Some(&Value::Bool(true))
    );

    // (b) clearing one member removes only it.
    let (keys, saved) = apply_on(&oracle, PARALLELIZATION_OBJECT, |c| {
        c.parallelization_block_mut().unwrap().task_level = None;
    });
    assert_eq!(keys, vec!["parallelization".to_owned()]);
    assert_eq!(saved.pointer("/parallelization/task_level"), None);
    assert_eq!(
        saved.pointer("/parallelization/plan_level"),
        Some(&Value::Bool(true))
    );

    // (c) a member on a boolean converts it to `{enabled, member}`.
    let (keys, saved) = apply_on(
        &oracle,
        r#"{"mode":"interactive","parallelization":false}"#,
        |c| c.parallelization_block_mut().unwrap().task_level = Some(true),
    );
    assert_eq!(keys, vec!["parallelization".to_owned()]);
    assert_eq!(
        saved.pointer("/parallelization"),
        Some(&serde_json::json!({"enabled": false, "task_level": true}))
    );
}

/// Every key the Config tab unsets only because gsd-core works without it.
const UNSETTABLE: &str = r#"{"mode":"yolo","granularity":"fine","model_profile":"quality",
"agent_skills":{"gsd-planner":["skills/x"],"gsd-executor":[]},
"git":{"protected_branches":["release"]},
"hooks":{"secret_read_exempt":["fixtures/.env"]},
"planning":{"sub_repos":["api"]},
"review":{"default_reviewers":["codex"],"max_prompt_tokens_per_reviewer":{"claude":1000,"nope":2}},
"workflow":{"code_review_depth_overrides":[{"paths":["src/auth"],"depth":"deep"}],
"security_asvs_level":2,"security_block_on":"low"}}"#;

fn holds_null(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.iter().any(holds_null),
        Value::Object(members) => members.values().any(holds_null),
        _ => false,
    }
}

type Edit = fn(&mut GsdConfig);

/// How the product clears each key of [`UNSETTABLE`].
fn unsetting_edits() -> [(&'static str, Edit); 12] {
    [
        ("mode", |c| c.mode.clear()),
        ("granularity", |c| c.granularity.clear()),
        ("model_profile", |c| c.model_profile.clear()),
        ("agent_skills", |c| c.agent_skills = None),
        ("git.protected_branches", |c| {
            c.git.as_mut().unwrap().protected_branches = None
        }),
        ("hooks.secret_read_exempt", |c| {
            c.hooks.as_mut().unwrap().secret_read_exempt = None
        }),
        ("planning.sub_repos", |c| {
            c.planning.as_mut().unwrap().sub_repos = None
        }),
        ("review.default_reviewers", |c| {
            c.review.as_mut().unwrap().default_reviewers = None
        }),
        ("review.max_prompt_tokens_per_reviewer", |c| {
            c.review.as_mut().unwrap().max_prompt_tokens_per_reviewer = None
        }),
        ("workflow.code_review_depth_overrides", |c| {
            c.workflow.as_mut().unwrap().code_review_depth_overrides = None
        }),
        ("workflow.security_asvs_level", |c| {
            c.workflow.as_mut().unwrap().security_asvs_level = None
        }),
        ("workflow.security_block_on", |c| {
            c.workflow.as_mut().unwrap().security_block_on = None
        }),
    ]
}

/// gsd-core deletes each key: a stored `null` would not read like an absent one.
#[test]
fn config_set_unsets_every_key_gsd_core_works_without() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let before: Value = serde_json::from_str(UNSETTABLE).unwrap();
    for (key, edit) in unsetting_edits() {
        let pointer = format!("/{}", key.replace('.', "/"));
        assert!(
            before.pointer(&pointer).is_some(),
            "{key} is in the fixture"
        );
        let (_, saved) = apply_on(&oracle, UNSETTABLE, edit);
        let left = saved.pointer(&pointer);
        let empty_map = Value::Object(Default::default());
        assert!(
            left.is_none() || (key == "agent_skills" && left == Some(&empty_map)),
            "{key} is still on disk: {saved}"
        );
        assert!(!holds_null(&saved), "{key}: {saved}");
    }
}

/// The Config tab refuses to unset these two in a project because gsd-core does. When this
/// fails, gsd-core accepts one of them: lift its refusal in `config_unset.rs`.
#[test]
fn config_set_still_refuses_to_unset_two_keys() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let fixture = r#"{"sub_repos":["api"],"review":{"reviewer_instances":{"a":{"cli":"codex"}}}}"#;
    for key in ["sub_repos", "review.reviewer_instances"] {
        let (_dir, root) = temp_project_with(fixture);
        let args = ["config-set", key, "null"].map(str::to_owned);
        let (ok, stdout, _stderr) = oracle.run(&root, &args);
        assert!(!ok, "gsd-core now unsets {key}: {stdout}");
    }
}

/// The Config tab offers exactly the values gsd-core stores.
#[test]
fn config_set_refuses_an_unknown_post_merge_gate() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let (_dir, root) = temp_project();
    let args = ["config-set", "workflow.post_merge_gate", "sometimes"].map(str::to_owned);
    let (ok, stdout, stderr) = oracle.run(&root, &args);
    assert!(!ok, "{stdout}");
    assert!(stderr.contains("on_merge"), "{stderr}");
    let left = std::fs::read_to_string(root.join(".planning/config.json")).unwrap();
    assert_eq!(left, FIXTURE);
}

/// What `config unset` asks about a key it does not find and has no field for.
#[test]
fn the_question_about_an_unset_key_is_answered_and_changes_nothing() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let (_dir, root) = temp_project();
    let file = root.join(".planning/config.json");
    let before = std::fs::read(&file).unwrap();
    for (key, known) in [
        ("workflow.reserch", false),
        ("workflow.research", true),
        ("review.models.codex", true),
    ] {
        let question = ConfigSetCall::CheckUnset {
            key: key.to_owned(),
        };
        let (ok, stdout, stderr) = oracle.run(&root, &question.args());
        assert_eq!(ok, known, "{key}: {stdout} {stderr}");
        assert_eq!(
            stderr.contains("Unknown config key"),
            !known,
            "{key}: {stderr}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), before, "{key}");
    }
}

/// Global defaults holding `stored`, changed by `edit` as the product saves it. Returns the
/// file afterwards.
fn save_defaults_on(oracle: &Oracle, stored: &str, edit: impl FnOnce(&mut GsdConfig)) -> Value {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".gsd/defaults.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, stored).unwrap();
    let before = parse_gsd_config(stored).unwrap();
    let mut after = before.clone();
    edit(&mut after);
    let plan = plan_save_defaults(&before, &after).expect("the edit can be sent");
    let [call] = plan.as_slice() else {
        panic!("one call per edit: {plan:?}");
    };
    let (ok, stdout, stderr) = oracle.run_at_home(home.path(), home.path(), &call.args());
    assert!(ok, "{stored}: {stderr}");
    let answer: Value = serde_json::from_str(&stdout).expect("the answer is JSON");
    assert_eq!(answer["saved"], true, "{answer}");
    assert_eq!(answer["skipped"], serde_json::json!([]), "{answer}");
    let created: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(created, [".gsd"], "gsd-tools made something else");
    serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap()
}

/// Each edit reads back as planned, and what it did not touch survives, a key this build
/// does not model included.
#[test]
fn config_save_defaults_saves_every_kind_of_global_edit() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let cases: [(&str, Edit, &str); 11] = [
        (
            r#""commit_docs":true"#,
            |c| c.commit_docs = Some(false),
            r#""commit_docs":false"#,
        ),
        (
            r#""response_language":"de""#,
            |c| c.response_language = Some("12".into()),
            r#""response_language":"12""#,
        ),
        (
            r#""response_language":"de""#,
            |c| c.response_language = Some("--cwd".into()),
            r#""response_language":"--cwd""#,
        ),
        (
            r#""context_window":1"#,
            |c| c.context_window = Some(400_000),
            r#""context_window":400000"#,
        ),
        (
            r#""workflow":{"research":true}"#,
            |c| c.workflow.as_mut().unwrap().post_merge_gate = Some("on_merge".into()),
            r#""workflow":{"research":true,"post_merge_gate":"on_merge"}"#,
        ),
        (
            r#""parallelization":false"#,
            |c| c.parallelization_block_mut().unwrap().task_level = Some(true),
            r#""parallelization":{"enabled":false,"task_level":true}"#,
        ),
        (
            r#""parallelization":{"enabled":true,"plan_level":true}"#,
            |c| assert!(c.set_parallelization_enabled(Some(false))),
            r#""parallelization":{"enabled":false,"plan_level":true}"#,
        ),
        (
            r#""workflow":{"research":true,"verifier":true}"#,
            |c| c.workflow.as_mut().unwrap().research = None,
            r#""workflow":{"verifier":true}"#,
        ),
        (
            r#""workflow":{"research":null,"verifier":true}"#,
            |c| c.explicit_nulls.clear(),
            r#""workflow":{"verifier":true}"#,
        ),
        (
            r#""agent_skills":{"gsd-planner":["skills/x"],"-x":[]}"#,
            |c| c.agent_skills = None,
            "",
        ),
        (
            r#""review":{"parallel_lanes":true,"reviewer_instances":{"a":{"cli":"codex"}}}"#,
            |c| c.review.as_mut().unwrap().reviewer_instances = None,
            r#""review":{"parallel_lanes":true}"#,
        ),
    ];
    for (stored, edit, expected) in cases {
        let with_others = |part: &str| {
            let comma = if part.is_empty() { "" } else { "," };
            format!(r#"{{"brand_new":{{"a":[1,null]}},"mode":"yolo"{comma}{part}}}"#)
        };
        let saved = save_defaults_on(&oracle, &with_others(stored), edit);
        let expected: Value = serde_json::from_str(&with_others(expected)).unwrap();
        assert!(json_equal(&saved, &expected), "{stored}: {saved}");
    }
}

/// The keys gsd-core works without go from the global defaults too.
#[test]
fn config_save_defaults_unsets_every_key_gsd_core_works_without() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    for (key, edit) in unsetting_edits() {
        let saved = save_defaults_on(&oracle, UNSETTABLE, edit);
        let mut expected: Value = serde_json::from_str(UNSETTABLE).unwrap();
        let top = expected.as_object_mut().unwrap();
        let gone = match key.split_once('.') {
            None => top.remove(key),
            Some((section, field)) => {
                let members = top[section].as_object_mut().unwrap();
                let gone = members.remove(field);
                if members.is_empty() {
                    top.remove(section);
                }
                gone
            }
        };
        assert!(gone.is_some(), "{key} is in the fixture");
        assert!(json_equal(&saved, &expected), "{key}: {saved}");
    }
}

/// The row of one spelling wins over a stored other one.
#[test]
fn config_save_defaults_leaves_one_spelling_of_a_setting() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let saved = save_defaults_on(&oracle, r#"{"planning":{"commit_docs":true}}"#, |c| {
        c.commit_docs = Some(false)
    });
    assert_eq!(saved, serde_json::json!({"commit_docs": false}));
}

/// The Config tab keeps these rows read-only in the Global view. When this fails, gsd-core
/// skips other keys than the ones listed here.
#[test]
fn config_save_defaults_skips_exactly_the_search_keys() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    for value in [Value::from("sk-test"), Value::Null] {
        let mut patch: serde_json::Map<String, Value> = SECRET_CONFIG_KEYS
            .iter()
            .map(|key| (key.to_string(), value.clone()))
            .collect();
        patch.insert("mode".into(), "yolo".into());
        let args = [SAVE_DEFAULTS.to_owned(), Value::Object(patch).to_string()];
        let (ok, stdout, stderr) = oracle.run_at_home(home.path(), home.path(), &args);
        assert!(ok, "{stderr}");
        let answer: Value = serde_json::from_str(&stdout).unwrap();
        let mut skipped: Vec<_> = answer["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .map(|key| key.as_str().unwrap())
            .collect();
        skipped.sort_unstable();
        let mut listed = SECRET_CONFIG_KEYS.to_vec();
        listed.sort_unstable();
        assert_eq!(skipped, listed);
        let file = std::fs::read_to_string(home.path().join(".gsd/defaults.json")).unwrap();
        let saved: Value = serde_json::from_str(&file).unwrap();
        assert_eq!(saved, serde_json::json!({"mode": "yolo"}));
    }
}

/// The Config tab forestalls these in the Global view or never sends them, except for
/// `context_profile`, where it shows gsd-core's refusal.
#[test]
fn config_save_defaults_refuses_what_the_sync_record_lists() {
    let Some(oracle) = Oracle::resolve() else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    for patch in [
        r#"{"context_profile":"dev"}"#,
        r#"{"sub_repos":null}"#,
        r#"{"workflow.research":true}"#,
        r#"{"autopause":null}"#,
        r#"{"agent_skills":null}"#,
        r#"{"agent_skills":{"a b":null}}"#,
        r#"{"review":{"reviewer_instances":null}}"#,
        r#"{"review":{"reviewer_instances":{"a":null}}}"#,
    ] {
        let args = [SAVE_DEFAULTS.to_owned(), patch.to_owned()];
        let (ok, stdout, _stderr) = oracle.run_at_home(home.path(), home.path(), &args);
        assert!(!ok, "gsd-core now takes {patch}: {stdout}");
    }
}

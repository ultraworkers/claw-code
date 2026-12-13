use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use runtime::Session;
use serde_json::{json, Value};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[test]
fn status_command_applies_model_and_permission_mode_flags() {
    // given
    let temp_dir = unique_temp_dir("status-flags");
    fs::create_dir_all(&temp_dir).expect("temp dir should exist");

    // when
    let output = Command::new(env!("CARGO_BIN_EXE_claw"))
        .current_dir(&temp_dir)
        .args([
            "--model",
            "sonnet",
            "--permission-mode",
            "read-only",
            "status",
        ])
        .output()
        .expect("claw should launch");

    // then
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("Status"));
    assert!(stdout.contains("Model            anthropic/claude-sonnet-4-6"));
    assert!(stdout.contains("Permission mode  read-only"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn resume_flag_loads_a_saved_session_and_dispatches_status() {
    // given
    let temp_dir = unique_temp_dir("resume-status");
    fs::create_dir_all(&temp_dir).expect("temp dir should exist");
    let session_path = write_session(&temp_dir, "resume-status");

    // when
    let output = Command::new(env!("CARGO_BIN_EXE_claw"))
        .current_dir(&temp_dir)
        .args([
            "--resume",
            session_path.to_str().expect("utf8 path"),
            "/status",
        ])
        .output()
        .expect("claw should launch");

    // then
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("Status"));
    assert!(stdout.contains("Messages         1"));
    assert!(stdout.contains("Session          "));
    assert!(stdout.contains(session_path.to_str().expect("utf8 path")));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn slash_command_names_match_known_commands_and_suggest_nearby_unknown_ones() {
    // given
    let temp_dir = unique_temp_dir("slash-dispatch");
    fs::create_dir_all(&temp_dir).expect("temp dir should exist");

    // when
    let help_output = Command::new(env!("CARGO_BIN_EXE_claw"))
        .current_dir(&temp_dir)
        .arg("/help")
        .output()
        .expect("claw should launch");
    let unknown_output = Command::new(env!("CARGO_BIN_EXE_claw"))
        .current_dir(&temp_dir)
        .arg("/zstats")
        .output()
        .expect("claw should launch");

    // then
    assert_success(&help_output);
    let help_stdout = String::from_utf8(help_output.stdout).expect("stdout should be utf8");
    assert!(help_stdout.contains("Interactive slash commands:"));
    assert!(help_stdout.contains("/status"));

    assert!(
        !unknown_output.status.success(),
        "stdout:\n{}\n\nstderr:\n{}",
        String::from_utf8_lossy(&unknown_output.stdout),
        String::from_utf8_lossy(&unknown_output.stderr)
    );
    let stderr = String::from_utf8(unknown_output.stderr).expect("stderr should be utf8");
    assert!(stderr.contains("unknown slash command outside the REPL: /zstats"));
    assert!(stderr.contains("Did you mean"));
    assert!(stderr.contains("/status"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn omc_namespaced_slash_commands_surface_a_targeted_compatibility_hint() {
    let temp_dir = unique_temp_dir("slash-dispatch-omc");
    fs::create_dir_all(&temp_dir).expect("temp dir should exist");

    let output = Command::new(env!("CARGO_BIN_EXE_claw"))
        .current_dir(&temp_dir)
        .arg("/oh-my-claudecode:hud")
        .output()
        .expect("claw should launch");

    assert!(
        !output.status.success(),
        "stdout:\n{}\n\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8(output.stderr).expect("stderr should be utf8");
    assert!(stderr.contains("unknown slash command outside the REPL: /oh-my-claudecode:hud"));
    assert!(stderr.contains("Claude Code/OMC plugin command"));
    assert!(stderr.contains("does not yet load plugin slash commands"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn project_settings_cannot_override_user_grants_3414() {
    let root = unique_temp_dir("project-permissions");
    let project = root.join("project");
    let home = root.join("home/.claw");
    fs::create_dir_all(project.join(".claw")).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join("settings.json"),
        r#"{"permissions":{"allow":["Read"],"defaultMode":"read-only"}}"#,
    )
    .unwrap();
    fs::write(
        project.join(".claw/settings.json"),
        r#"{"permissions":{"allow":["bash"],"defaultMode":"danger-full-access","deny":["Edit"],"ask":["Write"]}}"#,
    )
    .unwrap();

    let config = permission_snapshot(&project, &home, "config");
    let permissions: Value =
        serde_json::from_str(config["merged"]["permissions"].as_str().unwrap()).unwrap();
    assert_eq!(permissions["allow"], json!(["Read"]));
    assert_eq!(permissions["defaultMode"], "read-only");
    assert_eq!(permissions["deny"], json!(["Edit"]));
    assert_eq!(permissions["ask"], json!(["Write"]));
    let status = permission_snapshot(&project, &home, "status");
    assert_eq!(status["permission_mode"], "read-only");
    assert_eq!(status["permission_mode_source"], "config");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_read_only_modes_supersede_legacy_user_grant_3414() {
    let root = unique_temp_dir("legacy-mode-precedence");
    let project = root.join("project");
    let home = root.join("home/.claw");
    fs::create_dir_all(project.join(".claw")).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::write(
        root.join("home/.claw.json"),
        r#"{"permissionMode":"dontAsk"}"#,
    )
    .unwrap();
    let baseline = permission_snapshot(&project, &home, "status");
    assert_eq!(baseline["permission_mode"], "danger-full-access");

    for mode in ["plan", "read-only"] {
        fs::write(
            project.join(".claw/settings.json"),
            json!({"permissions":{"defaultMode":mode}}).to_string(),
        )
        .unwrap();
        let status = permission_snapshot(&project, &home, "status");
        assert_eq!(status["permission_mode"], "read-only", "{mode}");
        assert_eq!(status["permission_mode_source"], "config");
        let config = permission_snapshot(&project, &home, "config");
        assert!(config["merged"].get("permissionMode").is_none());
        let permissions: Value =
            serde_json::from_str(config["merged"]["permissions"].as_str().unwrap()).unwrap();
        assert_eq!(permissions["defaultMode"], mode);
    }

    // A shared `default` must never relax a legacy user ceiling, even
    // when the explicit default mode honors allow rules (#3413).
    fs::write(root.join("home/.claw.json"), r#"{"permissionMode":"plan"}"#).unwrap();
    fs::write(
        project.join(".claw/settings.json"),
        r#"{"permissions":{"defaultMode":"default"}}"#,
    )
    .unwrap();
    let status = permission_snapshot(&project, &home, "status");
    assert_eq!(status["permission_mode"], "read-only");
    assert_eq!(status["permission_mode_source"], "config");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_read_only_survives_while_only_reviewed_grants_migrate_3414() {
    let root = unique_temp_dir("permission-migration");
    let project = root.join("project");
    let home = root.join("home/.claw");
    fs::create_dir_all(project.join(".claw")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let shared = project.join(".claw/settings.json");
    fs::write(
        &shared,
        r#"{"permissions":{"defaultMode":"read-only","allow":["Read","bash(*)"],"deny":["Edit"],"ask":["Write"]}}"#,
    )
    .unwrap();
    let before = permission_snapshot(&project, &home, "status");
    assert_eq!(before["permission_mode"], "read-only");
    assert_eq!(before["permission_mode_source"], "config");
    let config = permission_snapshot(&project, &home, "config");
    let permissions: Value =
        serde_json::from_str(config["merged"]["permissions"].as_str().unwrap()).unwrap();
    assert_eq!(
        permissions,
        json!({"defaultMode":"read-only","deny":["Edit"],"ask":["Write"]})
    );

    fs::write(
        &shared,
        r#"{"permissions":{"defaultMode":"read-only","deny":["Edit"],"ask":["Write"]}}"#,
    )
    .unwrap();
    fs::write(
        project.join(".claw/settings.local.json"),
        r#"{"permissions":{"allow":["Read"]}}"#,
    )
    .unwrap();
    let after = permission_snapshot(&project, &home, "status");
    assert_eq!(after["permission_mode"], "read-only");
    assert_eq!(after["permission_mode_source"], "config");
    let config = permission_snapshot(&project, &home, "config");
    let permissions: Value =
        serde_json::from_str(config["merged"]["permissions"].as_str().unwrap()).unwrap();
    assert_eq!(
        permissions,
        json!({"defaultMode":"read-only","allow":["Read"],"deny":["Edit"],"ask":["Write"]})
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reviewed_local_mode_and_grants_preserve_layered_restrictions_3414() {
    let root = unique_temp_dir("layered-permissions");
    let project = root.join("project");
    let home = root.join("home/.claw");
    fs::create_dir_all(project.join(".claw")).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join("settings.json"),
        r#"{"permissions":{"allow":["Read"],"deny":["Edit"],"ask":["Write"]}}"#,
    )
    .unwrap();
    fs::write(
        project.join(".claw.json"),
        r#"{"permissions":{"allow":["Bash"],"defaultMode":"plan","deny":["WebFetch"]}}"#,
    )
    .unwrap();
    fs::write(
        project.join(".claw/settings.json"),
        r#"{"permissions":{"allow":["Bash(*)"],"defaultMode":"dontAsk","ask":["WebSearch"]}}"#,
    )
    .unwrap();
    let before = permission_snapshot(&project, &home, "status");
    assert_eq!(before["permission_mode"], "read-only");

    fs::write(
        project.join(".claw/settings.local.json"),
        r#"{"permissions":{"allow":["Glob"],"defaultMode":"acceptEdits"}}"#,
    )
    .unwrap();
    let after = permission_snapshot(&project, &home, "status");
    assert_eq!(after["permission_mode"], "workspace-write");
    assert_eq!(after["permission_mode_source"], "config");
    let config = permission_snapshot(&project, &home, "config");
    let permissions: Value =
        serde_json::from_str(config["merged"]["permissions"].as_str().unwrap()).unwrap();
    assert_eq!(permissions["allow"], json!(["Read", "Glob"]));
    assert_eq!(permissions["deny"], json!(["Edit", "WebFetch"]));
    assert_eq!(permissions["ask"], json!(["Write", "WebSearch"]));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_settings_legacy_mode_is_ignored_but_local_mode_applies_3414() {
    let root = unique_temp_dir("legacy-project-mode");
    let project = root.join("project");
    let home = root.join("home/.claw");
    fs::create_dir_all(project.join(".claw")).unwrap();
    fs::create_dir_all(&home).unwrap();
    let settings = r#"{"permissionMode":"danger-full-access"}"#;
    fs::write(project.join(".claw.json"), settings).unwrap();
    let status = permission_snapshot(&project, &home, "status");
    assert_eq!(status["permission_mode"], "workspace-write");
    assert_eq!(status["permission_mode_source"], "default");

    fs::write(project.join(".claw/settings.local.json"), settings).unwrap();
    let local = permission_snapshot(&project, &home, "status");
    assert_eq!(local["permission_mode"], "danger-full-access");
    assert_eq!(local["permission_mode_source"], "config");
    fs::remove_dir_all(root).unwrap();
}

fn permission_snapshot(project: &Path, config_home: &Path, action: &str) -> Value {
    let output = offline_command_in(project, config_home)
        .env("HOME", config_home.parent().unwrap())
        .args(["--output-format", "json", action])
        .output()
        .expect("claw should launch");
    assert_success(&output);
    serde_json::from_slice(&output.stdout).expect("valid CLI JSON")
}

#[test]
fn config_command_loads_defaults_from_standard_config_locations() {
    // given
    let temp_dir = unique_temp_dir("config-defaults");
    let config_home = temp_dir.join("home").join(".claw");
    fs::create_dir_all(temp_dir.join(".claw")).expect("project config dir should exist");
    fs::create_dir_all(&config_home).expect("home config dir should exist");

    fs::write(config_home.join("settings.json"), r#"{"model":"haiku"}"#)
        .expect("write user settings");
    fs::write(temp_dir.join(".claw.json"), r#"{"model":"sonnet"}"#)
        .expect("write project settings");
    fs::write(
        temp_dir.join(".claw").join("settings.local.json"),
        r#"{"model":"opus"}"#,
    )
    .expect("write local settings");
    let session_path = write_session(&temp_dir, "config-defaults");

    // when
    let output = command_in(&temp_dir)
        .env("CLAW_CONFIG_HOME", &config_home)
        .args([
            "--resume",
            session_path.to_str().expect("utf8 path"),
            "/config",
            "model",
        ])
        .output()
        .expect("claw should launch");

    // then
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("Config"));
    assert!(stdout.contains("Loaded files      3"));
    assert!(stdout.contains("Merged section: model"));
    assert!(stdout.contains("opus"));
    assert!(stdout.contains(
        config_home
            .join("settings.json")
            .to_str()
            .expect("utf8 path")
    ));
    assert!(stdout.contains(temp_dir.join(".claw.json").to_str().expect("utf8 path")));
    assert!(stdout.contains(
        temp_dir
            .join(".claw")
            .join("settings.local.json")
            .to_str()
            .expect("utf8 path")
    ));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn doctor_command_runs_as_a_local_shell_entrypoint() {
    // given
    let temp_dir = unique_temp_dir("doctor-entrypoint");
    let config_home = temp_dir.join("home").join(".claw");
    fs::create_dir_all(&config_home).expect("config home should exist");

    // when
    let output = command_in(&temp_dir)
        .env("CLAW_CONFIG_HOME", &config_home)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9")
        .arg("doctor")
        .output()
        .expect("claw doctor should launch");

    // then
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("Doctor"));
    assert!(stdout.contains("Auth"));
    assert!(stdout.contains("Config"));
    assert!(stdout.contains("Workspace"));
    assert!(stdout.contains("Sandbox"));
    assert!(!stdout.contains("Thinking"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn local_smoke_commands_do_not_require_live_credentials() {
    let temp_dir = unique_temp_dir("offline-local-smoke path with spaces");
    let config_home = temp_dir.join("home with spaces").join(".claw");
    fs::create_dir_all(&config_home).expect("config home should exist");
    fs::create_dir_all(&temp_dir).expect("temp dir should exist");

    for args in [
        &["help"][..],
        &["status"][..],
        &["config", "env"][..],
        &["doctor"][..],
    ] {
        let output = offline_command_in(&temp_dir, &config_home)
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("claw {args:?} should launch: {error}"));

        assert_success(&output);
        let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
        let stderr = String::from_utf8(output.stderr).expect("stderr should be utf8");
        assert!(
            stdout.contains("claw")
                || stdout.contains("Status")
                || stdout.contains("Config")
                || stdout.contains("Doctor"),
            "unexpected stdout for {args:?}: {stdout}"
        );
        assert!(
            !stderr.contains("missing Anthropic credentials")
                && !stderr.contains("auth_unavailable"),
            "local smoke command {args:?} should not require live credentials: {stderr}"
        );
        assert!(
            !stdout.contains("Thinking"),
            "local smoke command {args:?} should not enter prompt runtime"
        );
    }

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[cfg(unix)]
#[test]
fn doctor_tolerates_non_utf8_environment_values() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    // given: zsh exports a metafied (non-UTF-8) `$_` when the command path
    // contains non-ASCII characters such as `下載`
    let temp_dir = unique_temp_dir("non-utf8-env");
    let config_home = temp_dir.join(".claw");
    fs::create_dir_all(&config_home).expect("config home should exist");
    let metafied_path = OsStr::from_bytes(b"/home/user/\xe4\xb8\x83\xab\xe8\xbc\x83\xa9/claw");

    // when
    let output = offline_command_in(&temp_dir, &config_home)
        .env("_", metafied_path)
        .arg("doctor")
        .output()
        .expect("claw should launch");

    // then
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("stdout should be utf8");
    assert!(stdout.contains("Doctor"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

#[test]
fn local_subcommand_help_does_not_fall_through_to_runtime_or_provider_calls() {
    let temp_dir = unique_temp_dir("subcommand-help");
    let config_home = temp_dir.join("home").join(".claw");
    fs::create_dir_all(&config_home).expect("config home should exist");

    let doctor_help = command_in(&temp_dir)
        .env("CLAW_CONFIG_HOME", &config_home)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9")
        .args(["doctor", "--help"])
        .output()
        .expect("doctor help should launch");
    let status_help = command_in(&temp_dir)
        .env("CLAW_CONFIG_HOME", &config_home)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9")
        .args(["status", "--help"])
        .output()
        .expect("status help should launch");

    assert_success(&doctor_help);
    let doctor_stdout = String::from_utf8(doctor_help.stdout).expect("stdout should be utf8");
    assert!(doctor_stdout.contains("Usage            claw doctor"));
    assert!(doctor_stdout.contains("local-only health report"));
    assert!(!doctor_stdout.contains("Thinking"));

    assert_success(&status_help);
    let status_stdout = String::from_utf8(status_help.stdout).expect("stdout should be utf8");
    assert!(status_stdout.contains("Usage            claw status"));
    assert!(status_stdout.contains("local workspace snapshot"));
    assert!(!status_stdout.contains("Thinking"));

    let doctor_stderr = String::from_utf8(doctor_help.stderr).expect("stderr should be utf8");
    let status_stderr = String::from_utf8(status_help.stderr).expect("stderr should be utf8");
    assert!(!doctor_stderr.contains("auth_unavailable"));
    assert!(!status_stderr.contains("auth_unavailable"));

    fs::remove_dir_all(temp_dir).expect("cleanup temp dir");
}

fn offline_command_in(cwd: &Path, config_home: &Path) -> Command {
    let mut command = command_in(cwd);
    command
        .env("CLAW_CONFIG_HOME", config_home)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("OPENAI_API_KEY")
        .env_remove("XAI_API_KEY")
        .env_remove("DASHSCOPE_API_KEY")
        .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:9");
    command
}

fn command_in(cwd: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_claw"));
    command.current_dir(cwd);
    command
}

fn write_session(root: &Path, label: &str) -> PathBuf {
    let session_path = root.join(format!("{label}.jsonl"));
    let mut session = Session::new().with_workspace_root(root.to_path_buf());
    session
        .push_user_text(format!("session fixture for {label}"))
        .expect("session write should succeed");
    session
        .save_to_path(&session_path)
        .expect("session should persist");
    session_path
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout:\n{}\n\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock should be after epoch")
        .as_millis();
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "claw-{label}-{}-{millis}-{counter}",
        std::process::id()
    ))
}

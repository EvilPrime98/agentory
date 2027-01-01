use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

struct Env {
    config: PathBuf,
    project: PathBuf,
}

fn setup(name: &str) -> Env {
    let base = std::env::temp_dir().join(format!("agentory-cmd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (config, project) = (base.join("config"), base.join("project"));
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    let saved = json!([{ "id": "p1", "name": "project", "path": project }]);
    std::fs::write(config.join("projects.json"), saved.to_string()).unwrap();
    Env { config, project }
}

fn run(env: &Env, dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentory"))
        .arg("commands")
        .args(args)
        .current_dir(dir)
        .env("AGENTORY_CONFIG_DIR", &env.config)
        .output()
        .unwrap()
}

fn agentory(env: &Env, args: &[&str]) -> Output {
    run(env, &env.project, args)
}

fn json_out(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "stdout was not JSON: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn error(out: &Output) -> Value {
    let v: Value = serde_json::from_slice(&out.stderr).unwrap();
    v["error"].clone()
}

fn stored(env: &Env) -> Value {
    let text = std::fs::read_to_string(env.config.join("projects.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()[0].clone()
}

fn settings(env: &Env) -> Value {
    let file = env.project.join(".agentory").join("project.json");
    let text = std::fs::read_to_string(file).unwrap_or_else(|_| "{}".into());
    serde_json::from_str(&text).unwrap()
}

#[test]
fn add_set_rm_round_trip() {
    let env = setup("round");

    let out = agentory(&env, &["add", "Dev Server", "--command", "npm run dev"]);
    assert!(out.status.success());
    assert_eq!(json_out(&out)["id"], "dev-server");

    let out = agentory(&env, &["add", "Dev Server", "--command", "npm start"]);
    assert_eq!(json_out(&out)["id"], "dev-server-2");

    let out = agentory(&env, &["set", "dev-server", "--command", "pnpm dev"]);
    assert!(out.status.success());
    assert_eq!(settings(&env)["commands"][0]["command"], "pnpm dev");

    let out = agentory(&env, &["list"]);
    let items = json_out(&out);
    let custom: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["source"] == "custom")
        .collect();
    assert_eq!(custom.len(), 2);

    let out = agentory(&env, &["rm", "dev-server"]);
    assert!(out.status.success());
    assert_eq!(settings(&env)["commands"].as_array().unwrap().len(), 1);
    assert_eq!(settings(&env)["commands"][0]["id"], "dev-server-2");
}

#[test]
fn works_from_a_subdirectory_and_with_project_flag() {
    let env = setup("lookup");
    let out = run(&env, &env.project.join("src"), &["list"]);
    assert!(out.status.success());

    let elsewhere = env.config.clone();
    let out = run(
        &env,
        &elsewhere,
        &["list", "--project", env.project.to_str().unwrap()],
    );
    assert!(out.status.success());
}

#[test]
fn unregistered_directory_fails_with_not_registered() {
    let env = setup("unreg");
    let out = run(&env, &env.config, &["list"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(error(&out)["code"], "not_registered");
}

#[test]
fn detected_commands_can_be_hidden_and_restored() {
    let env = setup("detected");
    std::fs::write(env.project.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();

    let out = agentory(&env, &["list"]);
    let items = json_out(&out);
    assert!(
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["source"] == "detected" && c["id"].is_null() && c["name"] == "cargo build")
    );

    let has_build = |items: &serde_json::Value| {
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "cargo build")
    };

    let out = agentory(&env, &["set", "cargo build", "--name", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(error(&out)["code"], "read_only");

    let out = agentory(&env, &["rm", "cargo build"]);
    assert!(out.status.success());
    assert!(!has_build(&json_out(&agentory(&env, &["list"]))));

    let out = agentory(&env, &["rm", "cargo build"]);
    assert_eq!(error(&out)["code"], "read_only");

    let out = agentory(&env, &["restore"]);
    assert!(out.status.success());
    assert!(has_build(&json_out(&agentory(&env, &["list"]))));

    let out = agentory(&env, &["set", "nope", "--name", "x"]);
    assert_eq!(error(&out)["code"], "not_found");
}

#[test]
fn shell_validation_and_default_shell() {
    let env = setup("shell");

    let out = agentory(&env, &["shell", "no-such-shell"]);
    assert_eq!(out.status.code(), Some(2));
    let e = error(&out);
    assert_eq!(e["code"], "invalid");
    let allowed = e["allowed"][0].as_str().unwrap().to_string();

    let out = agentory(
        &env,
        &["add", "Build", "--command", "make", "--shell", "bogus"],
    );
    assert_eq!(error(&out)["code"], "invalid");

    let out = agentory(&env, &["shell", &allowed]);
    assert!(out.status.success());
    assert_eq!(json_out(&out)["shell"], allowed.as_str());
    assert_eq!(settings(&env)["defaultShell"], allowed.as_str());

    let out = agentory(&env, &["shell"]);
    assert_eq!(json_out(&out)["shell"], allowed.as_str());

    let out = agentory(&env, &["shell", "--clear"]);
    assert!(json_out(&out)["shell"].is_null());
    assert!(settings(&env).get("defaultShell").is_none());
}

#[test]
fn a_slash_command_is_stored_as_typed_with_no_shell() {
    let env = setup("slash");
    let out = agentory(&env, &["add", "Deploy", "--command", "/skill --flag"]);
    assert!(out.status.success());
    let saved = &settings(&env)["commands"][0];
    assert_eq!(saved["command"], "/skill --flag");
    assert!(saved.get("shell").is_none());
}

#[test]
fn only_a_slash_command_takes_a_model_and_effort() {
    let env = setup("flags");
    let flags = ["--model", "opus", "--effort", "high"];
    let add = ["add", "Deploy", "--command", "/deploy"];
    assert!(
        agentory(&env, &[&add[..], &flags].concat())
            .status
            .success()
    );
    assert_eq!(settings(&env)["commands"][0]["model"], "opus");
    assert_eq!(settings(&env)["commands"][0]["effort"], "high");

    let out = agentory(&env, &["set", "deploy", "--model", "default"]);
    assert!(out.status.success());
    assert!(settings(&env)["commands"][0].get("model").is_none());

    let out = agentory(&env, &["set", "deploy", "--effort", "huge"]);
    assert_eq!(error(&out)["code"], "invalid");

    let out = agentory(&env, &["set", "deploy", "--command", "npm run deploy"]);
    assert!(out.status.success());
    assert!(settings(&env)["commands"][0].get("effort").is_none());

    let out = agentory(&env, &["set", "deploy", "--model", "opus"]);
    assert_eq!(error(&out)["code"], "invalid");
}

#[test]
fn an_unreadable_project_file_fails_and_is_not_changed() {
    let env = setup("unreadable");
    let file = env.project.join(".agentory").join("project.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = "<<<<<<< ours\n{}\n";
    std::fs::write(&file, text).unwrap();
    for args in [&["list"][..], &["add", "Build", "--command", "make"]] {
        let out = agentory(&env, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(error(&out)["code"], "io", "{args:?}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn the_first_change_moves_old_settings_and_backs_up_the_list() {
    let env = setup("backup");
    let old = json!([{ "id": "p1", "name": "project", "path": env.project, "customName": "Old" }])
        .to_string();
    std::fs::write(env.config.join("projects.json"), &old).unwrap();
    assert!(
        agentory(&env, &["add", "Build", "--command", "make"])
            .status
            .success()
    );
    assert_eq!(settings(&env)["customName"], "Old");
    assert!(stored(&env).get("customName").is_none());
    let backup = env.config.join("projects.json.bak");
    assert_eq!(std::fs::read_to_string(backup).unwrap(), old);
}

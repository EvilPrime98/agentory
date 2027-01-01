use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

struct Env {
    config: PathBuf,
    project: PathBuf,
}

fn setup(name: &str) -> Env {
    let base = std::env::temp_dir().join(format!("agentory-project-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (config, project) = (base.join("config"), base.join("project"));
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(project.join("src")).unwrap();
    let saved = json!([{ "id": "p1", "name": "project", "path": project }]);
    std::fs::write(config.join("projects.json"), saved.to_string()).unwrap();
    Env { config, project }
}

fn run(env: &Env, dir: &Path, area: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agentory"))
        .arg(area)
        .args(args)
        .current_dir(dir)
        .env("AGENTORY_CONFIG_DIR", &env.config)
        .output()
        .unwrap()
}

fn project(env: &Env, args: &[&str]) -> Output {
    run(env, &env.project, "project", args)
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
fn name_is_read_set_and_cleared() {
    let env = setup("name");

    let out = project(&env, &["name"]);
    assert!(out.status.success());
    assert_eq!(
        json_out(&out),
        json!({ "name": "project", "folderName": "project" })
    );

    let out = project(&env, &["name", "  My\nAPI "]);
    assert!(out.status.success());
    assert_eq!(json_out(&out)["name"], "My API");
    assert_eq!(settings(&env)["customName"], "My API");
    assert_eq!(stored(&env)["name"], "project");
    assert_eq!(json_out(&project(&env, &["name"]))["name"], "My API");

    let out = project(&env, &["name", "--clear"]);
    assert!(out.status.success());
    assert_eq!(json_out(&out)["name"], "project");
    assert!(settings(&env).get("customName").is_none());

    for reset in ["  ", "project"] {
        project(&env, &["name", "x"]);
        let out = project(&env, &["name", reset]);
        assert_eq!(json_out(&out)["name"], "project", "{reset:?}");
        assert!(settings(&env).get("customName").is_none(), "{reset:?}");
    }
}

#[test]
fn project_is_found_from_a_subdirectory_or_the_flag() {
    let env = setup("lookup");
    let out = run(
        &env,
        &env.project.join("src"),
        "project",
        &["name", "From src"],
    );
    assert!(out.status.success());

    let flag = env.project.to_str().unwrap();
    let out = run(&env, &env.config, "project", &["name", "--project", flag]);
    assert_eq!(json_out(&out)["name"], "From src");

    let out = run(&env, &env.config, "project", &["name", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(error(&out)["code"], "not_registered");
}

#[test]
fn extras_are_read_collapsed_and_expanded() {
    let env = setup("extras");
    let answer = |collapsed: bool| json!({ "extrasCollapsed": collapsed });
    assert_eq!(json_out(&project(&env, &["extras"])), answer(false));

    for _ in 0..2 {
        let out = project(&env, &["extras", "collapse"]);
        assert_eq!(json_out(&out), answer(true));
        assert_eq!(stored(&env)["extrasCollapsed"], true);
    }
    assert_eq!(json_out(&project(&env, &["extras"])), answer(true));

    let out = project(&env, &["extras", "expand"]);
    assert_eq!(json_out(&out), answer(false));
    assert!(stored(&env).get("extrasCollapsed").is_none());
}

#[test]
fn global_extras_need_no_saved_entry() {
    let env = setup("global");
    let global = |args: &[&str]| {
        let args = [&["extras"], args, &["--global"]].concat();
        json_out(&run(&env, &env.config, "project", &args))["extrasCollapsed"].clone()
    };
    let other = stored(&env);
    assert_eq!(global(&[]), false);
    assert_eq!(global(&["expand"]), false);
    assert_eq!(global(&["collapse"]), true);
    assert_eq!(global(&[]), true);
    assert_eq!(global(&["expand"]), false);
    assert_eq!(stored(&env), other);
}

#[test]
fn other_writes_keep_the_custom_name_and_the_fold() {
    let env = setup("keep");
    project(&env, &["name", "My API"]);
    project(&env, &["extras", "collapse"]);
    let out = run(
        &env,
        &env.project,
        "commands",
        &["add", "Build", "--command", "make"],
    );
    assert!(out.status.success());
    assert_eq!(settings(&env)["customName"], "My API");
    assert_eq!(stored(&env)["extrasCollapsed"], true);
}

#[test]
fn bad_usage_changes_nothing() {
    let env = setup("usage");
    for args in [
        &["rename"][..],
        &["name", "a", "b"],
        &["name", "a", "--clear"],
        &["name", "--bogus"],
        &["name", "--global"],
        &["extras", "toggle"],
        &["extras", "collapse", "expand"],
        &["extras", "--bogus"],
        &["extras", "collapse", "--global", "--project", "."],
    ] {
        let out = project(&env, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(error(&out)["code"], "usage", "{args:?}");
    }
    assert!(settings(&env).get("customName").is_none());
    assert!(stored(&env).get("extrasCollapsed").is_none());
}

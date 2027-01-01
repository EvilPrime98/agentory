//! Skills of a project: the [`claude_spm`] crate, run on the blocking pool with Agentory's `PATH`,
//! its results turned into the lines the UI shows. A project works with this and with the Node
//! `spm` CLI alike.

pub mod store;

use std::collections::BTreeMap;
use std::path::Path;

pub use claude_spm::{AvailableSkill, Hit, Review, Snapshot, parse_market_ref};
use claude_spm::{Config, InstallOptions, Outcome, RepoAdded, Report, SkillReport, Spm};

use crate::model::{DoctorReport, LaunchFlags};
use crate::state::prefs::BARE_EFFORTS;

const DOCTOR_DAYS: u32 = 60;

fn client() -> Spm {
    Spm::new(Config {
        path: Some(crate::selfbuild::preflight::augmented_path()),
        user_agent: "agentory (spm-compatible)".into(),
        ..Config::from_env()
    })
}

async fn run<T: Send + 'static>(
    project: &Path,
    f: impl FnOnce(&Spm, &Path) -> claude_spm::Result<T> + Send + 'static,
) -> Result<T, String> {
    let project = project.to_path_buf();
    tokio::task::spawn_blocking(move || f(&client(), &project))
        .await
        .map_err(|e| format!("spm task failed: {e}"))?
        .map_err(|e| e.to_string())
}

/// The report's lines, as an error when any skill failed.
fn finish(report: Report) -> Result<String, String> {
    if report.has_failures() {
        Err(report.to_string())
    } else {
        Ok(report.to_string())
    }
}

pub fn read_snapshot(project: &Path) -> Snapshot {
    client().snapshot(project)
}

pub fn declared_flags(project: &Path, skills: &[String]) -> BTreeMap<String, LaunchFlags> {
    let dir = project.join(".claude").join("skills");
    skills
        .iter()
        .filter_map(|name| {
            let text = std::fs::read_to_string(dir.join(name).join("SKILL.md")).ok()?;
            let flags = LaunchFlags {
                model: declared_model(&text).map(str::to_string),
                effort: declared_effort(&text).map(str::to_string),
            };
            (flags != LaunchFlags::default()).then(|| (name.clone(), flags))
        })
        .collect()
}

/// A frontmatter value, without its quotes or trailing comment. Read line by line, because a
/// `SKILL.md` with an unquoted `:` elsewhere is not valid YAML.
fn frontmatter_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    lines.next().filter(|l| l.trim_end() == "---")?;
    let value = lines
        .take_while(|l| l.trim_end() != "---")
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
    Some(value.split(" #").next()?.trim().trim_matches(['"', '\'']))
}

/// The frontmatter `model`, when it names one that is safe to pass as an argument.
fn declared_model(text: &str) -> Option<&str> {
    let value = frontmatter_value(text, "model")?;
    let safe = |c: char| c.is_ascii_alphanumeric() || "-._:/[]@".contains(c);
    let names_one = !matches!(value, "" | "inherit" | "default") && !value.starts_with('-');
    (names_one && value.chars().all(safe)).then_some(value)
}

fn declared_effort(text: &str) -> Option<&str> {
    frontmatter_value(text, "effort").filter(|v| BARE_EFFORTS[1..].contains(v))
}

pub async fn set_skill_enabled(
    project: &Path,
    name: &str,
    enabled: bool,
) -> Result<String, String> {
    set_skills_enabled(project, vec![name.to_string()], enabled).await?;
    Ok(name.to_string())
}

pub async fn set_skills_enabled(
    project: &Path,
    names: Vec<String>,
    enabled: bool,
) -> Result<String, String> {
    run(project, move |spm, p| spm.set_enabled(p, &names, enabled)).await?;
    Ok(String::new())
}

pub async fn set_stop_inheritance(project: &Path, stop: bool) -> Result<String, String> {
    run(project, move |spm, p| spm.set_stop_inheritance(p, stop)).await?;
    Ok(String::new())
}

pub async fn use_global(project: &Path, skill: &str) -> Result<String, String> {
    let skill = skill.to_string();
    finish(run(project, move |spm, p| spm.use_global(p, &skill)).await?)
}

/// Create `spm.json`, optionally seeding the pool with `repo`, and switch isolation.
pub async fn init(project: &Path, repo: Option<&str>, isolate: bool) -> Result<String, String> {
    let repo = repo.map(str::to_string);
    run(project, move |spm, p| spm.init(p, repo.as_deref(), isolate)).await?;
    Ok(if isolate {
        "Initialized spm.json and .claude/skills; global skills are hidden for this project (.claude/settings.json)"
    } else {
        "Initialized spm.json and .claude/skills"
    }
    .to_string())
}

/// Install `skills` into the project; with none, recreate `.claude/skills` from `spm.json`.
pub async fn install(project: &Path, skills: &[String]) -> Result<String, String> {
    let names = skills.to_vec();
    let report = run(project, move |spm, p| {
        spm.install(p, &names, &InstallOptions::default())
    })
    .await?;
    if report.skills.is_empty() {
        return Ok("Nothing to install.".into());
    }
    finish(report)
}

pub async fn install_global(project: &Path, skills: &[String]) -> Result<String, String> {
    if skills.is_empty() {
        return Err("usage: install -g <skill...>".into());
    }
    let names = skills.to_vec();
    finish(
        run(project, move |spm, p| {
            spm.install_global(p, &names, &InstallOptions::default())
        })
        .await?,
    )
}

/// Search the skill markets by keyword.
pub async fn search_market(term: &str) -> Result<Vec<Hit>, String> {
    let term = term.to_string();
    run(Path::new(""), move |spm, _| spm.search_market(&term)).await
}

/// Where a prepare step ended up.
#[derive(Debug, Clone)]
pub enum Prepared {
    /// Nothing to approve; the text says what happened.
    Done(String),
    /// Show the review, then call [`confirm`] if the user approves.
    Review(Box<Review>),
}

impl From<claude_spm::Prepared> for Prepared {
    fn from(prepared: claude_spm::Prepared) -> Self {
        match prepared {
            claude_spm::Prepared::Done(report) => Self::Done(done_line(&report)),
            claude_spm::Prepared::Review(review) => Self::Review(review),
        }
    }
}

fn done_line(report: &SkillReport) -> String {
    match report.outcome {
        Outcome::EditsKept => format!(
            "• {}: already at the latest commit (use Update all to restore local edits)",
            report.name
        ),
        _ => report.to_string(),
    }
}

pub async fn prepare_install(
    project: &Path,
    market: &str,
    id: &str,
    global: bool,
) -> Result<Prepared, String> {
    let (market, id) = (market.to_string(), id.to_string());
    run(project, move |spm, p| {
        spm.prepare_install(p, &market, &id, global, false)
    })
    .await
    .map(Into::into)
}

pub async fn prepare_install_from_hit(
    project: &Path,
    hit: Hit,
    global: bool,
) -> Result<Prepared, String> {
    run(project, move |spm, p| {
        spm.prepare_install_hit(p, &hit, global, false)
    })
    .await
    .map(Into::into)
}

pub async fn prepare_update_latest(project: &Path, skill: &str) -> Result<Prepared, String> {
    let skill = skill.to_string();
    run(project, move |spm, p| spm.prepare_update_latest(p, &skill))
        .await
        .map(Into::into)
}

pub async fn outdated_skills(project: &Path) -> Result<Vec<String>, String> {
    run(project, |spm, p| spm.outdated(p)).await
}

/// Copy a reviewed skill.
pub async fn confirm(project: &Path, review: Review) -> Result<String, String> {
    run(project, move |spm, p| spm.confirm(p, review))
        .await
        .map(|r| r.to_string())
}

/// Every skill in the repo pool with its full description, by name.
pub async fn list_available(project: &Path) -> Result<Vec<AvailableSkill>, String> {
    run(project, |spm, p| spm.list_available(p)).await
}

pub async fn uninstall(project: &Path, skill: &str) -> Result<String, String> {
    let names = vec![skill.to_string()];
    finish(run(project, move |spm, p| spm.uninstall(p, &names)).await?)
}

/// Re-copy every installed skill from its repo. Market entries stay on their pinned commit.
pub async fn update(project: &Path) -> Result<String, String> {
    update_named(project, Vec::new()).await
}

pub async fn update_one(project: &Path, skill: &str) -> Result<String, String> {
    update_named(project, vec![skill.to_string()]).await
}

async fn update_named(project: &Path, names: Vec<String>) -> Result<String, String> {
    let report = run(project, move |spm, p| spm.update(p, &names)).await?;
    if report.skills.is_empty() {
        return Ok("No skills installed in this project.".into());
    }
    finish(report)
}

pub async fn repo_add(project: &Path, repo: &str) -> Result<String, String> {
    let spec = repo.to_string();
    run(project, move |spm, p| {
        Ok(match spm.repo_add(p, &spec)? {
            RepoAdded::AlreadyInPool => format!("• {spec}: already in the pool"),
            RepoAdded::Added { skills } => format!("✓ added {spec} ({skills} skills)"),
        })
    })
    .await
}

pub async fn repo_rm(project: &Path, repo: &str) -> Result<String, String> {
    let spec = repo.to_string();
    run(project, move |spm, p| spm.repo_rm(p, &spec, false))
        .await
        .map(|removed| format!("✓ removed {removed}"))
}

/// Context cost, usage over the last 60 days and overlaps of the skills Claude sees here.
pub async fn doctor(project: &Path) -> Result<DoctorReport, String> {
    run(project, |spm, p| spm.doctor(p, DOCTOR_DAYS)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_of_missing_folder_is_empty() {
        let s = read_snapshot(Path::new("Z:/definitely/not/here"));
        assert!(s.manifest.is_none());
        assert!(s.installed.is_empty());
    }

    #[test]
    fn a_partial_failure_still_names_what_succeeded() {
        let report = |outcome| SkillReport {
            name: "a".into(),
            outcome,
            clash: None,
        };
        let mixed = Report {
            skills: vec![report(Outcome::Removed), report(Outcome::NotInstalled)],
        };
        assert_eq!(
            finish(mixed).unwrap_err(),
            "✓ removed a\n✗ a: not installed"
        );
        assert_eq!(
            done_line(&report(Outcome::EditsKept)),
            "• a: already at the latest commit (use Update all to restore local edits)"
        );
    }

    fn skill_md(line: &str) -> String {
        format!("---\r\nname: a\r\ndescription: b: c\r\n{line}\r\n---\r\n")
    }

    #[test]
    fn only_a_usable_frontmatter_model_is_declared() {
        for (line, model) in [
            ("model: opus", Some("opus")),
            (
                "model: \"claude-opus-5-5\" # pinned",
                Some("claude-opus-5-5"),
            ),
            ("model: opus[1m]", Some("opus[1m]")),
            ("model: inherit", None),
            ("model: a & calc", None),
            ("model: --resume", None),
            ("effort: high", None),
        ] {
            assert_eq!(declared_model(&skill_md(line)), model, "{line}");
        }
        assert_eq!(declared_model("# no frontmatter\nmodel: opus\n"), None);
    }

    #[test]
    fn only_a_known_frontmatter_effort_is_declared() {
        for (line, effort) in [
            ("effort: high", Some("high")),
            ("effort: \"max\" # why", Some("max")),
            ("effort: huge", None),
            ("effort: --resume", None),
            ("model: opus", None),
        ] {
            assert_eq!(declared_effort(&skill_md(line)), effort, "{line}");
        }
        assert_eq!(declared_effort("# no frontmatter\neffort: high\n"), None);
    }
}

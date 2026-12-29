//! Token usage: the account's plan limits and per-session token counts (tailing Claude's
//! transcript files).
//!
//! The limits come from what each session's status line reports (`agentory status-line`, see
//! `platform::status`). Anthropic's OAuth usage endpoint is only asked when no session has
//! reported lately, and less often after it answers 429. It and the transcripts are undocumented
//! and may change; every failure keeps the last known values. The credentials file is only ever
//! read.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{Context, Entity};
use serde_json::Value;

use crate::platform::status;
use crate::runtime;
use crate::state::sessions::SessionsStore;

const LIMITS_INTERVAL: Duration = Duration::from_secs(120);
const LIMITS_DEBOUNCE: Duration = Duration::from_secs(30);
const LIMITS_FRESH: Duration = Duration::from_secs(5 * 60);
const LIMITS_STALE: Duration = Duration::from_secs(15 * 60);
const BACKOFF_MIN: Duration = Duration::from_secs(5 * 60);
const BACKOFF_MAX: Duration = Duration::from_secs(60 * 60);
/// Bounds a `Retry-After`, which comes from the network.
const RETRY_AFTER_MAX: Duration = Duration::from_secs(24 * 60 * 60);
const RESET_SLACK_SECS: u64 = 60;
const TRANSCRIPT_INTERVAL: Duration = Duration::from_secs(2);
/// Transcripts last written before the session began (minus this slack) belong to someone else.
const START_SLACK: Duration = Duration::from_secs(10);
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const DEFAULT_WINDOW: u64 = 200_000;
const LARGE_WINDOW: u64 = 1_000_000;
/// Claude Code's default auto-compact window for models with the large window.
const COMPACT_WINDOW: u64 = 400_000;
/// Compaction starts this far below the auto-compact window: the docs give 367K for 400K, and
/// 967K for 1M.
const COMPACT_RESERVE: u64 = 33_000;

#[derive(Clone, Copy, Debug)]
pub struct Limit {
    /// 0–100.
    pub percent: f32,
    /// Seconds since the Unix epoch.
    pub resets_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PlanUsage {
    pub five_hour: Option<Limit>,
    pub weekly: Option<Limit>,
}

impl PlanUsage {
    /// Add what a session reported. Sessions share the account, and an idle one repeats old
    /// numbers.
    fn merge(self, reported: Self) -> Self {
        Self {
            five_hour: merge_limit(self.five_hour, reported.five_hour),
            weekly: merge_limit(self.weekly, reported.weekly),
        }
    }

    fn live(self, now: u64) -> Self {
        let live = |l: Option<Limit>| l.filter(|l| l.resets_at.is_none_or(|at| at > now));
        Self {
            five_hour: live(self.five_hour),
            weekly: live(self.weekly),
        }
    }
}

/// The later window wins; within one window usage only grows.
fn merge_limit(known: Option<Limit>, reported: Option<Limit>) -> Option<Limit> {
    let (Some(k), Some(r)) = (known, reported) else {
        return reported.or(known);
    };
    let (old, new) = (k.resets_at.unwrap_or(0), r.resets_at.unwrap_or(0));
    let later = new > old.saturating_add(RESET_SLACK_SECS);
    let same = !later && old <= new.saturating_add(RESET_SLACK_SECS);
    Some(if later || (same && r.percent > k.percent) {
        r
    } else {
        k
    })
}

fn backoff(streak: u32, retry_after: Option<Duration>) -> Duration {
    let doubled = BACKOFF_MIN
        .saturating_mul(1 << streak.saturating_sub(1).min(8))
        .min(BACKOFF_MAX);
    retry_after.map_or(doubled, |r| r.min(RETRY_AFTER_MAX).max(doubled))
}

/// Whether Claude Code gives `model` the large window: Claude models do by default since Opus 4.7,
/// older ones only as `[1m]`.
fn has_large_window(model: &str) -> bool {
    let model = model.to_lowercase();
    let has = |names: &[&str]| names.iter().any(|n| model.contains(n));
    has(&["[1m]", "opus-4-7", "opus-4-8"])
        || (has(&["claude-"]) && !has(&["claude-3", "opus-4", "sonnet-4", "haiku-4"]))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Prompt and reply size of the latest assistant message: what the next prompt starts from.
    pub context_tokens: u64,
    pub model: Option<String>,
    pub reported_window: Option<u64>,
    pub compact_window: Option<u64>,
}

impl SessionUsage {
    fn context_window(&self) -> u64 {
        if let Some(window) = self.reported_window.filter(|w| *w > 0) {
            return window;
        }
        // The transcript may leave out `[1m]`, but a prompt this long needs the large window.
        if self.context_tokens > DEFAULT_WINDOW
            || self.model.as_deref().is_some_and(has_large_window)
        {
            LARGE_WINDOW
        } else {
            DEFAULT_WINDOW
        }
    }

    pub fn compacts_at(&self) -> u64 {
        self.compact_window
            .unwrap_or_else(|| self.context_window().min(COMPACT_WINDOW))
            .saturating_sub(COMPACT_RESERVE)
            .max(1)
    }

    /// How close the session is to compacting, 0–100 (clamped).
    pub fn context_percent(&self) -> f32 {
        (self.context_tokens as f32 / self.compacts_at() as f32 * 100.0).clamp(0.0, 100.0)
    }
}

/// The auto-compact window behind a status line's `context_window`. Claude Code only gives the
/// rounded share of it in use, so a usual size that fits the rounding is preferred.
fn compact_window(context: &Value) -> Option<u64> {
    let tokens = context["total_input_tokens"].as_f64()?;
    let percent = context["used_percentage"].as_f64()?;
    if tokens <= 0.0 || percent < 1.0 || percent >= 100.0 {
        return None;
    }
    let size = |percent: f64| (tokens * 100.0 / percent) as u64;
    // Wide enough for a share rounded down, up or to the nearest.
    let fits = size(percent + 1.0)..=size((percent - 1.0).max(0.5));
    [COMPACT_WINDOW, DEFAULT_WINDOW, LARGE_WINDOW]
        .into_iter()
        .find(|w| fits.contains(w))
        .or(Some(size(percent)))
}

/// Read-side state of one session's transcripts.
#[derive(Default)]
struct Tracker {
    start: Option<SystemTime>,
    /// Byte offset consumed per transcript file.
    files: HashMap<PathBuf, u64>,
    /// Message ids already counted (a message is written once per content block).
    seen: HashSet<String>,
    usage: SessionUsage,
    read_report_at: Option<SystemTime>,
}

struct Job {
    id: String,
    cwd: PathBuf,
    agent: bool,
    context_window: Option<u64>,
}

pub struct UsageStore {
    /// Last known plan limits, expired windows included (see `current_plan`).
    plan: PlanUsage,
    updated_at: Option<SystemTime>,
    pub sessions: HashMap<String, SessionUsage>,
    trackers: HashMap<String, Tracker>,
    scanning: bool,
    fetching: bool,
    last_fetch: Option<Instant>,
    blocked_until: Option<Instant>,
    rate_limit_streak: u32,
}

impl UsageStore {
    pub fn new(sessions: Entity<SessionsStore>, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                let ok = this.update(cx, |s, cx| {
                    s.refresh_limits(cx);
                    // The age of the data and the resets move on without new data.
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
                cx.background_executor().timer(LIMITS_INTERVAL).await;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TRANSCRIPT_INTERVAL).await;
                let ok = this.update(cx, |s, cx| {
                    let jobs: Vec<_> = sessions
                        .read(cx)
                        .items
                        .iter()
                        .map(|i| Job {
                            id: i.id.clone(),
                            cwd: i.cwd.clone(),
                            agent: i.kind.is_agent(),
                            context_window: i.live.read(cx).context_window,
                        })
                        .collect();
                    s.scan(jobs, cx);
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            plan: PlanUsage::default(),
            updated_at: None,
            sessions: HashMap::new(),
            trackers: HashMap::new(),
            scanning: false,
            fetching: false,
            last_fetch: None,
            blocked_until: None,
            rate_limit_streak: 0,
        }
    }

    pub fn current_plan(&self) -> PlanUsage {
        self.plan.live(now_secs())
    }

    pub fn age(&self) -> Option<Duration> {
        Some(self.updated_at?.elapsed().unwrap_or_default())
    }

    pub fn is_stale(&self) -> bool {
        self.age().is_none_or(|age| age > LIMITS_STALE)
    }

    /// Request the plan limits, unless they are recent or the endpoint asked us to wait.
    pub fn refresh_limits(&mut self, cx: &mut Context<Self>) {
        if self.fetching
            || self.blocked_until.is_some_and(|t| Instant::now() < t)
            || self
                .last_fetch
                .is_some_and(|t| t.elapsed() < LIMITS_DEBOUNCE)
            || self.age().is_some_and(|age| age < LIMITS_FRESH)
        {
            return;
        }
        self.fetching = true;
        self.last_fetch = Some(Instant::now());
        cx.spawn(async move |this, cx| {
            let result = runtime::run(fetch_limits()).await;
            this.update(cx, |s, cx| {
                s.fetching = false;
                match result {
                    Ok(plan) => {
                        s.plan = plan;
                        s.updated_at = Some(SystemTime::now());
                        s.blocked_until = None;
                        s.rate_limit_streak = 0;
                        cx.notify();
                    }
                    Err(FetchError::NotSent(e)) => {
                        tracing::debug!("usage limits not requested: {e}");
                    }
                    Err(FetchError::RateLimited { retry_after }) => {
                        s.rate_limit_streak = s.rate_limit_streak.saturating_add(1);
                        let wait = backoff(s.rate_limit_streak, retry_after);
                        s.blocked_until = Instant::now().checked_add(wait);
                        tracing::warn!(
                            "usage limits request failed: HTTP 429, waiting {}s",
                            wait.as_secs()
                        );
                    }
                    Err(FetchError::Failed(e)) => {
                        tracing::warn!("usage limits request failed: {e}");
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn scan(&mut self, jobs: Vec<Job>, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let trackers = std::mem::take(&mut self.trackers);
        cx.spawn(async move |this, cx| {
            let (trackers, reports) = runtime::run(async move { scan_all(trackers, jobs) }).await;
            this.update(cx, |s, cx| {
                s.scanning = false;
                let sessions: HashMap<_, _> = trackers
                    .iter()
                    .map(|(id, t)| (id.clone(), t.usage.clone()))
                    .collect();
                let changed = sessions != s.sessions || !reports.is_empty();
                for (at, reported) in reports {
                    s.plan = s.plan.merge(reported);
                    s.updated_at = s.updated_at.max(Some(at));
                }
                s.sessions = sessions;
                s.trackers = trackers;
                if changed {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

enum FetchError {
    NotSent(String),
    RateLimited { retry_after: Option<Duration> },
    Failed(String),
}

fn access_token() -> Result<String, String> {
    let path = dirs::home_dir()
        .ok_or("no home directory")?
        .join(".claude")
        .join(".credentials.json");
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("credentials: {e}"))?;
    let creds: Value = serde_json::from_str(&raw).map_err(|e| format!("credentials: {e}"))?;
    let oauth = &creds["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().ok_or("no access token")?;
    if oauth["expiresAt"]
        .as_u64()
        .is_some_and(|ms| ms / 1000 <= now_secs())
    {
        return Err("token expired".into());
    }
    Ok(token.to_string())
}

async fn fetch_limits() -> Result<PlanUsage, FetchError> {
    let token = access_token().map_err(FetchError::NotSent)?;
    let resp = reqwest::Client::new()
        .get(USAGE_URL)
        .bearer_auth(token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| FetchError::Failed(e.to_string()))?;
    let status = resp.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()?.trim().parse().ok())
            .map(Duration::from_secs);
        return Err(FetchError::RateLimited { retry_after });
    }
    if !status.is_success() {
        return Err(FetchError::Failed(format!("HTTP {status}")));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| FetchError::Failed(format!("HTTP {status}: {e}")))?;
    let limit = |key: &str| -> Option<Limit> {
        let v = body.get(key).filter(|v| !v.is_null())?;
        Some(Limit {
            percent: v["utilization"].as_f64()? as f32,
            resets_at: v["resets_at"].as_str().and_then(parse_iso),
        })
    };
    let plan = PlanUsage {
        five_hour: limit("five_hour"),
        weekly: limit("seven_day"),
    };
    if plan.five_hour.is_none() && plan.weekly.is_none() {
        return Err(FetchError::Failed(format!(
            "HTTP {status}: unrecognised response"
        )));
    }
    Ok(plan)
}

fn parse_limits(report: &Value) -> Option<PlanUsage> {
    let limit = |key: &str| -> Option<Limit> {
        let v = report.get(key)?;
        Some(Limit {
            percent: v["used_percentage"].as_f64()? as f32,
            resets_at: v["resets_at"].as_f64().map(|secs| secs as u64),
        })
    };
    let plan = PlanUsage {
        five_hour: limit("five_hour"),
        weekly: limit("seven_day"),
    };
    (plan.five_hour.is_some() || plan.weekly.is_some()).then_some(plan)
}

/// `2026-10-30T15:00:00.123+00:00` → Unix seconds. Fractions are ignored.
fn parse_iso(s: &str) -> Option<u64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time_end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (time, zone) = rest.split_at(time_end);
    let mut t = time.split(':');
    let h: i64 = t.next()?.parse().ok()?;
    let mi: i64 = t.next()?.parse().ok()?;
    let sec: i64 = t.next()?.split('.').next()?.parse().ok()?;
    let offset = match zone.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let (oh, om) = zone[1..].split_once(':')?;
            let secs = oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60;
            if sign == '+' { secs } else { -secs }
        }
        _ => 0,
    };
    // Days from civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + mi * 60 + sec - offset).ok()
}

/// Claude names a project's transcript folder after its cwd with every non-alphanumeric
/// character replaced by `-`.
fn project_dir(cwd: &Path) -> Option<PathBuf> {
    let name: String = cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Some(
        dirs::home_dir()?
            .join(".claude")
            .join("projects")
            .join(name),
    )
}

type Scan = (HashMap<String, Tracker>, Vec<(SystemTime, PlanUsage)>);

fn scan_all(mut trackers: HashMap<String, Tracker>, jobs: Vec<Job>) -> Scan {
    trackers.retain(|id, _| jobs.iter().any(|j| &j.id == id));
    let mut reports = Vec::new();
    for job in jobs {
        let t = trackers.entry(job.id.clone()).or_default();
        let start = *t.start.get_or_insert_with(SystemTime::now);
        scan_session(t, &job.cwd, start);
        t.usage.reported_window = job.context_window;
        if job.agent
            && let Some((bytes, at)) = status::read_usage(&job.id)
            && t.read_report_at != Some(at)
        {
            t.read_report_at = Some(at);
            let report: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            t.usage.compact_window =
                compact_window(&report["context_window"]).or(t.usage.compact_window);
            reports.extend(parse_limits(&report).map(|plan| (at, plan)));
        }
    }
    (trackers, reports)
}

fn scan_session(t: &mut Tracker, cwd: &Path, start: SystemTime) {
    let Some(dir) = project_dir(cwd) else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    // The newest transcript written since the session began is this session's.
    let newest = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(m, _)| *m + START_SLACK >= start)
        .max_by_key(|(m, _)| *m);
    if let Some((_, path)) = newest {
        t.files.entry(path).or_insert(0);
    }
    let paths: Vec<PathBuf> = t.files.keys().cloned().collect();
    for path in paths {
        let offset = t.files[&path];
        if let Some(new_offset) = read_new(t, &path, offset) {
            t.files.insert(path, new_offset);
        }
    }
}

/// Consume complete lines appended after `offset`; returns the new offset.
fn read_new(t: &mut Tracker, path: &Path, offset: u64) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len <= offset {
        return None;
    }
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = Vec::new();
    f.take(len - offset).read_to_end(&mut buf).ok()?;
    let end = buf.iter().rposition(|&b| b == b'\n')? + 1;
    for line in buf[..end].split(|&b| b == b'\n') {
        if let Ok(v) = serde_json::from_slice::<Value>(line) {
            apply_line(t, &v);
        }
    }
    Some(offset + end as u64)
}

fn apply_line(t: &mut Tracker, v: &Value) {
    if v["type"] != "assistant" {
        return;
    }
    let msg = &v["message"];
    let Some(usage) = msg.get("usage").filter(|u| u.is_object()) else {
        return;
    };
    // Synthetic entries (e.g. "<synthetic>") carry no real usage.
    let Some(model) = msg["model"].as_str().filter(|m| !m.starts_with('<')) else {
        return;
    };
    let n = |k: &str| usage[k].as_u64().unwrap_or(0);
    let (input, output) = (n("input_tokens"), n("output_tokens"));
    let (cache_read, cache_write) = (
        n("cache_read_input_tokens"),
        n("cache_creation_input_tokens"),
    );
    // A message's later lines may report a longer reply.
    t.usage.context_tokens = input + output + cache_read + cache_write;
    if let Some(id) = msg["id"].as_str()
        && !t.seen.insert(id.to_string())
    {
        return;
    }
    let u = &mut t.usage;
    u.input += input;
    u.output += output;
    u.cache_read += cache_read;
    u.cache_write += cache_write;
    u.model = Some(model.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(percent: f32, resets_at: u64) -> Option<Limit> {
        Some(Limit {
            percent,
            resets_at: Some(resets_at),
        })
    }

    fn values(l: Option<Limit>) -> Option<(f32, Option<u64>)> {
        l.map(|l| (l.percent, l.resets_at))
    }

    #[test]
    fn the_window_is_the_reported_one_or_follows_the_model() {
        let window = |model: &str, context_tokens, reported_window| {
            SessionUsage {
                model: Some(model.into()),
                context_tokens,
                reported_window,
                ..Default::default()
            }
            .context_window()
        };
        for model in [
            "claude-opus-5-6",
            "claude-sonnet-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-4-7",
            "global.anthropic.claude-opus-4-8",
            "claude-opus-4-6[1m]",
        ] {
            assert_eq!(window(model, 0, None), LARGE_WINDOW, "{model}");
        }
        for model in [
            "claude-opus-4-6",
            "claude-opus-4-20250514",
            "claude-sonnet-4-6",
            "claude-haiku-4-5-20251001",
            "claude-3-5-haiku-20241022",
            "another-model",
        ] {
            assert_eq!(window(model, 0, None), DEFAULT_WINDOW, "{model}");
        }
        assert_eq!(window("claude-opus-4-6", 200_001, None), LARGE_WINDOW);
        assert_eq!(window("claude-opus-5-6", 0, Some(200_000)), 200_000);
        assert_eq!(window("claude-opus-5-6", 0, Some(0)), LARGE_WINDOW);
    }

    #[test]
    fn the_compact_window_is_recovered_from_a_rounded_share() {
        let window = |tokens: u64, percent: Value| {
            compact_window(&serde_json::json!({
                "total_input_tokens": tokens,
                "used_percentage": percent,
            }))
        };
        for size in [DEFAULT_WINDOW, COMPACT_WINDOW, LARGE_WINDOW] {
            for tokens in [21_000, 114_400, 163_900] {
                let share = (tokens as f64 * 100.0 / size as f64).round();
                if share >= 5.0 {
                    assert_eq!(window(tokens, share.into()), Some(size), "{tokens}");
                }
            }
        }
        assert_eq!(window(300_000, 50.into()), Some(600_000));
        for (tokens, percent) in [(0, 0.into()), (900, 0.into()), (900, Value::Null)] {
            assert_eq!(window(tokens, percent), None);
        }
    }

    #[test]
    fn a_message_is_counted_once_but_its_last_line_sets_the_context() {
        let mut t = Tracker::default();
        for output in [1, 30] {
            let line = serde_json::json!({"type": "assistant", "message": {
                "id": "m1",
                "model": "claude-opus-5-6",
                "usage": {
                    "input_tokens": 2,
                    "cache_read_input_tokens": 100,
                    "output_tokens": output,
                },
            }});
            apply_line(&mut t, &line);
        }
        assert_eq!(t.usage.cache_read, 100);
        assert_eq!(t.usage.context_tokens, 132);
    }

    #[test]
    fn the_percentage_counts_up_to_compaction() {
        let usage = |model: &str, compact_window| SessionUsage {
            model: Some(model.into()),
            context_tokens: 183_500,
            compact_window,
            ..Default::default()
        };
        let current = usage("claude-opus-5-6", None);
        assert_eq!(current.compacts_at(), 367_000);
        assert_eq!(current.context_percent(), 50.0);
        let raised = usage("claude-opus-5-6", Some(LARGE_WINDOW));
        assert_eq!(raised.compacts_at(), 967_000);
        let older = usage("claude-opus-4-6", None);
        assert_eq!(older.compacts_at(), 167_000);
        assert_eq!(older.context_percent(), 100.0);
    }

    #[test]
    fn the_wait_doubles_up_to_an_hour() {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        for (streak, wait) in [(1, 5), (2, 10), (3, 20), (4, 40), (5, 60), (200, 60)] {
            assert_eq!(backoff(streak, None), minutes(wait), "{streak}");
        }
        assert_eq!(backoff(1, Some(Duration::ZERO)), minutes(5));
        assert_eq!(backoff(1, Some(minutes(90))), minutes(90));
        assert_eq!(backoff(1, Some(Duration::MAX)), RETRY_AFTER_MAX);
    }

    #[test]
    fn a_reported_window_replaces_only_an_older_or_lower_one() {
        let known = limit(40.0, 10_000);
        for (reported, expected) in [
            (limit(5.0, 10_061), limit(5.0, 10_061)),
            (limit(90.0, 9_939), known),
            (limit(41.0, 9_940), limit(41.0, 9_940)),
            (limit(39.0, 10_060), known),
            (None, known),
        ] {
            assert_eq!(values(merge_limit(known, reported)), values(expected));
        }
        assert_eq!(values(merge_limit(None, known)), values(known));
    }

    #[test]
    fn reports_may_lack_either_window() {
        let both = parse_limits(
            &serde_json::json!({"five_hour":{"used_percentage":14,"resets_at":1738425600},
                 "seven_day":{"used_percentage":48.5,"resets_at":1738857600}}),
        )
        .unwrap();
        assert_eq!(values(both.five_hour), values(limit(14.0, 1_738_425_600)));
        assert_eq!(values(both.weekly), values(limit(48.5, 1_738_857_600)));
        let weekly =
            parse_limits(&serde_json::json!({"seven_day":{"used_percentage":48}})).unwrap();
        assert!(weekly.five_hour.is_none());
        assert_eq!(values(weekly.weekly), Some((48.0, None)));
        let five_hour =
            parse_limits(&serde_json::json!({"five_hour":{"used_percentage":1}})).unwrap();
        assert!(five_hour.weekly.is_none());
        assert!(parse_limits(&serde_json::json!({})).is_none());
        assert!(parse_limits(&Value::Null).is_none());
    }

    #[test]
    fn windows_that_have_reset_are_dropped() {
        let plan = PlanUsage {
            five_hour: limit(80.0, 100),
            weekly: limit(30.0, 200),
        }
        .live(100);
        assert!(plan.five_hour.is_none());
        assert_eq!(values(plan.weekly), values(limit(30.0, 200)));
    }
}

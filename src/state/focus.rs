use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Entity, Subscription};
use serde::{Deserialize, Serialize};

use crate::backend::summary::{self, Summary};
use crate::backend::transcripts::{self, Recap};
use crate::model::{new_id, single_line};
use crate::runtime;
use crate::state::prefs::{self, PrefsStore};
use crate::state::sessions::SessionsStore;

const FILE_NAME: &str = "focus.json";
const TICK: Duration = Duration::from_secs(1);
const AGE_TICKS: u32 = 30;
const TRANSCRIPT_DELAY: Duration = Duration::from_millis(800);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Waiting {
    Finished,
    Permission,
    Question,
}

impl Waiting {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Finished => "focus.kind.finished",
            Self::Permission => "focus.kind.permission",
            Self::Question => "focus.kind.question",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub claude_id: String,
    pub project_id: String,
    pub session_name: String,
    pub cwd: PathBuf,
    pub kind: Waiting,
    #[serde(default)]
    pub prompt: String,
    pub since_ms: i64,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub summary: Option<Summary>,
    #[serde(skip)]
    pub ephemeral: bool,
    #[serde(skip)]
    pub turn: u64,
    #[serde(skip)]
    pub unsummarized: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Idea {
    pub id: String,
    pub text: String,
    pub project_id: String,
}

#[derive(Debug, Clone)]
pub enum FocusSignal {
    Turn(Box<Item>),
    Handled { claude_id: String },
    ProjectRemoved { project_id: String },
    Started { project_id: String, input: String },
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Board {
    pub waiting: Vec<Item>,
    pub parked: Vec<Idea>,
}

impl Board {
    pub fn item(&self, claude_id: &str) -> Option<&Item> {
        self.waiting.iter().find(|i| i.claude_id == claude_id)
    }

    fn item_for_turn(&mut self, claude_id: &str, turn: u64) -> Option<&mut Item> {
        self.waiting
            .iter_mut()
            .find(|i| i.claude_id == claude_id && i.turn == turn)
    }

    fn push(&mut self, mut item: Item) {
        if let Some(old) = self.item(&item.claude_id) {
            item.goal = old.goal.clone();
        }
        self.remove(&item.claude_id);
        self.waiting.insert(0, item);
    }

    fn remove(&mut self, claude_id: &str) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|i| i.claude_id != claude_id);
        self.waiting.len() != before
    }

    fn remove_project(&mut self, project_id: &str) {
        self.waiting.retain(|i| i.project_id != project_id);
        self.parked.retain(|i| i.project_id != project_id);
    }

    fn park(&mut self, text: &str, project_id: &str) -> bool {
        let text: String = single_line(text)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let text = text.trim().to_string();
        if text.is_empty() {
            return false;
        }
        self.parked.push(Idea {
            id: new_id("i"),
            text,
            project_id: project_id.to_string(),
        });
        true
    }

    fn started(&mut self, project_id: &str, input: &str) -> bool {
        let found = self
            .parked
            .iter()
            .position(|i| i.project_id == project_id && i.text == input);
        found.map(|at| self.parked.remove(at)).is_some()
    }

    fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            tracing::warn!("{} is unreadable: {e}", path.display());
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Self::default()
        })
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        let saved = Self {
            waiting: self
                .waiting
                .iter()
                .filter(|i| !i.ephemeral)
                .cloned()
                .collect(),
            parked: self.parked.clone(),
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&saved)?)?;
        std::fs::rename(&tmp, path)
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn path() -> Option<PathBuf> {
    Some(prefs::config_dir()?.join(FILE_NAME))
}

pub struct FocusStore {
    pub board: Board,
    sessions: Entity<SessionsStore>,
    prefs: Entity<PrefsStore>,
    turns: u64,
    _sub: Subscription,
}

impl FocusStore {
    pub fn new(
        sessions: Entity<SessionsStore>,
        prefs: Entity<PrefsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&sessions, |this, _, signal: &FocusSignal, cx| {
            this.apply(signal.clone(), cx)
        });
        cx.spawn(async move |this, cx| {
            let mut ticks = 0u32;
            loop {
                cx.background_executor().timer(TICK).await;
                ticks = ticks.wrapping_add(1);
                let alive = this.update(cx, |this, cx| {
                    this.summarize_unwatched(cx);
                    if ticks.is_multiple_of(AGE_TICKS) && !this.board.waiting.is_empty() {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            board: path().map(|p| Board::load(&p)).unwrap_or_default(),
            sessions,
            prefs,
            turns: 0,
            _sub: sub,
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = path()
            && let Err(e) = self.board.save(&path)
        {
            tracing::warn!("could not save the inbox: {e}");
        }
        cx.notify();
    }

    fn apply(&mut self, signal: FocusSignal, cx: &mut Context<Self>) {
        match signal {
            FocusSignal::Turn(item) => self.add(*item, cx),
            FocusSignal::Handled { claude_id } => self.dismiss(&claude_id, cx),
            FocusSignal::ProjectRemoved { project_id } => {
                self.board.remove_project(&project_id);
                self.changed(cx);
            }
            FocusSignal::Started { project_id, input } => {
                if self.board.started(&project_id, &input) {
                    self.changed(cx);
                }
            }
        }
    }

    fn add(&mut self, mut item: Item, cx: &mut Context<Self>) {
        self.turns += 1;
        item.turn = self.turns;
        item.since_ms = now_ms();
        let (claude_id, turn) = (item.claude_id.clone(), item.turn);
        self.board.push(item);
        self.changed(cx);
        if !self.prefs.read(cx).prefs.ai_summaries {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TRANSCRIPT_DELAY).await;
            let id = claude_id.clone();
            let recap = cx
                .background_executor()
                .spawn(async move { transcripts::recap(&id) })
                .await;
            if let Some(recap) = recap {
                this.update(cx, |this, cx| this.fill(&claude_id, turn, recap, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn fill(&mut self, claude_id: &str, turn: u64, recap: Recap, cx: &mut Context<Self>) {
        let Some(item) = self.board.item_for_turn(claude_id, turn) else {
            return;
        };
        if !recap.goal.is_empty() {
            item.goal = recap.goal;
        }
        item.result = recap.result;
        item.question = recap.question;
        item.unsummarized = (!recap.excerpt.is_empty()).then_some(recap.excerpt);
        self.changed(cx);
    }

    fn summarize_unwatched(&mut self, cx: &mut Context<Self>) {
        let prefs = &self.prefs.read(cx).prefs;
        if !prefs.ai_summaries {
            return;
        }
        let program = prefs.program().to_string();
        let language = match prefs.language.resolve() {
            crate::i18n::Lang::Es => "Spanish",
            crate::i18n::Lang::En => "English",
        };
        let sessions = self.sessions.read(cx);
        let due: Vec<(String, u64, String)> = self
            .board
            .waiting
            .iter_mut()
            .filter(|i| !sessions.watching(&i.claude_id))
            .filter_map(|i| Some((i.claude_id.clone(), i.turn, i.unsummarized.take()?)))
            .collect();
        for (claude_id, turn, excerpt) in due {
            let program = program.clone();
            cx.spawn(async move |this, cx| {
                let result =
                    runtime::run(
                        async move { summary::summarize(&program, &excerpt, language).await },
                    )
                    .await;
                match result {
                    Ok(summary) => {
                        this.update(cx, |this, cx| {
                            if let Some(item) = this.board.item_for_turn(&claude_id, turn) {
                                item.summary = Some(summary);
                                this.changed(cx);
                            }
                        })
                        .ok();
                    }
                    Err(e) => tracing::warn!("could not summarise a session: {e}"),
                }
            })
            .detach();
        }
    }

    pub fn dismiss(&mut self, claude_id: &str, cx: &mut Context<Self>) {
        if self.board.remove(claude_id) {
            self.changed(cx);
        }
    }

    pub fn park(&mut self, text: &str, project_id: &str, cx: &mut Context<Self>) {
        if self.board.park(text, project_id) {
            self.changed(cx);
        }
    }

    pub fn delete_idea(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.board.parked.len();
        self.board.parked.retain(|i| i.id != id);
        if self.board.parked.len() != before {
            self.changed(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(claude_id: &str, project_id: &str) -> Item {
        Item {
            claude_id: claude_id.into(),
            project_id: project_id.into(),
            session_name: "s".into(),
            cwd: PathBuf::from("p"),
            kind: Waiting::Finished,
            prompt: String::new(),
            since_ms: 1,
            goal: String::new(),
            result: String::new(),
            question: None,
            summary: None,
            ephemeral: false,
            turn: 0,
            unsummarized: None,
        }
    }

    #[test]
    fn one_item_per_conversation_newest_first() {
        let mut board = Board::default();
        board.push(Item {
            goal: "g".into(),
            result: "old".into(),
            ..item("a", "p")
        });
        board.push(item("b", "p"));
        board.push(item("a", "p"));
        let ids: Vec<_> = board.waiting.iter().map(|i| i.claude_id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(board.waiting[0].goal, "g");
        assert_eq!(board.waiting[0].result, "");
        assert!(board.remove("a"));
        assert!(!board.remove("a"));
    }

    #[test]
    fn ideas_are_one_line_and_leave_when_started() {
        let mut board = Board::default();
        assert!(!board.park("  \n ", "p"));
        assert!(board.park(" try\r\ndark\x1b mode ", "p"));
        let text = board.parked[0].text.clone();
        assert!(!text.chars().any(char::is_control));
        assert!(!board.started("other", &text));
        assert!(board.started("p", &text));
        assert!(board.parked.is_empty());
    }

    #[test]
    fn saved_boards_come_back_without_ephemeral_items() {
        let dir = std::env::temp_dir().join(format!("agentory-focus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let mut board = Board::default();
        board.push(item("kept", "p"));
        board.push(Item {
            ephemeral: true,
            ..item("gone", "p")
        });
        board.park("later", "p");
        board.save(&path).unwrap();
        let loaded = Board::load(&path);
        assert_eq!(loaded.waiting, vec![item("kept", "p")]);
        assert_eq!(loaded.parked, board.parked);

        std::fs::write(&path, "not json").unwrap();
        assert_eq!(Board::load(&path), Board::default());
        assert!(path.with_extension("json.bad").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn removing_a_project_drops_its_items_and_ideas() {
        let mut board = Board::default();
        board.push(item("a", "p"));
        board.push(item("b", "q"));
        board.park("x", "p");
        board.remove_project("p");
        assert_eq!(board.waiting.len(), 1);
        assert!(board.parked.is_empty());
    }
}

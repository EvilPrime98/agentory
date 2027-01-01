//! App state: one entity per data domain, reachable everywhere through the [`Stores`] global.

pub mod control_commands;
pub mod dispatch;
pub mod focus;
pub mod git;
pub mod live;
pub mod orchestrator;
pub mod plan;
pub mod prefs;
pub mod project_file;
pub mod projects;
pub mod review;
pub mod selfbuild;
pub mod sessions;
pub mod skills;
pub mod usage;
pub mod workflows;

use gpui::{App, AppContext as _, Entity, Global};

use crate::model::Folder;

/// Handles to the shared entities. Stored as a gpui `Global` so overlays and background tasks can
/// reach them without threading them through every constructor.
#[derive(Clone)]
pub struct Stores {
    pub focus: Entity<focus::FocusStore>,
    pub git: Entity<git::GitStore>,
    pub orchestrator: Entity<orchestrator::OrchestratorStore>,
    pub prefs: Entity<prefs::PrefsStore>,
    pub projects: Entity<projects::ProjectsStore>,
    pub review: Entity<review::ReviewStore>,
    pub selfbuild: Entity<selfbuild::SelfBuildStore>,
    pub sessions: Entity<sessions::SessionsStore>,
    pub speech: Entity<crate::speech::controller::SpeechController>,
    pub skills: Entity<skills::SkillsStore>,
    pub usage: Entity<usage::UsageStore>,
    pub workflows: Entity<workflows::WorkflowsStore>,
}

impl Global for Stores {}

impl Stores {
    pub fn folder(&self, project_id: &str, folder: Folder, cx: &App) -> String {
        let project = self.projects.read(cx).get(project_id);
        folder.resolve(
            project.and_then(|p| p.folder_override(folder)),
            self.prefs.read(cx).prefs.folder(folder),
        )
    }

    pub fn new(cx: &mut App) -> Self {
        let prefs = cx.new(|_| prefs::PrefsStore::load());
        prefs.update(cx, |p, cx| p.watch(cx));
        // Language follows the preference; changing it re-renders every window.
        let initial = prefs.read(cx).prefs.language;
        crate::i18n::set(initial);
        let mut last_language = initial;
        cx.observe(&prefs, move |prefs, cx| {
            let language = prefs.read(cx).prefs.language;
            if language != last_language {
                last_language = language;
                crate::i18n::apply(language, cx);
            }
        })
        .detach();
        // Same for the theme; System also follows OS appearance changes (see `AppRoot::new`).
        let initial_theme = prefs.read(cx).prefs.theme;
        crate::ui::theme::set_mode(initial_theme.resolve(cx.window_appearance()));
        let mut last_theme = initial_theme;
        cx.observe(&prefs, move |prefs, cx| {
            let theme = prefs.read(cx).prefs.theme;
            if theme != last_theme {
                last_theme = theme;
                crate::ui::theme::apply(theme, cx);
            }
        })
        .detach();
        let sessions = cx.new(sessions::SessionsStore::new);
        // Terminals follow the font size preference whichever page is mounted.
        let sessions_for_font = sessions.clone();
        cx.observe(&prefs, move |prefs, cx| {
            let size = prefs.read(cx).prefs.terminal_font_size;
            sessions_for_font.update(cx, |s, cx| s.set_font_size(size, cx));
        })
        .detach();
        let usage = cx.new(|cx| usage::UsageStore::new(sessions.clone(), cx));
        let selfbuild = cx.new(|cx| selfbuild::SelfBuildStore::new(prefs.clone(), cx));
        let speech = cx.new(|cx| {
            crate::speech::controller::SpeechController::new(sessions.clone(), prefs.clone(), cx)
        });
        let focus = cx.new(|cx| focus::FocusStore::new(sessions.clone(), prefs.clone(), cx));
        let orchestrator = cx
            .new(|cx| orchestrator::OrchestratorStore::new(&sessions, &speech, prefs.clone(), cx));
        Self {
            orchestrator,
            focus,
            git: cx.new(|_| git::GitStore::default()),
            prefs,
            selfbuild,
            review: cx.new(|_| review::ReviewStore::default()),
            projects: cx.new(|cx| {
                let mut store = projects::ProjectsStore::load();
                store.watch(cx);
                store
            }),
            sessions,
            speech,
            skills: cx.new(|_| skills::SkillsStore::default()),
            usage,
            workflows: cx.new(|_| workflows::WorkflowsStore::default()),
        }
    }
}

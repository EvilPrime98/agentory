use gpui::{
    AnyElement, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*, px,
};

use crate::backend::account::{self, Account, Profile, State};
use crate::i18n::{t, t_args, t_n};
use crate::model::GitAuthor;
use crate::route::{Navigate, Route};
use crate::runtime;
use crate::state::{Stores, sessions};
use crate::ui::command_editor::field;
use crate::ui::components::button::{ButtonVariant, button};
use crate::ui::components::card::{card, row_base};
use crate::ui::components::icon_button::glyph_button;
use crate::ui::components::note::muted_note;
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::text_input::{TextInput, TextInputEvent};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme;
use crate::ui::toast;

struct Loaded {
    accounts: Option<Vec<Account>>,
    ssh_remote: bool,
    machine_author: Option<GitAuthor>,
}

pub struct AccountsPage {
    scrollbar: Scrollbar,
    stores: Stores,
    project_id: String,
    loaded: Option<Loaded>,
    name: Entity<TextInput>,
    email: Entity<TextInput>,
    shown_author: Option<GitAuthor>,
    generation: u64,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Navigate> for AccountsPage {}

fn warning(text: String) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(
            icon(Icon::Warning, px(14.0))
                .flex_none()
                .mt(px(2.0))
                .text_color(theme::warning()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(theme::TEXT_SM)
                .child(text),
        )
        .into_any_element()
}

fn tag(text: String, color: gpui::Rgba) -> AnyElement {
    div()
        .text_size(theme::TEXT_XS)
        .text_color(color)
        .child(text)
        .into_any_element()
}

impl AccountsPage {
    pub fn new(stores: Stores, project_id: String, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| TextInput::new("", cx).joining_lines());
        let email = cx.new(|cx| TextInput::new("", cx).joining_lines());
        let mut subs = vec![
            cx.observe(&stores.projects, |this, _, cx| {
                this.follow_saved_author(cx);
                cx.notify();
            }),
            cx.observe(&stores.sessions, |_, _, cx| cx.notify()),
        ];
        for input in [&name, &email] {
            subs.push(cx.subscribe(input, |this, _, ev: &TextInputEvent, cx| {
                if matches!(ev, TextInputEvent::Submit) {
                    this.save_author(cx);
                }
            }));
        }
        let mut this = Self {
            scrollbar: Scrollbar::new(),
            stores,
            project_id,
            loaded: None,
            name,
            email,
            shown_author: None,
            generation: 0,
            _subs: subs,
        };
        this.follow_saved_author(cx);
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.stores.projects.read(cx).path_of(&self.project_id) else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        self.loaded = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let loaded = runtime::run(async move {
                let (accounts, ssh_remote, machine_author) = tokio::join!(
                    account::list(),
                    account::has_ssh_remote(&dir),
                    account::machine_author(&dir)
                );
                Loaded {
                    accounts,
                    ssh_remote,
                    machine_author,
                }
            })
            .await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.loaded = Some(loaded);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn choose(&mut self, login: Option<String>, cx: &mut Context<Self>) {
        let id = self.project_id.clone();
        self.stores
            .projects
            .update(cx, |p, cx| p.set_github_account(&id, login, cx));
    }

    fn saved_author(&self, cx: &Context<Self>) -> Option<GitAuthor> {
        let projects = self.stores.projects.read(cx);
        projects.get(&self.project_id)?.git_author.clone()
    }

    fn fill_author(&mut self, author: Option<GitAuthor>, cx: &mut Context<Self>) {
        let (name, email) = author
            .as_ref()
            .map(|a| (a.name.clone(), a.email.clone()))
            .unwrap_or_default();
        self.name.update(cx, |i, cx| i.set_value(name, cx));
        self.email.update(cx, |i, cx| i.set_value(email, cx));
        self.shown_author = author;
    }

    /// Refills only when the saved author changes, so other project changes keep what is typed.
    fn follow_saved_author(&mut self, cx: &mut Context<Self>) {
        let saved = self.saved_author(cx);
        if saved != self.shown_author {
            self.fill_author(saved, cx);
        }
    }

    fn save_author(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().to_string();
        let email = self.email.read(cx).value().to_string();
        let author = if name.trim().is_empty() && email.trim().is_empty() {
            None
        } else {
            let Some(author) = GitAuthor::parse(&name, &email) else {
                toast::invalid(cx, t("accounts.author.invalid"));
                return;
            };
            Some(author)
        };
        self.store_author(author, cx);
    }

    fn store_author(&mut self, author: Option<GitAuthor>, cx: &mut Context<Self>) {
        // Shows the cleaned values even when they match what was already saved.
        self.fill_author(author.clone(), cx);
        let id = self.project_id.clone();
        self.stores
            .projects
            .update(cx, |p, cx| p.set_git_author(&id, author, cx));
    }

    fn add_account(&self, cx: &mut Context<Self>) {
        cx.emit(Navigate(Route::Sessions));
        sessions::begin_gh_login(&self.project_id, cx);
    }

    fn option(
        &self,
        index: usize,
        login: Option<String>,
        label: String,
        selected: bool,
        tags: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dot = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if selected {
                theme::accent()
            } else {
                theme::border_strong()
            })
            .when(selected, |s| {
                s.child(div().size(px(8.0)).rounded(px(4.0)).bg(theme::accent()))
            });
        row_base(index)
            .id(("account", index))
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()))
            .on_click(cx.listener(move |this, _, _, cx| this.choose(login.clone(), cx)))
            .child(dot)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_MD)
                    .child(label),
            )
            .children(tags)
            .into_any_element()
    }

    fn accounts_card(&self, saved: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        let refresh = glyph_button("accounts-refresh", Icon::Refresh, move |_, _, cx| {
            this.update(cx, |this, cx| this.refresh(cx))
        })
        .into_any_element();
        let mut rows = vec![self.option(
            0,
            None,
            t("accounts.global"),
            saved.is_none(),
            Vec::new(),
            cx,
        )];
        match self.loaded.as_ref().map(|l| l.accounts.as_deref()) {
            None => rows.push(muted_note(t("accounts.loading").into()).into_any_element()),
            Some(None) => {
                rows.push(muted_note(t("accounts.no_gh").into()).into_any_element());
            }
            Some(Some(accounts)) => {
                for account in accounts {
                    let mut tags = Vec::new();
                    if account.global {
                        tags.push(tag(t("accounts.is_global"), theme::text_muted()));
                    }
                    if account.state == State::Rejected {
                        tags.push(tag(t("accounts.rejected_tag"), theme::error()));
                    }
                    rows.push(self.option(
                        rows.len(),
                        Some(account.login.clone()),
                        account.login.clone(),
                        saved == Some(account.login.as_str()),
                        tags,
                        cx,
                    ));
                }
                if accounts.is_empty() {
                    rows.push(muted_note(t("accounts.none").into()).into_any_element());
                }
                if let Some(login) = saved
                    && !accounts.iter().any(|a| a.login == login)
                {
                    let tags = vec![tag(t("accounts.signed_out_tag"), theme::error())];
                    let (login, label) = (login.to_string(), login.to_string());
                    rows.push(self.option(rows.len(), Some(login), label, true, tags, cx));
                }
            }
        }
        card(&t("accounts.title"), None, Some(refresh), rows).into_any_element()
    }

    fn author_card(&self, saved: Option<&GitAuthor>, cx: &mut Context<Self>) -> AnyElement {
        let machine = self.loaded.as_ref().map(|l| l.machine_author.as_ref());
        let (name_hint, email_hint) = machine
            .flatten()
            .map(|a| (a.name.clone(), a.email.clone()))
            .unwrap_or_default();
        self.name.update(cx, |i, _| i.set_placeholder(name_hint));
        self.email.update(cx, |i, _| i.set_placeholder(email_hint));
        let using =
            |key: &str, a: &GitAuthor| t_args(key, &[("name", &a.name), ("email", &a.email)]);
        let applies = match (saved, machine) {
            (Some(author), _) => Some(using("accounts.author.using", author)),
            (None, Some(Some(author))) => Some(using("accounts.author.using_git", author)),
            (None, Some(None)) => Some(t("accounts.author.git_unset")),
            (None, None) => None,
        };
        let mut body = vec![
            field(t("accounts.author.name").into(), self.name.clone()).into_any_element(),
            field(t("accounts.author.email").into(), self.email.clone()).into_any_element(),
        ];
        body.extend(applies.map(|text| {
            div()
                .text_size(theme::TEXT_SM)
                .child(text)
                .into_any_element()
        }));
        body.push(muted_note(t("accounts.author.hint").into()).into_any_element());
        body.push(
            div()
                .flex()
                .gap(px(8.0))
                .child(button(
                    "accounts-author-save",
                    t("common.save"),
                    ButtonVariant::Classic,
                    cx.listener(|this, _, _, cx| this.save_author(cx)),
                ))
                .when(saved.is_some(), |s| {
                    s.child(button(
                        "accounts-author-reset",
                        t("accounts.author.reset"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| this.store_author(None, cx)),
                    ))
                })
                .into_any_element(),
        );
        card(&t("accounts.author.title"), None, None, body).into_any_element()
    }

    fn status_card(&self, profile: &Profile, cx: &mut Context<Self>) -> AnyElement {
        let saved = profile.login.as_deref();
        let mut body = vec![
            div()
                .text_size(theme::TEXT_SM)
                .child(match saved {
                    Some(login) => t_args("accounts.using", &[("login", login)]),
                    None => t("accounts.using_global"),
                })
                .into_any_element(),
        ];
        if let (Some(login), Some(loaded)) = (saved, &self.loaded) {
            let state = loaded
                .accounts
                .as_ref()
                .and_then(|all| all.iter().find(|a| a.login == login))
                .map(|a| a.state);
            let key = match state {
                None => Some("accounts.warn.signed_out"),
                Some(State::Rejected) => Some("accounts.warn.rejected"),
                Some(State::Unknown) => Some("accounts.warn.unchecked"),
                Some(State::Ok) => None,
            };
            if let Some(key) = key {
                body.push(warning(t_args(key, &[("login", login)])));
            }
            if loaded.ssh_remote {
                body.push(warning(t_args("accounts.warn.ssh", &[("login", login)])));
            }
        }
        let stale = self
            .stores
            .sessions
            .read(cx)
            .on_other_account(&self.project_id, profile);
        if stale > 0 {
            body.push(warning(t_n("accounts.warn.stale", stale)));
        }
        card("", None, None, body).into_any_element()
    }
}

impl Render for AccountsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self
            .stores
            .projects
            .read(cx)
            .get(&self.project_id)
            .map(Profile::of)
            .unwrap_or_default();
        let accounts = self.accounts_card(profile.login.as_deref(), cx);
        let author = self.author_card(profile.author.as_ref(), cx);
        let status = self.status_card(&profile, cx);
        self.scrollbar.overlay(
            div()
                .id("accounts-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .items_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(720.0))
                        .p(px(24.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_size(theme::TEXT_XL)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(t("accounts.title")),
                        )
                        .child(muted_note(t("accounts.intro").into()))
                        .child(accounts)
                        .child(author)
                        .child(status)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap(px(4.0))
                                .child(button(
                                    "accounts-add",
                                    t("accounts.add"),
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, _, cx| this.add_account(cx)),
                                ))
                                .child(muted_note(t("accounts.add_hint").into())),
                        ),
                ),
        )
    }
}

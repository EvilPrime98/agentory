mod composer;
mod navigate;
mod prompts;
mod timeline;
mod tools;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, ClipboardItem, Context, CursorStyle, Entity, ExternalPaths, FocusHandle, Focusable,
    FollowMode, InteractiveElement, IntoElement, KeyDownEvent, ListAlignment, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, canvas, div, list, point,
    prelude::*, px,
};

use crate::backend::completions::{Index, Trigger};
use crate::backend::transcripts::{self, ChatItem, Tail};
use crate::i18n::{t, t_args};
use crate::model::SessionStatus;
use crate::state::Stores;
use crate::state::live::Live;
use crate::state::prefs::SessionView;
use crate::ui::components::button::small_button;
use crate::ui::components::markdown::markdown_selectable;
use crate::ui::components::scrollbar::Scrollbar;
use crate::ui::components::selectable::{Pos, Registry, Sink, ordered};
use crate::ui::components::text_area::{TextArea, TextAreaEvent};
use crate::ui::terminal::Terminal;
use crate::ui::theme;

use composer::Picker;
use navigate::{Find, Palette};
pub(crate) use prompts::{Prompt, detect_prompt, dialog_open};
use timeline::{Entry, Row, SUBAGENT, Timeline};

const POLL: Duration = Duration::from_millis(400);
/// Rows drawn beyond the viewport, so scrolling has them ready.
const OVERDRAW: f32 = 600.0;
const GRAB_SLOP: f32 = 28.0;
const DRAWER_H: f32 = 320.0;

pub struct ChatView {
    stores: Stores,
    session_id: String,
    claude_id: String,
    terminal: Entity<Terminal>,
    live: Entity<Live>,
    timeline: Timeline,
    rows: Vec<Row>,
    list: ListState,
    scrollbar: Scrollbar<ListState>,
    expanded: HashSet<String>,
    subagents: HashMap<String, Vec<(String, String)>>,
    cards: HashMap<u64, prompts::CardState>,
    composer: Entity<TextArea>,
    prompt: Option<Prompt>,
    screen_dialog: bool,
    drawer_pinned: bool,
    drawer_dismissed: bool,
    refused: bool,
    caught_up: bool,
    index: Option<Arc<Index>>,
    menu_sel: usize,
    picker: Option<Picker>,
    history_search: bool,
    dismissed: Option<Trigger>,
    history: Option<usize>,
    find: Option<Find>,
    palette: Option<Palette>,
    changes_open: bool,
    blocks: Registry,
    selection: Option<(Pos, Pos)>,
    dragging: bool,
    pointer: gpui::Point<gpui::Pixels>,
    _task: Task<()>,
    _index_task: Task<()>,
    _subs: [Subscription; 3],
}

fn duration_text(ms: u64) -> String {
    let secs = ms / 1000;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

impl ChatView {
    pub fn new(
        stores: Stores,
        session_id: String,
        claude_id: String,
        terminal: Entity<Terminal>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (cwd, live) = stores
            .sessions
            .read(cx)
            .get(&session_id)
            .map(|s| (s.cwd.clone(), s.live.clone()))
            .unwrap_or_else(|| (Default::default(), cx.new(|_| Live::default())));
        let composer = cx.new(|cx| TextArea::new(cx).submit_on_enter());
        let draft = live.read(cx).draft.clone();
        if !draft.is_empty() {
            composer.update(cx, |c, cx| c.set_text(&draft, cx));
        }
        let sub = cx.subscribe(&composer, |this, _, ev: &TextAreaEvent, cx| match ev {
            TextAreaEvent::Submit => this.send(cx),
            TextAreaEvent::Changed => {
                this.menu_sel = 0;
                this.dismissed = None;
                this.history = None;
                this.picker = None;
                this.save_draft(cx);
            }
            TextAreaEvent::Save => {}
        });
        let observe = cx.observe(&composer, |_, _, cx| cx.notify());
        let observe_live = cx.observe(&live, |_, _, cx| cx.notify());
        let index_task = cx.spawn(async move |this, cx| {
            let index = cx
                .background_executor()
                .spawn(async move { Index::build(&cwd) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.index = Some(Arc::new(index));
                cx.notify();
            });
        });
        let tailed = claude_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut tail = Tail::new(tailed.clone());
            loop {
                let Ok(agents) = this.update(cx, |this, _| this.watched_agents()) else {
                    break;
                };
                let id = tailed.clone();
                let (back, reset, items, calls) = cx
                    .background_executor()
                    .spawn(async move {
                        let items = tail.poll();
                        let reset = tail.take_reset();
                        let calls: Vec<_> = agents
                            .into_iter()
                            .map(|a| {
                                let calls = transcripts::subagent_calls(&id, &a);
                                (a, calls)
                            })
                            .collect();
                        (tail, reset, items, calls)
                    })
                    .await;
                tail = back;
                let updated = this.update(cx, |this, cx| {
                    if reset {
                        this.reset();
                        cx.notify();
                    }
                    for (agent, calls) in calls {
                        if this.subagents.get(&agent) != Some(&calls) {
                            this.subagents.insert(agent, calls);
                            cx.notify();
                        }
                    }
                    this.refresh(items, cx);
                });
                if updated.is_err() {
                    break;
                }
                cx.background_executor().timer(POLL).await;
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            stores,
            session_id,
            claude_id,
            terminal,
            live,
            timeline: Timeline::default(),
            rows: Vec::new(),
            scrollbar: Scrollbar::for_list(list.clone()),
            list,
            expanded: HashSet::new(),
            subagents: HashMap::new(),
            cards: HashMap::new(),
            composer,
            prompt: None,
            screen_dialog: false,
            drawer_pinned: false,
            drawer_dismissed: false,
            refused: false,
            caught_up: false,
            index: None,
            menu_sel: 0,
            picker: None,
            history_search: false,
            dismissed: None,
            history: None,
            find: None,
            palette: None,
            changes_open: false,
            blocks: Registry::default(),
            selection: None,
            dragging: false,
            pointer: point(px(0.0), px(0.0)),
            _index_task: index_task,
            _task: task,
            _subs: [sub, observe, observe_live],
        }
    }

    pub fn claude_id(&self) -> &str {
        &self.claude_id
    }

    fn status(&self, cx: &gpui::App) -> SessionStatus {
        self.stores
            .sessions
            .read(cx)
            .get(&self.session_id)
            .map_or(SessionStatus::Exited, |s| s.status)
    }

    fn reset(&mut self) {
        self.timeline = Timeline::default();
        self.rows.clear();
        self.list.reset(0);
        self.blocks.reset();
        self.selection = None;
        self.caught_up = false;
        self.follow_tail();
    }

    fn watched_agents(&self) -> Vec<String> {
        self.timeline
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Tool(t)
                    if SUBAGENT.contains(&t.name.as_str()) && self.expanded.contains(&t.id) =>
                {
                    Some(t.id.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn refresh(&mut self, items: Vec<ChatItem>, cx: &mut Context<Self>) {
        let mut changed = !items.is_empty();
        let mut settled = Vec::new();
        for item in items {
            if let ChatItem::Assistant(text) = &item {
                self.live.update(cx, |live, _| live.finish_stream(text));
            }
            let answered = self.timeline.apply(item);
            if let Some(at) = answered.filter(|_| self.caught_up)
                && let Entry::Tool(tool) = &self.timeline.entries[at]
            {
                settled.push((tool.name.clone(), tool.args()));
            }
        }
        self.caught_up = true;
        for (tool, input) in settled {
            let session = self.session_id.clone();
            self.stores
                .sessions
                .update(cx, |s, cx| s.settle_request(&session, &tool, &input, cx));
        }

        let status = self.status(cx);
        let screen = self.terminal.read(cx).screen_text();
        let asked = !self.live.read(cx).requests.is_empty();
        let prompt = (status == SessionStatus::NeedsInput && !asked)
            .then(|| detect_prompt(&screen))
            .flatten();
        let dialog = status != SessionStatus::Exited && dialog_open(&screen);
        if prompt != self.prompt || dialog != self.screen_dialog {
            self.prompt = prompt;
            self.screen_dialog = dialog;
            changed = true;
        }
        if !dialog {
            self.drawer_dismissed = false;
        }
        if self.refused && !self.blocked(cx) {
            self.refused = false;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn sync_rows(&mut self, cx: &gpui::App) {
        let status = self.status(cx);
        let live = self.live.read(cx);
        let mut rows = self.timeline.entry_rows();
        if live.stream.is_some() {
            rows.push(Row::Stream);
        }
        rows.extend(live.requests.iter().map(|r| Row::Request(r.id)));
        let waiting = !live.requests.is_empty();
        let question = self
            .timeline
            .open_question()
            .filter(|_| !waiting && status != SessionStatus::Exited);
        match question {
            Some(at) => rows.push(Row::Question(at)),
            None if !waiting && self.prompt.is_some() => rows.push(Row::Screen),
            None => {}
        }
        if status == SessionStatus::Working && !waiting && self.prompt.is_none() {
            rows.push(Row::Working);
        }
        if status == SessionStatus::Exited {
            rows.push(Row::Exited);
        }
        if rows.is_empty() {
            rows.push(Row::Empty);
        }
        let same = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(a, b)| a == b)
            .count();
        if same != self.rows.len() || same != rows.len() {
            self.list.splice(same..self.rows.len(), rows.len() - same);
            self.rows = rows;
        }
    }

    fn follow_tail(&mut self) {
        self.list.set_follow_mode(FollowMode::Tail);
    }

    fn drawer_open(&self) -> bool {
        // A dialog no card can answer shows the terminal by itself.
        let carded = matches!(self.prompt, Some(Prompt::Permission { .. }));
        self.drawer_pinned
            || (self.screen_dialog && !self.drawer_dismissed && !carded && self.cards.is_empty())
    }

    pub(super) fn show_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drawer_pinned = true;
        let handle = self.terminal.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    fn toggle_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawer_open() {
            self.drawer_pinned = false;
            self.drawer_dismissed = true;
            self.focus_composer(window, cx);
            cx.notify();
        } else {
            self.show_drawer(window, cx);
        }
    }

    fn open_terminal_view(&mut self, cx: &mut Context<Self>) {
        let id = self.session_id.clone();
        self.stores
            .sessions
            .update(cx, |s, cx| s.set_view(&id, SessionView::Terminal, cx));
    }

    fn autoscroll(&mut self, cx: &mut Context<Self>) {
        let view = self.list.viewport_bounds();
        let y = self.pointer.y;
        let past = if y < view.top() {
            f32::from(view.top() - y)
        } else if y > view.bottom() {
            -f32::from(y - view.bottom())
        } else {
            return;
        };
        let step = (past.abs() * 10.0).clamp(80.0, 4000.0) / 60.0;
        self.list.scroll_by(px(-past.signum() * step));
        if let Some(head) = self.blocks.hit(self.pointer, None)
            && let Some((anchor, _)) = self.selection
        {
            self.selection = Some((anchor, head));
        }
        cx.notify();
    }

    fn sink(&self, entry: usize) -> Sink {
        Sink::new(
            &self.blocks,
            entry,
            self.selection.map(|(a, b)| ordered(a, b)),
        )
    }

    fn hover_button(
        id: (&'static str, usize),
        label: String,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .invisible()
            .group_hover("message", |s| s.visible())
            .px(px(6.0))
            .rounded(px(4.0))
            .text_size(px(11.0))
            .text_color(theme::text_muted())
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover_soft()).text_color(theme::text()))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }

    fn copy_button(id: (&'static str, usize), text: &str) -> AnyElement {
        let text = text.to_string();
        Self::hover_button(id, t("chat.copy"), move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
        })
    }

    fn assistant_bubble(&self, text: &str, ix: usize, finished: bool) -> AnyElement {
        let sink = self.sink(ix);
        div()
            .group("message")
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .bg(theme::bg_panel())
                    .shadow(theme::shadow_raised())
                    .cursor(CursorStyle::IBeam)
                    .border_1()
                    .border_color(theme::border_subtle())
                    .child(markdown_selectable(text, &sink)),
            )
            .when(finished, |d| d.child(Self::copy_button(("copy", ix), text)))
            .child(sink.marker())
            .into_any_element()
    }

    fn entry_view(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let muted = |text: String| {
            div()
                .text_size(px(12.0))
                .text_color(theme::text_muted())
                .child(text)
        };
        match &self.timeline.entries[ix] {
            Entry::User(text) => {
                let sink = self.sink(ix);
                let edited = text.clone();
                div()
                    .group("message")
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(
                        div()
                            .max_w(px(560.0))
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(10.0))
                            .bg(theme::accent_soft())
                            .cursor(CursorStyle::IBeam)
                            .text_size(px(13.0))
                            .child(sink.text(text.clone(), Vec::new())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .child(Self::hover_button(
                                ("edit", ix),
                                t("chat.edit_from_here"),
                                cx.listener(move |this, _, window, cx| {
                                    this.edit_from_here(&edited, window, cx)
                                }),
                            ))
                            .child(Self::copy_button(("copy", ix), text)),
                    )
                    .child(sink.marker())
                    .into_any_element()
            }
            Entry::Assistant(text) => self.assistant_bubble(text, ix, true),
            Entry::Tool(tool) => self.tool_card(tool, cx),
            Entry::Command { name, args } => {
                let line = if name == "!" {
                    format!("! {args}")
                } else {
                    format!("{name} {args}")
                };
                div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w(px(560.0))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(theme::border_subtle())
                            .font_family(theme::FONT)
                            .text_size(px(12.0))
                            .child(line.trim().to_string()),
                    )
                    .into_any_element()
            }
            Entry::Output { text, is_error } => tools::code_box(
                text,
                if *is_error {
                    theme::error()
                } else {
                    theme::text_secondary()
                },
            ),
            Entry::Turn { duration_ms, files } => {
                let key = format!("turn-{ix}");
                let open = self.expanded.contains(&key);
                let mut label = t_args("chat.turn.took", &[("time", &duration_text(*duration_ms))]);
                if !files.is_empty() {
                    let count = t_args("chat.turn.files", &[("count", &files.len().to_string())]);
                    label = format!("{label} · {count}");
                }
                muted(label)
                    .id(("turn", ix))
                    .when(!files.is_empty(), |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&key, cx)))
                    })
                    .when(open, |d| {
                        d.children(files.iter().map(|f| div().pl(px(12.0)).child(f.clone())))
                    })
                    .into_any_element()
            }
            Entry::Compacted => muted(t("chat.compacted")).into_any_element(),
            Entry::PrLink { number, url } => {
                let url = url.clone();
                div()
                    .flex()
                    .child(small_button(
                        ("pr", ix),
                        t_args("chat.pr", &[("number", &number.to_string())]),
                        move |_, _, cx| cx.open_url(&url),
                    ))
                    .into_any_element()
            }
        }
    }

    fn row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        let muted = |text: String| {
            div()
                .text_size(px(12.0))
                .text_color(theme::text_muted())
                .child(text)
                .into_any_element()
        };
        let found = self.found();
        let mut marked = false;
        let content = match row {
            Row::Entry(at) => {
                marked = found == Some(at);
                self.entry_view(at, cx)
            }
            Row::Group(start, end) => {
                marked = found.is_some_and(|f| (start..end).contains(&f));
                self.group_row(start, end, cx)
            }
            Row::Stream => match &self.live.read(cx).stream {
                Some(stream) => {
                    let text = stream.text.clone();
                    self.assistant_bubble(&text, self.timeline.entries.len(), false)
                }
                None => div().into_any_element(),
            },
            Row::Request(id) => self.request_card(id, cx),
            Row::Question(at) => match &self.timeline.entries[at] {
                Entry::Tool(tool) => {
                    let input = tool.args();
                    self.unhooked_question(&input, cx)
                }
                _ => div().into_any_element(),
            },
            Row::Screen => match self.prompt.clone() {
                Some(prompt) => self.screen_card(&prompt, cx),
                None => div().into_any_element(),
            },
            Row::Working => muted(t("chat.working")),
            Row::Exited => muted(t("chat.exited")),
            Row::Empty => muted(t("chat.empty")),
        };
        div()
            .id(("row", ix))
            .w_full()
            .px(px(16.0))
            .py(px(5.0))
            .border_l_2()
            .border_color(if marked {
                gpui::rgb_to_hsla(theme::accent())
            } else {
                gpui::transparent_black()
            })
            .child(content)
            .into_any_element()
    }

    fn drawer(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .h(px(DRAWER_H))
            .border_t_1()
            .border_color(theme::border_strong())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(4.0))
                    .text_size(px(12.0))
                    .text_color(theme::text_muted())
                    .child(t("chat.bar.terminal"))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(small_button(
                                "drawer-full",
                                t("chat.dialog.open_terminal"),
                                cx.listener(|this, _, _, cx| this.open_terminal_view(cx)),
                            ))
                            .child(small_button(
                                "drawer-close",
                                t("common.close"),
                                cx.listener(|this, _, window, cx| this.toggle_drawer(window, cx)),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(self.terminal.clone()),
            )
            .into_any_element()
    }
}

fn drag_tracker(
    dragging: bool,
    on_move: impl Fn(&MouseMoveEvent, &mut Window, &mut gpui::App) + 'static,
    on_up: impl Fn(&MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            if dragging {
                window.set_window_cursor_style(CursorStyle::IBeam);
            }
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                if phase.bubble() {
                    on_move(ev, window, cx);
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase.bubble() {
                    on_up(ev, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

impl Focusable for ChatView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.composer.read(cx).focus_handle(cx)
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.dragging {
            self.autoscroll(cx);
        }
        self.blocks.new_frame();
        self.sync_cards(cx);
        self.sync_rows(cx);

        let view = cx.entity();
        let conversation = list(self.list.clone(), move |ix, _, cx| {
            view.update(cx, |this, cx| this.row(ix, cx))
        })
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right_0()
        .py(px(10.0));

        let latest = (!self.list.is_following_tail()).then(|| {
            div()
                .absolute()
                .bottom(px(10.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    small_button(
                        "chat-latest",
                        t("chat.latest"),
                        cx.listener(|this, _, _, cx| {
                            this.follow_tail();
                            cx.notify();
                        }),
                    )
                    .bg(theme::bg_modal())
                    .shadow(theme::shadow_float())
                    .occlude(),
                )
        });

        let area = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.pointer = ev.position;
                    this.selection = this
                        .blocks
                        .hit(ev.position, Some(GRAB_SLOP))
                        .map(|p| (p, p));
                    this.dragging = this.selection.is_some();
                    cx.notify();
                }),
            )
            .child(conversation)
            .children(self.scrollbar.bar())
            .child(drag_tracker(
                self.dragging,
                cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if !this.dragging {
                        return;
                    }
                    if ev.pressed_button != Some(MouseButton::Left) {
                        this.dragging = false;
                        cx.notify();
                        return;
                    }
                    this.pointer = ev.position;
                    if let Some(head) = this.blocks.hit(ev.position, None)
                        && let Some((anchor, _)) = this.selection
                    {
                        this.selection = Some((anchor, head));
                    }
                    cx.notify();
                }),
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.dragging {
                        this.dragging = false;
                        if this.selection.is_some_and(|(a, b)| a == b) {
                            this.selection = None;
                        }
                        cx.notify();
                    }
                }),
            ))
            .children(latest)
            .children(self.palette_view(cx));

        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let ks = &e.keystroke;
                let m = &ks.modifiers;
                let chord = (m.control || m.platform) && !m.alt && !m.shift;
                match ks.key.as_str() {
                    "f" if chord => this.open_find(window, cx),
                    "k" if chord => this.open_palette(window, cx),
                    "r" if chord => this.search_history(cx),
                    "up" | "down" if m.alt && !m.control && !m.shift => {
                        this.jump_prompt(ks.key == "down", cx)
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .children(self.find_bar(cx))
            .child(area)
            .children(self.changes_panel(cx))
            .child(self.composer_area(cx));

        div()
            .id("chat")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(theme::bg_app())
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.attach(paths.paths(), window, cx)
            }))
            .child(main)
            .when(self.drawer_open(), |d| d.child(self.drawer(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::duration_text;

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(4_200), "4s");
        assert_eq!(duration_text(1_149_489), "19m 9s");
        assert_eq!(duration_text(3_720_000), "1h 2m");
    }
}

use std::{
    path::{MAIN_SEPARATOR, Path},
    time::Instant,
};

use ely_gpui_component::{
    buttons::{ButtonVariant, IconButton},
    forms::{Input, TextInput},
    i18n::{I18n, text},
    lists::ListItem,
    primitives::{Icon, IconName, Tooltip},
    theme::{ActiveTheme, ControlSize, IconSize, Radius},
};
use gpui::{
    AnyElement, App, Entity, MouseButton, ObjectFit, Rems, StyledImage, Subscription, div, img,
    prelude::*, rems,
};

use crate::{
    agents::{self, Agent, Pose, Status},
    term::{Record, State, TerminalView},
    workspace::{Drawer, TITLE, Workspace},
};

pub(crate) mod compact;
mod drag;
mod link;
pub mod menu;
pub use link::LinkId;
mod status;
pub mod task;

#[cfg(test)]
use status::LISTED;
use status::hover;
pub use status::line;
pub mod orb;
mod panes;

pub use panes::{Layout, Pane, Program, Toward};

pub use drag::{Moving, after_move, row};

use orb::Look;

/// A row of the sessions column: one or more panes, one of them focused.
pub struct Session {
    /// Its hooks report under this; it names the session whichever pane comes or goes.
    pub id: u64,
    pub link_id: LinkId,
    /// The coding agent it runs, if any, in its first pane.
    pub agent: Option<Agent>,
    pub panes: Vec<Pane>,
    pub layout: Layout,
    /// The pane that takes the keys, as its place in `panes`.
    pub focused: usize,
    /// The name the user gave it; empty leaves the title to its program.
    pub name: String,
    /// The field its row shows while the user renames it.
    pub editing: Option<(Entity<TextInput>, Subscription)>,
    /// A bell rang while it was hidden.
    pub bell: bool,
    /// The user's own shell under its terminal, once opened.
    pub drawer: Option<Drawer>,
    /// A line to type at its first prompt: a restored agent's resume.
    pub pending: Option<String>,
    /// It started waiting on the user while hidden.
    pub waiting: bool,
    /// The look its mark shows, and since when.
    pub look: Option<(Look, Instant)>,
    /// What its hooked agents did, kept after they leave.
    pub log: agents::timeline::Timeline,
    /// The trinket its character wears, from her own box: `agents::assets::trinket`.
    pub trinket: usize,
    /// The group its row sits in; none sits above every group.
    pub group: Option<u64>,
}

/// The first trinket none of `taken` wears.
pub fn free_trinket(taken: impl IntoIterator<Item = usize>) -> usize {
    let taken: Vec<usize> = taken.into_iter().collect();
    (0..).find(|index| !taken.contains(index)).unwrap_or(0)
}

impl Session {
    /// The focused pane.
    pub fn pane(&self) -> &Pane {
        &self.panes[self.focused]
    }

    /// Its first pane, the oldest it holds: its agent, its hooks and its messages are this one's.
    pub fn main(&self) -> &Pane {
        &self.panes[0]
    }

    /// The focused pane's terminal.
    pub fn terminal(&self) -> &Entity<TerminalView> {
        &self.pane().terminal
    }

    /// What it is called: the user's name, else its focused program's title, else the app's name.
    pub fn named(&self) -> &str {
        [self.name.as_str(), self.pane().title.as_str()]
            .into_iter()
            .find(|title| !title.is_empty())
            .unwrap_or(TITLE)
    }

    /// What a row calls `agent`: the name the user gave, else hers.
    pub fn called(&self, agent: &Agent) -> String {
        match self.name.as_str() {
            "" => agent.kind.name().to_string(),
            name => name.to_string(),
        }
    }

    /// The look its mark takes from its terminal now.
    pub fn looks(&self, cx: &App) -> Option<Look> {
        let view = self.terminal().read(cx);
        let failed = view.ended().is_some_and(|code| code != 0);
        look(view.records().shown().map(|(_, record)| record), failed)
    }

    /// The look its agent's state takes, as hooks and its output tell it.
    pub fn agent_look(&self) -> Option<Look> {
        Some(match self.agent.as_ref()?.status {
            Status::Working => Look::Working(None),
            Status::NeedsInput => Look::Waiting,
            Status::Idle => Look::Idle,
        })
    }

    /// Notes the look its mark takes `now`; true while the mark moves.
    pub fn note(&mut self, now: Instant, cx: &App) -> bool {
        let shows = self.looks(cx);
        if self.look.map(|(shown, _)| shown) != shows {
            self.look = shows.map(|shows| (shows, now));
        }
        self.look
            .is_some_and(|(look, since)| orb::moves(look, now.saturating_duration_since(since)))
    }
}

/// The most characters shown of each part.
const SHORT: usize = 120;

/// `folder` as a row shows it: the home folder as `~`, on one line.
pub fn shown(folder: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| folder.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{MAIN_SEPARATOR}{}", rest.display()),
        None => folder.display().to_string(),
    };
    one_line(&shown)
}

/// A row's folder this many characters long or shorter shows whole.
const WHOLE: usize = 24;

/// `folder` as a row shows it: [`shown`], and past [`WHOLE`] characters each folder but the last cut to its first, as fish's prompt cuts them.
pub fn brief(folder: &Path, home: Option<&Path>) -> String {
    let whole = shown(folder, home);
    if whole.chars().count() <= WHOLE {
        return whole;
    }
    let parts: Vec<&str> = whole.split(MAIN_SEPARATOR).collect();
    let (last, rest) = parts.split_last().expect("split yields a part");
    let cut = rest.iter().map(|part| {
        let mut chars = part.chars();
        match chars.next() {
            Some('.') => chars.next().map_or(".".into(), |c| format!(".{c}")),
            Some(c) if *part != "~" => c.to_string(),
            _ => part.to_string(),
        }
    });
    cut.chain(std::iter::once(last.to_string()))
        .collect::<Vec<_>>()
        .join(std::path::MAIN_SEPARATOR_STR)
}

/// `text` on one line, as gpui shapes labels: each control character as its picture, `␊` for a newline.
pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\0'..='\x1f' => char::from_u32(0x2400 + c as u32).expect("a control picture"),
            '\x7f' => '\u{2421}',
            c => c,
        })
        .collect()
}

/// The session shown once session `closed` of `left + 1` is gone, `active` having been shown.
pub fn after_close(active: usize, closed: usize, left: usize) -> usize {
    if closed < active || active == left {
        active - 1
    } else {
        active
    }
}

/// Its agent waits for an answer.
pub fn waits(session: &Session) -> bool {
    let agent = session.agent.as_ref();
    agent.is_some_and(|agent| agent.status == Status::NeedsInput)
}

/// The character of `agent` in `pose`, on a tile of its color.
pub fn avatar(
    agent: &Agent,
    pose: Pose,
    size: Rems,
    (session, now): (&Session, Instant),
    cx: &App,
) -> impl IntoElement {
    let frame = agents::assets::frame(agent.kind, pose, session.id, now, cx);
    let trinket = crate::skins::custom(crate::skins::Slot::agent(agent.kind), cx)
        .is_none()
        .then(|| agents::assets::trinket(agent.kind, session.trinket))
        .flatten();
    div()
        .relative()
        .size(size)
        .rounded(cx.theme().radius(Radius::Lg))
        .bg(agent.kind.color().opacity(0.14))
        .children(frame.map(|frame| img(frame).size_full().object_fit(ObjectFit::Contain)))
        .children(trinket.map(|trinket| {
            img(trinket)
                .absolute()
                .right_0()
                .bottom_0()
                .size(rems(size.0 * 0.4))
                .object_fit(ObjectFit::Contain)
        }))
}

/// Session `index`'s item: its title and folder, or its agent's character and doing; else the mark of its status and a bell while one rang unseen; a button that closes it.
fn item(
    workspace: &Entity<Workspace>,
    index: usize,
    session: &Session,
    active: bool,
    home: Option<&Path>,
    now: Instant,
    cx: &App,
) -> ListItem {
    let pid = session.id as usize;
    let folder = brief(&session.main().folder, home);
    let select = workspace.clone();
    let editing = session.editing.is_some();
    let state = session.task_state(cx);
    let result = workspace.clone();
    let link = session.link_id;
    // A job left running in a drawer out of sight.
    let running = session
        .drawer
        .as_ref()
        .is_some_and(|drawer| drawer.busy && !(active && drawer.open));
    let item = match &session.agent {
        Some(agent) => {
            let pose = agent.pose(now, session.id);
            let since = agents::ago(now.saturating_duration_since(agent.since));
            let speed = agent
                .speed_label()
                .map_or(String::new(), |label| format!(" · {label}"));
            let updated = agents::updated(agent.active, now);
            ListItem::new(("session", pid), folder)
                .description(format!(
                    "{} · {} · {since}{speed}",
                    one_line(&session.called(agent)),
                    text(cx, state.label(), &[])
                ))
                .detail(text(cx, "et.session.updated", &[("time", &updated)]))
                // The shown session's character stands out.
                .leading(avatar(
                    agent,
                    pose,
                    rems(if active { 5. } else { 3.5 }),
                    (session, now),
                    cx,
                ))
        }
        None => ListItem::new(("session", pid), folder)
            .description(one_line(session.named()))
            .detail(text(cx, state.label(), &[])),
    };
    let item = item
        .selected(active)
        .strong(session.bell || state.needs_attention())
        // The column's own double click opens a session; a press in the field it renames with stays the field's.
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            match (editing, event.click_count()) {
                (true, _) => {}
                (false, 2..) => select.update(cx, |this, cx| this.rename(index, window, cx)),
                (false, _) => select.update(cx, |this, cx| this.select(index, window, cx)),
            }
        })
        .trailing(
            div()
                .min_w(cx.theme().control_height(ControlSize::Sm))
                .flex()
                .items_center()
                .justify_center()
                .children(session.log.completion().map(|_| {
                    IconButton::new(("session-result", session.id), IconName::BookOpen)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .tooltip(text(cx, "et.task.result", &[]))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            result.update(cx, |this, cx| this.open_task_result(link, window, cx));
                        })
                }))
                .children(
                    running
                        .then(|| Icon::new(IconName::Terminal).color(cx.theme().colors.fg_muted)),
                ),
        );
    let item = match &session.editing {
        Some((input, _)) => item.editor(editor(workspace, session, input)),
        None => item,
    };
    // A character shows its agent's state itself.
    if session.agent.is_some() {
        return item;
    }
    let mark = mark(session, now, cx);
    let bell = session
        .bell
        .then(|| Icon::new(IconName::Bell).color(cx.theme().colors.warning));
    if mark.is_none() && bell.is_none() {
        return item;
    }
    item.leading(
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(mark)
            .children(bell),
    )
}

/// The field a session's row renames it with; Escape drops what it holds.
fn editor(
    workspace: &Entity<Workspace>,
    session: &Session,
    input: &Entity<TextInput>,
) -> impl IntoElement {
    let (workspace, id) = (workspace.clone(), session.id);
    div()
        // A press selecting text stays the field's: the row would lift it for a drag.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                workspace.update(cx, |this, cx| this.end_rename(id, false, window, cx));
            }
        })
        .child(Input::new(input).size(ControlSize::Sm))
}

/// What a mark shows: the most pressing record's state, else a failed last command.
pub fn look(record: Option<&Record>, failed: bool) -> Option<Look> {
    Some(
        match (record.map(|record| (record.state, record.progress)), failed) {
            (Some((State::Blocked, _)), _) => Look::Waiting,
            (Some((State::Error, _)), _) => Look::Error,
            (Some((State::Working, progress)), _) => Look::Working(progress),
            (Some((State::Done, _)), _) => Look::Done,
            (_, true) => Look::Error,
            (Some((State::Idle, _)), false) => Look::Idle,
            (None, false) => return None,
        },
    )
}

/// The session's mark: its look's dots in its state's color; hover lists the records.
fn mark(session: &Session, now: Instant, cx: &App) -> Option<AnyElement> {
    let (look, since) = session.look?;
    let theme = cx.theme();
    let colors = &theme.colors;
    let color = match look {
        Look::Working(_) => colors.info,
        Look::Waiting => colors.warning,
        Look::Error => colors.danger,
        Look::Done => colors.success,
        Look::Idle => colors.fg_muted,
    };
    let pid = session.id as usize;
    // Hover reads the records as they stand, so an open one follows them, and scrolls within the window.
    let watched = session.terminal().downgrade();
    let tip = Tooltip::rich(move |window, cx| {
        let lines = watched.upgrade().map_or_else(Vec::new, |terminal| {
            let view = terminal.read(cx);
            let failed = view.ended().filter(|&code| code != 0);
            hover(view.records(), failed, cx.global::<I18n>())
        });
        let room = window.viewport_size().height - rems(3.).to_pixels(window.rem_size());
        div()
            .id("session-hover")
            .max_h(room)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(lines)
            .into_any_element()
    });
    // Every mark takes a 24-pixel box, so the title stays put as the state changes.
    Some(
        div()
            .id(("session-status", pid))
            .size(theme.icon_size(IconSize::Xl))
            .flex()
            .items_center()
            .justify_center()
            .hoverable_tooltip(tip)
            .child(orb::lattice(look, color, now, since))
            .into_any_element(),
    )
}

/// A program's text as hover shows it: on one line, 120 characters at most, without what could disguise it.
pub fn plain(text: &str) -> String {
    let kept: String = text.chars().filter(|&c| !invisible(c)).collect();
    let line = one_line(&kept);
    match line.char_indices().nth(SHORT) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line,
    }
}

/// C1 controls, direction controls and invisible formatting; joiners stay, as scripts and emoji need them.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{80}'..='\u{9f}'
            | '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

#[cfg(test)]
mod tests;

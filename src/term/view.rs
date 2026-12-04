use std::{
    collections::HashMap,
    path::PathBuf,
    process::ExitStatus,
    rc::Rc,
    time::{Duration, Instant},
};

use alacritty_terminal::{
    event::Event,
    grid::Dimensions,
    term::{ClipboardType, TermMode},
    vte::ansi::CursorShape,
};
use ely_gpui_component::{
    forms::{Copy, Paste, SelectAll},
    menus::ContextMenu,
    theme::ActiveTheme,
};
use futures::StreamExt;
use gpui::{
    Bounds, Context, EventEmitter, ExternalPaths, FocusHandle, Focusable, IntoElement, MouseButton,
    ParentElement, Pixels, Render, SharedString, Styled, Subscription, Task, Window, canvas, div,
    prelude::*, px,
};

use super::{
    click::Shell,
    clipboard,
    find::Finder,
    fonts,
    frame::frame,
    graphics::{Pictures, runs},
    ink::Ink,
    input::{self, Clear, Find, Held, NextPrompt, PreviousPrompt, ResetModes, Went},
    marks::Mark,
    menu::FileMenu,
    mouse::MouseMode,
    paint,
    pointer::Pointer,
    pty::{Events, Pty, PtyEvent, config, fit},
    rail::Rail,
    reports::Notices,
    scrollbar::{self, Span},
    status::{Records, State},
    turns::Turns,
    zoom,
};
use crate::{settings::SettingsStore, themes};

/// How long the cursor shows, then hides, while it blinks.
pub const BLINK: Duration = Duration::from_millis(600);
/// Output this soon after a resize or a focus report is the program's redraw, not work.
const REPLY: Duration = Duration::from_millis(500);

/// What a terminal tells its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    Title(String),
    Speed(crate::agents::speed::Speed),
    Folder(PathBuf, Option<String>),
    Bell,
    /// The state its row shows changed, to this one.
    Shows(Option<State>),
    /// Its last command's status changed, to this one.
    Ended(Option<i32>),
    Exited(ExitStatus),
    /// A Files node's drag landed on it: the node's tree key.
    Dragged(SharedString),
    Focused,
}

/// A program on a pseudo-terminal, drawn cell by cell in the theme and font the settings choose.
pub struct TerminalView {
    pub(super) pty: Pty,
    pub(super) focus: FocusHandle,
    /// Text an input method is composing, drawn at the cursor.
    pub(super) marked: Option<String>,
    /// The cursor's cell in the window, from the last layout.
    pub(super) caret: Bounds<Pixels>,
    /// The cursor's glide to `target`: where it was drawn and when it set off.
    glide: Option<((f32, f32), Instant)>,
    /// The cell the cursor heads for; a new one starts a glide.
    target: Option<(usize, usize)>,
    pub(super) pointer: Pointer,
    pub(super) menu: FileMenu,
    /// The mouse mode, as the tap follows it.
    pub(super) mouse: MouseMode,
    /// Kitty graphics' textures.
    pictures: Pictures,
    /// Keys go as Windows' records, as ConPTY asks.
    #[cfg(windows)]
    pub(super) win32: bool,
    /// herdr's client leads the session, so herdr opens its panes' links.
    pub(super) herdr: bool,
    /// Keys whose press this terminal saw, so their releases may go out, each with how its press went.
    pub(super) held: HashMap<Held, Went>,
    pub(super) finder: Option<Finder>,
    pub(super) size: (usize, usize),
    /// How many folders the program has reported.
    pub(super) reports: u64,
    /// What programs say they are doing, OSC 7501.
    pub(super) records: Records,
    /// The status its shell's last command ended with; none before one, or when it gave none.
    pub(super) ended: Option<i32>,
    /// A command started, as OSC 133 C says, since the last one ended, at the moment C came.
    pub(super) ran: Option<Instant>,
    /// Where the shell stands, as its OSC 133 marks say.
    pub(super) shell: Shell,
    /// The system notifications it posted.
    pub(super) notices: Notices,
    /// kitty's clipboard protocol: its write, grants and read asking.
    pub(super) clips: clipboard::Session,
    /// A paste that waits for the user's word.
    pub(super) pasting: Option<String>,
    /// The program's title; empty while it names none.
    pub(super) title: String,
    /// The prompts an agent here took, and the rail that marks them.
    pub(super) turns: Turns,
    pub(super) turns_dirty: bool,
    turns_grid: (usize, usize, usize),
    pub(super) rail: Rail,
    /// Cached font metrics for this terminal view.
    fonts: fonts::Cache,
    /// It is the session shown.
    pub(super) front: bool,
    /// Its window is active.
    pub(super) active: bool,
    cell: (u16, u16),
    /// Focused in an active window, as the program last heard.
    focused: bool,
    blinking: bool,
    shown: bool,
    /// When the program last drew, its replies to `poked` aside.
    pub(super) drew: std::time::Instant,
    /// When it last heard of a resize or a focus change.
    poked: std::time::Instant,
    /// The folder its shell last reported, which relative paths start from.
    pub(super) folder: Option<PathBuf>,
    /// The kitty keyboard flags, as the parser last left them.
    kitty: TermMode,
    _events: Task<()>,
    blink: Option<Task<()>>,
    /// Wakes the view at its animations' next frame.
    animate: Option<Task<()>>,
    /// Packs idle history once output and scrolling rest.
    compactor: Option<Task<()>>,
    /// When output last came or the view last moved.
    stirred: Instant,
    /// When idle history was last compacted.
    compacted_at: Option<Instant>,
    /// The view's place in the history as last drawn.
    offset: usize,
    _herdr: Task<()>,
    _focus: [Subscription; 3],
    _settings: Subscription,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    /// Draws `pty`; the first layout fits its grid to the box.
    pub fn new(pty: Pty, events: Events, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let size = {
            let term = pty.term.lock();
            (term.columns(), term.screen_lines())
        };
        let focus = cx.focus_handle().tab_stop(true);
        let refocus =
            |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| view.refocus(window, cx);
        Self {
            pty,
            _focus: [
                cx.observe_window_activation(window, refocus),
                cx.on_focus(&focus, window, refocus),
                cx.on_blur(&focus, window, refocus),
            ],
            focus,
            marked: None,
            caret: Bounds::default(),
            glide: None,
            target: None,
            pointer: Pointer::default(),
            menu: FileMenu::default(),
            mouse: MouseMode::default(),
            pictures: Pictures::default(),
            #[cfg(windows)]
            win32: false,
            herdr: false,
            held: HashMap::new(),
            finder: None,
            size,
            reports: 0,
            records: Records::default(),
            ended: None,
            ran: None,
            shell: Shell::Busy,
            notices: Notices::default(),
            clips: clipboard::Session::default(),
            pasting: None,
            title: String::new(),
            turns: Turns::default(),
            turns_dirty: false,
            turns_grid: (0, size.1, size.0),
            rail: Rail::default(),
            fonts: fonts::Cache::default(),
            front: true,
            active: false,
            cell: (8, 16),
            focused: false,
            blinking: false,
            shown: true,
            drew: std::time::Instant::now(),
            poked: std::time::Instant::now(),
            folder: None,
            kitty: TermMode::empty(),
            _events: Self::pump(events, cx),
            blink: None,
            animate: None,
            compactor: None,
            stirred: Instant::now(),
            compacted_at: None,
            offset: 0,
            _herdr: super::herdr::follow(cx),
            _settings: cx.observe_global::<SettingsStore>(|view, cx| {
                view.pty
                    .term
                    .lock()
                    .set_options(config(SettingsStore::get(cx)));
                view.turns_dirty = true;
                view.search(false, cx);
                cx.notify();
            }),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pty.pid
    }

    /// What programs in this terminal say they are doing.
    pub fn records(&self) -> &Records {
        &self.records
    }

    /// The last command's status; none while a command runs.
    pub fn ended(&self) -> Option<i32> {
        self.ended
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = SettingsStore::get(cx).clone();
        let theme = themes::active(&settings, window.appearance(), cx);
        let mut term = self.pty.term.lock();
        let grid = (term.history_size(), term.screen_lines(), term.columns());
        let now = Instant::now();
        if self.turns_dirty || grid != self.turns_grid || self.turns.needs_poll(now) {
            self.turns.follow(&mut term, now);
            self.turns_dirty = false;
            self.turns_grid = grid;
        }
        let offset = term.grid().display_offset();
        let ink = Ink::new(&theme, term.colors());
        let lit = self.finder.as_ref().map_or_else(Vec::new, |finder| {
            finder.lit(&term, cx.theme().colors.warning)
        });
        if let Some(position) = self.pointer.hover {
            let layout = (self.pointer.origin, self.pointer.cell, self.size);
            if self.pointer.hovered_link_stale
                || offset != self.offset
                || self.pointer.hover_layout != layout
            {
                self.pointer.hovered_link =
                    self.pointer
                        .hovered(position, self.size)
                        .and_then(|(column, row)| {
                            super::links::hit_at(
                                &term,
                                alacritty_terminal::index::Point::new(
                                    alacritty_terminal::index::Line(row as i32 - offset as i32),
                                    alacritty_terminal::index::Column(column),
                                ),
                            )
                        });
                self.pointer.hovered_link_stale = false;
                self.pointer.hover_layout = layout;
            }
        }
        let shown = frame(&term, &ink, &lit, self.pointer.hovered_link.as_ref());
        let mut graphics = self.pty.graphics();
        // Only a drawn session ticks; a hidden one pauses.
        let next = graphics.tick(now);
        let virtual_runs = graphics.has_virtual().then(|| runs(&term));
        let (pictures, stale) = self.pictures.shown(
            &graphics,
            virtual_runs.as_deref().unwrap_or(&[]),
            offset,
            (term.columns(), term.screen_lines()),
        );
        drop(graphics);
        self.animate = next.map(|delay| {
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(delay).await;
                view.update(cx, |_, cx| cx.notify()).ok();
            })
        });
        let blinks = term.cursor_style().blinking;
        let span = Span::of(&term);
        drop(term);
        if offset != self.offset {
            self.offset = offset;
            self.stir(cx);
        }
        let focused = self.focus.is_focused(window) && window.is_window_active();
        self.blinking = focused && blinks;
        if !self.blinking {
            self.shown = true;
        }
        self.sync_blink(cx);
        let cursor = shown
            .cursor
            .clone()
            .and_then(|cursor| match (focused, self.shown) {
                (false, _) => Some((cursor, CursorShape::HollowBlock)),
                (true, false) => None,
                (true, true) => {
                    let shape = cursor.shape;
                    Some((cursor, shape))
                }
            });
        let target = cursor.as_ref().map(|(c, _)| (c.row, c.column));
        self.follow(target, settings.cursor_smooth);
        let root = div()
            .id(("terminal", cx.entity_id()))
            .key_context(input::CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_action(cx.listener(|view, _: &Copy, _, cx| view.copy(cx)))
            .on_action(cx.listener(|view, _: &Paste, _, cx| view.paste(cx)))
            .on_action(cx.listener(|view, _: &SelectAll, _, cx| view.select_all(cx)))
            .on_action(cx.listener(|view, _: &Find, window, cx| view.find(window, cx)))
            .on_action(cx.listener(|view, _: &Clear, _, cx| {
                view.turns_dirty = true;
                view.clear(cx);
            }))
            .on_action(cx.listener(|view, _: &ResetModes, _, cx| view.reset_modes(cx)))
            .on_action(cx.listener(|v, _: &PreviousPrompt, _, cx| v.scroll_to_prompt(true, cx)))
            .on_action(cx.listener(|view, _: &NextPrompt, _, cx| view.scroll_to_prompt(false, cx)))
            .on_any_mouse_down(cx.listener(Self::pressed_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .when(self.pointer.on_link, |root| {
                root.cursor(gpui::CursorStyle::PointingHand)
            })
            .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|view, hovered: &bool, window, cx| {
                if *hovered {
                    let position = window.mouse_position();
                    view.pointer.hover = Some(position);
                    view.pointer.at = position;
                    let next_link =
                        view.pointer
                            .hovered(position, view.size)
                            .and_then(|(column, row)| {
                                let term = view.pty.term.lock();
                                let point = alacritty_terminal::index::Point::new(
                                    alacritty_terminal::index::Line(
                                        row as i32 - term.grid().display_offset() as i32,
                                    ),
                                    alacritty_terminal::index::Column(column),
                                );
                                super::links::hit_at(&term, point)
                            });
                    view.pointer.hovered_link_stale = false;
                    view.pointer.hover_layout = (view.pointer.origin, view.pointer.cell, view.size);
                    if view.pointer.hovered_link != next_link {
                        view.pointer.hovered_link = next_link;
                        cx.notify();
                    }
                } else {
                    view.pointer.hover = None;
                    view.pointer.hovered_link_stale = false;
                    let changed = view.pointer.hovered_link.take().is_some()
                        || std::mem::replace(&mut view.pointer.on_link, false);
                    if changed {
                        cx.notify();
                    }
                }
            }))
            .on_scroll(cx.listener(Self::wheel))
            .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| view.drop_paths(paths, cx)))
            .on_drop(
                cx.listener(|view, drag: &crate::files::FileDrag, _, cx| view.dragged(drag, cx)),
            )
            .size_full()
            .px(px(settings.padding_x))
            .when(!self.turns.list.is_empty(), |root| {
                root.pl(px(settings.padding_x) + Rail::width(window, cx))
            })
            .py(px(settings.padding_y))
            // The window's glass grounds the theme's background; a program's own paints over it.
            .when(ink.bg != theme.background, |root| {
                root.bg(ink.bg.alpha(settings.background_opacity))
            });
        let root = [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
            .into_iter()
            .fold(root, |root, button| {
                root.on_mouse_up(button, cx.listener(Self::mouse_up))
                    .on_mouse_up_out(button, cx.listener(Self::mouse_up))
            });
        let root = match self.fonts.look(&settings, zoom::size(cx), &ink, window) {
            Ok(look) => {
                // Device pixels, as kitty reports them, so images draw crisp.
                let scale = window.scale_factor();
                let cell = (
                    (f32::from(look.cell.width) * scale).round() as u16,
                    (f32::from(look.cell.height) * scale).round() as u16,
                );
                if cell != self.cell {
                    log::debug!("terminal {}: a cell is {cell:?} pixels", self.pty.pid);
                    self.cell = cell;
                    let mut graphics = self.pty.graphics();
                    graphics.cell = (cell.0.into(), cell.1.into());
                    drop(graphics);
                    self.pty.resize(self.size, cell);
                }
                let preedit = self.marked.clone();
                root.child(paint::grid(
                    cx.entity(),
                    Rc::new(shown),
                    cursor,
                    preedit,
                    look,
                    (pictures, stale),
                ))
            }
            Err(error) => {
                log::error!("terminal {}: {error:#}", self.pty.pid);
                root.text_color(ink.fg).child(format!("{error:#}"))
            }
        };
        let rail = self.rail(settings.padding_y, offset, window, cx);
        let request = self.menu.request();
        let menu = self.menu.items(cx);
        let this = cx.entity();
        div()
            .relative()
            .size_full()
            .child(
                ContextMenu::new(("terminal-menu", cx.entity_id()), menu)
                    .manual(request)
                    .size_full()
                    .child(root),
            )
            .children(scrollbar::bar(span, window, cx))
            .children(rail)
            .child(canvas(
                |_, _, _| {},
                move |_, _, window, cx| super::pointer::follow_drag(&this, window, cx),
            ))
            .children(
                self.find_box(cx)
                    .map(|found| div().absolute().top_2().right_4().child(found)),
            )
            .children(self.clipboard_prompt(cx))
            .children(self.paste_prompt(cx))
    }
}

mod cursor;
mod events;

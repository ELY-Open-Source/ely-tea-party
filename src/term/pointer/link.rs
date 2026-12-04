//! The pointer over a link while the open modifier is held.

use alacritty_terminal::index::{Column, Line, Point as Cell};
use gpui::{Context, Modifiers, ModifiersChangedEvent, MouseButton, MouseMoveEvent, Window};

use super::{Button, Gesture, TerminalView, Tracking, opens};

impl TerminalView {
    /// Points the pointer when the open modifier is down over a link.
    pub(super) fn hover(&mut self, modifiers: &Modifiers, cx: &mut Context<Self>) {
        let open = opens(modifiers);
        self.pointer.opens = open;
        let on_link = if !open {
            false
        } else if !self.pointer.hovered_link_stale
            && self.pointer.hovered_link.is_some()
            && self.pointer.hovered(self.pointer.at, self.size).is_some()
        {
            true
        } else {
            let (_, point, _) = self.cell_at(self.pointer.at);
            self.link(point).is_some()
        };
        if self.pointer.on_link != on_link {
            self.pointer.on_link = on_link;
            cx.notify();
        }
    }

    pub(in crate::term) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer.at = event.position;
        let previous = self
            .pointer
            .hover
            .and_then(|position| self.pointer.hovered(position, self.size));
        let hovered = self.pointer.hovered(event.position, self.size);
        self.pointer.hover = Some(event.position);
        let (cell, _) = self.screen_cell(event.position);
        let open = opens(&event.modifiers);
        let cell_changed = previous != hovered || self.pointer.hovered_link_stale;
        let opens_changed = self.pointer.opens != open;
        self.pointer.opens = open;

        let mut notify = false;
        if cell_changed || opens_changed {
            let mut point = None;
            let need_lock = (cell_changed && hovered.is_some()) || open;
            if need_lock {
                let term = self.pty.term.lock();
                let offset = term.grid().display_offset() as i32;
                if cell_changed {
                    let next_link = hovered.and_then(|(column, row)| {
                        crate::term::links::hit_at(
                            &term,
                            Cell::new(Line(row as i32 - offset), Column(column)),
                        )
                    });
                    self.pointer.hovered_link_stale = false;
                    self.pointer.hover_layout = (self.pointer.origin, self.pointer.cell, self.size);
                    if self.pointer.hovered_link != next_link {
                        self.pointer.hovered_link = next_link;
                        notify = true;
                    }
                }
                if open {
                    point = Some(Cell::new(Line(cell.1 as i32 - offset), Column(cell.0)));
                }
            } else if cell_changed {
                self.pointer.hovered_link_stale = false;
                self.pointer.hover_layout = (self.pointer.origin, self.pointer.cell, self.size);
                if self.pointer.hovered_link.take().is_some() {
                    notify = true;
                }
            }
            let on_link = if !open {
                false
            } else if hovered == Some(cell) && self.pointer.hovered_link.is_some() {
                true
            } else if let Some(point) = point {
                self.link(point).is_some()
            } else {
                false
            };
            if self.pointer.on_link != on_link {
                self.pointer.on_link = on_link;
                notify = true;
            }
        }
        if notify {
            cx.notify();
        }
        // The window hands a selection drag its moves, past the grid too.
        if self.pointer.selecting && event.pressed_button == Some(MouseButton::Left) {
            return;
        }
        let tracking = self.tracking(&event.modifiers);
        if tracking != Tracking::Off && self.pointer.last != Some(cell) {
            let held = [Button::Left, Button::Right, Button::Middle]
                .into_iter()
                .find(|button| self.pointer.pressed.contains(button));
            self.report(held, Gesture::Motion, cell, &event.modifiers, tracking);
        }
    }

    pub(in crate::term) fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover(&event.modifiers, cx);
    }
}

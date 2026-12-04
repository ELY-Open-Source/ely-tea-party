//! An agent's prompts in the scrollback: the row each one shows on carries a mark, as a prompt's link, so it scrolls and trims with its text.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use alacritty_terminal::{
    grid::{Dimensions, Scroll},
    index::{Column, Line},
    term::{
        Term,
        cell::{Flags, Hyperlink},
    },
};
use gpui::Context;

use super::{prompts::LINK, view::TerminalView};

/// What a mark's link id starts with; a prompt's own carries a bare number.
const MARK: &str = "\u{7f}t";

/// The most prompts a terminal keeps; older ones drop.
const KEPT: usize = 200;

/// How many characters of a prompt find its row.
const PROBE: usize = 16;

/// How many prompts never found are still sought.
const SOUGHT: usize = 3;

/// How often rows are read for a prompt not yet found.
const SEEK_EVERY: Duration = Duration::from_millis(250);

/// How long after a session comes back its agent may take to draw the conversation again.
const REDRAWN_WITHIN: Duration = Duration::from_secs(90);

/// How often the rows are swept for the prompts that came back.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

/// How many prompts a row may pass over to show a later one: the agent draws some no more.
const PASSED: usize = 4;

/// Where a prompt is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Not yet found, or lost from the row the agent redrew.
    Seeking,
    /// On this line: negative in the scrollback.
    At(i32),
    /// Trimmed from the scrollback.
    Gone,
    /// Never found.
    Lost,
}

/// A prompt and how its turn ended.
#[derive(Clone, Debug)]
pub struct Turn {
    id: u32,
    pub prompt: String,
    pub reply: Option<String>,
    pub place: Place,
    marked: bool,
}

/// The prompts an agent took in this terminal, in order.
#[derive(Default)]
pub struct Turns {
    pub list: Vec<Turn>,
    next: u32,
    sought: Option<Instant>,
    /// Until when the prompts that came back are sought, and when they last were.
    redrawn: Option<(Instant, Option<Instant>)>,
}

impl Turns {
    pub fn prompted(&mut self, prompt: String) {
        self.next += 1;
        self.list.push(Turn {
            id: self.next,
            prompt,
            reply: None,
            place: Place::Seeking,
            marked: false,
        });
        if self.list.len() > KEPT {
            self.list.remove(0);
        }
        self.sought = None;
    }

    /// Puts `turns`, a conversation that came back, before the prompts taken since; its agent draws them again soon.
    pub fn restore(&mut self, turns: Vec<(String, Option<String>)>, now: Instant) {
        let room = KEPT.saturating_sub(self.list.len());
        let skip = turns.len().saturating_sub(room);
        let mut list = Vec::with_capacity(KEPT);
        for (prompt, reply) in turns.into_iter().skip(skip) {
            self.next += 1;
            list.push(Turn {
                id: self.next,
                prompt,
                reply,
                place: Place::Lost,
                marked: false,
            });
        }
        list.append(&mut self.list);
        self.list = list;
        self.redrawn = Some((now + REDRAWN_WITHIN, None));
    }

    /// Marks, in one pass down the rows, the prompts never found, in their order.
    fn sweep<T>(&mut self, term: &mut Term<T>, top: i32, bottom: i32) {
        let waiting: Vec<(usize, String)> = (self.list.iter().enumerate())
            .filter(|(_, turn)| !turn.marked)
            .map(|(index, turn)| (index, probe(&turn.prompt)))
            .filter(|(_, probe)| !probe.is_empty())
            .collect();
        let mut next = 0;
        for line in top..=bottom {
            if next == waiting.len() {
                break;
            }
            if term.grid()[Line(line)][Column(0)].hyperlink().is_some() {
                continue;
            }
            let shown = text(term, line);
            let ahead = waiting[next..].iter().take(PASSED);
            let Some(hit) = ahead.clone().position(|(_, probe)| leads(&shown, probe)) else {
                continue;
            };
            let turn = &mut self.list[waiting[next + hit].0];
            let link = Hyperlink::new(Some(format!("{MARK}{}", turn.id)), LINK.to_string());
            term.grid_mut()[Line(line)][Column(0)].set_hyperlink(Some(link));
            turn.place = Place::At(line);
            turn.marked = true;
            next += hit + 1;
        }
        log::debug!(
            "turns: {next} of {} prompts that came back found",
            waiting.len()
        );
    }

    /// The last turn ended saying `reply`.
    pub fn replied(&mut self, reply: String) {
        if let Some(turn) = self.list.last_mut() {
            turn.reply = Some(reply);
        }
    }

    /// Whether `follow` needs to run again on a timer even without new terminal output.
    pub fn needs_poll(&self, now: Instant) -> bool {
        if self.list.is_empty() {
            return false;
        }
        if let Some((until, swept)) = self.redrawn
            && (now >= until
                || self.list.iter().all(|turn| turn.marked)
                || swept.is_none_or(|at| now.saturating_duration_since(at) >= SWEEP_EVERY))
        {
            return true;
        }
        self.sought
            .is_none_or(|at| now.saturating_duration_since(at) >= SEEK_EVERY)
            && self.list.iter().any(|turn| turn.place == Place::Seeking)
    }

    /// Reads where each prompt's mark is now, and seeks and marks the rows of those not found.
    pub fn follow<T>(&mut self, term: &mut Term<T>, now: Instant) {
        if self.list.is_empty() {
            return;
        }
        let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
        let mut found = HashMap::new();
        for line in top..=bottom {
            let cell = &term.grid()[Line(line)][Column(0)];
            if let Some(id) = cell.hyperlink().and_then(|link| mark(link.id())) {
                found.entry(id).or_insert(line);
            }
        }
        let last = self.list.len() - 1;
        for (index, turn) in self.list.iter_mut().enumerate() {
            turn.place = match found.get(&turn.id) {
                Some(&line) => Place::At(line),
                None if turn.marked && index < last => Place::Gone,
                None if turn.marked || last - index < SOUGHT => Place::Seeking,
                None => Place::Lost,
            };
            turn.marked |= matches!(turn.place, Place::At(_));
        }
        if let Some((until, swept)) = self.redrawn {
            if now >= until || self.list.iter().all(|turn| turn.marked) {
                self.redrawn = None;
            } else if swept.is_none_or(|at| now.saturating_duration_since(at) >= SWEEP_EVERY) {
                self.redrawn = Some((until, Some(now)));
                self.sweep(term, top, bottom);
            }
        }
        let due = self
            .sought
            .is_none_or(|at| now.saturating_duration_since(at) >= SEEK_EVERY);
        if !due || !self.list.iter().any(|turn| turn.place == Place::Seeking) {
            return;
        }
        self.sought = Some(now);
        for index in 0..self.list.len() {
            if self.list[index].place != Place::Seeking {
                continue;
            }
            let at = |turn: &Turn| match turn.place {
                Place::At(line) => Some(line),
                _ => None,
            };
            let from = self.list[..index]
                .iter()
                .rev()
                .find_map(at)
                .map_or(top, |line| line + 1);
            let to = self.list[index + 1..]
                .iter()
                .find_map(at)
                .map_or(bottom, |line| line - 1);
            let Some(line) = seek(term, &self.list[index].prompt, from, to) else {
                continue;
            };
            let turn = &mut self.list[index];
            let link = Hyperlink::new(Some(format!("{MARK}{}", turn.id)), LINK.to_string());
            term.grid_mut()[Line(line)][Column(0)].set_hyperlink(Some(link));
            turn.place = Place::At(line);
            turn.marked = true;
            log::debug!("turns: prompt {} found on line {line}", turn.id);
        }
    }
}

fn mark(id: &str) -> Option<u32> {
    id.strip_prefix(MARK)?.parse().ok()
}

/// The start of `prompt`'s first line that finds its row: past images' and pastes' placeholders, spaces collapsed.
fn probe(prompt: &str) -> String {
    let mut line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    while let Some(rest) = line.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        line = rest.1.trim_start();
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    words.join(" ").chars().take(PROBE).collect()
}

/// Whether `shown` opens with `probe` after no more than an agent's mark for a prompt, so a reply quoting a prompt is passed by.
fn leads(shown: &str, probe: &str) -> bool {
    shown.find(probe).is_some_and(|at| {
        // A placeholder for an image or a paste stands before the words, as in the probe.
        let mut before = shown[..at].to_string();
        while let Some((open, close)) = before.find('[').zip(before.find(']')) {
            if close < open {
                break;
            }
            before.replace_range(open..=close, "");
        }
        before.chars().count() <= 4 && !before.chars().any(char::is_alphanumeric)
    })
}

/// The text `line` shows, spaces collapsed.
fn text<T>(term: &Term<T>, line: i32) -> String {
    let row = &term.grid()[Line(line)];
    let spacers = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    let shown: String = (0..term.columns())
        .map(|column| &row[Column(column)])
        .filter(|cell| !cell.flags.intersects(spacers))
        .map(|cell| cell.c)
        .collect();
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first line from `from` to `to` that shows `prompt`.
fn seek<T>(term: &Term<T>, prompt: &str, from: i32, to: i32) -> Option<i32> {
    let probe = probe(prompt);
    if probe.is_empty() {
        return None;
    }
    (from..=to).find(|&line| text(term, line).contains(&probe))
}

impl TerminalView {
    /// An agent in this terminal took `prompt`.
    pub fn prompted(&mut self, prompt: String, cx: &mut Context<Self>) {
        log::debug!("terminal {}: an agent took a prompt", self.pty.pid);
        self.turns.prompted(prompt);
        self.turns_dirty = true;
        cx.notify();
    }

    /// The conversation this session's agent resumes held `turns`.
    pub fn restore_turns(&mut self, turns: Vec<(String, Option<String>)>, cx: &mut Context<Self>) {
        log::info!(
            "terminal {}: {} prompts come back",
            self.pty.pid,
            turns.len()
        );
        self.turns.restore(turns, Instant::now());
        self.turns_dirty = true;
        cx.notify();
    }

    /// The agent's turn ended saying `reply`.
    pub fn replied(&mut self, reply: String, cx: &mut Context<Self>) {
        self.turns.replied(reply);
        cx.notify();
    }

    /// Scrolls to the prompt `back` prompts before the last, if the scrollback still holds it.
    pub fn show_prompt(&mut self, back: usize, cx: &mut Context<Self>) {
        let list = &self.turns.list;
        let place = (list.len().checked_sub(back + 1)).map(|index| list[index].place);
        match place {
            Some(Place::At(line)) => self.scroll_to_turn(line, cx),
            place => log::info!(
                "terminal {}: the prompt {back} back is not in the scrollback: {place:?}",
                self.pty.pid
            ),
        }
    }

    /// Scrolls so prompt `line` shows a row below the view's top.
    pub(super) fn scroll_to_turn(&mut self, line: i32, cx: &mut Context<Self>) {
        let mut term = self.pty.term.lock();
        let history = term.grid().history_size() as i32;
        let offset = (1 - line).clamp(0, history);
        let delta = offset - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(delta));
        drop(term);
        log::debug!("terminal {}: to the prompt on line {line}", self.pty.pid);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;

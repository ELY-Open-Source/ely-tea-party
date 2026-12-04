use std::{
    cell::RefCell,
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::Arc,
};

use gpui::{
    Font, FontId, Hsla, LineLayout, Pixels, Point, ShapedGlyph, SharedString, TextRun, Window,
    point, px,
};
use unicode_segmentation::UnicodeSegmentation;

use super::Look;

/// Maximum cached shaped sections per thread.
const SHAPE_CACHE_CAP: usize = 1024;

thread_local! {
    static SHAPE_CACHE: RefCell<SectionCache<Arc<LineLayout>>> =
        RefCell::new(SectionCache::new(SHAPE_CACHE_CAP));
    static LEFT_SCRATCH: RefCell<Vec<Pixels>> = const { RefCell::new(Vec::new()) };
}

/// Zero-allocation `&str` wrapper for `WindowTextSystem::layout_line` cache lookups.
struct StrRef<'a>(&'a str);

impl AsRef<str> for StrRef<'_> {
    fn as_ref(&self) -> &str {
        self.0
    }
}

impl From<StrRef<'_>> for SharedString {
    fn from(value: StrRef<'_>) -> Self {
        SharedString::new(value.0)
    }
}

struct CacheEntry<V> {
    text: Box<str>,
    size_bits: u32,
    font_id: FontId,
    runs: Vec<(usize, Font)>,
    value: V,
}

impl<V> CacheEntry<V> {
    fn matches(&self, text: &str, size_bits: u32, font_id: FontId, runs: &[TextRun]) -> bool {
        self.size_bits == size_bits
            && self.font_id == font_id
            && self.text.as_ref() == text
            && self.runs.len() == runs.len()
            && self
                .runs
                .iter()
                .zip(runs)
                .all(|((len, font), run)| *len == run.len && *font == run.font)
    }
}

/// Bounded shaped-section cache keyed on text, font size, primary font id, and run fonts/lengths.
struct SectionCache<V> {
    entries: HashMap<u64, CacheEntry<V>>,
    cap: usize,
}

impl<V: Clone> SectionCache<V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            cap,
        }
    }

    fn key_hash(text: &str, size_bits: u32, font_id: FontId, runs: &[TextRun]) -> u64 {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        size_bits.hash(&mut hasher);
        font_id.hash(&mut hasher);
        runs.len().hash(&mut hasher);
        for run in runs {
            run.len.hash(&mut hasher);
            run.font.hash(&mut hasher);
        }
        hasher.finish()
    }

    fn get_hashed(
        &self,
        hash: u64,
        text: &str,
        size_bits: u32,
        font_id: FontId,
        runs: &[TextRun],
    ) -> Option<V> {
        self.entries
            .get(&hash)
            .filter(|entry| entry.matches(text, size_bits, font_id, runs))
            .map(|entry| entry.value.clone())
    }

    fn insert_hashed(
        &mut self,
        hash: u64,
        text: &str,
        size_bits: u32,
        font_id: FontId,
        runs: &[TextRun],
        value: V,
    ) {
        if self.entries.len() >= self.cap {
            self.entries.clear();
        }
        self.entries.insert(
            hash,
            CacheEntry {
                text: text.into(),
                size_bits,
                font_id,
                runs: runs.iter().map(|run| (run.len, run.font.clone())).collect(),
                value,
            },
        );
    }
}

/// Runs made black, so shaping caches on text and font.
#[cfg(test)]
fn shaping_runs(runs: &[TextRun]) -> Vec<TextRun> {
    runs.iter()
        .cloned()
        .map(|mut run| {
            run.color = gpui::black();
            run
        })
        .collect()
}

/// Neighboring runs of one color, each with its text.
fn sections<'a>(
    content: &'a str,
    runs: &'a [TextRun],
) -> impl Iterator<Item = (&'a str, &'a [TextRun])> {
    runs.chunk_by(|a, b| a.color == b.color)
        .scan(0, |byte, runs| {
            let end = *byte + runs.iter().map(|run| run.len).sum::<usize>();
            let text = &content[*byte..end];
            *byte = end;
            Some((text, runs))
        })
}

/// True when `text` contains only ASCII space bytes and needs no glyph shaping or painting.
pub(super) fn is_blank(text: &str) -> bool {
    text.bytes().all(|b| b == b' ')
}

/// Each character's cluster column; clusters stop at sections and spaces.
fn anchors(content: &str, runs: &[TextRun]) -> Vec<usize> {
    if content.is_ascii() {
        return (0..content.len()).collect();
    }
    let mut map = vec![0; content.len()];
    let (mut byte, mut column) = (0, 0);
    for (text, _) in sections(content, runs) {
        if text.is_ascii() {
            for (offset, slot) in map[byte..byte + text.len()].iter_mut().enumerate() {
                *slot = column + offset;
            }
            byte += text.len();
            column += text.len();
            continue;
        }
        for cluster in text.graphemes(true) {
            let parts = match cluster.strip_prefix(' ') {
                Some(rest) if !rest.is_empty() => [" ", rest],
                _ => [cluster, ""],
            };
            for part in parts.into_iter().filter(|part| !part.is_empty()) {
                for (inner, _) in part.char_indices() {
                    map[byte + inner] = column;
                }
                byte += part.len();
                column += part.chars().count();
            }
        }
    }
    map
}

/// Computes each touched column's leftmost shaped x offset into `left`, returning the base column.
fn column_lefts(
    anchors: Option<&[usize]>,
    start: usize,
    glyphs: impl Iterator<Item = (usize, Pixels)> + Clone,
    left: &mut Vec<Pixels>,
) -> Option<usize> {
    let col = |index: usize| match anchors {
        Some(map) => map[start + index],
        None => start + index,
    };
    let (mut min_col, mut max_col) = (usize::MAX, 0);
    let mut any = false;
    for (index, _) in glyphs.clone() {
        let c = col(index);
        min_col = min_col.min(c);
        max_col = max_col.max(c);
        any = true;
    }
    if !any {
        return None;
    }
    left.clear();
    left.resize(max_col - min_col + 1, px(f32::INFINITY));
    for (index, x) in glyphs {
        let slot = &mut left[col(index) - min_col];
        if x < *slot {
            *slot = x;
        }
    }
    Some(min_col)
}

/// Each glyph's x: its cluster's column, its offset within kept.
#[cfg(test)]
fn places(
    anchors: &[usize],
    start: usize,
    glyphs: &[(usize, Pixels)],
    cell: Pixels,
) -> Vec<Pixels> {
    let mut left = Vec::new();
    let Some(min_col) = column_lefts(Some(anchors), start, glyphs.iter().copied(), &mut left)
    else {
        return Vec::new();
    };
    glyphs
        .iter()
        .map(|&(index, x)| {
            let column = anchors[start + index];
            cell * column as f32 + (x - left[column - min_col])
        })
        .collect()
}

/// Shapes a single-color section, consulting the thread-local bounded cache first.
pub(super) fn shape(text: &str, runs: &[TextRun], look: &Look, window: &Window) -> Arc<LineLayout> {
    let size_bits = f32::from(look.size).to_bits();
    let hash = SectionCache::<Arc<LineLayout>>::key_hash(text, size_bits, look.font_id, runs);
    if let Some(cached) = SHAPE_CACHE.with(|cache| {
        cache
            .borrow()
            .get_hashed(hash, text, size_bits, look.font_id, runs)
    }) {
        return cached;
    }
    let shaped = window
        .text_system()
        .layout_line(StrRef(text), look.size, runs, None);
    SHAPE_CACHE.with(|cache| {
        cache.borrow_mut().insert_hashed(
            hash,
            text,
            size_bits,
            look.font_id,
            runs,
            Arc::clone(&shaped),
        );
    });
    shaped
}

fn paint_glyph(
    content: &str,
    font_id: FontId,
    glyph: &ShapedGlyph,
    at: Point<Pixels>,
    color: Hsla,
    size: Pixels,
    window: &mut Window,
) {
    let painted = if glyph.is_emoji {
        window.paint_emoji(at, font_id, glyph.id, size)
    } else {
        window.paint_glyph(at, font_id, glyph.id, size, color)
    };
    if let Err(error) = painted {
        log::error!("terminal: a glyph of `{content}` failed to paint: {error:#}");
    }
}

/// Paints an already-shaped single-color layout naturally from `top`.
pub(super) fn paint_layout(
    content: &str,
    shaped: &LineLayout,
    top: Point<Pixels>,
    color: Hsla,
    look: &Look,
    window: &mut Window,
) {
    let baseline = top.y + look.baseline;
    for run in &shaped.runs {
        for glyph in &run.glyphs {
            let at = point(
                top.x + glyph.position.x,
                baseline + upward(glyph.position.y),
            );
            paint_glyph(content, run.font_id, glyph, at, color, look.size, window);
        }
    }
}

/// Shapes each color section apart; `force` puts glyphs in cells.
pub(super) fn draw(
    content: &str,
    runs: &[TextRun],
    top: Point<Pixels>,
    force: Option<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    if content.is_empty() || runs.is_empty() {
        return;
    }
    let baseline = top.y + look.baseline;
    let anchors = force
        .is_some()
        .then(|| (!content.is_ascii()).then(|| anchors(content, runs)))
        .flatten();
    let (mut start, mut pen) = (0, top.x);
    let mut left = LEFT_SCRATCH.with(|scratch| std::mem::take(&mut *scratch.borrow_mut()));
    for (text, runs) in sections(content, runs) {
        if is_blank(text) {
            start += text.len();
            if force.is_none() {
                pen += look.cell.width * text.len() as f32;
            }
            continue;
        }
        let shaped = shape(text, runs, look, window);
        let color = runs[0].color;
        match force {
            Some(cell) => {
                let positions = shaped
                    .runs
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(|g| (g.index, g.position.x)));
                if let Some(min_col) = column_lefts(anchors.as_deref(), start, positions, &mut left)
                {
                    for run in &shaped.runs {
                        for glyph in &run.glyphs {
                            let column = match &anchors {
                                Some(map) => map[start + glyph.index],
                                None => start + glyph.index,
                            };
                            let x = top.x
                                + cell * column as f32
                                + (glyph.position.x - left[column - min_col]);
                            let at = point(x, baseline + upward(glyph.position.y));
                            paint_glyph(content, run.font_id, glyph, at, color, look.size, window);
                        }
                    }
                }
            }
            None => {
                paint_layout(content, &shaped, point(pen, top.y), color, look, window);
            }
        }
        start += text.len();
        pen += shaped.width;
    }
    LEFT_SCRATCH.with(|scratch| *scratch.borrow_mut() = left);
}

/// Adds `len` bytes in `font` and `color` to the last run, or starts one.
pub(super) fn extend(runs: &mut Vec<TextRun>, len: usize, font: &gpui::Font, color: gpui::Hsla) {
    match runs.last_mut() {
        Some(last) if last.color == color && last.font == *font => last.len += len,
        _ => runs.push(TextRun {
            len,
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }),
    }
}

/// Asks for a character's emoji presentation, which a program may count as one cell.
const EMOJI: char = '\u{FE0F}';

/// `look` at the size an emoji fits one cell, when the cell after it holds a character the emoji would cover.
pub(super) fn narrowed(
    row: &crate::term::frame::Row,
    column: usize,
    content: &str,
    look: &Look,
) -> Option<Look> {
    if !content.ends_with(EMOJI) {
        return None;
    }
    // A wide cell's second half is a space, as is a free cell.
    let next = row.text.chars().nth(column + 1)?;
    if next == ' ' && !row.alone.iter().any(|(at, ..)| *at == column + 1) {
        return None;
    }
    let size = look.size.min(look.cell.width * 0.85);
    Some(Look {
        size,
        baseline: look.baseline - (look.size - size) * 0.3,
        ..look.clone()
    })
}

/// CoreText gives glyph offsets growing upward; the screen grows downward.
#[cfg(target_os = "macos")]
fn upward(y: Pixels) -> Pixels {
    -y
}

#[cfg(not(target_os = "macos"))]
fn upward(y: Pixels) -> Pixels {
    y
}

#[cfg(test)]
mod tests;

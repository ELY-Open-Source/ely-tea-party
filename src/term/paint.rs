mod decor;
mod edges;
mod glyphs;

use std::{borrow::Cow, rc::Rc, sync::Arc};

use unicode_segmentation::UnicodeSegmentation;

use decor::{decorate, paint_cursor, paint_drawn};
use glyphs::{draw, extend};

use alacritty_terminal::vte::ansi::CursorShape;
use gpui::{
    Bounds, ContentMask, Corners, ElementInputHandler, Entity, Font, FontId, FontStyle, FontWeight,
    Hsla, IntoElement, Pixels, Point, RenderImage, Size, Styled, TextRun, Window, canvas, fill,
    point, px, size,
};

use super::{
    boxes,
    frame::{Cursor, Frame, Style, Underline},
    graphics::{Layer, Shown},
    view::TerminalView,
};

/// How the grid paints: font, cell, metrics and the cursor's colors.
#[derive(Clone)]
pub struct Look {
    pub font: Font,
    pub font_id: FontId,
    /// Draws icons the font lacks.
    pub icons: Font,
    /// Draws CJK characters; none leaves them to `font`.
    pub cjk: Option<Font>,
    pub size: Pixels,
    pub cell: Size<Pixels>,
    /// From a cell's top to the text's baseline.
    pub baseline: Pixels,
    pub descent: Pixels,
    pub rule: Pixels,
    pub cursor: Hsla,
    pub cursor_text: Hsla,
    /// The terminal's own text and ground, for text an input method composes.
    pub fg: Hsla,
    pub bg: Hsla,
}

/// The grid fitted to its box: it sizes the pty, then paints each row, the cursor and composed text.
pub fn grid(
    view: Entity<TerminalView>,
    frame: Rc<Frame>,
    cursor: Option<(Cursor, CursorShape)>,
    preedit: Option<String>,
    look: Look,
    (pictures, stale): (Vec<Shown>, Vec<Arc<RenderImage>>),
) -> impl IntoElement {
    let cell = look.cell;
    let (fit, input) = (view.clone(), view);
    let at = frame.caret;
    canvas(
        move |bounds, window, cx| {
            let columns = (bounds.size.width / cell.width).floor() as usize;
            let lines = (bounds.size.height / cell.height).floor() as usize;
            let origin = snapped(bounds.origin, window);
            fit.update(cx, |view, cx| {
                let moved = view.pointer.hover.is_some()
                    && (view.pointer.origin != origin || view.pointer.cell != cell);
                (view.pointer.origin, view.pointer.cell) = (origin, cell);
                if let Some((row, column)) = at {
                    let corner =
                        origin + point(cell.width * column as f32, cell.height * row as f32);
                    let caret = Bounds::new(corner, cell);
                    if caret != view.caret {
                        log::trace!("terminal {}: the caret moves to {caret:?}", view.pty.pid);
                        view.caret = caret;
                    }
                }
                if view.fit(columns, lines, cx) || moved {
                    cx.notify();
                    window.request_animation_frame();
                }
            });
        },
        move |bounds, _, window, cx| {
            log::trace!(
                "terminal: paint {:?}, row 0 {:?}, caret {at:?}, its row's grounds {:?}, cursor {:?}, composing {preedit:?}",
                bounds,
                frame.rows.first().map(|row| row.text.trim_end()),
                at.map(|(row, _)| grounds(&frame.rows[row])),
                cursor.as_ref().map(|(_, shape)| shape),
            );
            let focus = input.read(cx).focus.clone();
            window.handle_input(&focus, ElementInputHandler::new(bounds, input.clone()), cx);
            let origin = snapped(bounds.origin, window);
            drop_pictures(stale, window);
            let top = |index: usize| origin + point(px(0.), cell.height * index as f32);
            // A layer is ordered once, not per glyph; in one, quads lie under glyphs, so grounds, text and the cursor take one each.
            paint_pictures(&pictures, Layer::Under, origin, cell, window);
            window.paint_layer(|window| edges::paint(&frame, bounds, origin, &look, window));
            paint_pictures(&pictures, Layer::Between, origin, cell, window);
            window.paint_layer(|window| {
                for (index, row) in frame.rows.iter().enumerate() {
                    paint_text(row, top(index), &look, window);
                }
            });
            paint_pictures(&pictures, Layer::Over, origin, cell, window);
            match (&preedit, at, &cursor) {
                (Some(text), Some(at), _) => window
                    .paint_layer(|window| paint_preedit(text, at, bounds, origin, &look, window)),
                (None, _, Some((cursor, shape))) => {
                    let at = input.read(cx).glide_position((cursor.row, cursor.column));
                    // Until it lands, the cursor draws again.
                    if at != (cursor.row as f32, cursor.column as f32) {
                        window.request_animation_frame();
                    }
                    window.paint_layer(|window| {
                        paint_cursor(cursor, *shape, at, origin, &look, window)
                    })
                }
                _ => {}
            }
        },
    )
    .size_full()
}

/// `length` on a whole device pixel at `scale`.
fn snap_px(length: Pixels, scale: f32) -> Pixels {
    px((f32::from(length) * scale).round() / scale)
}

/// `origin` on a whole device pixel.
fn snapped(origin: Point<Pixels>, window: &Window) -> Point<Pixels> {
    let scale = window.scale_factor();
    point(snap_px(origin.x, scale), snap_px(origin.y, scale))
}

/// Text an input method composes, over the cursor's cell on the terminal's ground, underlined.
fn paint_preedit(
    text: &str,
    (row, column): (usize, usize),
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    // gpui shapes no newline; a composition may hold one.
    let text = &crate::sessions::one_line(text);
    let cell = look.cell;
    let corner = origin + point(cell.width * column as f32, cell.height * row as f32);
    let style = Style {
        fg: look.fg,
        bg: None,
        bold: false,
        italic: false,
        underline: Underline::Single,
        underline_color: look.fg,
        strike: false,
    };
    let runs = runs(text, &style, look.fg, look, window);
    let shaped =
        (!text.is_empty() && !runs.is_empty()).then(|| glyphs::shape(text, &runs, look, window));
    let width = shaped
        .as_ref()
        .map_or(cell.width, |line| line.width.max(cell.width));
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        window.paint_quad(fill(Bounds::new(corner, size(width, cell.height)), look.bg));
        if let Some(shaped) = &shaped {
            glyphs::paint_layout(text, shaped, corner, look.fg, look, window);
        }
        decorate(corner, width, &style, look, window);
    });
}

fn face(style: &Style, base: &Font) -> Font {
    Font {
        weight: if style.bold {
            FontWeight((base.weight.0 + 300.).min(900.))
        } else {
            base.weight
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..base.clone()
    }
}

/// Borrows `base` when neither bold nor italic; clones and adjusts it otherwise.
fn styled_font<'a>(style: &Style, base: &'a Font) -> Cow<'a, Font> {
    if style.bold || style.italic {
        Cow::Owned(face(style, base))
    } else {
        Cow::Borrowed(base)
    }
}

/// Each run's style with the columns it covers.
fn spans(row: &super::frame::Row) -> Vec<(usize, usize, Style)> {
    let (mut byte, mut column) = (0, 0);
    row.runs
        .iter()
        .map(|(len, style)| {
            let slice = &row.text[byte..byte + len];
            let columns = if slice.is_ascii() {
                *len
            } else {
                slice.chars().count()
            };
            let span = (column, columns, *style);
            byte += len;
            column += columns;
            span
        })
        .collect()
}

/// Takes textures out of the window's atlas.
pub fn drop_pictures(pictures: Vec<Arc<RenderImage>>, window: &mut Window) {
    if !pictures.is_empty() {
        log::debug!("terminal: {} textures dropped", pictures.len());
    }
    for picture in pictures {
        if let Err(error) = window.drop_image(picture) {
            log::error!("terminal: a texture did not drop: {error:#}");
        }
    }
}

/// Kitty graphics placements of `layer`, cells measured from `origin`.
fn paint_pictures(
    pictures: &[Shown],
    layer: Layer,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    window: &mut Window,
) {
    let at = |cells: Bounds<f32>| {
        Bounds::new(
            origin + point(cell.width * cells.origin.x, cell.height * cells.origin.y),
            size(
                cell.width * cells.size.width,
                cell.height * cells.size.height,
            ),
        )
    };
    for shown in pictures.iter().filter(|shown| shown.layer == layer) {
        let (clip, whole) = (at(shown.clip), at(shown.whole));
        let picture = Arc::clone(&shown.picture);
        // A mask clips it; gpui's clip rounds to source pixels.
        let mask = Some(ContentMask { bounds: clip });
        let painted = window.with_content_mask(mask, |window| {
            window.paint_image(whole, whole, Corners::default(), picture, 0, false)
        });
        if let Err(error) = painted {
            log::error!("terminal: an image did not paint: {error:#}");
        }
    }
}

/// The columns of a row that paint a ground, with its color.
fn grounds(row: &super::frame::Row) -> Vec<(usize, usize, Hsla)> {
    spans(row)
        .into_iter()
        .filter_map(|(column, columns, style)| Some((column, columns, style.bg?)))
        .collect()
}

/// The prefix of `row.text` without trailing ASCII spaces, paired with its clipped style runs.
fn visible_slices(row: &super::frame::Row) -> (&str, impl Iterator<Item = (&str, &Style)>) {
    let end = row.text.trim_end_matches(' ').len();
    let trimmed = &row.text[..end];
    let mut byte = 0;
    let slices = row.runs.iter().map_while(move |(len, style)| {
        if byte >= end {
            return None;
        }
        let next = (byte + *len).min(end);
        let slice = &trimmed[byte..next];
        byte = next;
        Some((slice, style))
    });
    (trimmed, slices)
}

/// A row's text and decorations.
fn paint_text(row: &super::frame::Row, top: Point<Pixels>, look: &Look, window: &mut Window) {
    let cell = look.cell;
    let at = |column: usize| top + point(cell.width * column as f32, px(0.));
    let (trimmed, slices) = visible_slices(row);
    if !trimmed.is_empty() {
        let mut row_runs = Vec::with_capacity(row.runs.len());
        for (slice, style) in slices {
            push_runs(&mut row_runs, slice, style, style.fg, look, window);
        }
        draw(trimmed, &row_runs, top, Some(cell.width), look, window);
    }
    for (column, content, style) in &row.alone {
        let small = glyphs::narrowed(row, *column, content, look);
        let look = small.as_ref().unwrap_or(look);
        paint_alone(content, style.fg, style, at(*column), look, window);
    }
    let (mut byte, mut column) = (0, 0);
    for (len, style) in &row.runs {
        let slice = &row.text[byte..byte + len];
        let columns = if slice.is_ascii() {
            *len
        } else {
            slice.chars().count()
        };
        if style.underline != Underline::None || style.strike {
            let width = cell.width * columns as f32;
            decorate(at(column), width, style, look, window);
        }
        byte += len;
        column += columns;
    }
}

/// Appends text runs for `text` in `style` and `color` into `out`.
fn push_runs_with(
    out: &mut Vec<TextRun>,
    text: &str,
    style: &Style,
    color: Hsla,
    look: &Look,
    mut has_glyph: impl FnMut(char) -> bool,
) {
    if text.is_empty() {
        return;
    }
    let base = styled_font(style, &look.font);
    if text.is_ascii() {
        extend(out, text.len(), &base, color);
        return;
    }
    let cjk = look.cjk.as_ref().map(|cjk| styled_font(style, cjk));
    for cluster in text.graphemes(true) {
        let first = cluster.chars().next().expect("a cluster holds a character");
        if let Some(cjk) = cjk.as_deref().filter(|_| super::fonts::cjk(first)) {
            extend(out, cluster.len(), cjk, color);
            continue;
        }
        for ch in cluster.chars() {
            let missing = private(ch) && !has_glyph(ch);
            extend(
                out,
                ch.len_utf8(),
                if missing { &look.icons } else { &base },
                color,
            );
        }
    }
}

/// Appends text runs for `text` in `style` and `color` into `out`.
fn push_runs(
    out: &mut Vec<TextRun>,
    text: &str,
    style: &Style,
    color: Hsla,
    look: &Look,
    window: &Window,
) {
    let system = window.text_system();
    push_runs_with(out, text, style, color, look, |ch| {
        system.advance(look.font_id, look.size, ch).is_ok()
    });
}

/// Text runs for `text` in `style` and `color`: a CJK cluster takes the CJK font, an icon the font lacks the icon font.
fn runs(text: &str, style: &Style, color: Hsla, look: &Look, window: &Window) -> Vec<TextRun> {
    let mut out = Vec::new();
    push_runs(&mut out, text, style, color, look, window);
    out
}

/// Unicode's private use areas, where Nerd Font icons live.
fn private(ch: char) -> bool {
    matches!(ch, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
}

/// Paints `content` alone at `origin`, a cell's top-left, its marks where shaping puts them.
fn text(
    content: &str,
    color: Hsla,
    style: &Style,
    origin: Point<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    let runs = runs(content, style, color, look, window);
    draw(content, &runs, origin, None, look, window);
}

/// Paints a cell's text alone at `corner`: a drawn base as shapes, its marks over a no-break space.
fn paint_alone(
    content: &str,
    color: Hsla,
    style: &Style,
    corner: Point<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    let mut chars = content.chars();
    match chars.next() {
        Some(base) if boxes::drawn(base) => {
            paint_drawn(base, color, corner, look, window);
            let marks = chars.as_str();
            if !marks.is_empty() {
                let shown = format!("\u{A0}{marks}");
                text(&shown, color, style, corner, look, window);
            }
        }
        _ => text(content, color, style, corner, look, window),
    }
}

#[cfg(test)]
mod tests;

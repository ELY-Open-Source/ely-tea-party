use alacritty_terminal::vte::ansi::CursorShape;
use gpui::{
    Bounds, ContentMask, Hsla, PathBuilder, Pixels, Point, StrikethroughStyle, UnderlineStyle,
    Window, fill, outline, point, px, size,
};

use super::{Look, glyphs, paint_alone, snap_px, snapped};
use crate::term::{
    boxes::{self, Shape},
    frame::{Cursor, Style, Underline},
};

/// Paints `ch` as shapes in `color`, clipped to the cell at `corner`, a device pixel corner.
pub(super) fn paint_drawn(
    ch: char,
    color: Hsla,
    corner: Point<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let device = |length: Pixels| (f32::from(length) * scale).round() as u32;
    let (w, h, t) = (
        device(look.cell.width),
        device(look.cell.height),
        device(look.rule).max(1),
    );
    let at = |(x, y): (f32, f32)| corner + point(px(x / scale), px(y / scale));
    let mask = ContentMask {
        bounds: Bounds::new(corner, look.cell),
    };
    window.with_content_mask(Some(mask), |window| {
        for piece in boxes::shapes(ch, w, h, t) {
            match piece {
                Shape::Rect { x, y, w, h, alpha } => {
                    let length = |device: u32| px(device as f32 / scale);
                    let bounds = Bounds::new(at((x as f32, y as f32)), size(length(w), length(h)));
                    window.paint_quad(fill(bounds, color.opacity(alpha)));
                }
                Shape::Fill(points) => {
                    let mut builder = PathBuilder::fill();
                    builder.move_to(at(points[0]));
                    for &corner in &points[1..] {
                        builder.line_to(at(corner));
                    }
                    builder.close();
                    match builder.build() {
                        Ok(path) => window.paint_path(path, color),
                        Err(error) => log::error!(
                            "terminal: U+{:04X} failed to tessellate: {error:?}",
                            ch as u32
                        ),
                    }
                }
            }
        }
    });
}

/// Underlines and strikethrough under `width` from `origin`, a cell's top-left.
pub(super) fn decorate(
    origin: Point<Pixels>,
    width: Pixels,
    style: &Style,
    look: &Look,
    window: &mut Window,
) {
    if style.underline == Underline::None && !style.strike {
        return;
    }
    let scale = window.scale_factor();
    let rule = look.rule;
    let line = snap_px(
        origin.y + look.baseline + (look.descent * 0.45).max(rule),
        scale,
    );
    let bar = |x: Pixels, y: Pixels, w: Pixels| {
        fill(
            Bounds::new(point(x, y), size(w, rule)),
            style.underline_color,
        )
    };
    match style.underline {
        Underline::None => {}
        Underline::Single => window.paint_quad(bar(origin.x, line, width)),
        Underline::Double => {
            window.paint_quad(bar(origin.x, line - rule, width));
            window.paint_quad(bar(origin.x, line + rule, width));
        }
        Underline::Curly => window.paint_underline(
            point(origin.x, line - rule),
            width,
            &UnderlineStyle {
                thickness: rule,
                color: Some(style.underline_color),
                wavy: true,
            },
        ),
        Underline::Dotted => {
            let mut x = origin.x;
            while x < origin.x + width {
                window.paint_quad(bar(x, line, rule));
                x += rule * 2.;
            }
        }
        Underline::Dashed => {
            let dash = look.cell.width * 0.5;
            let mut x = origin.x;
            while x < origin.x + width {
                window.paint_quad(bar(x, line, dash.min(origin.x + width - x)));
                x += dash * 2.;
            }
        }
    }
    if style.strike {
        let middle = snap_px(origin.y + look.baseline - look.size * 0.3, scale);
        window.paint_strikethrough(
            point(origin.x, middle),
            width,
            &StrikethroughStyle {
                thickness: rule,
                color: Some(style.fg),
            },
        );
    }
}

pub(super) fn paint_cursor(
    cursor: &Cursor,
    shape: CursorShape,
    at: (f32, f32),
    origin: Point<Pixels>,
    look: &Look,
    window: &mut Window,
) {
    let cell = look.cell;
    let landed = at == (cursor.row as f32, cursor.column as f32);
    let corner = snapped(
        origin + point(cell.width * at.1, cell.height * at.0),
        window,
    );
    let width = cell.width * if cursor.wide { 2. } else { 1. };
    let whole = Bounds::new(corner, size(width, cell.height));
    match shape {
        CursorShape::Block => {
            let color = if landed {
                look.cursor
            } else {
                look.cursor.opacity(0.75)
            };
            window.paint_quad(fill(whole, color));
            // The character inverts once the block lands on it.
            if landed && !glyphs::is_blank(&cursor.text) {
                paint_alone(
                    &cursor.text,
                    look.cursor_text,
                    &cursor.style,
                    corner,
                    look,
                    window,
                );
            }
        }
        CursorShape::HollowBlock => {
            window.paint_quad(outline(whole, look.cursor, gpui::BorderStyle::Solid));
        }
        CursorShape::Beam => {
            let bar = Bounds::new(corner, size((look.rule * 2.).max(px(1.)), cell.height));
            window.paint_quad(fill(bar, look.cursor));
        }
        CursorShape::Underline => {
            let height = look.rule * 2.;
            let bar = Bounds::new(
                corner + point(px(0.), cell.height - height),
                size(width, height),
            );
            window.paint_quad(fill(bar, look.cursor));
        }
        CursorShape::Hidden => {}
    }
}

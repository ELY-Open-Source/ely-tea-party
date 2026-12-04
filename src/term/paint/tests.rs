use super::*;
use crate::term::frame::{Row, Underline};

#[test]
fn spans_count_columns_not_bytes() {
    let style = Style {
        fg: gpui::black(),
        bg: None,
        bold: false,
        italic: false,
        underline: Underline::None,
        underline_color: gpui::black(),
        strike: false,
    };
    let bold = Style {
        bold: true,
        ..style
    };
    let row = Row {
        text: "中 ab".into(),
        runs: vec![(4, style), (2, bold)],
        alone: Vec::new(),
        keeps: false,
    };
    let spans: Vec<_> = spans(&row).into_iter().map(|(at, n, _)| (at, n)).collect();
    assert_eq!(spans, [(0, 2), (2, 2)]);
}

#[test]
fn icons_live_in_the_private_use_areas() {
    assert!(private('\u{E0B0}'));
    assert!(private('\u{F0035}'));
    assert!(!private('a'));
    assert!(!private('中'));
}

#[test]
fn bold_sits_300_above_the_text_up_to_900() {
    let style = Style {
        fg: gpui::black(),
        bg: None,
        bold: false,
        italic: false,
        underline: Underline::None,
        underline_color: gpui::black(),
        strike: false,
    };
    let bold = Style {
        bold: true,
        ..style
    };
    let weight = |text: f32, style: &Style| {
        face(
            style,
            &gpui::Font {
                weight: FontWeight(text),
                ..gpui::font("JetBrains Mono")
            },
        )
        .weight
        .0
    };
    assert_eq!(weight(400., &style), 400.);
    assert_eq!(weight(400., &bold), 700.);
    assert_eq!(weight(300., &bold), 600.);
    assert_eq!(weight(700., &bold), 900.);
}

#[test]
fn an_emoji_in_one_cell_shrinks_only_beside_a_character() {
    let style = Style {
        fg: gpui::black(),
        bg: None,
        bold: false,
        italic: false,
        underline: Underline::None,
        underline_color: gpui::black(),
        strike: false,
    };
    let look = Look {
        font: gpui::font("JetBrains Mono"),
        font_id: gpui::FontId(0),
        icons: gpui::font("JetBrains Mono"),
        cjk: None,
        size: px(13.),
        cell: size(px(8.), px(16.)),
        baseline: px(12.),
        descent: px(3.),
        rule: px(1.),
        cursor: gpui::black(),
        cursor_text: gpui::black(),
        fg: gpui::black(),
        bg: gpui::black(),
    };
    let row = |text: &str| Row {
        text: text.into(),
        runs: vec![(text.len(), style)],
        alone: vec![(0, "\u{26A0}\u{FE0F}".into(), style)],
        keeps: false,
    };
    let fitted = |text: &str| glyphs::narrowed(&row(text), 0, "\u{26A0}\u{FE0F}", &look);
    assert!(fitted("  a").is_none(), "a free cell takes the overhang");
    assert!(fitted(" ").is_none(), "the row's end");
    let small = fitted(" a").expect("a character beside it");
    assert!(small.size <= look.cell.width && small.baseline < look.baseline);
    assert!(glyphs::narrowed(&row(" a"), 0, "\u{2500}", &look).is_none());
}

fn plain_style(fg: Hsla) -> Style {
    Style {
        fg,
        bg: None,
        bold: false,
        italic: false,
        underline: Underline::None,
        underline_color: fg,
        strike: false,
    }
}

fn sample_look() -> Look {
    Look {
        font: gpui::font("JetBrains Mono"),
        font_id: gpui::FontId(0),
        icons: gpui::font("JetBrainsMono Nerd Font Mono"),
        cjk: Some(gpui::font("PingFang SC")),
        size: px(13.),
        cell: size(px(8.), px(16.)),
        baseline: px(12.),
        descent: px(3.),
        rule: px(1.),
        cursor: gpui::white(),
        cursor_text: gpui::black(),
        fg: gpui::white(),
        bg: gpui::black(),
    }
}

#[test]
fn visible_slices_trims_trailing_spaces_and_skips_blank_rows() {
    let s1 = plain_style(gpui::white());
    let s2 = plain_style(gpui::red());

    let blank = Row {
        text: "     ".into(),
        runs: vec![(3, s1), (2, s2)],
        alone: Vec::new(),
        keeps: false,
    };
    let (trimmed, slices) = visible_slices(&blank);
    assert_eq!(trimmed, "");
    assert_eq!(slices.count(), 0);

    let trailing = Row {
        text: "ab   ".into(),
        runs: vec![(3, s1), (2, s2)],
        alone: Vec::new(),
        keeps: false,
    };
    let (trimmed, slices) = visible_slices(&trailing);
    let slices: Vec<_> = slices.collect();
    assert_eq!(trimmed, "ab");
    assert_eq!(slices, vec![("ab", &s1)]);

    let wide = Row {
        text: "中   ".into(),
        runs: vec![(4, s1), (2, s2)],
        alone: Vec::new(),
        keeps: false,
    };
    let (trimmed, slices) = visible_slices(&wide);
    let slices: Vec<_> = slices.collect();
    assert_eq!(trimmed, "中");
    assert_eq!(slices, vec![("中", &s1)]);

    let inner = Row {
        text: "  a b  ".into(),
        runs: vec![(4, s1), (3, s2)],
        alone: Vec::new(),
        keeps: false,
    };
    let (trimmed, slices) = visible_slices(&inner);
    let slices: Vec<_> = slices.collect();
    assert_eq!(trimmed, "  a b");
    assert_eq!(slices, vec![("  a ", &s1), ("b", &s2)]);
}

#[test]
fn ascii_fast_path_emits_one_run_and_coalesces_matching_runs() {
    let look = sample_look();
    let s1 = plain_style(gpui::white());
    let s1_underlined = Style {
        underline: Underline::Single,
        ..s1
    };
    let s2 = plain_style(gpui::red());
    let bold = Style { bold: true, ..s1 };

    let mut out = Vec::new();
    let mut glyph_queries = 0usize;
    push_runs_with(&mut out, "hello ", &s1, s1.fg, &look, |_| {
        glyph_queries += 1;
        true
    });
    push_runs_with(
        &mut out,
        "world",
        &s1_underlined,
        s1_underlined.fg,
        &look,
        |_| {
            glyph_queries += 1;
            true
        },
    );
    push_runs_with(&mut out, "!", &s2, s2.fg, &look, |_| {
        glyph_queries += 1;
        true
    });
    push_runs_with(&mut out, "B", &bold, bold.fg, &look, |_| {
        glyph_queries += 1;
        true
    });

    assert_eq!(glyph_queries, 0, "ASCII never queries glyph presence");
    assert_eq!(out.len(), 3);
    assert_eq!(
        (out[0].len, out[0].color, &out[0].font),
        (11, gpui::white(), &look.font)
    );
    assert_eq!(
        (out[1].len, out[1].color, &out[1].font),
        (1, gpui::red(), &look.font)
    );
    assert_eq!((out[2].len, out[2].font.weight), (1, FontWeight(700.)));
}

#[test]
fn non_ascii_runs_route_cjk_and_missing_pua_icons() {
    let look = sample_look();
    let style = plain_style(gpui::white());
    let mut out = Vec::new();
    push_runs_with(&mut out, "a中\u{E0B0}b", &style, style.fg, &look, |ch| {
        ch != '\u{E0B0}'
    });

    assert_eq!(out.len(), 4);
    assert_eq!((out[0].len, &out[0].font), (1, &look.font));
    assert_eq!(
        (out[1].len, &out[1].font),
        ("中".len(), look.cjk.as_ref().expect("cjk font"))
    );
    assert_eq!((out[2].len, &out[2].font), ("\u{E0B0}".len(), &look.icons));
    assert_eq!((out[3].len, &out[3].font), (1, &look.font));
}

#[test]
fn snap_px_aligns_to_whole_device_pixels() {
    for scale in [1.0_f32, 1.25, 1.5, 2.0] {
        for raw in [12.3_f32, 14.7, 27.1, 41.6] {
            let snapped = snap_px(px(raw), scale);
            let device = f32::from(snapped) * scale;
            assert!(
                (device - device.round()).abs() < 1e-4,
                "scale={scale}, raw={raw}, device={device}"
            );
        }
    }
}

use super::*;
use gpui::px;

fn run(len: usize, color: gpui::Hsla) -> TextRun {
    TextRun {
        len,
        color,
        ..Default::default()
    }
}

#[test]
fn shaping_keeps_fonts_and_original_paint_colors() {
    let original = vec![
        TextRun {
            len: "中".len(),
            font: gpui::font("JetBrains Mono"),
            color: gpui::white(),
            ..Default::default()
        },
        TextRun {
            len: 2,
            font: gpui::font("JetBrainsMono Nerd Font Mono").bold().italic(),
            color: gpui::black(),
            ..Default::default()
        },
    ];
    let runs = original.clone();
    let shaped = shaping_runs(&runs);
    assert_eq!(shaped.len(), runs.len());
    for (shaped, source) in shaped.iter().zip(&runs) {
        let mut expected = source.clone();
        expected.color = gpui::black();
        assert_eq!(*shaped, expected);
    }
    assert_eq!(runs, original);
    assert!(shaping_runs(&[]).is_empty());
}

#[test]
fn different_colors_shape_operators_separately() {
    let runs = [run(1, gpui::white()), run(1, gpui::black())];
    for text in ["!=", "->", "=="] {
        let parts: Vec<_> = sections(text, &runs).collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].0, &text[..1]);
        assert_eq!(parts[1].0, &text[1..]);
        assert_eq!(parts[0].1[0].color, gpui::white());
        assert_eq!(parts[1].1[0].color, gpui::black());
    }
}

#[test]
fn same_color_keeps_the_operator_in_one_shaping_call() {
    let runs = [run(1, gpui::white()), run(1, gpui::white())];
    for text in ["!=", "->", "=="] {
        let parts: Vec<_> = sections(text, &runs).collect();
        assert_eq!(parts, [(text, runs.as_slice())]);
    }
}

#[test]
fn sections_preserve_utf8_boundaries_and_font_changes() {
    let runs = [
        run(3, gpui::white()),
        TextRun {
            font: gpui::font("JetBrains Mono").bold(),
            ..run(2, gpui::white())
        },
        run(1, gpui::black()),
    ];
    let parts: Vec<_> = sections("中 ab", &runs).collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].0, "中 a");
    assert_eq!(parts[0].0.chars().count(), 3);
    assert_eq!(parts[0].1, &runs[..2]);
    assert_eq!(parts[1].0, "b");
    assert!(sections("", &[]).next().is_none());
}

fn plain(content: &str) -> Vec<usize> {
    anchors(content, &[run(content.len(), gpui::white())])
}

#[test]
fn a_space_never_holds_the_mark_after_it() {
    let map = plain("👨 🏾X");
    assert_eq!((map[0], map[4], map[5], map[9]), (0, 1, 2, 3));
}

#[test]
fn clusters_break_where_colors_change() {
    let flag = "🇺🇸X";
    let split = [
        run(4, gpui::white()),
        run(4, gpui::black()),
        run(1, gpui::white()),
    ];
    assert_eq!((plain(flag)[0], plain(flag)[4]), (0, 0));
    assert_eq!(anchors(flag, &split)[4], 1);
}

#[test]
fn anchors_count_characters_and_join_clusters() {
    let map = plain("中 aகொא");
    assert_eq!(
        (map[0], map[3], map[4], map[5], map[8], map[11]),
        (0, 1, 2, 3, 3, 5)
    );
}

#[test]
fn right_to_left_glyphs_keep_their_logical_columns() {
    let map = plain("abc אב");
    let shaped = [(2, px(0.)), (0, px(10.))];
    assert_eq!(places(&map, 4, &shaped, px(10.)), [px(50.), px(40.)]);
}

#[test]
fn glyphs_of_one_character_keep_their_offsets() {
    let map = plain("ab");
    let shaped = [(0, px(1.)), (0, px(4.)), (1, px(12.))];
    assert_eq!(places(&map, 0, &shaped, px(10.)), [px(0.), px(3.), px(10.)]);
}

#[test]
fn a_reordered_cluster_keeps_its_shape() {
    let map = plain("xகொ");
    let shaped = [(4, px(0.)), (1, px(14.5)), (4, px(29.))];
    let placed = places(&map, 0, &shaped, px(14.5));
    assert_eq!(placed, [px(14.5), px(29.), px(43.5)]);
}

#[test]
fn anchors_ascii_fast_path_maps_each_byte_to_its_column() {
    let text = "fn main() -> Result<()>";
    let runs = [
        run(3, gpui::red()),
        run(7, gpui::white()),
        run(text.len() - 10, gpui::blue()),
    ];
    let expected: Vec<usize> = (0..text.len()).collect();
    assert_eq!(anchors(text, &runs), expected);

    // Mixed non-ASCII and ASCII sections preserve column offsets.
    let mixed = "中 abc";
    let mixed_runs = [run("中 ".len(), gpui::red()), run(3, gpui::white())];
    let map = anchors(mixed, &mixed_runs);
    assert_eq!((map[0], map[3], map[4], map[5], map[6]), (0, 1, 2, 3, 4));
}

#[test]
fn places_dense_vec_handles_empty_and_high_column_slices() {
    let row = " ".repeat(100) + "hello";
    let map = plain(&row);
    assert!(places(&map, 100, &[], px(8.)).is_empty());

    let shaped = [(0, px(0.)), (1, px(8.)), (1, px(10.)), (4, px(32.))];
    assert_eq!(
        places(&map, 100, &shaped, px(8.)),
        [px(800.), px(808.), px(810.), px(832.)]
    );
}

#[test]
fn is_blank_detects_ascii_spaces_only() {
    assert!(is_blank(""));
    assert!(is_blank(" "));
    assert!(is_blank("     "));
    assert!(!is_blank(" a "));
    assert!(!is_blank("\u{A0}"));
    assert!(!is_blank("中"));
}

#[test]
fn section_cache_hits_across_colors_and_bounds_capacity() {
    let mut cache = SectionCache::new(2);
    let font_id = gpui::FontId(1);
    let size_bits = 13.0_f32.to_bits();
    let white_runs = [TextRun {
        len: 5,
        font: gpui::font("JetBrains Mono"),
        color: gpui::white(),
        ..Default::default()
    }];
    let red_runs = [TextRun {
        color: gpui::red(),
        ..white_runs[0].clone()
    }];
    let bold_runs = [TextRun {
        font: gpui::font("JetBrains Mono").bold(),
        ..white_runs[0].clone()
    }];

    let h1 = SectionCache::<usize>::key_hash("hello", size_bits, font_id, &white_runs);
    cache.insert_hashed(h1, "hello", size_bits, font_id, &white_runs, 42);

    // Different color with identical font & length hits the same entry.
    let h_red = SectionCache::<usize>::key_hash("hello", size_bits, font_id, &red_runs);
    assert_eq!(
        cache.get_hashed(h_red, "hello", size_bits, font_id, &red_runs),
        Some(42)
    );
    // Different font, size, font_id, or text misses.
    let h_bold = SectionCache::<usize>::key_hash("hello", size_bits, font_id, &bold_runs);
    assert_eq!(
        cache.get_hashed(h_bold, "hello", size_bits, font_id, &bold_runs),
        None
    );
    let h_size = SectionCache::<usize>::key_hash("hello", 14.0_f32.to_bits(), font_id, &white_runs);
    assert_eq!(
        cache.get_hashed(h_size, "hello", 14.0_f32.to_bits(), font_id, &white_runs),
        None
    );
    let h_id = SectionCache::<usize>::key_hash("hello", size_bits, gpui::FontId(2), &white_runs);
    assert_eq!(
        cache.get_hashed(h_id, "hello", size_bits, gpui::FontId(2), &white_runs),
        None
    );

    // Inserting beyond cap clears prior entries and keeps the map bounded.
    let h2 = SectionCache::<usize>::key_hash("world", size_bits, font_id, &white_runs);
    cache.insert_hashed(h2, "world", size_bits, font_id, &white_runs, 7);
    let h3 = SectionCache::<usize>::key_hash("again", size_bits, font_id, &white_runs);
    cache.insert_hashed(h3, "again", size_bits, font_id, &white_runs, 9);
    assert_eq!(cache.entries.len(), 1);
    assert_eq!(
        cache.get_hashed(h3, "again", size_bits, font_id, &white_runs),
        Some(9)
    );
    assert_eq!(
        cache.get_hashed(h1, "hello", size_bits, font_id, &white_runs),
        None
    );
}

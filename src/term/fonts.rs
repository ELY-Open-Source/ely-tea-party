//! The terminal's font, cell and metrics.

use gpui::{
    Font, FontFallbacks, FontFeatures, FontId, FontStyle, FontWeight, Pixels, Size, TextSystem,
    Window, px, size,
};

use super::{ink::Ink, paint::Look};
use crate::settings::Settings;

/// The bundled Nerd Font that draws icons any font lacks; gpui loads no font without an `m`.
pub const ICONS: &str = "JetBrainsMono Nerd Font Mono";

/// The bundled code font, the default.
pub const MONO: &str = "JetBrains Mono";

/// `font` as gpui loads it; gpui falls back to another font without a word, and loads none without an `m`.
pub fn load_font(font: &Font, system: &TextSystem) -> anyhow::Result<FontId> {
    let id = system.resolve_font(font);
    let loaded = system.get_font_for_id(id);
    anyhow::ensure!(
        loaded.is_some_and(|loaded| loaded.family == font.family),
        "the terminal cannot load {:?}",
        font.family
    );
    Ok(id)
}

/// Key for cached font metrics; changes when font settings, zoom or display scale change.
#[derive(PartialEq, Eq)]
struct Key {
    font_family: String,
    ligatures: bool,
    font_fallbacks: Vec<String>,
    font_weight: u32,
    cjk_font: String,
    line_height: u32,
    points: u32,
    scale: u32,
}

impl Key {
    fn matches(&self, settings: &Settings, points: f32, scale: f32) -> bool {
        self.font_family == settings.font_family
            && self.ligatures == settings.ligatures
            && self.font_fallbacks == settings.font_fallbacks
            && self.font_weight == settings.font_weight.to_bits()
            && self.cjk_font == settings.cjk_font
            && self.line_height == settings.line_height.to_bits()
            && self.points == points.to_bits()
            && self.scale == scale.to_bits()
    }

    fn of(settings: &Settings, points: f32, scale: f32) -> Self {
        Self {
            font_family: settings.font_family.clone(),
            ligatures: settings.ligatures,
            font_fallbacks: settings.font_fallbacks.clone(),
            font_weight: settings.font_weight.to_bits(),
            cjk_font: settings.cjk_font.clone(),
            line_height: settings.line_height.to_bits(),
            points: points.to_bits(),
            scale: scale.to_bits(),
        }
    }
}

/// Resolved font and cell metrics, independent of theme colors.
struct Metrics {
    font: Font,
    font_id: FontId,
    icons: Font,
    cjk: Option<Font>,
    size: Pixels,
    cell: Size<Pixels>,
    baseline: Pixels,
    descent: Pixels,
    rule: Pixels,
}

impl Metrics {
    fn look(&self, ink: &Ink) -> Look {
        Look {
            font_id: self.font_id,
            icons: self.icons.clone(),
            cjk: self.cjk.clone(),
            baseline: self.baseline,
            descent: self.descent,
            rule: self.rule,
            size: self.size,
            cell: self.cell,
            font: self.font.clone(),
            cursor: ink.cursor,
            cursor_text: ink.cursor_text,
            fg: ink.fg,
            bg: ink.bg,
        }
    }
}

/// Cached font metrics for a terminal view, avoiding per-frame font resolution and measurement.
#[derive(Default)]
pub(super) struct Cache {
    cached: Option<(Key, Metrics)>,
}

impl Cache {
    /// Font, cell and metrics at `points` on this window, reused while font inputs stay the same.
    pub(super) fn look(
        &mut self,
        settings: &Settings,
        points: f32,
        ink: &Ink,
        window: &Window,
    ) -> anyhow::Result<Look> {
        let scale = window.scale_factor();
        if let Some((key, metrics)) = &self.cached
            && key.matches(settings, points, scale)
        {
            return Ok(metrics.look(ink));
        }
        match measure(settings, points, scale, window) {
            Ok(metrics) => {
                let look = metrics.look(ink);
                self.cached = Some((Key::of(settings, points, scale), metrics));
                Ok(look)
            }
            Err(error) => {
                self.cached = None;
                Err(error)
            }
        }
    }
}

/// Resolves and measures the terminal's font at `points` and `scale`.
fn measure(
    settings: &Settings,
    points: f32,
    scale: f32,
    window: &Window,
) -> anyhow::Result<Metrics> {
    let font = Font {
        family: settings.font_family.clone().into(),
        features: if settings.ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        },
        fallbacks: (!settings.font_fallbacks.is_empty())
            .then(|| FontFallbacks::from_fonts(settings.font_fallbacks.clone())),
        weight: FontWeight(settings.font_weight),
        style: FontStyle::Normal,
    };
    let text = px(points);
    let system = window.text_system();
    let id = load_font(&font, system)?;
    let advance = system
        .advance(id, text, 'M')
        .map_err(|error| anyhow::anyhow!("{} cannot measure M: {error}", settings.font_family))?;
    let snap = |length: Pixels| px((f32::from(length) * scale).round() / scale);
    let cell = size(
        snap(advance.width).max(px(1.)),
        snap(text * settings.line_height),
    );
    let (ascent, descent) = (system.ascent(id, text), system.descent(id, text).abs());
    let icons = Font {
        family: ICONS.into(),
        features: FontFeatures::default(),
        ..font.clone()
    };
    let cjk = (!settings.cjk_font.is_empty()).then(|| Font {
        family: settings.cjk_font.clone().into(),
        ..font.clone()
    });
    Ok(Metrics {
        font_id: id,
        icons,
        cjk,
        baseline: (cell.height - ascent - descent) / 2. + ascent,
        descent,
        rule: rule(points, scale),
        size: text,
        cell,
        font,
    })
}

/// The underline and box-drawing thickness at `points` and `scale`, rounded up to a device pixel.
fn rule(points: f32, scale: f32) -> Pixels {
    px(((points / 14.).max(1.) * scale).ceil() / scale)
}

/// Han, kana, Hangul, Bopomofo, CJK punctuation, vertical, small and fullwidth forms.
pub fn cjk(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11FF}'
            | '\u{2E80}'..='\u{2FFF}'
            | '\u{3000}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{A960}'..='\u{A97F}'
            | '\u{AC00}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE1F}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FFEF}'
            | '\u{16FE0}'..='\u{16FFF}'
            | '\u{1AFF0}'..='\u{1B16F}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

#[cfg(test)]
mod tests {
    use gpui::{Pixels, px};

    /// The whole device pixels a rule of `thickness` covers at `scale`.
    fn device(thickness: Pixels, scale: f32) -> u32 {
        (f32::from(thickness) * scale).round() as u32
    }

    #[test]
    fn rule_rounds_up_to_a_device_pixel() {
        assert_eq!(super::rule(13., 1.), px(1.));
        assert_eq!(super::rule(14., 1.), px(1.));
        assert_eq!(super::rule(16., 1.), px(2.));
        assert_eq!(super::rule(13., 1.25), px(2. / 1.25));
        assert_eq!(super::rule(16., 1.25), px(2. / 1.25));
        assert_eq!(device(super::rule(13., 1.25), 1.25), 2);
        assert_eq!(device(super::rule(16., 1.25), 1.25), 2);
        // A heavy arm is twice a light one, as Ghostty draws it.
        assert_eq!(device(super::rule(16., 1.25), 1.25) * 2, 4);
    }

    #[test]
    fn cjk_holds_han_kana_hangul_and_fullwidth_alone() {
        let more = [
            '\u{FE11}',
            '\u{FE12}',
            '\u{FE51}',
            '\u{1B000}',
            '\u{1AFF0}',
            '\u{1B11F}',
        ];
        for ch in ['中', '文', 'か', 'カ', '한', 'ㄅ', '。', '，', 'Ａ', '𠀀']
            .into_iter()
            .chain(more)
        {
            assert!(super::cjk(ch), "{ch}");
        }
        for ch in [
            'a', 'M', '─', '█', '\u{E0B0}', 'é', 'Ж', '😀', '\u{FE00}', '\u{FE20}',
        ] {
            assert!(!super::cjk(ch), "{ch}");
        }
    }

    #[test]
    fn cache_key_detects_any_font_metric_change() {
        let mut settings = crate::settings::Settings::default();
        let key = super::Key::of(&settings, 14., 2.);
        assert!(key.matches(&settings, 14., 2.));
        assert!(!key.matches(&settings, 15., 2.));
        assert!(!key.matches(&settings, 14., 1.));

        settings.font_family = "Menlo".into();
        assert!(!key.matches(&settings, 14., 2.));
        settings = crate::settings::Settings::default();

        settings.ligatures = !settings.ligatures;
        assert!(!key.matches(&settings, 14., 2.));
        settings = crate::settings::Settings::default();

        settings.font_fallbacks = vec!["Menlo".into()];
        assert!(!key.matches(&settings, 14., 2.));
        settings = crate::settings::Settings::default();

        settings.font_weight = 600.;
        assert!(!key.matches(&settings, 14., 2.));
        settings = crate::settings::Settings::default();

        settings.cjk_font = "PingFang SC".into();
        assert!(!key.matches(&settings, 14., 2.));
        settings = crate::settings::Settings::default();

        settings.line_height = 1.5;
        assert!(!key.matches(&settings, 14., 2.));
    }
}

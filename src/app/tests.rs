use gpui::{Bounds, point, px, size};

use super::{inside, named, placed};

fn area(x: f32, y: f32, width: f32, height: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

#[test]
fn a_place_whose_monitor_went_opens_nowhere() {
    let screen = area(0., 0., 1920., 1080.);
    let window = |x, y| area(x, y, 900., 600.);
    assert_eq!(placed(window(2500., 100.), screen, screen), None);
    assert_eq!(
        placed(window(400., -200.), screen, screen),
        Some(window(400., 0.))
    );
    assert_eq!(
        placed(window(400., 100.), screen, screen),
        Some(window(400., 100.))
    );
    let (display, visible) = (area(0., 0., 3008., 1269.), area(0., 30., 3008., 1148.));
    let tall = area(300., -600., 1200., 1269.);
    let fitted = area(300., 30., 1200., 1148.);
    assert_eq!(placed(tall, display, visible), Some(fitted));
}

#[test]
fn a_window_opens_on_the_one_display_its_uuid_names() {
    let ids = |all: &[&str]| {
        all.iter()
            .map(|id| Some(id.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(named(&ids(&["a", "b"]), "b"), Some(1));
    assert_eq!(named(&ids(&["a"]), "z"), None);
    assert_eq!(
        named(&ids(&["0", "0"]), "0"),
        None,
        "X screens share a nil uuid"
    );
    assert_eq!(named(&[None, Some("b".into())], "b"), Some(1));
}

#[test]
fn a_window_opens_inside_its_display() {
    let area = area(-2560., 25., 2560., 1415.);
    let kept = |x, y| {
        inside(
            super::Bounds::new(point(px(x), px(y)), size(px(900.), px(600.))),
            area,
        )
        .origin
    };
    assert_eq!(kept(-2000., 300.), point(px(-2000.), px(300.)));
    assert_eq!(kept(-2000., -300.), point(px(-2000.), px(25.)));
    assert_eq!(kept(-100., 1200.), point(px(-900.), px(840.)));
    assert_eq!(kept(-9000., 300.), point(px(-2560.), px(300.)));
}

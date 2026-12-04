use super::*;

/// A 2 by 2 picture, every pixel opaque.
fn picture() -> Arc<RenderImage> {
    let mut pixels = Vec::new();
    for _ in 0..4 {
        pixels.extend_from_slice(&[10, 20, 30, 255]);
    }
    let buffer = RgbaImage::from_raw(2, 2, pixels).expect("four pixels");
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

fn faded(mask_box: ((f32, f32), (f32, f32))) -> Arc<RenderImage> {
    let mask = Mask::new(90.0, "transparent, black", mask_box.1).expect("two stops");
    fade(&picture(), &mask, mask_box, (0.0, 0.0), (2.0, 2.0), 1.0)
}

#[test]
fn a_picture_stretches_no_further_than_memory_bears() {
    assert_eq!(fine((640, 400), (1200.0, 722.0), 2.0), (2400, 1444));
    assert_eq!(fine((640, 400), (300.0, 200.0), 1.0), (640, 400));
    assert_eq!(fine((8, 8), (9000.0, 10.0), 1.0), (4096, 10));
    let strip = (1, 1_000_000);
    assert_eq!(fine(strip, (1024.0, 768.0), 1.0), strip, "a strip stays");
    assert_eq!(fine((8000, 8000), (9000.0, 9000.0), 1.0), (8000, 8000));
}

#[test]
fn a_picture_drawn_larger_fades_by_the_pixels_it_is_drawn_in() {
    let dot = RgbaImage::from_raw(1, 1, vec![10, 20, 30, 255]).expect("a pixel");
    let dot = RenderImage::new(vec![Frame::new(dot)]);
    let mask_box = ((0.0, 0.0), (4.0, 1.0));
    let mask = Mask::new(90.0, "transparent, black", mask_box.1).expect("two stops");
    let faded = fade(&dot, &mask, mask_box, (0.0, 0.0), (4.0, 1.0), 1.0);
    let bytes = faded.as_bytes(0).expect("a frame");
    let alphas: Vec<u8> = bytes.chunks(4).map(|pixel| pixel[3]).collect();
    assert_eq!(alphas, [32, 96, 159, 223]);
}

#[test]
fn the_mask_fades_the_pictures_alpha() {
    let faded = faded(((0.0, 0.0), (2.0, 2.0)));
    let bytes = faded.as_bytes(0).expect("a frame");
    assert_eq!(bytes[3], 64, "the left is a quarter through the stops");
    assert_eq!(bytes[7], 191, "the right is three quarters");
    assert_eq!(bytes[..3], [10, 20, 30], "the colors stay");
}

#[test]
fn a_mask_box_leaves_the_picture_outside_it_clear() {
    let faded = faded(((0.0, 0.0), (1.0, 2.0)));
    let bytes = faded.as_bytes(0).expect("a frame");
    // 90 degrees' cosine is a hair off 0, so half of 255 rounds either way.
    assert!(
        bytes[3].abs_diff(128) <= 1,
        "the left pixel is halfway through the box"
    );
    assert_eq!(bytes[7], 0, "the right lies outside the mask box");
    let none = self::faded(((0.0, 0.0), (0.0, 0.0)));
    let bytes = none.as_bytes(0).expect("a frame");
    assert_eq!([bytes[3], bytes[7]], [0, 0], "a box of no size masks all");
}

#[test]
fn a_mask_box_keeps_its_place_and_size() {
    let settings = Settings::default();
    let box_of = |size: &str, place: &str| {
        let mut settings = settings.clone();
        settings.background_mask_size = size.parse().expect("a size");
        settings.background_mask_position = place.parse().expect("a place");
        mask_box(&settings, (200.0, 100.0))
    };
    assert_eq!(box_of("cover", "center"), ((0.0, 0.0), (200.0, 100.0)));
    assert_eq!(
        box_of("40% 100%", "right top"),
        ((120.0, 0.0), (80.0, 100.0))
    );
    assert_eq!(box_of("50% 50%", "center"), ((50.0, 25.0), (100.0, 50.0)));
}

fn key(image: &RenderImage, width: f32) -> Key {
    Key {
        image: image.id,
        angle: 90.0f32.to_bits(),
        stops: "transparent, black".into(),
        lengths: [0.0, 0.0, width, 2.0, width, 2.0, 0.0, 0.0, width, 2.0, 1.0].map(f32::to_bits),
    }
}

fn job(key: Key, generation: u64, image: &Arc<RenderImage>) -> Job {
    let mask_box = ((0.0, 0.0), (2.0, 2.0));
    Job {
        key,
        generation,
        image: image.clone(),
        mask: Mask::new(90.0, "transparent, black", mask_box.1).expect("two stops"),
        mask_box,
        place: (0.0, 0.0),
        drawn: (2.0, 2.0),
        container: (2.0, 2.0),
        scale: 1.0,
    }
}

#[test]
fn two_windows_cache_coalesce_and_forget_masks_independently() {
    let win_a = WindowId::from(1001);
    let win_b = WindowId::from(2002);
    let raw = picture();
    let masked_a1 = faded(((0.0, 0.0), (2.0, 2.0)));
    let masked_a2 = faded(((0.0, 0.0), (1.0, 2.0)));
    let masked_b1 = faded(((0.0, 0.0), (2.0, 2.0)));

    // Window A first request: returns unmasked fallback and launches a worker.
    let k_a1 = key(&raw, 100.0);
    let (shown, first_a) = request_mask(win_a, k_a1.clone(), &raw, |k, g| job(k, g, &raw));
    assert_eq!(shown.id, raw.id);
    let first_a = first_a.expect("spawns worker for window A");

    // Rapid resize on Window A while first job is in flight coalesces to latest key only.
    let k_a2 = key(&raw, 120.0);
    let k_a3 = key(&raw, 140.0);
    let (_, dup2) = request_mask(win_a, k_a2, &raw, |k, g| job(k, g, &raw));
    let (_, dup3) = request_mask(win_a, k_a3.clone(), &raw, |k, g| job(k, g, &raw));
    assert!(dup2.is_none(), "single in-flight worker per window");
    assert!(dup3.is_none(), "coalesces over previous queued job");

    // Window B independently spawns its own worker and completes without affecting Window A.
    let k_b1 = key(&raw, 200.0);
    let (_, first_b) = request_mask(win_b, k_b1.clone(), &raw, |k, g| job(k, g, &raw));
    let first_b = first_b.expect("spawns independent worker for window B");
    let (stale_b, accepted_b, next_b) =
        complete_job(win_b, first_b.key, first_b.generation, masked_b1.clone());
    assert!(stale_b.is_none());
    assert!(accepted_b);
    assert!(next_b.is_none());

    // Window A's first job finishes: commits masked_a1 and returns the coalesced k_a3 job.
    let (stale_a, accepted_a, next_a) =
        complete_job(win_a, first_a.key, first_a.generation, masked_a1.clone());
    assert!(stale_a.is_none());
    assert!(accepted_a);
    let next_a = next_a.expect("runs latest coalesced job");
    assert_eq!(next_a.key, k_a3);

    // Window A's second job finishes: replaces masked_a1 (returning it as stale) and becomes ready.
    let (stale_a, accepted_a, next_a) =
        complete_job(win_a, next_a.key, next_a.generation, masked_a2.clone());
    assert_eq!(stale_a.map(|img| img.id), Some(masked_a1.id));
    assert!(accepted_a);
    assert!(next_a.is_none());

    // Cache hits return each window's own masked image.
    let (hit_a, spawn_a) = request_mask(win_a, k_a3, &raw, |k, g| job(k, g, &raw));
    let (hit_b, spawn_b) = request_mask(win_b, k_b1.clone(), &raw, |k, g| job(k, g, &raw));
    assert!(spawn_a.is_none());
    assert!(spawn_b.is_none());
    assert_eq!(hit_a.id, masked_a2.id);
    assert_eq!(hit_b.id, masked_b1.id);

    // Forgetting Window A drops only Window A's texture; Window B stays cached.
    assert_eq!(forget_window(win_a).map(|img| img.id), Some(masked_a2.id));
    let (still_b, spawn_b) = request_mask(win_b, k_b1, &raw, |k, g| job(k, g, &raw));
    assert!(spawn_b.is_none());
    assert_eq!(still_b.id, masked_b1.id);

    // Clean up Window B.
    assert_eq!(forget_window(win_b).map(|img| img.id), Some(masked_b1.id));
}

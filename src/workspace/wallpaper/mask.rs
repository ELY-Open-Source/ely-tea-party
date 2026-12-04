//! The picture's mask: its alpha in the picture's straight BGRA bytes.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui::{AnyWindowHandle, App, DevicePixels, ImageId, RenderImage, Size, Window, WindowId};
use image::{Frame, RgbaImage, imageops};

use crate::settings::{Mask, Settings};

thread_local! {
    /// Each window's cached masked picture and background worker state.
    static KEPT: RefCell<HashMap<WindowId, Entry>> = RefCell::new(HashMap::new());
}

#[derive(Default)]
struct Entry {
    /// The last finished masked picture and the key that produced it.
    ready: Option<(Key, Arc<RenderImage>)>,
    /// The key and generation currently computing on the background thread.
    in_flight: Option<(Key, u64)>,
    /// Whether a background worker loop is currently active for this window.
    worker_running: bool,
    /// The newest request waiting behind an in-flight worker (coalesces rapid resizes).
    queued: Option<Job>,
    /// Monotonically increasing generation counter per window.
    generation: u64,
    /// Minimum generation allowed to commit into `ready` (bumped by `forget`).
    min_generation: u64,
}

struct Job {
    key: Key,
    generation: u64,
    image: Arc<RenderImage>,
    mask: Mask,
    mask_box: ((f32, f32), (f32, f32)),
    place: (f32, f32),
    drawn: (f32, f32),
    container: (f32, f32),
    scale: f32,
}

/// What makes a masked copy: the picture, the mask's settings, and every length that places it.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    image: ImageId,
    angle: u32,
    stops: String,
    lengths: [u32; 11],
}

/// The most device pixels a side of a picture is stretched to before its mask.
const FINEST: f32 = 4096.0;
/// The most pixels a stretched picture holds, 64 MiB of them.
const MOST: u64 = 4096 * 4096;

/// The pixels a picture of `held` fades in when drawn `drawn` points at `scale`: more where it is drawn larger.
fn fine(held: (u32, u32), drawn: (f32, f32), scale: f32) -> (u32, u32) {
    let side = |held: u32, drawn: f32| held.max((drawn * scale).min(FINEST).ceil() as u32);
    let (wide, high) = (side(held.0, drawn.0), side(held.1, drawn.1));
    // A long strip stretched across would outgrow memory; the GPU stretches it instead.
    if u64::from(wide) * u64::from(high) > MOST {
        return held;
    }
    (wide, high)
}

/// The mask's box in the picture's box: its place, then its size.
pub(super) fn mask_box(settings: &Settings, container: (f32, f32)) -> ((f32, f32), (f32, f32)) {
    let size = settings.background_mask_size.points(container, container);
    let free = (container.0 - size.0, container.1 - size.1);
    (settings.background_mask_position.points(free), size)
}

/// The picture's first frame with the mask as its alpha, clear outside the mask's box.
fn fade(
    image: &RenderImage,
    mask: &Mask,
    (origin, size): ((f32, f32), (f32, f32)),
    place: (f32, f32),
    drawn: (f32, f32),
    scale: f32,
) -> Arc<RenderImage> {
    let pixels = image.size(0);
    let held = (pixels.width.0 as u32, pixels.height.0 as u32);
    let (wide, high) = fine(held, drawn, scale);
    let bytes = image.as_bytes(0).expect("a picture's first frame").to_vec();
    let frame = RgbaImage::from_raw(held.0, held.1, bytes).expect("as many bytes as it holds");
    let frame = if (wide, high) == held {
        frame
    } else {
        imageops::resize(&frame, wide, high, imageops::FilterType::Triangle)
    };
    let (width, height) = (wide as usize, high as usize);
    let mut bytes = frame.into_raw();
    let inside = |at: f32| (0.0..=1.0).contains(&at);
    for y in 0..height {
        let v = (place.1 + (y as f32 + 0.5) / height as f32 * drawn.1 - origin.1) / size.1;
        for x in 0..width {
            let u = (place.0 + (x as f32 + 0.5) / width as f32 * drawn.0 - origin.0) / size.0;
            // A box of no size gives no number, which lies outside it.
            let alpha = if inside(u) && inside(v) {
                mask.alpha(u, v).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let at = (y * width + x) * 4 + 3;
            bytes[at] = (f32::from(bytes[at]) * alpha).round() as u8;
        }
    }
    let faded = RgbaImage::from_raw(wide, high, bytes);
    let frame = Frame::new(faded.expect("as many bytes as before"));
    Arc::new(RenderImage::new(vec![frame]))
}

/// Schedules a background mask job for `id` when needed, returning the picture to draw now and any job to launch.
fn request_mask(
    id: WindowId,
    key: Key,
    fallback: &Arc<RenderImage>,
    make_job: impl FnOnce(Key, u64) -> Job,
) -> (Arc<RenderImage>, Option<Job>) {
    KEPT.with(|kept| {
        let mut map = kept.borrow_mut();
        let entry = map.entry(id).or_default();
        if let Some((held, picture)) = &entry.ready
            && *held == key
        {
            entry.queued = None;
            return (picture.clone(), None);
        }
        let current = entry
            .ready
            .as_ref()
            .map(|(_, picture)| picture.clone())
            .unwrap_or_else(|| fallback.clone());
        if entry
            .in_flight
            .as_ref()
            .is_some_and(|(held, _)| *held == key)
        {
            entry.queued = None;
            return (current, None);
        }
        if entry.queued.as_ref().is_some_and(|job| job.key == key) {
            return (current, None);
        }
        entry.generation += 1;
        let generation = entry.generation;
        let job = make_job(key.clone(), generation);
        if entry.worker_running {
            entry.queued = Some(job);
            (current, None)
        } else {
            entry.worker_running = true;
            entry.in_flight = Some((key, generation));
            (current, Some(job))
        }
    })
}

/// Commits a finished background mask job for `id`, returning `(stale_to_drop, accepted, next_job)`.
fn complete_job(
    id: WindowId,
    key: Key,
    generation: u64,
    picture: Arc<RenderImage>,
) -> (Option<Arc<RenderImage>>, bool, Option<Job>) {
    KEPT.with(|kept| {
        let mut map = kept.borrow_mut();
        let Some(entry) = map.get_mut(&id) else {
            return (None, false, None);
        };
        let accepted = generation >= entry.min_generation;
        let stale = if accepted {
            entry.ready.replace((key, picture)).map(|(_, old)| old)
        } else {
            None
        };
        if let Some(next) = entry.queued.take() {
            entry.in_flight = Some((next.key.clone(), next.generation));
            return (stale, accepted, Some(next));
        }
        entry.in_flight = None;
        entry.worker_running = false;
        if entry.ready.is_none() {
            map.remove(&id);
        }
        (stale, accepted, None)
    })
}

/// Invalidates and removes `id`'s cached mask, returning any texture that needs `window.drop_image`.
fn forget_window(id: WindowId) -> Option<Arc<RenderImage>> {
    KEPT.with(|kept| {
        let mut map = kept.borrow_mut();
        let entry = map.get_mut(&id)?;
        let stale = entry.ready.take().map(|(_, old)| old);
        entry.in_flight = None;
        entry.queued = None;
        entry.generation += 1;
        entry.min_generation = entry.generation;
        if !entry.worker_running {
            map.remove(&id);
        }
        stale
    })
}

fn prune_windows(live: &HashSet<WindowId>) {
    KEPT.with(|kept| {
        let mut map = kept.borrow_mut();
        if map.len() > live.len() {
            map.retain(|id, _| live.contains(id));
        }
    });
}

fn finish_job(
    id: WindowId,
    key: Key,
    generation: u64,
    picture: Arc<RenderImage>,
    size: Size<DevicePixels>,
    container: (f32, f32),
    window: &mut Window,
) -> Option<Job> {
    let (stale, accepted, next) = complete_job(id, key, generation, picture);
    if let Some(stale) = stale
        && let Err(error) = window.drop_image(stale)
    {
        log::error!("background: a masked picture's texture did not drop: {error:#}");
    }
    if accepted {
        log::debug!("background: masked {size:?} for a box of {container:?}");
        window.request_animation_frame();
    }
    next
}

fn spawn_worker(handle: AnyWindowHandle, mut job: Job, cx: &mut App) {
    let id = handle.window_id();
    cx.spawn(async move |cx| {
        loop {
            let key = job.key.clone();
            let generation = job.generation;
            let container = job.container;
            let size = job.image.size(0);
            let picture = cx
                .background_executor()
                .spawn(async move {
                    fade(
                        &job.image,
                        &job.mask,
                        job.mask_box,
                        job.place,
                        job.drawn,
                        job.scale,
                    )
                })
                .await;
            let next = cx.update(|cx| {
                let updated = handle.update(cx, |_, window, _| {
                    finish_job(id, key, generation, picture, size, container, window)
                });
                match updated {
                    Ok(next) => next,
                    Err(_) => {
                        KEPT.with(|kept| kept.borrow_mut().remove(&id));
                        None
                    }
                }
            });
            match next {
                Some(queued) => job = queued,
                None => break,
            }
        }
    })
    .detach();
}

/// The masked picture for this frame, computing new masks off the UI thread while reusing the previous image.
pub(super) fn masked(
    image: &Arc<RenderImage>,
    settings: &Settings,
    place: (f32, f32),
    drawn: (f32, f32),
    container: (f32, f32),
    window: &mut Window,
    cx: &mut App,
) -> Arc<RenderImage> {
    let handle = window.window_handle();
    let id = handle.window_id();
    if KEPT.with(|kept| kept.borrow().len() > cx.windows().len()) {
        let live: HashSet<WindowId> = cx.windows().into_iter().map(|w| w.window_id()).collect();
        prune_windows(&live);
    }
    let mask_box = mask_box(settings, container);
    let (origin, size) = mask_box;
    let scale = window.scale_factor();
    let key = Key {
        image: image.id,
        angle: settings.background_mask_angle.to_bits(),
        stops: settings.background_mask_stops.clone(),
        lengths: [
            place.0,
            place.1,
            drawn.0,
            drawn.1,
            container.0,
            container.1,
            origin.0,
            origin.1,
            size.0,
            size.1,
            scale,
        ]
        .map(f32::to_bits),
    };
    let (angle, stops) = (
        settings.background_mask_angle,
        &settings.background_mask_stops,
    );
    let (picture, to_spawn) = request_mask(id, key, image, |key, generation| Job {
        key,
        generation,
        image: image.clone(),
        mask: Mask::new(angle, stops, size).expect("the settings checked the mask"),
        mask_box,
        place,
        drawn,
        container,
        scale,
    });
    if let Some(job) = to_spawn {
        spawn_worker(handle, job, cx);
    }
    picture
}

/// Drops this window's kept masked picture and its texture, which gpui keeps until told.
pub(super) fn forget(window: &mut Window) {
    let id = window.window_handle().window_id();
    if let Some(stale) = forget_window(id)
        && let Err(error) = window.drop_image(stale)
    {
        log::error!("background: a masked picture's texture did not drop: {error:#}");
    }
}

#[cfg(test)]
mod tests;

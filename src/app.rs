use std::{borrow::Cow, cell::RefCell, path::Path, rc::Rc, sync::Arc, time::Duration};

use anyhow::Context as _;
use ely_gpui_component::theme::ActiveTheme;
use gpui::{
    App, AppContext, Bounds, Context, DisplayId, ImageAssetLoader, Pixels, Resource, Size, Task,
    TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, point,
    px, size,
};

#[cfg(target_os = "macos")]
use crate::term::mac;
use crate::{
    agents, blur, i18n, keymap, menus,
    sessions::Program,
    settings::{self, Place, SettingsStore},
    term::{ICONS, Launch, MONO, config, shell::ShellIntegration, spawn},
    themes, update,
    workspace::{self, TITLE, Workspace},
};

pub mod args;
mod dropped;
mod refused;

pub use dropped::{dropped, dropped_folder};
pub use refused::refused;

/// How long the window's size holds before it is kept, so a drag saves once.
const SETTLE: Duration = Duration::from_millis(500);

/// The id the macOS bundle and Linux desktop entry share.
pub const APP_ID: &str = "net.toddzheng.ely-tea-party";

/// Fonts, settings, language and scripts, checked before any window.
pub fn start(cx: &mut App) -> anyhow::Result<()> {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf")),
            Cow::Borrowed(include_bytes!(
                "../assets/fonts/JetBrainsMono-BoldItalic.ttf"
            )),
            Cow::Borrowed(include_bytes!(
                "../assets/fonts/JetBrainsMonoNerdFontMono-Regular.ttf"
            )),
        ])
        .context("app: the bundled fonts failed to register")?;
    let names = cx.text_system().all_font_names();
    for family in [MONO, ICONS] {
        anyhow::ensure!(
            names.iter().any(|name| name == family),
            "app: {family} is not among the registered fonts"
        );
    }
    SettingsStore::init(cx)?;
    crate::butler::Credentials::init(cx);
    crate::memory::Service::init(cx)?;
    crate::skins::init(cx)?;
    i18n::init(cx);
    crate::interface::init(cx);
    ShellIntegration::init(cx)?;
    crate::communication::init(cx)?;
    #[cfg(unix)]
    {
        let reports = workspace::Reports::new(agents::hooks::listen()?, cx);
        cx.set_global(reports);
        cx.on_app_quit(|_| async { agents::hooks::close() })
            .detach();
    }
    // Before the keymap, which keeps what is bound so far.
    workspace::bind_keys(cx);
    settings::window::init(cx);
    menus::init(cx);
    keymap::init(cx);
    update::init(cx);
    crate::control::start(cx);
    cx.set_app_identity(APP_ID, TITLE);
    // A press on a notification goes to the window whose session posted it.
    cx.on_system_notification_response(|response, cx| {
        let tag = response.tag;
        let pressed = cx
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<Workspace>())
            .any(|workspace| {
                workspace
                    .update(cx, |this, window, cx| this.pressed(&tag, window, cx))
                    .unwrap_or(false)
            });
        if !pressed {
            log::info!("app: notification {tag} pressed, but no session holds it");
        }
    });
    // Settings alone hold no terminal, so they go with the last one.
    cx.on_window_closed(|cx, _| {
        let windows = cx.windows();
        if !windows
            .iter()
            .any(|window| window.downcast::<Workspace>().is_some())
        {
            log::info!("app: no terminal window left; quitting");
            cx.quit();
        }
    })
    .detach();
    #[cfg(target_os = "macos")]
    {
        mac::repeat_held_keys();
        mac::deliver_command_key_ups()?;
        crate::dock::start(cx);
    }
    #[cfg(target_os = "linux")]
    themes::omarchy::start(cx)?;
    themes::apply(cx);
    let chosen = |settings: &settings::Settings| {
        let theme = (settings.theme.clone(), settings.dark_theme.clone());
        (
            theme,
            settings.custom_themes.clone(),
            settings.background_opacity,
            !settings.background_image.is_empty(),
        )
    };
    let mut image = SettingsStore::get(cx).background_image.clone();
    cx.observe_global::<SettingsStore>(move |cx| {
        let now = SettingsStore::get(cx).background_image.clone();
        // A picture named anew reads its file, not gpui's cache.
        if now != image && !now.is_empty() {
            let path: Arc<Path> = Path::new(&now).into();
            cx.remove_asset::<ImageAssetLoader>(&Resource::Path(path));
            log::info!("app: the background image reads {now} afresh");
        }
        image = now;
    })
    .detach();
    let mut worn = chosen(SettingsStore::get(cx));
    cx.observe_global::<SettingsStore>(move |cx| {
        let now = chosen(SettingsStore::get(cx));
        if now != worn {
            worn = now;
            themes::apply(cx);
        }
    })
    .detach();
    Ok(())
}

/// What the main window does with the sessions saved at the last quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restore {
    Off,
    /// The first saved session takes the window's first.
    First,
    /// The window's first session stays, shown, and the saved ones follow it: a folder or a program was named.
    Behind,
}

/// Opens the main window running `launch`, started for `program`, or, with `restore`, the sessions saved last time.
pub fn open(
    mut launch: Launch,
    program: Program,
    restore: Restore,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<Workspace>> {
    let saved = (restore != Restore::Off && SettingsStore::get(cx).restore_sessions)
        .then(workspace::restore::load)
        .flatten()
        .filter(|saved| !saved.sessions.is_empty());
    let first = saved.as_ref().filter(|_| restore == Restore::First);
    if let Some(folder) = first.and_then(workspace::restore::first_folder) {
        launch = crate::term::shell::launch(
            &SettingsStore::get(cx).shell,
            &[],
            folder.to_path_buf(),
            &cx.global::<ShellIntegration>().0,
        )?;
    }
    let id = agents::next_session();
    launch.env.extend(agents::env(id, false)?);
    let (pty, events) = spawn(&launch, (80, 24), (8, 16), config(SettingsStore::get(cx)))?;
    let saved = saved.map(|saved| (saved, restore == Restore::Behind));
    open_started(id, (pty, events, launch), program, saved, cx)
}

/// A session Windows handed over: a new row in the main window, else the first one.
#[cfg(windows)]
pub fn adopt(handoff: crate::defterm::Handoff, cx: &mut App) -> anyhow::Result<()> {
    let title = handoff.title.clone();
    let started = crate::term::adopt(handoff, config(SettingsStore::get(cx)))?;
    let main = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<Workspace>());
    log::info!("app: a handed session, titled {title:?}, opens");
    let main = match main {
        Some(main) => {
            main.update(cx, |workspace, window, cx| {
                workspace.adopt(started, window, cx)
            })?;
            main
        }
        None => {
            // Its program runs already, so no hook of it names this session.
            open_started(
                agents::next_session(),
                started,
                Program::default(),
                None,
                cx,
            )?
        }
    };
    main.update(cx, |_, window, _| window.activate_window())?;
    cx.activate(true);
    // A copy COM started may lack Windows' leave to take the front.
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        let front = main.update(cx, |_, window, _| {
            let front = window.is_window_active();
            if !front {
                window.request_attention();
            }
            front
        });
        match front {
            Ok(true) => log::info!("app: a handed session's window is in front"),
            Ok(false) => {
                log::warn!("app: Windows kept a handed session's window behind; it flashes")
            }
            Err(error) => log::error!("app: a handed session's window went: {error:#}"),
        }
    })
    .detach();
    Ok(())
}

/// Opens the main window on started session `id`, the `saved` sessions with it, behind it if so said.
fn open_started(
    id: u64,
    (pty, events, launch): (crate::term::Pty, crate::term::Events, Launch),
    program: Program,
    saved: Option<(workspace::restore::Saved, bool)>,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<Workspace>> {
    let (bounds, display_id) = opening_bounds(cx);
    let background = blur::appearance(SettingsStore::get(cx));
    let least = px(*settings::WINDOW.start());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id,
        // No smaller than the settings keep.
        window_min_size: Some(size(least, least)),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            appears_transparent: true,
            traffic_light_position: Some(cx.theme().traffic_light_origin()),
        }),
        // Ely's columns draw the controls; only Linux reads this, and must not draw its own.
        window_decorations: Some(WindowDecorations::Client),
        window_background: background,
        ..Default::default()
    };
    // Windows' wheel settings, read where gpui reads its own.
    #[cfg(windows)]
    crate::term::keep_wheel()?;
    let window = cx.open_window(options, |window, cx| {
        window.set_app_id(APP_ID);
        window
            .observe_window_appearance(|_, cx| themes::apply(cx))
            .detach();
        cx.new(|cx| {
            keep_bounds(window, cx);
            let mut workspace = Workspace::new(id, (pty, events, launch), program, window, cx);
            if let Some((saved, behind)) = saved {
                workspace.restore(saved, behind, window, cx);
            }
            workspace
        })
    })?;
    crate::pet::follow(window, cx);
    log::info!(
        "app: main window open at {:?}, blur: {background:?} on {}",
        bounds,
        std::env::consts::OS
    );
    Ok(window)
}

/// The kept size and place on its display, else centered on the primary.
fn opening_bounds(cx: &App) -> (Bounds<Pixels>, Option<DisplayId>) {
    let settings = SettingsStore::get(cx);
    let kept = size(px(settings.window_width), px(settings.window_height));
    if let Some(place) = &settings.window_place {
        let displays = cx.displays();
        let ids: Vec<_> = displays
            .iter()
            .map(|display| display.uuid().ok().map(|id| id.to_string()))
            .collect();
        if let Some(at) = named(&ids, &place.display) {
            let display = &displays[at];
            let area = display.visible_bounds();
            let origin = display.bounds().origin + point(px(place.x), px(place.y));
            match placed(Bounds::new(origin, kept), display.bounds(), area) {
                Some(bounds) => {
                    log::info!("app: the window opens where it was left, on {area:?}");
                    return (bounds, Some(display.id()));
                }
                None => log::info!("app: the kept place lies off its display; centered"),
            }
        }
    }
    let room = cx
        .primary_display()
        .map(|display| display.visible_bounds().size);
    let fitted = fit(kept, room);
    // macOS grows a window by a point on a side whose edge falls on a half point.
    let centered = Bounds::centered(None, fitted, cx);
    (
        Bounds::new(centered.origin.map(|at| at.round()), fitted),
        None,
    )
}

/// The one display of `ids` named `kept`; none when gone or shared.
fn named(ids: &[Option<String>], kept: &str) -> Option<usize> {
    let mut found = (0..ids.len()).filter(|&at| ids[at].as_deref() == Some(kept));
    match (found.next(), found.next()) {
        (Some(at), None) => Some(at),
        (None, _) => {
            log::info!("app: display {kept} is gone; centered");
            None
        }
        (Some(_), Some(_)) => {
            log::info!("app: display {kept} names more than one display; centered");
            None
        }
    }
}

/// `kept` fitted and moved inside `area`; none when its middle left `display`.
fn placed(
    kept: Bounds<Pixels>,
    display: Bounds<Pixels>,
    area: Bounds<Pixels>,
) -> Option<Bounds<Pixels>> {
    let fitted = Bounds::new(kept.origin, fit(kept.size, Some(area.size)));
    display
        .contains(&kept.center())
        .then(|| inside(fitted, area))
}

/// `bounds` moved inside `area`, which holds its size.
fn inside(bounds: Bounds<Pixels>, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let clamp =
        |at: Pixels, low: Pixels, side: Pixels, room: Pixels| at.min(low + room - side).max(low);
    let origin = point(
        clamp(
            bounds.origin.x,
            area.origin.x,
            bounds.size.width,
            area.size.width,
        ),
        clamp(
            bounds.origin.y,
            area.origin.y,
            bounds.size.height,
            area.size.height,
        ),
    );
    Bounds::new(origin, bounds.size)
}

/// `kept`, each side no wider than `room` where that is known.
fn fit(kept: Size<Pixels>, room: Option<Size<Pixels>>) -> Size<Pixels> {
    let side = |want: Pixels, side: Option<Pixels>| match side {
        Some(side) if side > px(0.) && want > side => {
            log::info!(
                "app: a kept side of {} px passes the screen's {}; the window takes it",
                f32::from(want),
                f32::from(side)
            );
            side
        }
        _ => want,
    };
    size(
        side(kept.width, room.map(|area| area.width)),
        side(kept.height, room.map(|area| area.height)),
    )
}

/// Keeps the window's place and size once settled, unless maximized, full screen or hidden.
fn keep_bounds(window: &mut Window, cx: &mut Context<Workspace>) {
    let settling: Rc<RefCell<Option<Task<()>>>> = Rc::default();
    let settle = move |window: &mut Window, cx: &mut Context<Workspace>| {
        let task = cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(SETTLE).await;
            // Read once settled: X11 marks a window maximized late, and unmaximized while hidden.
            let kept = cx.update(|window, cx| {
                if !window.is_visible() || window.is_maximized() || window.is_fullscreen() {
                    log::debug!(
                        "app: the window is hidden, maximized or full screen; its kept bounds stay"
                    );
                    return Ok(());
                }
                let bounds = window.window_bounds().get_bounds();
                let place = window.display(cx).and_then(|display| {
                    let at = bounds.origin - display.bounds().origin;
                    match display.uuid() {
                        Ok(id) => Some(Place {
                            display: id.to_string(),
                            x: f32::from(at.x).round(),
                            y: f32::from(at.y).round(),
                        }),
                        Err(error) => {
                            log::warn!("app: the window's display has no uuid: {error:#}");
                            None
                        }
                    }
                });
                let [width, height] =
                    [bounds.size.width, bounds.size.height].map(|side| f32::from(side).round());
                SettingsStore::update(cx, |settings| {
                    settings.window_width = width;
                    settings.window_height = height;
                    if place.is_some() {
                        settings.window_place = place.clone();
                    }
                })
                .with_context(|| {
                    format!("app: the window, {width} by {height} at {place:?}, is not kept")
                })
            });
            match kept {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log::error!("{error:#}"),
                Err(_) => log::debug!("app: the window closed before its bounds settled"),
            }
        });
        settling.replace(Some(task));
    };
    let shown = settle.clone();
    cx.observe_window_bounds(window, move |_, window, cx| settle(window, cx))
        .detach();
    // Bounds skipped while hidden are read once it shows.
    cx.observe_window_visibility(window, move |_, visibility, window, cx| {
        if visibility.is_visible() {
            shown(window, cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests;

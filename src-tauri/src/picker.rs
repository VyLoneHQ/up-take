//! Taking a colour from the screen for a colour watch area (roadmap `1.61`).
//!
//! The founder, 2026-12-02, after his rig pass of `#194`: the colour box's
//! own eyedropper does not sample the screen in WebView2, so the panel gets
//! two buttons beside the box, *"Both and as it is right now, with the pick
//! from screen working"*:
//!
//! * **Pick from screen** ([`panel_pick_colour`]): every monitor is captured
//!   once, with UP-TAKE's own drawing out of the picture
//!   ([`crate::overlay::capture_aside`]) and the panel hidden. A borderless
//!   window per monitor then shows that still with a crosshair and a
//!   magnifier (`src/routes/picker`), so the colour taken is the colour of the
//!   pixel under the pointer when the pick began, and never one of UP-TAKE's
//!   own windows. A left click takes the pixel, `Esc` or a right click
//!   cancels.
//! * **Area's main colour** ([`panel_area_main_colour`]): the most common exact colour
//!   of what is under the area right now (not an average).
//!
//! # Pixels are read here, not in the page
//!
//! The page sends which monitor and which pixel (in that monitor's own
//! physical pixels, worked out from the still's size and the window's, so a
//! different scale factor on each monitor cannot move it) and this module
//! reads the colour from the lossless bitmap it holds, so the colour is the
//! screen's own pixel and not whatever the page's canvas makes of it.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use uptake_core::area::{AreaId, AreaStore};
use uptake_core::bitmap::RgbaBitmap;
use uptake_core::geometry::Rect;

/// Every picker window's label starts with this, then the monitor's index.
const LABEL_PREFIX: &str = "colour-picker-";

/// Whether a pick is under way: from the click on *Pick from screen* until
/// the windows are gone. The placement hooks leave keys and presses alone
/// while it is (`Esc` is the picker's), and the panel stays open behind it.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// One monitor's capture: where it sits, the exact pixels, and the PNG the
/// page paints.
struct Shot {
    rect: Rect,
    bitmap: RgbaBitmap,
    png: Vec<u8>,
    /// Where UP-TAKE's own windows (notification cards) were on screen when
    /// this was taken, desktop pixels: what lies under them is the window's,
    /// not the screen's, and is never picked (review of `#194`, finding 1).
    own: Vec<Rect>,
}

struct Session {
    area: AreaId,
    shots: Vec<Shot>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// How many picker windows exist, so a pick that fails before its pictures
/// are taken still closes them all.
static WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// Whether a pick is under way.
#[must_use]
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

fn label(index: usize) -> String {
    format!("{LABEL_PREFIX}{index}")
}

/// Runs `work` on the main thread and waits for its answer. Called from
/// threads of this module's own, never from an input hook or the main thread.
fn on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = send.send(work());
    })
    .map_err(|error| error.to_string())?;
    receive
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|error| error.to_string())
}

/// Sets the colour of the open area and tells every page. `from_area` is
/// [`uptake_core::watch::Tuning::colour_from_area`].
fn apply(app: &AppHandle, area: AreaId, colour: [u8; 3], from_area: bool) {
    let tuning = {
        let store = app.state::<Mutex<AreaStore>>();
        let store = store.lock().unwrap_or_else(PoisonError::into_inner);
        store.get(area).map(|area| area.tuning)
    };
    let Some(mut tuning) = tuning else { return };
    tuning.colour = colour;
    tuning.colour_from_area = from_area;
    if crate::overlay::set_area_tuning(app, area, tuning)
        && let Err(error) = crate::overlay::emit_areas(app)
    {
        crate::diagnostics::trouble("picker: could not tell the pages", &error);
    }
}

/// IPC surface: *Pick from screen*. Returns at once; the pick runs on a
/// thread of its own, and the panel's page hears the result as its area
/// changing.
///
/// # Errors
///
/// When no panel is open.
#[tauri::command]
pub fn panel_pick_colour(app: AppHandle) -> Result<(), String> {
    let area = crate::panel::open_area().ok_or("no area settings panel is open")?;
    if ACTIVE.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let started = std::thread::Builder::new()
        .name("uptake-colour-picker".into())
        .spawn(move || {
            if let Err(error) = begin(&app, area) {
                crate::diagnostics::trouble("picker: could not start", &error);
                finish(&app, None);
            }
        });
    if let Err(error) = started {
        ACTIVE.store(false, Ordering::SeqCst);
        return Err(error.to_string());
    }
    Ok(())
}

/// Opens the pickers, then hides the panel and captures every monitor.
///
/// The order is the fix for the glitch the founder saw (his rig pass,
/// 2026-12-02: *"the screen 'glitches' a bit before the color picker and the
/// loop appears"*). It used to hide the panel, capture each monitor in turn
/// (every capture took the overlay's drawing out of the picture and put it
/// back, so area frames blinked once per monitor), and only then build the
/// picker windows, so the screen sat bare while WebView2 started. Now the
/// windows are built hidden and start loading first, the drawing steps aside
/// once for all monitors, and the pages take their pictures the moment they
/// exist. Nothing is visible until a picture is decoded.
fn begin(app: &AppHandle, area: AreaId) -> Result<(), String> {
    let monitors: Vec<Rect> = crate::overlay::monitors_cached()
        .iter()
        .map(|monitor| monitor.bounds)
        .collect();
    if monitors.is_empty() {
        return Err("no monitor to pick from".into());
    }
    let built = app.clone();
    let rects = monitors.clone();
    on_main(app, move || open_windows(&built, &rects))??;
    let hidden = app.clone();
    on_main(app, move || {
        if let Some(window) = hidden.get_webview_window(crate::panel::LABEL) {
            let _ = crate::notice::hide_shown(&window);
        }
    })?;
    // Let the compositor take the panel off the screen before the capture.
    crate::freeze::present_frames();
    let own = own_to_leave_out(
        crate::settings::current().show_in_screen_recordings,
        crate::notice::own_windows_on_screen(),
    );
    let shots = crate::overlay::capture_aside_many(app, monitors.clone(), || {
        let mut shots = Vec::new();
        for rect in &monitors {
            let captured =
                uptake_capture::capture_region(*rect).map_err(|error| error.to_string())?;
            let png = crate::output::encode_png(&captured.bitmap)?;
            shots.push(Shot {
                rect: captured.rect,
                bitmap: captured.bitmap,
                png,
                own: own.clone(),
            });
        }
        Ok(shots)
    })?;
    *SESSION.lock().unwrap_or_else(PoisonError::into_inner) = Some(Session { area, shots });
    Ok(())
}

/// One window per monitor, hidden until its page has the picture.
fn open_windows(app: &AppHandle, rects: &[Rect]) -> Result<(), String> {
    WINDOWS.store(0, Ordering::SeqCst);
    for (index, rect) in rects.iter().enumerate() {
        let window = WebviewWindowBuilder::new(
            app,
            label(index),
            WebviewUrl::App(format!("picker/?i={index}").into()),
        )
        .title("UP-TAKE")
        // Clear until the page has painted its still (`picker_ready`): a
        // window's first frame is otherwise WebView2's opaque black.
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|error| format!("could not make a picker window: {error}"))?;
        // Closed by Windows (Alt+F4) rather than by the page: end the pick
        // as `Esc` does, or the session stays active and the next pick is
        // refused (review of `#194`, round 6, finding 2). `finish` destroys
        // the windows, which asks nothing, so this runs once per pick.
        let ending = app.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let ending = ending.clone();
                std::thread::spawn(move || finish(&ending, None));
            }
        });
        WINDOWS.store(index + 1, Ordering::SeqCst);
        // Moved onto its monitor before it is sized, so the size is read at
        // that monitor's scale; and placed again after, as moving a window
        // across scales can nudge it. The window is hidden, so none of this
        // is seen.
        let at = tauri::PhysicalPosition::new(rect.origin.x, rect.origin.y);
        let size = tauri::PhysicalSize::new(rect.size.width, rect.size.height);
        window
            .set_position(at)
            .and_then(|()| window.set_size(size))
            .and_then(|()| window.set_position(at))
            .map_err(|error| format!("could not place a picker window: {error}"))?;
    }
    Ok(())
}

/// IPC surface: a picker page has decoded its picture; show its window.
#[tauri::command]
pub fn picker_ready(app: AppHandle, index: usize) {
    let shown = app.clone();
    let Some(rect) = SESSION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|session| session.shots.get(index).map(|shot| shot.rect))
    else {
        return;
    };
    let _ = app.run_on_main_thread(move || {
        let Some(window) = shown.get_webview_window(&label(index)) else {
            return;
        };
        crate::notice::own_window_at(&label(index), rect);
        #[cfg(windows)]
        if let Ok(hwnd) = window.hwnd() {
            let show_in_recordings = crate::settings::current().show_in_screen_recordings;
            if let Err(error) = crate::overlay::write_affinity_to(hwnd.0, show_in_recordings) {
                crate::diagnostics::trouble("picker: capture policy not applied", &error);
            }
            crate::panel::show_on_top(hwnd.0);
        }
        #[cfg(not(windows))]
        let _ = window.show();
        // The first to show takes the keyboard; a pointer moving onto another
        // monitor's window asks for it with `picker_focus`.
        let _ = window.set_focus();
    });
}

/// IPC surface: the pointer is over this monitor's window; give it the
/// keyboard, so `Esc` works on whichever monitor the user is looking at.
#[tauri::command]
pub fn picker_focus(app: AppHandle, index: usize) {
    let shown = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = shown.get_webview_window(&label(index)) {
            let _ = window.set_focus();
        }
    });
}

/// IPC surface: the picture of monitor `index`, a PNG. **Empty** while the
/// pictures are still being taken (the windows load first, so the page asks
/// again shortly).
///
/// # Errors
///
/// When no pick is under way or the monitor is unknown.
#[tauri::command]
pub fn picker_still(index: usize) -> Result<tauri::ipc::Response, String> {
    let session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    match session.as_ref() {
        Some(session) => session
            .shots
            .get(index)
            .map(|shot| tauri::ipc::Response::new(shot.png.clone()))
            .ok_or_else(|| "no picture to pick from".to_owned()),
        None if is_active() => Ok(tauri::ipc::Response::new(Vec::<u8>::new())),
        None => Err("no picture to pick from".to_owned()),
    }
}

/// The colour at pixel (`x`, `y`) of monitor `index`'s picture.
fn colour_of(index: usize, x: u32, y: u32) -> Option<[u8; 3]> {
    SESSION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|session| session.shots.get(index))
        .and_then(|shot| shot.bitmap.colour_at(x, y))
}

/// The windows of UP-TAKE's own whose pixels a colour is not taken from:
/// only when *Show UP-TAKE in screen recordings* is on, since only then are
/// they in the capture. With it off they are left out of the capture, and
/// what the picture shows under them is the screen's own (review of `#194`,
/// round 2, finding 1).
fn own_to_leave_out(in_captures: bool, own: Vec<Rect>) -> Vec<Rect> {
    if in_captures { own } else { Vec::new() }
}

/// Whether pixel (`x`, `y`) of monitor `index`'s picture lies under one of
/// UP-TAKE's own windows that was on screen when it was taken.
fn under_own_window(index: usize, x: u32, y: u32) -> bool {
    SESSION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|session| session.shots.get(index))
        .is_some_and(|shot| covered(&shot.own, shot.rect, x, y))
}

/// Whether the monitor pixel (`x`, `y`), in a picture of `monitor`, is inside
/// any of `own` (desktop pixels).
fn covered(own: &[Rect], monitor: Rect, x: u32, y: u32) -> bool {
    let (desktop_x, desktop_y) = (
        i64::from(monitor.origin.x) + i64::from(x),
        i64::from(monitor.origin.y) + i64::from(y),
    );
    own.iter().any(|part| {
        (i64::from(part.origin.x)..i64::from(part.origin.x) + i64::from(part.size.width))
            .contains(&desktop_x)
            && (i64::from(part.origin.y)..i64::from(part.origin.y) + i64::from(part.size.height))
                .contains(&desktop_y)
    })
}

/// IPC surface: the user clicked pixel (`x`, `y`) of monitor `index`'s
/// picture. Takes its colour, and ends the pick. A click on a part of the
/// picture that was UP-TAKE's own window (a card) does nothing: that colour
/// is not the screen's.
#[tauri::command]
pub fn picker_pick(app: AppHandle, index: usize, x: u32, y: u32) {
    if under_own_window(index, x, y) {
        return;
    }
    let colour = colour_of(index, x, y);
    std::thread::spawn(move || finish(&app, colour));
}

/// IPC surface: `Esc` or a right click. Ends the pick, changing nothing.
#[tauri::command]
pub fn picker_cancel(app: AppHandle) {
    std::thread::spawn(move || finish(&app, None));
}

/// Ends the pick: the windows go, the colour (if any) is taken, and the
/// panel comes back.
fn finish(app: &AppHandle, colour: Option<[u8; 3]>) {
    let session = SESSION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    // Already ended (a close and a click at once): nothing left to end.
    if session.is_none() && !ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let closing = app.clone();
    let count = WINDOWS.swap(0, Ordering::SeqCst);
    let closed = on_main(app, move || {
        for index in 0..count {
            crate::notice::own_window_gone(&label(index));
            if let Some(window) = closing.get_webview_window(&label(index)) {
                let _ = window.destroy();
            }
        }
    });
    if let Err(error) = closed {
        crate::diagnostics::trouble("picker: windows not closed", &error);
    }
    if let (Some(session), Some(colour)) = (&session, colour) {
        apply(app, session.area, colour, false);
    }
    ACTIVE.store(false, Ordering::SeqCst);
    // The panel was hidden for the capture; put it back, and give the
    // keyboard back to placing.
    crate::panel::refresh(app);
    crate::panel::panel_return_keyboard(app.clone());
}

/// IPC surface: *Area's main colour*. Returns at once; the page hears the
/// result as its area changing.
///
/// # Errors
///
/// When no panel is open.
#[tauri::command]
pub fn panel_area_main_colour(app: AppHandle) -> Result<(), String> {
    let area = crate::panel::open_area().ok_or("no area settings panel is open")?;
    let started = std::thread::Builder::new()
        .name("uptake-main-colour".into())
        .spawn(move || {
            let Some(bounds) = crate::overlay::area_bounds(&app, area) else {
                return;
            };
            // The panel and any card on screen: the area's colour is what
            // lies under them (review of `#194`, finding 1).
            let own = own_to_leave_out(
                crate::settings::current().show_in_screen_recordings,
                crate::notice::own_windows_on_screen(),
            );
            let read = crate::overlay::capture_aside(&app, bounds, || {
                uptake_capture::capture_region(bounds).map_err(|error| error.to_string())
            });
            // In the picture's own pixels, from where the capture really
            // starts: it is clipped to the desktop, so that may not be where
            // the area starts (review of `#194`, round 4, finding 2).
            match read.map(|captured| {
                let own = in_picture(&own, captured.rect.origin.x, captured.rect.origin.y);
                captured.bitmap.main_colour_outside(&own)
            }) {
                Ok(Some(colour)) => apply(&app, area, colour, true),
                Ok(None) => {}
                Err(error) => crate::diagnostics::trouble("picker: main colour not read", &error),
            }
        });
    started.map(|_| ()).map_err(|error| error.to_string())
}

/// `windows`, in desktop pixels, moved into a picture whose top left is at
/// `x, y` on the desktop.
fn in_picture(windows: &[Rect], x: i32, y: i32) -> Vec<Rect> {
    windows
        .iter()
        .map(|window| {
            Rect::new(
                window.origin.x - x,
                window.origin.y - y,
                window.size.width,
                window.size.height,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{covered, in_picture, own_to_leave_out};
    use uptake_core::geometry::Rect;

    /// Review of `#194`, finding 1: a pixel under a card that was on screen
    /// when the monitor was captured is not the screen's, on any monitor.
    #[test]
    fn a_pixel_under_a_card_is_not_pickable() {
        let monitor = Rect::new(1920, 0, 1920, 1080);
        let card = Rect::new(2000, 100, 300, 80);
        assert!(covered(&[card], monitor, 100, 120));
        assert!(!covered(&[card], monitor, 400, 120));
        assert!(!covered(&[card], monitor, 100, 300));
        assert!(!covered(&[], monitor, 100, 120));
    }

    /// Review of `#194`, round 2, finding 1: with UP-TAKE left out of
    /// captures its windows are not in the picture, so nothing is left out
    /// for them; with it in captures they are.
    #[test]
    fn own_windows_are_left_out_only_when_they_are_in_the_capture() {
        let card = Rect::new(2000, 100, 300, 80);
        assert!(own_to_leave_out(false, vec![card]).is_empty());
        assert_eq!(own_to_leave_out(true, vec![card]), vec![card]);
    }

    /// Review of `#194`, round 4, finding 2: the capture is clipped to the
    /// desktop, so a window is moved into the picture from where the picture
    /// really starts, not from where the area does. An area from x -100 to
    /// 100 is read from 0; a card over 0 to 60 is left out of that picture.
    #[test]
    fn own_windows_are_placed_from_the_clipped_picture() {
        use uptake_core::bitmap::RgbaBitmap;
        use uptake_core::geometry::Size;
        let (card, page) = ([200_u8, 0, 0], [0_u8, 0, 200]);
        let mut pixels = Vec::new();
        for _ in 0..10 {
            for x in 0..100 {
                let colour = if x < 60 { card } else { page };
                pixels.extend_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
        let picture = RgbaBitmap::from_pixels(Size::new(100, 10), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        let window = [Rect::new(0, 0, 60, 10)];
        assert_eq!(
            picture.main_colour_outside(&in_picture(&window, 0, 0)),
            Some(page),
            "from the picture's own origin"
        );
        assert_eq!(
            picture.main_colour_outside(&in_picture(&window, -100, 0)),
            Some(card),
            "from the area's origin the card is missed"
        );
    }
}

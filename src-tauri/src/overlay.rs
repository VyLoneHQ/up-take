//! Overlay window lifecycle: sizing it over the whole virtual desktop,
//! showing, hiding, and keeping it fitted while the display configuration
//! changes underneath it.
//!
//! The window itself is declared in `tauri.conf.json` and created hidden at
//! startup — showing it is then a reposition + `show()`, cheap enough for the
//! < 100 ms hotkey-to-visible budget (quality-bars.md §1). Creating the window
//! on demand would not be.
//!
//! Geometry decisions live in `uptake_core::geometry`; this module only maps
//! Tauri's monitor reports into core types and talks to the OS.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow,
    WebviewWindowBuilder,
};
use uptake_core::area::{
    AfterCreate, Area, AreaId, AreaStore, AreaType, Input, Layer, OcrBehaviour,
};
use uptake_core::geometry::{Monitor, Point, Rect, Size, virtual_desktop_bounds};
use uptake_core::interaction;
use uptake_core::sticky::Sticky;
use uptake_core::watch::Watch;

use crate::click_through;
use crate::overlay_state::{Event, OverlayState, next};
use crate::placement;

/// Label of the overlay window as declared in `tauri.conf.json`.
pub const WINDOW_LABEL: &str = "overlay";

/// Creates the overlay window from its entry in `tauri.conf.json`, which is
/// marked `create: false` so that Tauri does not make it first.
///
/// `take_focus` is whether the window and its web view ask for the keyboard
/// focus as they are created (`I-457`). Tauri's default is yes; at a hidden
/// start that made a window nobody can see the foreground window in 33 of 34
/// traced starts. Called once, from `setup`, before anything reads the window.
pub fn create(app: &AppHandle, take_focus: bool) -> Result<(), String> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == WINDOW_LABEL)
        .ok_or_else(|| format!("No window '{WINDOW_LABEL}' in tauri.conf.json."))?
        .clone();
    WebviewWindowBuilder::from_config(app, &config)
        .map_err(|error| format!("overlay window config: {error}"))?
        .focused(take_focus)
        .build()
        .map_err(|error| format!("overlay window: {error}"))?;
    Ok(())
}

/// Resizes the overlay to cover the entire virtual desktop and shows it.
///
/// Bounds are recomputed on every call rather than cached, which covers
/// display changes that happen while the app sits hidden in the tray. The
/// other half of M-6 — a display change while the overlay is *visible* — is
/// [`sync_bounds`]'s job, driven by `overlay_wndproc` and the window-event hook
/// in `lib.rs`.
pub fn show(app: &AppHandle) -> Result<(), String> {
    let window = overlay_window(app)?;
    apply_bounds(&window, desired_bounds(&window)?)?;
    // The same enumeration `desired_bounds` just did, kept for the placement
    // poll — see `MONITOR_CACHE`. Refreshed here because `show` is the path a
    // display change taken while the overlay was hidden arrives by.
    refresh_monitor_cache(&window);
    // Known baseline before anything is visible: **click-through** (ADR-0014).
    // The overlay must never degrade the live content it sits over, so it
    // ignores the cursor whenever it is visible — in `Placement` the mouse hook
    // (`placement`) supplies the drag, and in `Living` clicks belong to the apps
    // underneath. The poll re-asserts this within one frame; setting it here too
    // means the first visible frame is already click-through rather than
    // stealing a click before the poll's first tick.
    window
        .set_ignore_cursor_events(true)
        .map_err(|e| format!("Could not set overlay click-through: {e}"))?;
    // What the setting owes the window is written on the right side of the
    // show: an exclusion before the first visible frame (ADR-0019), and a
    // `WDA_NONE` once the window is on screen. See `affinity_write`.
    #[cfg(windows)]
    show_settling(
        &EXCLUDED_FROM_CAPTURE,
        &AFFINITY_LEDGER,
        || {
            window
                .show()
                .map_err(|e| format!("Could not show the overlay: {e}"))
        },
        |setting| write_affinity(&window, setting),
        |error| crate::diagnostics::trouble("overlay", &error),
    )?;
    #[cfg(not(windows))]
    window
        .show()
        .map_err(|e| format!("Could not show the overlay: {e}"))?;
    // Focus so keyboard input reaches the overlay even though it is
    // click-through: `WS_EX_TRANSPARENT` affects only mouse hit-testing, so a
    // focused click-through window still receives `Esc` (M-11 keyboard-only).
    // The hook swallows placement clicks, so focus is not stolen mid-placement;
    // and the global hotkey re-focuses from anywhere (F-13) as the guaranteed
    // fallback if it ever is.
    window
        .set_focus()
        .map_err(|e| format!("Could not focus the overlay: {e}"))?;
    click_through::activate(app);
    Ok(())
}

/// Hides the overlay. The window stays alive so the next `show` is instant.
pub fn hide(app: &AppHandle) -> Result<(), String> {
    // Stop the poll first: quality-bars.md §1 requires zero poll activity
    // while the overlay is hidden. The poll thread re-asserts click-through —
    // the window's only state (ADR-0016) — as it parks.
    click_through::deactivate(app);
    overlay_window(app)?
        .hide()
        .map_err(|e| format!("Could not hide the overlay: {e}"))?;
    // Opt-in, debug-only, off unless UPTAKE_DEV_RESHOW is set: brings the
    // overlay back from a spawned thread so a display change can be made in
    // between. See dev_harness.rs for why that thread is the point.
    #[cfg(debug_assertions)]
    crate::dev_harness::schedule_reshow(app);
    Ok(())
}

/// Re-fits a *visible* overlay to the virtual desktop and refreshes the
/// monitor cache. This is M-6 while the overlay is up: a monitor hot-plugged,
/// unplugged, rearranged, or changing resolution or DPI.
///
/// Idempotent and self-converging: bounds are only written when they differ
/// from what the window already has, so the `Moved`/`Resized` events its own
/// writes raise come back here, find nothing left to fix, and stop. That
/// convergence is also what heals tao's `WM_DPICHANGED` handling — tao
/// rescales the window's physical size to preserve its *logical* size, which
/// is right for a normal window and wrong for one that must cover the virtual
/// desktop physically.
///
/// The re-fit is also what keeps the frontend's own conversions honest: a
/// scale change ends in the overlay being written back to a display-derived
/// rect, whose `resize` reaches the WebView and re-renders everything at the
/// fresh `devicePixelRatio` (ADR-0011 — the physical rects Rust emits are
/// converted frontend-side).
///
/// A hidden overlay is left alone — [`show`] recomputes bounds anyway, and
/// resizing a hidden window would spend cycles on state the next `show`
/// discards.
pub fn sync_bounds(app: &AppHandle) -> Result<(), String> {
    let window = overlay_window(app)?;
    if !window
        .is_visible()
        .map_err(|e| format!("Could not read overlay visibility: {e}"))?
    {
        return Ok(());
    }
    let desired = desired_bounds(&window)?;
    if needs_write(current_bounds(&window)?, desired) {
        apply_bounds(&window, desired)?;
    }
    // A display change is exactly when the cached monitor list goes stale, and
    // this is the function every display change routes through while visible.
    // An area snapped to a monitor that no longer exists would be contained
    // against a rectangle that is no longer there.
    // The warm sessions hold a *copy* of the monitor list too, and until
    // 2026-07-30 nothing resynced it: `sync_warm_sessions` was called only from
    // `apply`, i.e. on a state transition, so a display moved during a Placement
    // visit left the sessions keyed to entry-time bounds while `freeze` asked
    // with fresh ones. `capture_monitor` matches by centre containment, so after
    // a monitor swap one display's pixels were served and reported as another's
    // — published as the frozen still and croppable to the clipboard. Found as
    // `Vuln 2` in PR #28's security review.
    //
    // **Gated on the cache having actually changed**, not on the event: this
    // function is re-entered by its own `apply_bounds` corrections (see the
    // window-event handler in `lib.rs`), so an unconditional call resynced twice
    // per real change and on every no-op pass besides. `start` would short-
    // circuit those, but a rebuild is not free — it blocks on each pump's
    // handshake — and this path runs on the event-loop thread.
    if refresh_monitor_cache(&window) {
        crate::freeze::sync_warm_sessions(
            matches!(
                *lock(&app.state::<Mutex<OverlayState>>()),
                OverlayState::Placement
            ),
            placement::real_cursor(app),
        );
    }
    Ok(())
}

/// Whether [`sync_bounds`] must write the window's bounds.
///
/// Extracted and test-pinned because the whole sync ↔ window-event cycle
/// terminates on this returning `false` once the bounds agree: `apply_bounds`
/// raises `Moved`/`Resized`, which route straight back into `sync_bounds`. A
/// version of this that ever answers `true` for equal rectangles is not a
/// cosmetic bug — it is an unbounded `SetWindowPos` loop.
fn needs_write(current: Rect, desired: Rect) -> bool {
    current != desired
}

/// The rectangle the overlay must occupy: the whole virtual desktop.
fn desired_bounds(window: &WebviewWindow) -> Result<Rect, String> {
    virtual_desktop_bounds(monitors(window)?.iter().map(|monitor| monitor.bounds))
        .ok_or_else(|| "No display detected — the overlay needs at least one monitor.".to_string())
}

/// The window's current rectangle. Inner, not outer, to match the origin the
/// click-through regions are anchored to.
///
/// The two coincide only while the overlay is **both** `decorations: false`
/// **and** `shadow: false` in `tauri.conf.json`. Both halves matter: tao treats
/// an undecorated window *with* shadows as having hidden offsets and inflates
/// `set_inner_size` by the window/client delta (`window_state.rs`
/// `undecorated_with_shadows`, applied in `window.rs` `set_inner_size`). Turn
/// shadows on and this function's rectangle can never equal the one
/// [`apply_bounds`] writes, so [`needs_write`] answers `true` forever and every
/// correction raises the event that triggers the next one — a self-sustaining
/// `SetWindowPos` loop, not a few pixels of drift. Compare against the same
/// coordinate family the writes use before changing either flag.
fn current_bounds(window: &WebviewWindow) -> Result<Rect, String> {
    let position = window
        .inner_position()
        .map_err(|e| format!("Could not read the overlay position: {e}"))?;
    let size = window
        .inner_size()
        .map_err(|e| format!("Could not read the overlay size: {e}"))?;
    Ok(Rect {
        origin: Point::new(position.x, position.y),
        size: Size::new(size.width, size.height),
    })
}

/// The overlay's current origin, for debug instrumentation only.
///
/// `None` rather than an error when the window cannot be read: a diagnostic
/// that can fail a caller is a diagnostic that changes behaviour.
#[cfg(debug_assertions)]
pub fn current_origin(app: &AppHandle) -> Option<(i32, i32)> {
    let position = overlay_window(app).ok()?.inner_position().ok()?;
    Some((position.x, position.y))
}

fn apply_bounds(window: &WebviewWindow, bounds: Rect) -> Result<(), String> {
    window
        .set_position(PhysicalPosition::new(bounds.origin.x, bounds.origin.y))
        .map_err(|e| format!("Could not position the overlay: {e}"))?;
    window
        .set_size(PhysicalSize::new(bounds.size.width, bounds.size.height))
        .map_err(|e| format!("Could not size the overlay: {e}"))
}

/// Snapshot of the current monitors as core types — the single place Tauri's
/// monitor reports become [`Monitor`] values.
///
/// Tauri already reports physical pixels here, so this is a type mapping, not
/// a coordinate-space conversion — the only sanctioned CSS↔physical conversion
/// lives in `uptake_core::geometry`, and it uses the *window's* scale factor,
/// never these per-monitor ones (see the `Monitor` docs for what they are for).
fn monitors(window: &WebviewWindow) -> Result<Vec<Monitor>, String> {
    let monitors = window
        .available_monitors()
        .map_err(|e| format!("Could not enumerate monitors: {e}"))?;
    Ok(monitors
        .iter()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            Monitor::new(
                Rect {
                    origin: Point::new(position.x, position.y),
                    size: Size::new(size.width, size.height),
                },
                monitor.scale_factor(),
            )
        })
        .collect())
}

pub(crate) fn overlay_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window(WINDOW_LABEL)
        .ok_or_else(|| format!("Window '{WINDOW_LABEL}' does not exist — check tauri.conf.json."))
}

/// Excludes the overlay from every capture API (its own, screen-sharing, and
/// every other process's), or stops doing so
/// ([ADR-0019](../../../Projects/UP-TAKE/DECISIONS/ADR-0019-overlay-excluded-from-capture.md)).
///
/// # What roadmap 1.14 changed here, and what it did not
///
/// ⚠️ **This was `exclude_from_capture`, called once, and its docs said
/// *permanently*.** ADR-0019 always named a *Show UP-TAKE in screen
/// recordings* setting; 1.14 ships it, so the affinity now follows that
/// setting. It is written at startup **and** whenever the setting changes, or
/// at the next show when the overlay is hidden at the time (the last section
/// below). The word is struck rather than dropped because a reader who
/// remembers *permanent* needs to see it go.
///
/// **Decision 1 is untouched, and it is the one that matters.** It says
/// `uptake-capture` stays ignorant of the overlay forever, which is what makes
/// a self-containing live mirror structurally impossible rather than merely
/// defended against. Nothing here toggles the affinity **around a capture**;
/// it changes only when a person changes a setting, and the capture path still
/// cannot see this window or ask about it.
///
/// A failed call **degrades, it does not abort** (decision 4): below Windows
/// 10.0.19041 `SetWindowDisplayAffinity` fails, logged rather than treated as
/// a startup failure, and the overlay is then visible in captures like any
/// other window.
///
/// # What it records, for the freeze
///
/// [`EXCLUDED_FROM_CAPTURE`] is set to whether the exclusion is **in force**,
/// not to what the setting asks: `false` with the setting on, and `false` when
/// the call failed, because on both the overlay is in every capture including
/// UP-TAKE's own. ADR-0019 decision 6 hides UP-TAKE's drawing around a freeze exactly
/// then, and a flag that followed the setting would leave the old-Windows case
/// uncovered.
///
/// **Written under the lock a freeze holds for its whole capture** (round 3 of
/// `#109`'s review). A freeze that decided *excluded, nothing to hide* and then
/// had the setting flip to *show* mid-capture would capture the overlay's
/// drawing. So a change made during a freeze waits for it, at most one
/// capture, and a freeze never runs across a change. Every other capture that
/// asks whether the drawing is in shot holds the same lock for as long
/// ([`capture_aside`], [`with_exclusion_held`]), and a change waits for one of
/// those in the same way.
///
/// # A hidden overlay is written to in one case only
///
/// Excluding a window that has never been shown, which is the startup of a
/// default install. Every other change that finds the overlay hidden is owed
/// instead, and [`show`] makes it. [`affinity_write`] has the reason, which
/// is a stray window on the user's desktop.
#[cfg(windows)]
pub fn apply_capture_exclusion(app: &AppHandle, show_in_recordings: bool) -> Result<(), String> {
    let window = overlay_window(app);
    apply_setting(
        &EXCLUDED_FROM_CAPTURE,
        &AFFINITY_LEDGER,
        show_in_recordings,
        || {
            window
                .as_ref()
                .map_err(Clone::clone)?
                .is_visible()
                .map_err(|e| format!("Could not read overlay visibility: {e}"))
        },
        |setting| write_affinity(window.as_ref().map_err(Clone::clone)?, setting),
    )
}

/// [`apply_capture_exclusion`] without the window: the flag, the ledger, and
/// the decision whether `write` runs now. Split out so the tests can stand in
/// for the window.
#[cfg(windows)]
fn apply_setting(
    excluded: &RwLock<bool>,
    ledger: &Mutex<AffinityLedger>,
    show_in_recordings: bool,
    visible: impl FnOnce() -> Result<bool, String>,
    write: impl FnOnce(bool) -> Result<(), String>,
) -> Result<(), String> {
    let mut excluded = excluded.write().unwrap_or_else(PoisonError::into_inner);
    // Cleared first, so every early return below leaves it saying "in shot",
    // which is the answer that costs a frame rather than a dirty still. It
    // also stays there while a setting is owed: a capture taken before the
    // show that writes it hides UP-TAKE's drawing first.
    *excluded = false;
    let visible = visible()?;
    if lock(ledger).apply(show_in_recordings, visible) {
        write(show_in_recordings)?;
        *excluded = !show_in_recordings;
    }
    Ok(())
}

/// When the affinity the setting asks for is written to the window.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AffinityWrite {
    /// In the call that applies the setting.
    Now,
    /// By [`show`], just before it puts the window on screen.
    BeforeShow,
    /// By [`show`], once the window is on screen.
    AfterShow,
}

/// Decides when a setting is written to the window.
///
/// # What Windows does to a hidden window
///
/// `SetWindowDisplayAffinity` can make Windows draw a window that is hidden.
/// Its title bar and frame appear on the desktop while `IsWindowVisible` goes
/// on answering false, so it cannot be moved and clicks fall through it. It
/// stays until the window is next shown and hidden. Measured on Windows 11
/// build 26200 by asking Windows Graphics Capture for the window, on this
/// overlay and on a plain window with a caption that belongs to no framework,
/// so the behaviour is the system's and not a framework's. Not every system
/// does it: the test
/// `windows_draws_a_hidden_window_told_wda_none_and_not_one_told_to_exclude`
/// asks the machine it runs on, and says where the answer was no.
///
/// | The hidden window | told `WDA_NONE` | told `WDA_EXCLUDEFROMCAPTURE` |
/// | --- | --- | --- |
/// | has never been shown | is drawn | is not drawn |
/// | was shown, then hidden | is drawn | answers as a window on screen does |
///
/// The top left cell was the stray window titled *UP-TAKE* after a hidden
/// start with *Show UP-TAKE in screen recordings* on: `setup` made the call
/// on a window that had never been shown, and nothing showed it until the
/// first summon.
///
/// # The rule
///
/// A visible window is written to at once. A hidden one is written to only in
/// the cell that draws nothing. That cell is also the startup of a default
/// install, where the exclusion must be in force before the first visible
/// frame (ADR-0019).
///
/// Everything else waits for [`show`]. An exclusion goes on just before the
/// window appears, for the same ADR-0019 reason. `WDA_NONE` goes on after,
/// when the window it is written to is a visible one.
#[cfg(windows)]
const fn affinity_write(
    show_in_recordings: bool,
    visible: bool,
    shown_before: bool,
) -> AffinityWrite {
    match (visible, show_in_recordings, shown_before) {
        (true, _, _) | (false, false, false) => AffinityWrite::Now,
        (false, false, true) => AffinityWrite::BeforeShow,
        (false, true, _) => AffinityWrite::AfterShow,
    }
}

/// What [`affinity_write`] has to remember between a setting and a show.
#[cfg(windows)]
#[derive(Debug, Default)]
struct AffinityLedger {
    /// The setting the next show owes the window, as `show_in_recordings`.
    owed: Option<bool>,
    /// Whether the window has ever been on screen.
    shown_before: bool,
}

#[cfg(windows)]
impl AffinityLedger {
    const fn new() -> Self {
        Self {
            owed: None,
            shown_before: false,
        }
    }

    /// Takes a setting. `true` means write it now. Otherwise it is owed to
    /// the next show, in place of anything owed before it.
    fn apply(&mut self, show_in_recordings: bool, visible: bool) -> bool {
        let now =
            affinity_write(show_in_recordings, visible, self.shown_before) == AffinityWrite::Now;
        self.owed = (!now).then_some(show_in_recordings);
        now
    }

    /// Whether the owed setting waits for this point in a show.
    fn owes(&self, at: AffinityWrite) -> bool {
        matches!(
            (self.owed, at),
            (Some(false), AffinityWrite::BeforeShow) | (Some(true), AffinityWrite::AfterShow)
        )
    }

    /// The setting owed at this point in a show, taken so it is written once.
    fn take_owed(&mut self, at: AffinityWrite) -> Option<bool> {
        if self.owes(at) {
            self.owed.take()
        } else {
            None
        }
    }
}

/// The ledger for the overlay window. Changed only under
/// [`EXCLUDED_FROM_CAPTURE`]'s write lock, apart from the mark that the window
/// has been shown, so the flag and the ledger cannot disagree about which
/// setting was applied last.
#[cfg(windows)]
static AFFINITY_LEDGER: Mutex<AffinityLedger> = Mutex::new(AffinityLedger::new());

/// Runs `show` with whatever the setting owes the window written on the right
/// side of it: an exclusion before, `WDA_NONE` after.
///
/// A write that fails is handed to `trouble` and the show goes on, as a
/// failed write at startup does not stop the app. The overlay is then in
/// captures and the flag says so.
#[cfg(windows)]
fn show_settling(
    excluded: &RwLock<bool>,
    ledger: &Mutex<AffinityLedger>,
    show: impl FnOnce() -> Result<(), String>,
    write: impl Fn(bool) -> Result<(), String>,
    trouble: impl Fn(&String),
) -> Result<(), String> {
    if let Err(error) = settle(excluded, ledger, AffinityWrite::BeforeShow, &write) {
        trouble(&error);
    }
    show()?;
    lock(ledger).shown_before = true;
    if let Err(error) = settle(excluded, ledger, AffinityWrite::AfterShow, &write) {
        trouble(&error);
    }
    Ok(())
}

/// Writes the owed setting if it waits for `at`.
///
/// The write lock is taken only when something is owed, which is the first
/// show after a setting was applied to a hidden overlay. No freeze can be
/// running then, because a freeze needs Placement. A capture that runs while
/// the overlay is hidden can be: the whole-screen grab holds the same lock
/// through [`capture_aside`]. That show then waits until that capture lets go
/// of the lock, as a change of the setting always has. How long that is with
/// a setting owed, when the capture first asks the page to hide its drawing,
/// has not been measured. An ordinary show owes nothing and never takes the
/// lock.
#[cfg(windows)]
fn settle(
    excluded: &RwLock<bool>,
    ledger: &Mutex<AffinityLedger>,
    at: AffinityWrite,
    write: impl Fn(bool) -> Result<(), String>,
) -> Result<(), String> {
    if !lock(ledger).owes(at) {
        return Ok(());
    }
    let mut excluded = excluded.write().unwrap_or_else(PoisonError::into_inner);
    // Taken under the lock. A change of setting since the look above has
    // either written its own affinity or owes a different one, and this must
    // not undo it.
    let Some(show_in_recordings) = lock(ledger).take_owed(at) else {
        return Ok(());
    };
    write(show_in_recordings)?;
    *excluded = !show_in_recordings;
    Ok(())
}

/// Changes the overlay's display affinity.
#[cfg(windows)]
fn write_affinity(window: &WebviewWindow, show_in_recordings: bool) -> Result<(), String> {
    let hwnd = window
        .hwnd()
        .map_err(|e| format!("Could not get the overlay window handle: {e}"))?
        .0;
    write_affinity_to(hwnd, show_in_recordings)
}

/// The one call that changes a window's display affinity. Takes a bare handle
/// so the tests can make the same call on a window of their own.
#[cfg(windows)]
pub(crate) fn write_affinity_to(
    hwnd: windows_sys::Win32::Foundation::HWND,
    show_in_recordings: bool,
) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    let affinity = if show_in_recordings {
        WDA_NONE
    } else {
        WDA_EXCLUDEFROMCAPTURE
    };
    // SAFETY: every caller passes a live top-level window handle owned by this
    // process, valid for the duration of this call.
    let ok = unsafe { SetWindowDisplayAffinity(hwnd, affinity) };
    if ok == 0 {
        return Err(
            "SetWindowDisplayAffinity failed (Windows build below 10.0.19041?) — the overlay \
             will be visible in screen captures."
                .to_string(),
        );
    }
    Ok(())
}

/// Whether the overlay is excluded from capture right now -- see
/// [`apply_capture_exclusion`]. A lock rather than an atomic because a capture
/// reads it and then holds it until it is done: a freeze, [`capture_aside`]
/// and [`with_exclusion_held`] all do.
///
/// Starts `false`, the answer that makes a freeze hide the drawing, so a freeze
/// that could somehow run before startup applies the affinity errs toward a
/// clean still.
static EXCLUDED_FROM_CAPTURE: RwLock<bool> = RwLock::new(false);

/// Whether UP-TAKE's own drawing is in a capture taken now: the setting is on,
/// or the call that excludes it failed. See [`apply_capture_exclusion`].
///
/// For a caller deciding whether pixels taken EARLIER can be trusted, such as
/// the frame held since mouse-down, which was taken with the drawing on screen
/// and cannot be stepped aside after the fact. A capture taken now goes through
/// [`capture_aside`] instead, which also holds the answer steady.
pub(crate) fn overlay_in_capture() -> bool {
    !*EXCLUDED_FROM_CAPTURE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Runs `capture` with the exclusion held steady, telling it whether UP-TAKE's
/// drawing is in the shot.
///
/// For a capture that cannot step aside, such as the frame held since
/// mouse-down, which is taken while the user drags. Holding the lock for the
/// whole capture is what makes the answer true of the pixels: a setting change
/// waits for it, at most one capture, exactly as it waits for a freeze. Sampling
/// the setting before and after instead misses it being switched on and back
/// off during the capture (the second review of `up-take` `#111`).
pub(crate) fn with_exclusion_held<T>(capture: impl FnOnce(bool) -> T) -> T {
    let excluded = EXCLUDED_FROM_CAPTURE
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    capture(!*excluded)
}

/// Runs `capture` with UP-TAKE's drawing inside `bounds` out of the shot
/// (UP-TAKE `I-427`, `ADR-0019` decision 6 applied to every capture).
///
/// With the overlay excluded from capture this is just `capture()`. Otherwise
/// the page hides what it draws inside `bounds`, confirms, the compositor is
/// waited for, `capture` runs, and the drawing comes back. **Fails closed**, as
/// the freeze does: no confirmation, no capture, and the reason says so.
///
/// Until `I-427` only the freeze did this, so with *Show UP-TAKE in screen
/// recordings* on, an OCR area read its own *Reading...* label and close
/// button, and Copy or Save put UP-TAKE's chrome into the user's picture.
///
/// Only `bounds` is hidden, not the monitor: the rest of the screen, other
/// areas included, stays drawn while the capture runs.
///
/// # Errors
///
/// `capture`'s own error, or a sentence saying the drawing could not be taken
/// out of the picture.
pub(crate) fn capture_aside<T>(
    app: &AppHandle,
    bounds: Rect,
    capture: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    capture_aside_many(app, vec![bounds], capture)
}

/// [`capture_aside`] for several rectangles at once: ONE hide, one
/// compositor wait and one reveal around the whole capture. Called once per
/// monitor, the drawing blinked off and on again for each (the colour pick's
/// glitch, `1.61`).
pub(crate) fn capture_aside_many<T>(
    app: &AppHandle,
    bounds: Vec<Rect>,
    capture: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    // Held for the whole capture, as the freeze holds it: the setting cannot
    // flip between deciding "nothing to hide" and taking the pixels.
    let excluded = EXCLUDED_FROM_CAPTURE
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    if *excluded {
        return capture();
    }
    let page = page_aside(app, bounds);
    let _aside = crate::freeze::step_aside(&page).map_err(|_| {
        "UP-TAKE could not take its own drawing out of the picture, so nothing was captured"
            .to_string()
    })?;
    capture()
}

/// The page adapter every step-aside uses: the freeze's, and [`capture_aside`]'s.
///
/// `freeze::PageAside` holds the logic and its tests; this is the one place
/// that turns its two requests into the two events.
fn page_aside(
    app: &AppHandle,
    covers: Vec<Rect>,
) -> crate::freeze::PageAside<impl Fn(crate::freeze::PageRequest<'_>) -> Result<(), String>> {
    let page_app = app.clone();
    crate::freeze::PageAside::new(
        move |request| match request {
            crate::freeze::PageRequest::Hide { token, covers } => crate::watch::emit_redraw(
                &page_app,
                FREEZE_HIDE_EVENT,
                FreezeHidePayload {
                    token,
                    rects: covers
                        .iter()
                        .map(|rect| {
                            (
                                rect.origin.x,
                                rect.origin.y,
                                rect.size.width,
                                rect.size.height,
                            )
                        })
                        .collect(),
                },
            )
            .map_err(|error| error.to_string()),
            crate::freeze::PageRequest::Reveal { token } => page_app
                .emit(FREEZE_REVEAL_EVENT, FreezeRevealPayload { token })
                .map_err(|error| error.to_string()),
        },
        covers,
    )
}

/// The event asking the overlay page to hide its drawing on the monitors a
/// freeze covers (sent for `freeze::PageAside`). The page answers with
/// [`overlay_freeze_hidden`].
const FREEZE_HIDE_EVENT: &str = "overlay://freeze-hide";

/// The event asking the page to show that drawing again.
const FREEZE_REVEAL_EVENT: &str = "overlay://freeze-reveal";

/// What [`FREEZE_HIDE_EVENT`] carries.
#[derive(Clone, Serialize)]
struct FreezeHidePayload {
    /// Names this freeze's hide, so the page's answer and the later reveal
    /// cannot be mistaken for another freeze's.
    token: u64,
    /// The monitors the freeze covers, physical virtual-desktop px. The page
    /// hides everything it draws inside them.
    rects: Vec<(i32, i32, u32, u32)>,
}

/// What [`FREEZE_REVEAL_EVENT`] carries.
#[derive(Clone, Serialize)]
struct FreezeRevealPayload {
    token: u64,
}

/// The page's confirmation that it has hidden what a freeze asked for, and
/// painted it.
///
/// **`async`, so it does not run on the main thread.** Two callers wait for
/// this while holding [`EXCLUDED_FROM_CAPTURE`]'s read side: the freeze and
/// [`capture_aside`]. Three take its write side: `settings_write`, which runs
/// on the main thread; [`show`] when a setting is owed to the window; and
/// startup's [`apply_capture_exclusion`], once, before anything can read. A
/// synchronous command here would queue on the main thread behind a writer
/// that is itself waiting for the reader to let go, and the reader would time
/// out on a page that had in fact answered.
#[tauri::command]
pub async fn overlay_freeze_hidden(token: u64) {
    if !crate::freeze::acknowledge_hidden(token) {
        crate::diagnostics::note_about(
            "freeze: a hide confirmation arrived for no waiting freeze",
            &format_args!("token {token}"),
        );
    }
}

// ---------------------------------------------------------------------------
// The three-state interaction model (ADR-0012).
//
// `overlay_state` decides *what* the next state is (pure, tested there); this
// section performs the effect — showing or hiding the window, driving the
// click-through poll through `show`/`hide`, and emitting the state to the
// frontend so it can render the focus indicator.
// ---------------------------------------------------------------------------

/// The Tauri event the overlay frontend listens on for state changes.
const STATE_EVENT: &str = "overlay://state";

/// Whether the state payload carries the monitor list: in every state that
/// draws areas.
///
/// **It was Placement only until 2026-11-03**, when the list fed nothing but
/// Placement's per-monitor frames. The page's watch-mark check (`markSeen`,
/// `#lib/mark-check`) later started requiring the dot to lie inside a monitor
/// from this same list, so in Living it found no monitor, confirmed no mark,
/// and no watch area read once the user handed the screen back: found at the
/// maintainer's rig with a trace build (`monitors=0` in Living, every reading
/// skipped).
const fn sends_monitors(state: OverlayState) -> bool {
    !matches!(state, OverlayState::Hidden)
}

/// The focus-indicator geometry sent to the frontend.
///
/// Monitor rects are **physical virtual-desktop pixels**; the frontend converts
/// them to CSS with its own `devicePixelRatio` (ADR-0011 — the WebView is the
/// authority on its scale) and the `origin` reported here. Rust deliberately
/// does not pre-convert: doing so would reintroduce the scale-mismatch bug
/// ADR-0011 exists to prevent.
#[derive(Serialize, Clone)]
struct StatePayload {
    /// `"hidden"`, `"placement"`, or `"living"`.
    state: &'static str,
    /// The overlay's virtual-desktop origin (its inner top-left), physical px.
    origin: (i32, i32),
    /// Each monitor's bounds in physical virtual-desktop px, in every state
    /// that draws areas ([`sends_monitors`]). Empty while hidden.
    monitors: Vec<(i32, i32, u32, u32)>,
    /// The type armed for the next drag, or `null` for none (ADR-0018 §3).
    ///
    /// **Absence means `Default`** — the indicator shows no type cue when
    /// nothing is armed, rather than showing "Default" as if it were a
    /// selection. That is the ADR's wording and it matters: a permanent cue
    /// naming the resting state is the "which mode am I in?" noise the design
    /// avoids.
    armed: Option<&'static str>,
    /// Whether the screen is frozen (task 1.9d). Only ever true in Placement.
    ///
    /// Sent on every state so the frontend has one source for it rather than
    /// inferring it from the last toggle it happened to see — an inferred copy
    /// of a fact Rust already owns is how the stale-menu and replayed-flash
    /// defects of 1.9b happened.
    frozen: bool,
    /// Each frozen still as `(x, y, width, height, url)` — physical
    /// virtual-desktop px plus the URL the WebView fetches the image from. The
    /// URL ends `.png` whatever the display format is — it is an opaque
    /// versioned identifier and never a filename, and the served `Content-Type`
    /// is what decides how the bytes are read.
    ///
    /// Empty whenever [`Self::frozen`] is false, and the two are derived from
    /// the same call rather than assembled separately: a payload claiming
    /// frozen with no stills would render as a live screen the app believes is
    /// frozen.
    stills: Vec<(i32, i32, u32, u32, String)>,
    /// The in-flight `Ctrl+Space` → painted probe, or `null`.
    ///
    /// Present on exactly one payload per freeze — the one carrying the new
    /// stills — because [`crate::freeze::take_paint_probe`] clears as it reads.
    /// Always `null` in a release build, where nothing stamps one.
    ///
    /// The frontend echoes it back through `overlay_report_freeze_latency`
    /// **after every still has decoded**, which is the half of
    /// `quality-bars.md` §1's row that 1.9f's `72–78 ms` never covered.
    freeze_probe: Option<u64>,
}

const fn state_name(state: OverlayState) -> &'static str {
    match state {
        OverlayState::Hidden => "hidden",
        OverlayState::Placement => "placement",
        OverlayState::Living => "living",
    }
}

/// An [`AreaType`] as the frontend names it — the same lowercase wire
/// convention [`layer_name`] uses for [`Layer`].
pub(crate) const fn type_name(kind: AreaType) -> &'static str {
    match kind {
        AreaType::Default => "default",
        AreaType::Screenshot => "screenshot",
        AreaType::Record => "record",
        AreaType::Ocr => "ocr",
        AreaType::Upscale => "upscale",
        AreaType::Analysis => "analysis",
        AreaType::Filter => "filter",
        AreaType::Watch => "watch",
    }
}

/// Summons the overlay into Placement. The tray, a single-instance relaunch
/// and the startup show on a hand launch all enter here. Idempotent: summoning
/// an already-visible overlay re-shows and re-focuses it.
pub fn summon(app: &AppHandle) {
    drive(app, Event::Summon);
}

/// Toggles input focus between UP-TAKE and the real screen — the global hotkey.
pub fn toggle(app: &AppHandle) {
    drive(app, Event::Toggle);
}

/// Handles `Esc` from the overlay.
///
/// `Esc` backs out of exactly one thing, innermost first: an open area menu, then
/// a drag in progress (ADR-0012: mid-drag `Esc` = cancel, state unchanged), then
/// the armed type (ADR-0018 §4), then Placement itself. Anything else would make
/// `Esc` skip past a transient thing the user can see on screen — dismissing the
/// menu *and* leaving Placement on one keypress is the shape users read as "it
/// did too much".
///
/// **A cancelled drag deliberately keeps its arming.** The user asked for a
/// Screenshot and mis-drew the rectangle; making them re-arm before retrying
/// would punish the correction. That is why the drag rung is strictly inside the
/// arming rung rather than clearing both.
///
/// Every inner case is read from the placement module rather than tracked here,
/// because the hook is the only thing that knows a gesture is live.
pub fn escape(app: &AppHandle) {
    if placement::close_menu(app) {
        return;
    }
    // An open settings panel is closed first, as the menu is: the panel does
    // not hold the keyboard while placing, so Esc reaches the overlay, and
    // leaving placing with the panel still up was the defect (review of
    // `#161`, round 2).
    if crate::panel::is_open() {
        crate::panel::close(app);
        return;
    }
    if placement::is_dragging() {
        placement::cancel_drag();
        drive(
            app,
            Event::Escape {
                mid_drag: true,
                armed: placement::armed().is_some(),
            },
        );
        return;
    }
    let armed = placement::armed().is_some();
    if armed {
        placement::disarm();
    }
    drive(
        app,
        Event::Escape {
            mid_drag: false,
            armed,
        },
    );
}

/// Applies an event to the current state and performs the resulting effect.
///
/// The state lock is held only long enough to read-and-update it, then dropped
/// before the window/IPC work in [`apply`], which does not need it — holding a
/// mutex across a Win32 call would widen the critical section for nothing.
fn drive(app: &AppHandle, event: Event) {
    let target = {
        let cell = app.state::<Mutex<OverlayState>>();
        let mut guard = lock(&cell);
        let target = next(*guard, event, has_areas(app));
        *guard = target;
        target
    };
    if let Err(error) = apply(app, target) {
        crate::diagnostics::trouble(
            "overlay: could not apply state",
            &format_args!("{target:?}: {error}"),
        );
    }
    // The first-run tour hears about every settled state, after the state's own
    // effect so the coach is drawn over a window that is already showing
    // (roadmap 1.18). `collapse_living_if_empty` is the one other caller of
    // `apply`, and it says the same thing.
    crate::first_run::on_state(app, target);
}

/// Performs a state's effect: show or hide the window (which also (de)activates
/// the poll), set the placement layer's mode, and emit the new state and area
/// set to the frontend.
///
/// The `placement` module owns the mouse hook, which is installed for **every
/// visible state** (ADR-0016): in Placement it owns whole gestures, in Living
/// it routes per-area input. The crosshair cursor belongs to Placement alone —
/// `enter_living` drops it. `exit` (→ Hidden) tears the hook down as soon as
/// the transition allows — the one exception being a button still physically
/// held from an abandoned drag, which the hook briefly outlives on purpose
/// rather than leak that button's eventual release to the app underneath (see
/// the `placement` module docs).
fn apply(app: &AppHandle, state: OverlayState) -> Result<(), String> {
    // The state the machine settled on, logged where the effect happens rather
    // than where the decision is made — so the line reports what the overlay
    // actually became, not what `next` intended. Debug-only; task 1.15 owns
    // real logging. Added for task 1.9b's rig pass, where every other check
    // (did arming work, did the Screenshot auto-exit) is only readable if the
    // current state is an observation instead of an assumption.
    #[cfg(debug_assertions)]
    crate::diagnostics::note_about("overlay: state", &format_args!("{state:?}"));
    // Every state transition returns the screen to live (ADR-0026 decision 4).
    // Placed here, at the one point every transition funnels through, rather
    // than at each entry: freeze exists only inside Placement, so "reset on
    // entry" and "never frozen outside Placement" are the same rule, and
    // writing it once means a state added later cannot forget it. A frozen
    // screen surviving into Living would be the worst version of this feature —
    // a still the user cannot dismiss and did not ask to keep.
    crate::freeze::thaw();
    // Warm capture sessions live and die with Placement, placed here beside the
    // thaw and for the same reason: one funnel, so a state added later cannot
    // forget to stop them. A no-op unless the setting is on (roadmap 1.9f).
    crate::freeze::sync_warm_sessions(
        matches!(state, OverlayState::Placement),
        placement::real_cursor(app),
    );
    match state {
        OverlayState::Hidden => {
            // Emit first so the frontend clears its indicator, then hide.
            emit_state(app, state)?;
            placement::exit(app);
            hide(app)
        }
        OverlayState::Placement => {
            show(app)?;
            placement::enter(app);
            emit_state(app, state)?;
            emit_areas(app)
        }
        OverlayState::Living => {
            show(app)?;
            placement::enter_living(app);
            emit_state(app, state)?;
            emit_areas(app)
        }
    }
}

/// Emits the current state to the overlay frontend, with the monitor geometry
/// the focus indicator needs in Placement.
fn emit_state(app: &AppHandle, state: OverlayState) -> Result<(), String> {
    let window = overlay_window(app)?;
    // The real virtual-desktop origin travels with **every** state, not just
    // Placement. Living draws the persistent area borders and converts them to
    // CSS against this origin (ADR-0011); sending (0, 0) for Living was what made
    // the areas jump by the origin the moment Placement handed off to Living.
    let position = window
        .inner_position()
        .map_err(|e| format!("Could not read the overlay position: {e}"))?;
    let origin = (position.x, position.y);
    // Sent in every state that draws areas ([`sends_monitors`]): the page
    // checks each watch mark against them in Living as well. The per-monitor
    // focus frames stay a Placement-only indicator, which the page decides
    // (`showsTint`), not this list.
    // Read from `MONITOR_CACHE` rather than re-enumerating. `show` refreshes the
    // cache immediately before this runs, so it is current — and using the one
    // list means `overlay://active-monitor`'s index cannot address a different
    // array than the one sent here. A fresh enumeration would be a second
    // source of truth for the same fact, which is how the badge would end up
    // highlighting the wrong monitor.
    let monitors = if sends_monitors(state) {
        monitor_rects()
            .iter()
            .map(|bounds| {
                (
                    bounds.origin.x,
                    bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    // Arming is Placement-only state, and reading it in any other state would
    // report something the user cannot act on. `placement` clears it on exit
    // anyway, so this guard is the second lock on the same door.
    let armed = if matches!(state, OverlayState::Placement) {
        placement::armed().map(type_name)
    } else {
        None
    };
    // One read, two fields: `frozen` is "are there stills" by construction
    // rather than a flag that could disagree with the list beside it.
    let stills: Vec<(i32, i32, u32, u32, String)> = crate::freeze::stills_for_display()
        .into_iter()
        .map(|(bounds, url)| {
            (
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
                url,
            )
        })
        .collect();
    crate::watch::emit_redraw(
        app,
        STATE_EVENT,
        StatePayload {
            state: state_name(state),
            origin,
            monitors,
            armed,
            frozen: !stills.is_empty(),
            // Taken only when this payload actually carries stills. A thaw or an
            // unrelated re-emit must not consume a probe a freeze is still
            // waiting to attach to — and must not report one against a paint
            // that drew nothing.
            freeze_probe: if stills.is_empty() {
                None
            } else {
                crate::freeze::take_paint_probe()
            },
            stills,
        },
    )
    .map_err(|e| format!("Could not emit overlay state: {e}"))
}

/// Toggles the frozen view — `Ctrl+Space` in Placement (task 1.9d, ADR-0026).
///
/// # Placement-only, and it says so rather than going quiet
///
/// ADR-0026 decision 2 scopes freeze to Placement. Called from any other state
/// this logs and does nothing: the frontend does not send the key outside
/// Placement, so reaching here from Living means the two disagree about the
/// state, which is worth a line rather than a silent return.
///
/// # Why freezing spawns and thawing does not
///
/// A freeze is one capture per monitor — approaching a second on a four-monitor
/// desktop — and this runs on the event-loop thread. Blocking it would hang the
/// window it is about to redraw. Thawing only drops the stills, so it is
/// immediate and emits inline.
///
/// The state is emitted **after** the captures land, so the frontend never shows
/// a frozen indicator over live pixels. The visible cost is that a freeze takes
/// effect a beat after the key; the alternative is a lie on screen for the same
/// beat, and this project has already recorded what a green-looking wrong state
/// costs.
pub fn toggle_freeze(app: &AppHandle) {
    // First, before the state is read: the order is the fix for a stale worker
    // undoing a transition. See `freeze::generation`.
    let generation = crate::freeze::generation();
    let state = *lock(&app.state::<Mutex<OverlayState>>());
    if !matches!(state, OverlayState::Placement) {
        crate::diagnostics::note_about(
            "overlay: freeze toggle ignored outside Placement",
            &format_args!("{state:?}"),
        );
        return;
    }
    if crate::freeze::is_frozen() {
        crate::freeze::thaw();
        if let Err(error) = emit_state(app, state) {
            crate::diagnostics::trouble("overlay: could not emit state after thawing", &error);
        }
        return;
    }
    // Stamped here — on the key, on the calling thread, before the capture
    // thread is even spawned — because `quality-bars.md` §1's row measures what
    // the user waits for. Anything later would time a stage and call it the
    // promise.
    crate::freeze::stamp_paint_probe();
    // Read on this thread, before the spawn, for the same reason the probe is
    // stamped here: it is the cursor at the moment the user pressed the key, and
    // by the time the capture thread runs the pointer may have moved. The scope
    // must describe what the user was looking at when they asked.
    let cursor = placement::real_cursor(app);
    let app = app.clone();
    std::thread::spawn(move || {
        // Narrowed to the cursor's monitor unless the 1.14 setting widens it
        // (ADR-0026's third amendment, inverting ADR-0014 §4). `monitor_rects`
        // stays the full list because the log below reports the freeze as a
        // ratio of the desktop, and "1/1" would hide which of four screens is
        // frozen — the exact thing the ratio was added to show.
        let desktop = monitor_rects();
        let monitors = crate::freeze::monitors_in_scope(&desktop, crate::freeze::scope_for(cursor));
        // Timed because the wait between the key and the still appearing is the
        // whole felt cost of this feature and nothing else reported it. Logged
        // in the same shape `output.rs` uses for the export path, with the
        // stage split, because "slow" is not actionable and "the capture is
        // slow" is. The stage figures are per-monitor maxima and the total is
        // wall-clock, so they do not add up — see `FreezeReport`.
        // Held until the freeze returns: the exclusion cannot change under a
        // capture that decided on it (round 3 of `#109`'s review). A setting
        // change waits for at most one capture.
        let excluded = EXCLUDED_FROM_CAPTURE
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        // The page hides only what this freeze covers, which is `monitors`:
        // the cursor's monitor, or every monitor with the 1.14 setting.
        // The adapter is `freeze::PageAside`, tested there; this is only the
        // line that turns its two requests into the two events.
        let page = page_aside(&app, monitors.clone());
        let stepping: Option<&dyn crate::freeze::StepAside> =
            (!*excluded).then_some(&page as &dyn crate::freeze::StepAside);
        let outcome = crate::freeze::freeze(&monitors, generation, stepping);
        drop(excluded);
        let report = match outcome {
            Ok(report) => report,
            // Nothing was published, so nothing is emitted: the state the
            // frontend already holds is the correct one in both cases. Logged
            // rather than silent — from the user's side the key did nothing, and
            // a ~420 ms window where that is the right behaviour is exactly what
            // a session reads a log to explain.
            Err(skipped) => {
                crate::diagnostics::trouble("freeze: no stills published", &skipped);
                return;
            }
        };
        // Reported as a ratio, not as a success: a freeze that captured three of
        // four monitors is a real state the user is about to select on, and
        // "frozen" alone would hide which screens are still live.
        //
        // **Two ratios since the narrowing, and collapsing them into one would
        // make the line lie.** Against the desktop it says how much of the screen
        // the user is now looking at frozen; against the scope it says whether
        // the freeze did what it was asked. A single `1/1` cannot distinguish a
        // narrowed freeze that worked from a whole-desktop freeze that lost three
        // monitors, and a single `1/4` cannot distinguish it from a whole-desktop
        // freeze that lost three either. `UT-F-46`'s rule is that a run reports
        // the condition it ran under, and the scope is that condition here.
        crate::diagnostics::measurement(&format!(
            "freeze: froze {}/{} monitor(s) in scope, {} of {} on the desktop, in {} ms, \
             warm {}/{}, slowest monitor: capture {} ms, encode {} ms, {}",
            report.count,
            monitors.len(),
            report.count,
            desktop.len(),
            report.elapsed_ms,
            report.warm_served,
            report.count,
            report.slowest_capture_ms,
            report.slowest_encode_ms,
            // The condition the run was taken under (`UT-F-46`): with the
            // setting on the same freeze pays for a hide, and a timing that
            // does not say which case it is cannot be compared with another.
            report.step_aside_ms.map_or_else(
                || "overlay left in place".to_string(),
                |ms| format!("overlay stepped aside in {ms} ms"),
            )
        ));
        // Per-monitor, with the encoded size beside the timings, because
        // `quality-bars.md` §1's row is content-dependent and a maximum cannot
        // say what it was taken against. The byte length is the run describing
        // its own conditions mechanically — never the operator's word for what
        // was on screen, which is exactly what `UT-F-47` and `UT-F-46` cost.
        //
        // Unconditional rather than gated on a dev flag: `I-11` is what a switch
        // nobody can prove is on looks like, and a rig operator reading a freeze
        // line is the reader this exists for.
        for cost in &report.per_monitor {
            crate::diagnostics::measurement(&format!(
                "freeze:   {}x{} at ({}, {}), capture {} ms, encode {} ms, \
                 {} bytes, {}",
                cost.rect.size.width,
                cost.rect.size.height,
                cost.rect.origin.x,
                cost.rect.origin.y,
                cost.capture_ms,
                cost.encode_ms,
                cost.encoded_bytes,
                if cost.served_warm { "warm" } else { "cold" }
            ));
        }
        if let Err(error) = emit_state(&app, OverlayState::Placement) {
            crate::diagnostics::trouble("overlay: could not emit state after freezing", &error);
        }
    });
}

/// Whether any areas exist — read from the managed [`AreaStore`]. When it is
/// empty, `Living` collapses to `Hidden` (overlay_state), because a
/// click-through overlay with nothing on it is indistinguishable from hidden.
fn has_areas(app: &AppHandle) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    !lock(&store).is_empty()
}

/// The Tauri event carrying the current areas to the frontend, which draws each
/// as a persistent border. Physical rects; the frontend converts with its own
/// origin and `devicePixelRatio` (ADR-0011), exactly as it does the monitor
/// frames and the selection box.
const AREAS_EVENT: &str = "overlay://areas";
const PIN_EVENT: &str = "overlay://pin";

/// The Tauri event carrying one area's OCR state (roadmap 1.26).
///
/// A separate event from `overlay://areas` for the reason [`PIN_EVENT`] is
/// separate: an area exists the instant the drag ends and its recognition lands
/// hundreds of milliseconds later, so folding the text into the area set would
/// either delay the area or re-emit every area on every recognition.
const OCR_EVENT: &str = "overlay://ocr";

/// One OCR area's selection changed (roadmap `1.41`, `ADR-0046`).
const OCR_SELECTION_EVENT: &str = "overlay://ocr-selection";

/// One area as the frontend draws it.
#[derive(Serialize, Clone)]
struct AreaPayload {
    /// The store's id, so the frontend keys on identity rather than on
    /// geometry — two areas may legitimately share bounds.
    id: u64,
    /// Bounds in physical virtual-desktop px.
    rect: (i32, i32, u32, u32),
    /// The close control's rectangle, physical px. Computed here rather than in
    /// the frontend because the **hook hit-tests this exact rectangle**
    /// (`uptake_core::interaction`); a control drawn from a second, independent
    /// layout calculation would eventually be drawn somewhere it cannot be
    /// clicked, which is the F-13 failure in miniature.
    close: (i32, i32, u32, u32),
    /// `"front"`, `"auto"` or `"back"` — the area's stacking tier (ADR-0013),
    /// so a pinned area can be marked as such on screen.
    layer: &'static str,
    /// The area's type on the wire, following [`type_name`]'s convention, so a
    /// type that carries its own visual treatment can be styled without the
    /// frontend inferring what the area is.
    ///
    /// Added with the Filter type. Before it every area drew identically, so
    /// this field would have been inert: [`type_name`] existed only to name the
    /// *armed* type in the placement badge, never a placed one.
    kind: &'static str,
    /// How the area shows what it read, `"in_place"` or `"rendered"` (roadmap
    /// `1.45`). Every area carries one; the page reads it only for an OCR area.
    /// Before `1.45` the page took it from the settings, for every OCR area at
    /// once.
    ocr_behaviour: OcrBehaviour,
    /// Whether the area follows a window, and whether it is waiting for one
    /// (roadmap `1.47`): `free`, `following` or `paused`. The page marks a
    /// sticky area and says so when it is paused.
    sticky: Sticky,
    /// What a watch area tells the user about (roadmap `1.58`): `changes`,
    /// `settles`, `fills` for a progress bar, `colour` or `snapshot` (roadmap
    /// `1.61`).
    watch: Watch,
    /// Whether the user paused the area's ongoing work (`ADR-0053`). The page
    /// says *paused* on a paused area of a type that keeps working.
    held: bool,
    /// Whether the area reads its region now: [`Area::is_watching`], the
    /// answer the watcher reads by. The page draws the *watching* mark from
    /// this and from nothing else (`ADR-0048`).
    watching: bool,
    /// The name the user gave the area, or `null` (the founder, 2026-11-03).
    /// The page shows it on the area; every card the area raises leads with it.
    name: Option<String>,
    /// The area's magnification (§3.4), `1.0` at natural size.
    ///
    /// **The frontend does not scale anything with this.** The magnified
    /// pixels arrive as a pin and fill the area, so the ratio is already in the
    /// image. It is here so the area can *say* how far it is zoomed, which is
    /// what makes §3.4's floor discoverable: without a badge, a user who has
    /// scrolled has no cue that scrolling back is what returns the area to the
    /// live screen. Same argument as the `frozen` badge.
    zoom: f32,
    /// The grab bar's rectangle, physical px, or `null` when neither placement
    /// fits on a screen. Roadmap 1.17(b2), [ADR-0028](../../../Projects/UP-TAKE/DECISIONS/ADR-0028-grabbable-chrome-for-a-pass-through-area.md)
    /// D1.
    ///
    /// Laid out here for the same reason `close` is, and the reason is not
    /// symmetry: **the hook hit-tests this exact rectangle**. A bar drawn from a
    /// second layout calculation on the frontend would eventually be drawn
    /// somewhere it cannot be grabbed, and unlike a misplaced close control it
    /// would fail *silently*: the area would simply refuse to move, which reads
    /// as the feature not working rather than as chrome being in the wrong
    /// place.
    ///
    /// `null` is a real state and not an error: an area whose bar fits neither
    /// above nor below behaves exactly as it did before this task.
    bar: Option<(i32, i32, u32, u32)>,
}

/// The area set sent to the frontend.
#[derive(Serialize, Clone)]
struct AreasPayload {
    /// Every area, bottom-first (paint order — later areas draw over earlier
    /// ones), in the tier-aware order the store already maintains.
    areas: Vec<AreaPayload>,
}

const fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Front => "front",
        Layer::Auto => "auto",
        Layer::Back => "back",
    }
}

/// A rect as the `(x, y, width, height)` tuple the frontend receives.
pub(crate) const fn as_tuple(rect: Rect) -> (i32, i32, u32, u32) {
    (
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    )
}

/// What the page is told about one area.
///
/// A function of its own so that a test can ask what an area is sent as. The
/// first review of sticky areas (roadmap `1.47`) sent every area as `free`
/// from inside [`emit_areas`] and no test noticed.
fn payload_of(area: &Area, monitors: &[Rect], name: Option<&str>) -> AreaPayload {
    AreaPayload {
        id: area.id.get(),
        rect: as_tuple(area.bounds),
        close: as_tuple(interaction::close_control(area.bounds, monitors)),
        layer: layer_name(area.layer),
        kind: type_name(area.kind),
        ocr_behaviour: area.ocr_behaviour,
        sticky: area.sticky,
        watch: area.watch,
        held: area.held,
        watching: area.is_watching(),
        name: name.map(str::to_string),
        zoom: area.zoom.factor(),
        bar: interaction::grab_bar(area.bounds, monitors).map(as_tuple),
    }
}

/// Emits the current area set. Called on entering a visible state, on the
/// frontend's mount request, and by the placement hook after every change.
///
/// Since roadmap `1.47` the thread that follows windows also needs the page
/// told, each time a sticky area moves or pauses. It does not call this from
/// its own thread. It runs it on the main thread (`sticky::tell_the_page`),
/// because a set sent from another thread is queued behind the event loop and
/// can reach the page after a newer one the main thread sent directly.
pub(crate) fn emit_areas(app: &AppHandle) -> Result<(), String> {
    // Fetched once, before the store lock: the close control's position depends
    // on the monitors, because on a small area it sits *outside* the area and
    // has to pick a corner that is actually on a screen. The grab bar has the
    // same dependence for the same reason (it picks above or below).
    let monitors = monitor_rects();
    let areas = {
        let store = app.state::<Mutex<AreaStore>>();
        let store = lock(&store);
        store
            .iter()
            .map(|area| payload_of(area, &monitors, store.name(area.id)))
            .collect()
    };
    let sent = crate::watch::emit_redraw(app, AREAS_EVENT, AreasPayload { areas })
        .map_err(|e| format!("Could not emit overlay areas: {e}"));
    // The settings panel follows its area, and closes when it goes (1.60).
    crate::panel::refresh(app);
    sent
}

/// What a hit-test resolves to: the identity and the menu-relevant properties
/// of an area, detached from the store so no lock outlives the call.
#[derive(Clone, Copy)]
pub(crate) struct AreaSummary {
    pub id: AreaId,
    pub layer: Layer,
    pub input: Input,
    /// What the area is — the area menu shows Copy/Save only for `Default`
    /// areas (task 1.9's scope; a typed capture area is 1.9b's).
    pub kind: AreaType,
    /// How it shows what it read, for an OCR area's Behaviour rows (roadmap
    /// `1.45`).
    pub ocr_behaviour: OcrBehaviour,
    /// Whether the area follows a window (roadmap `1.47`), for the menu's
    /// tick.
    pub sticky: Sticky,
    /// What a watch area watches for (roadmap `1.58`), for its Watch rows.
    pub watch: Watch,
    /// Whether the user paused it (`ADR-0053`), for the Pause/Resume row.
    pub held: bool,
}

impl AreaSummary {
    fn of(area: &uptake_core::area::Area) -> Self {
        Self {
            id: area.id,
            layer: area.layer,
            input: area.input,
            kind: area.kind,
            ocr_behaviour: area.ocr_behaviour,
            sticky: area.sticky,
            watch: area.watch,
            held: area.held,
        }
    }
}

/// The topmost area containing `point`, whatever its input mode — the area a
/// placement gesture or a Placement menu acts on. `None` when the point is
/// over empty overlay.
///
/// [`AreaStore::hit_test_any`], not `hit_test`: a pass-through area is invisible
/// to a click in `Living` and must still be grabbable while editing the layout,
/// or it can never be moved or removed.
pub(crate) fn area_at(app: &AppHandle, point: Point) -> Option<AreaSummary> {
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard.hit_test_any(point).map(AreaSummary::of)
}

/// The topmost area that claims a `Living` mouse event at `point` (ADR-0016,
/// V-7). `None` means the event belongs to the user's apps: the point is over
/// empty overlay, or over the *body* of a pass-through area.
///
/// [`AreaStore::hit_test`], not `hit_test_any` — the difference *is* the input
/// model. Since [ADR-0024](../../../Projects/UP-TAKE/DECISIONS/ADR-0024-direct-manipulation-in-living.md)
/// §2 that difference is narrower than it was: a pass-through area no longer
/// misses every click regardless of stacking, it misses clicks on its **body**
/// and takes them on its **chrome**. A Filter pinned to `Front` still never
/// steals a click from the app underneath it, which is the property that
/// motivated the split.
pub(crate) fn interactive_area_at(app: &AppHandle, point: Point) -> Option<AreaSummary> {
    let monitors = monitor_rects();
    let bodies = LivingBodies::now();
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard
        .hit_test_with(point, &monitors, |area| bodies.take_input(area))
        .map(AreaSummary::of)
}

/// What Living needs to know, beyond each area's own fields, to decide whether
/// a press on an area's **body** is the area's (`ADR-0047`): which OCR areas
/// hold text. Whether an area reads in place is its own since roadmap `1.45`.
///
/// **Taken before the area store is locked**, and that is why it is a value
/// rather than a closure that asks `ocr` as it goes: asking under the store
/// lock would hold it and the OCR lock together. Nothing holds both today, and
/// a lock order nobody has to reason about is the one worth keeping. The cost
/// is that the answer can be one press old: words land from the poll thread,
/// so a reading that finishes between this snapshot and the store lock is seen
/// on the next press, not this one.
///
/// One constructor and one rule, shared by every Living question below, so the
/// press, the menu, the chord and the hover cannot come to disagree about which
/// bodies are the user's apps'.
pub(crate) struct LivingBodies {
    /// The areas whose latest reading found characters.
    with_text: BTreeSet<u64>,
}

impl LivingBodies {
    /// The OCR engine's current answers.
    pub(crate) fn now() -> Self {
        Self {
            with_text: crate::ocr::areas_with_text(),
        }
    }

    /// Whether `area`'s body takes a press in Living: [`Area::body_takes_input`]
    /// with this snapshot's answer for it.
    pub(crate) fn take_input(&self, area: &Area) -> bool {
        area.body_takes_input(self.with_text.contains(&area.id.get()))
    }
}

/// Applies `notches` of scroll to an area's magnification (§3.4) and starts
/// whatever capture that implies.
///
/// Returns whether the zoom moved. A scroll that saturates at the floor or the
/// ceiling returns `false` and is still the area's to swallow. The caller
/// decides that on [`AreaType::supports_zoom`], before calling here, because
/// *"was this scroll ours"* and *"did anything change"* are different questions
/// and only the first one may pass an event through to the user's application.
///
/// # The three outcomes
///
/// Natural size clears the pin, so the area shows the live screen underneath;
/// any other zoom requests a capture of the sub-rectangle that fills it. The
/// third outcome is *nothing changed*, which must not request a capture: a user
/// holding a scroll at the ceiling would otherwise re-capture at full rate
/// forever, which is a live area in all but name and precisely the cost §3.2
/// says a passive area does not pay.
pub(crate) fn zoom_area(app: &AppHandle, id: AreaId, notches: i32) -> bool {
    // **The area AFTER the zoom moved, not the zoom on its own.** Roadmap 1.29
    // made *"what capture does this area hold?"* a question about the type as
    // well as the factor, and `Area::retake` is where both are answered
    // together -- so this reads the area back rather than reconstructing the
    // question from a field.
    let retake = {
        let store = app.state::<Mutex<AreaStore>>();
        let mut guard = lock(&store);
        let before = guard.get(id).map(|area| area.zoom);
        let after = guard.zoom_by(id, notches);
        // `zoom_by` answers `None` for an unknown id and for a type that does
        // not zoom; either way there is nothing to capture.
        let (Some(after), Some(before)) = (after, before) else {
            return false;
        };
        if after == before {
            return false;
        }
        let Some(area) = guard.get(id) else {
            return false;
        };
        area.retake()
    };
    // Here `retake` and the old `!zoom.is_natural()` are equivalent, because
    // only `Default` reaches this function and `Default` never sharpens. It is
    // derived anyway: the site where the two STOPPED being equivalent
    // (`refresh_magnification`) is the one that would have failed silently, and
    // a rule with two implementations is how that happens.
    match retake {
        None => crate::output::clear_magnification(app, id),
        Some(retake) => crate::output::magnify_into_area(app, id, retake),
    }
    // The badge is on the area payload, so the area set has to go out again for
    // the new factor to be visible.
    if let Err(error) = emit_areas(app) {
        crate::diagnostics::trouble("overlay: zoomed but could not emit the areas", &error);
    }
    true
}

/// Re-takes the capture an area is already showing, because what it is a
/// picture *of* has moved.
///
/// An area holding a re-taken still holds a still of the screen inside its own
/// bounds. Move or resize it and that still is now a picture of somewhere else,
/// with no cue that it is stale: the area goes on displaying the old content,
/// pin-sharp, wherever the user drops it. Called at the end of a move or a
/// resize rather than during one: a capture per mouse-move event is the F-33
/// budget many times over, and the intermediate frames are not what the user is
/// looking at.
///
/// A no-op for an area that holds no capture, which since roadmap 1.29 is
/// **not** the same set as "an area at natural size".
///
/// # 🔴 The line this function turns on, and why it is `Area::retake`
///
/// This asked `!area.zoom.is_natural()` until 1.29, and that predicate is now
/// **false for `Upscale`**, the type whose entire content is a re-taken still.
/// Left as it was, an `Upscale` area moved or resized by the user would keep
/// rendering a sharpened photograph of where it used to be, and a converted one
/// would never take its first capture at all: `convert_area` reaches this
/// function for exactly that, and its own comment promises the call *"is
/// correct for every type without knowing which ones are magnified"*. That
/// promise is only kept because the question moved into
/// [`uptake_core::area::Area::retake`] with it.
///
/// The name is now narrower than the function, the way `clear_magnification`'s
/// already is. Recorded rather than renamed: a rename reaches three modules and
/// this branch is a behaviour change, not a naming one.
pub(crate) fn refresh_magnification(app: &AppHandle, id: AreaId) {
    let target = {
        let store = app.state::<Mutex<AreaStore>>();
        let guard = lock(&store);
        guard.get(id).and_then(|area| area.retake())
    };
    if let Some(retake) = target {
        crate::output::magnify_into_area(app, id, retake);
    }
}

/// Raises an area to the top of its tier — §3.2a's "the area you last touched
/// is on top", applied to a `Living` click (ADR-0016). Returns whether the id
/// resolved.
pub(crate) fn raise_area(app: &AppHandle, id: AreaId) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store).bring_to_front(id)
}

/// Sets whether an area takes input or lets it fall through (V-7).
pub(crate) fn set_area_input(app: &AppHandle, id: AreaId, input: Input) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store).set_input(id, input)
}

/// Sets how one OCR area shows what it read, from its own menu (roadmap `1.45`,
/// `ADR-0046` decision 9). Returns whether it changed, the caller's cue to
/// re-emit.
///
/// **A switch to In place reads the area again.** A Rendered area is not re-read
/// when it moves, so its characters describe wherever it was last read, and
/// drawing or selecting them in place would mark pixels it no longer covers
/// (review of `#115`, round 7, when this was the settings window's job for every
/// area at once). **A switch to Rendered drops the selection**, because a
/// Rendered area draws no band, and a selection nobody can see would still take
/// `Ctrl+C` in Living.
pub(crate) fn set_area_ocr_behaviour(app: &AppHandle, id: AreaId, behaviour: OcrBehaviour) -> bool {
    let changed = {
        let store = app.state::<Mutex<AreaStore>>();
        lock(&store).set_ocr_behaviour(id, behaviour)
    };
    if !changed {
        return false;
    }
    match behaviour {
        OcrBehaviour::InPlace => placement::reread_in_place_ocr(app, id),
        OcrBehaviour::Rendered => {
            if crate::ocr::clear_selection(id) {
                emit_ocr_selection(app, id, None);
            }
        }
    }
    true
}

/// Sets what a watch area tells the user about (roadmap `1.58`) and wakes the
/// watcher, which reads the new choice on its next look. Returns whether it
/// changed.
pub(crate) fn set_area_watch(app: &AppHandle, id: AreaId, watch: Watch) -> bool {
    let changed = {
        let store = app.state::<Mutex<AreaStore>>();
        lock(&store).set_watch(id, watch)
    };
    if changed {
        crate::watch::note_watch_chosen(id);
        crate::watch::wake(app);
    }
    changed
}

/// Changes how a watch area reads and reports (roadmap `1.65`) and wakes the
/// watcher, which reads the new tuning on its next look. Returns whether it
/// changed. `change` is given the tuning as it is now, under the store's
/// lock, so what it leaves alone stays as the user has it: a colour read in
/// the background wrote back all of an older one, and could switch the
/// notifications on again (review of `#224`, round 8).
pub(crate) fn update_area_tuning(
    app: &AppHandle,
    id: AreaId,
    change: impl FnOnce(&mut uptake_core::watch::Tuning),
) -> bool {
    let changed = change_tuning(&app.state::<Mutex<AreaStore>>(), id, change, |area| {
        // Noted for the watcher only when a card was still waiting, which
        // nobody saw: one a page had drawn counts toward Once (review of
        // `#224`, round 15).
        if crate::notice::withdraw(app, area) {
            crate::watch::note_cards_withdrawn(id);
        }
    });
    if changed {
        crate::watch::wake(app);
    }
    changed
}

/// [`update_area_tuning`] without the app: `withdraw` takes the cards of an
/// area whose notifications were just switched off. Not at any other change
/// while they are off: that one could take a card raised after they were on
/// again (review of `#224`, round 9).
pub(crate) fn change_tuning(
    store: &Mutex<AreaStore>,
    id: AreaId,
    change: impl FnOnce(&mut uptake_core::watch::Tuning),
    withdraw: impl FnOnce(u64),
) -> bool {
    let (changed, switched_off) = {
        let mut store = lock(store);
        let Some(mut tuning) = store.get(id).map(|area| area.tuning) else {
            return false;
        };
        let were_on = tuning.notifications;
        change(&mut tuning);
        let switched_off = were_on && !tuning.notifications;
        (store.set_tuning(id, tuning), switched_off)
    };
    if changed && switched_off {
        // After the store has the choice: a card is queued under the store's
        // lock (`watch::with_card`), so none can follow this.
        withdraw(id.get());
    }
    changed
}

/// Pauses (`true`) or resumes (`false`) an area's ongoing work (`ADR-0053`)
/// and wakes the watcher, which sleeps while every watch area is paused.
/// Returns whether it changed; `false` for a type with nothing to pause.
pub(crate) fn set_area_held(app: &AppHandle, id: AreaId, held: bool) -> bool {
    let changed = {
        let store = app.state::<Mutex<AreaStore>>();
        lock(&store).set_held(id, held)
    };
    if changed {
        crate::watch::wake(app);
    }
    changed
}

/// Whether `id` is an OCR area whose text can be selected, copied or read
/// again (`Area::text_is_live`): it reads in place and it is in sight. `false`
/// for an area that is gone.
///
/// The name is older than the second half. A sticky area whose window is
/// minimised or closed still reads in place and answers `false` here, so that
/// no gesture on text reaches an area that is hidden while the user works:
/// every caller is such a gesture, or the re-read after a move.
pub(crate) fn area_reads_in_place(app: &AppHandle, id: AreaId) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store).get(id).is_some_and(|area| area.text_is_live())
}

/// Whether `id` waits out of sight (`Area::waits_out_of_sight`). `false` for
/// an area that is gone.
pub(crate) fn area_waits_out_of_sight(app: &AppHandle, id: AreaId) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store)
        .get(id)
        .is_some_and(|area| area.waits_out_of_sight())
}

/// Converts an area to another type from its own menu (roadmap task 1.27),
/// dropping any pinned pixels the new type cannot mean.
///
/// Returns whether the area set changed, which is the caller's cue to re-emit.
/// Converting an area to the type it already has is a real request that changes
/// nothing, so it answers `false` rather than redrawing.
///
/// # Why the store cannot do the whole job
///
/// [`AreaStore::set_kind`] owns the model and answers with a
/// [`uptake_core::area::Conversion`]; the pixels are here. Two of them, in fact:
/// the pinned bitmap in [`crate::captures`] and any magnify capture still in
/// flight, which is why this goes through [`crate::output::clear_magnification`]
/// rather than forgetting the bitmap alone. `overlay::dismiss_area` learned that
/// distinction from an independent review, and the failure is the same one here:
/// a worker landing after the conversion would `insert` pixels for an area that
/// no longer displays them.
///
/// **`clear_magnification` rather than `cancel_magnification`, and the
/// difference is the whole point of the row.** Dismissal has no frontend left to
/// tell. A conversion does, and an area that goes on rendering its old pin under
/// a badge nothing can clear is precisely the stranded state 1.27 exists to
/// prevent.
pub(crate) fn convert_area(app: &AppHandle, id: AreaId, kind: AreaType) -> bool {
    // Scoped so the store lock is released before the capture calls below, which
    // take `MAGNIFY` and then the capture store.
    // Read before the store lock, so the two locks are never held together.
    let default_behaviour = crate::settings::current().ocr_behaviour;
    let outcome = {
        let store = app.state::<Mutex<AreaStore>>();
        let mut guard = lock(&store);
        let conversion = guard.set_kind(id, kind);
        // An area converted to OCR is a new OCR area, so it starts with the
        // user's default (roadmap 1.45), before the reading below begins.
        if kind == AreaType::Ocr && conversion.is_some_and(|conversion| conversion.changed) {
            guard.set_ocr_behaviour(id, default_behaviour);
        }
        let bounds = guard.get(id).map(|area| area.bounds);
        conversion.zip(bounds)
    };
    let Some((conversion, bounds)) = outcome else {
        return false;
    };
    // Becoming a watch area starts it watching, the same as making one
    // (`ADR-0053` decision 1), so the watcher is woken for the same reason
    // `create_area` wakes it.
    if conversion.changed && kind.keeps_working() {
        crate::watch::wake(app);
    }
    if conversion.discard_capture {
        crate::output::clear_magnification(app, id);
    }
    // **A conversion INTO a capturing type has to take that capture**, and the
    // order matters: the discard above reaches `captures::forget`, which removes
    // the area's entry from `CaptureStore` synchronously, while this capture
    // inserts from a spawned thread. Doing these the other way round would let
    // the discard erase the pin the capture had just stored.
    //
    // **The generation is NOT what makes this ordering necessary**, and the two
    // are worth keeping apart: `output::capture_into_area` never reads or writes
    // `MAGNIFY`, so a generation bump cannot touch it. The magnify generation is
    // what orders the line further down. Corrected 2026-08-21; the previous
    // wording gave one mechanism for both and it was the right one for only one.
    //
    // ADR-0018 §6 says every type must answer "and then what?", and roadmap 1.27
    // reserved this exact question: *"a conversion to `Screenshot` has to decide
    // whether it captures"*. This function shipped answering the other three axes
    // and silently defaulting that one to *no*, which the independent review of
    // `#55` caught. A `Screenshot` holding no pinned still renders the live
    // screen, is indistinguishable from a `Default` area, and hands `Copy` and
    // `Save image` a live grab taken at click time, which is the pre-1.17(a)
    // behaviour `output::export_source` exists to have fixed. The menu row says
    // "Screenshot"; this is what makes the row true.
    //
    // [`placement::captures_on_create`] rather than a second match, for the reason
    // that function's own doc gives: two hand-maintained copies of *does this type
    // capture?* agree today and drift the moment a type is added.
    if conversion.changed && placement::captures_on_create(kind) {
        crate::output::capture_into_area(app, id, bounds);
    }
    // **AND A CONVERSION INTO AN OCR AREA HAS TO RUN THE RECOGNITION**, which is
    // the paragraph above applied to roadmap 1.26's type. The menu row says
    // "Type: OCR"; an OCR area that never recognises anything is a rectangle
    // showing the live screen, indistinguishable from `Default`, and it is the
    // same defect a `Screenshot` holding no pinned still was.
    //
    // `placement::recognises_on_create` rather than `kind == AreaType::Ocr`,
    // for the reason the capture above uses a predicate: one statement of *does
    // this type recognise?*, reached by both of its callers.
    if conversion.changed && placement::recognises_on_create(kind) {
        crate::ocr::recognise_into_area(app, id, bounds);
    } else if conversion.changed {
        // A conversion AWAY from OCR takes its words with it (roadmap 1.41):
        // otherwise a press on where a word was would still select, and
        // `Ctrl+C` would still copy text the area no longer shows (review of
        // `#115`, round 1). Harmless for an area that never was OCR.
        crate::ocr::forget_words(id);
    }
    // **AND A CONVERSION INTO A BORN-MAGNIFIED TYPE HAS TO TAKE ITS FIRST
    // MAGNIFIED CAPTURE**, which is the same argument one paragraph up wearing
    // different clothes: an `Upscale` area showing nothing is a rectangle
    // showing the live screen, indistinguishable from `Default`, and the menu
    // row says "Upscale".
    //
    // `refresh_magnification` rather than a second `magnify_into_area` call,
    // because it already asks the area for its own source rectangle and no-ops
    // at natural size -- so this line is correct for every type without
    // knowing which ones are magnified, and stays correct when a ninth is.
    // Ordered AFTER the discard above, and THIS is the line the generation
    // orders: `clear_magnification` reaches `Magnify::cancel`, which bumps
    // `next_generation` and stamps it as `id`'s current one. A request issued
    // before that is superseded, and `magnify_once` drops it at `is_current` --
    // so magnifying first would do the work and throw the result away.
    //
    // Not the same mechanism as the capture's ordering one paragraph up, which
    // turns on `captures::forget` instead. Two orderings, two reasons, both
    // "after the discard"; they were given one shared reason until 2026-08-21
    // and it was the wrong one for the capture. See UP-TAKE `I-286` for what
    // neither of these lines is observed by.
    if conversion.changed {
        refresh_magnification(app, id);
    }
    conversion.changed
}

/// Every area's id and bounds, topmost first.
///
/// For hit tests that are not the area's own interaction surface: an in-place
/// OCR selection's handles hang below their words and can lie on the resize
/// band or outside the area altogether (review of `#115`, round 5).
pub(crate) fn areas_top_down(app: &AppHandle) -> Vec<(AreaId, Rect)> {
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard
        .iter_top_down()
        .map(|area| (area.id, area.bounds))
        .collect()
}

/// The topmost area whose *interaction surface* contains `point`, and which
/// part of it was grabbed.
///
/// Distinct from [`area_at`] because that surface is no longer the area's own
/// rectangle: a small area's close control sits outside its bounds, so a point
/// that grabs a control need not be a point inside anything. Asking
/// `interaction::handle_at` per area, top-down, is what keeps "what is drawn"
/// and "what responds" the same set of rectangles.
pub(crate) fn area_handle_at(
    app: &AppHandle,
    point: Point,
) -> Option<(AreaId, Rect, interaction::Handle)> {
    let monitors = monitor_rects();
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard.iter_top_down().find_map(|area| {
        interaction::handle_at(area.bounds, point, &monitors)
            .map(|handle| (area.id, area.bounds, handle))
    })
}

/// The topmost **interactive** area whose interaction surface contains `point`.
///
/// The `Living` counterpart of [`area_handle_at`], and it draws the same
/// distinction [`AreaStore::hit_test`] and `hit_test_any` already do: in
/// `Placement` the user is editing the workspace, so every area is grabbable
/// whatever its [`Input`]; in `Living` a pass-through area's *body* belongs to
/// the app underneath.
///
/// # Task 1.17(b): chrome is grabbable, the body is not
///
/// This used to filter pass-through areas out entirely, which is what made them
/// **ungrabbable in `Living`** — a `Filter` or `Record` area (pass-through by
/// default) could only be touched by re-entering `Placement`, and flipping any
/// area to pass-through stranded it there. [ADR-0024](../../../Projects/UP-TAKE/DECISIONS/ADR-0024-direct-manipulation-in-living.md)
/// §2 redefines the property: the body passes clicks through, the chrome does
/// not.
///
/// The resolution deliberately mirrors [`AreaStore::hit_test`] rather than
/// re-deriving it — same rule, expressed once per side of the IPC boundary,
/// because two copies of "what takes input" drifting apart is how a click gets
/// swallowed by an area that would not have handled it.
///
/// **A pass-through area is not moved through *this* function**, and both of the
/// routes that do move one have since landed. Its chrome here is the resize band
/// and the close control; `Handle::Body` is the move grab, and the body is
/// precisely what passes through. 1.17(b2) added the hover-revealed bar, which
/// arrives here as [`Handle::Bar`] like any other chrome; 1.17(c) added the
/// `Win+Shift` chord, which does **not** come through here at all. See
/// [`chord_movable_area_at`], which the caller tries only after this one has
/// declined.
pub(crate) fn interactive_area_handle_at(
    app: &AppHandle,
    point: Point,
) -> Option<(AreaId, Rect, interaction::Handle)> {
    let monitors = monitor_rects();
    let bodies = LivingBodies::now();
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard
        .grab_test_with(point, &monitors, |area| bodies.take_input(area))
        .map(|(area, handle)| (area.id, area.bounds, handle))
}

/// The area a `Win+Shift`+left-drag grabs in `Living`, and the handle it grabs by.
///
/// **The PRESS path only.** The hover path resolves the same question inside
/// [`living_pointer_at`], under the lock it already holds; see
/// [`LivingPointer::chord`] for why a second resolver here was wrong. The two
/// still agree because both ask [`AreaStore::chord_move_test`], which is the one
/// place the rule lives.
///
/// The fallback to [`interactive_area_handle_at`], and the caller tries that one
/// **first**. Chrome grabs without the chord, so a chord press that lands on a
/// resize band still resizes and one on the close control still closes: the chord
/// adds the body, it does not reinterpret the chrome. ADR-0028 keeps both routes
/// on purpose, the bar being the visible route and the chord the fast one, so
/// neither is allowed to shadow the other.
///
/// # The handle is `Body`, and that is a decision rather than a shortcut
///
/// The chord grants exactly one thing: a body grab on an area whose body would
/// otherwise pass the click through. [`Handle::Body`] already *means* that grab,
/// and `living_lbutton_down` already turns it into a move. A third `Handle`
/// variant would have to be threaded through the cursor-shape mapping and the
/// hover chrome, and would then describe the same gesture a second time. The
/// three-way hand-maintained mapping the review of 1.17(b) had to derive is the
/// record of what that costs. ADR-0024 section 3 calls the chord a way to move an
/// area "from anywhere in its body", which is a claim about which *surface*
/// answers, not about which gesture runs.
///
/// # No `monitor_rects()`
///
/// Unlike every other resolver here this one needs no monitor list, because
/// [`AreaStore::chord_move_test`] tests bounds containment and never chrome. That
/// is worth stating because it looks like an omission: it is the reason this is
/// cheap enough to sit on the press path behind a modifier check.
pub(crate) fn chord_movable_area_at(
    app: &AppHandle,
    point: Point,
) -> Option<(AreaId, Rect, interaction::Handle)> {
    let bodies = LivingBodies::now();
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard
        .chord_move_test_with(point, |area| bodies.take_input(area))
        .map(|area| (area.id, area.bounds, interaction::Handle::Body))
}

/// What the pointer is doing in `Living`: what it would grab, and what it is over.
///
/// # Why both answers come from one call
///
/// They are two different questions ([`AreaStore::grab_test`] and
/// [`AreaStore::hover_test`]) and the poll asks them on the same tick, so asking
/// them separately took the store lock twice and read `monitor_rects` twice on
/// the poll path this module keeps deliberately short. Worse, two locks are two
/// snapshots: an area created or dismissed between them could be reported hovered
/// on a tick that said nothing was grabbed. One lock, one answer, no window.
///
/// ⛔ **This paragraph said "the 221 Hz path" and that rate was wrong for this
/// function.** `poll_loop` paces at 4 ms only while `DRAGGING`; this is called
/// solely from `pump_hover`, gated on `!menu_open && !gesture_live`, so it runs
/// **before** any gesture exists, at the 16 ms rate, about **60 Hz**.
/// `precapture.rs` already states the correct doctrine -- *"the poll ticks at
/// 60 Hz idle and 221 Hz mid-gesture"* -- so this was an outlier rather than an
/// ambiguity. Corrected 2026-08-27 by round 2 of `PR #74`'s review, **which found
/// it two lines above a field that same pull request had just added, in a commit
/// whose message claimed the false-rate claims were "both gone".**
///
/// ⚠️ **THAT ENUMERATION WAS SHORT AND THIS ONE MAY BE TOO.** `grep -rn "221 Hz"`
/// over `src-tauri/` and `crates/` returns ten sites. This change corrects the
/// one the review named and audits none of the others; `placement.rs:2021`
/// ("every hover transition, at 221 Hz") looks like the same error and is
/// **deliberately left alone rather than swept**, because a sweep by the author
/// who just got the count wrong is `UT-F-76`'s exact shape. Tracked as a backlog
/// row instead.
pub(crate) struct LivingPointer {
    /// The area a press would act on, and where. `None` means the click belongs
    /// to whatever is behind the overlay.
    pub grabbed: Option<(AreaId, Rect, interaction::Handle)>,
    /// The area whose chrome should be drawn.
    pub hovered: Option<AreaId>,
    /// Whether `hovered` came from containment rather than from `grabbed`.
    ///
    /// **The frontend needs this and cannot derive it**, which is the whole
    /// reason it is on the wire. A hovered id means two things there: draw the
    /// close control, and light the area up to show what a press would grab. The
    /// second is a promise a pass-through body does not keep, so a Filter area the
    /// cursor merely sits inside must get the control without the highlight.
    /// Sending the id alone lit every large Filter area permanently, caught by the
    /// independent review of `#56` before it reached anyone.
    pub chrome_only: bool,
    /// What the `Win+Shift` chord would grab here, if it is being held.
    ///
    /// Resolved **inside this call, under the same lock**, rather than by a
    /// second resolver at the call site. The review of `PR #74` found all three
    /// reasons that matters, and none of them is style:
    ///
    /// 1. A separate resolver took **a second `AreaStore` lock on the same tick**,
    ///    which is the exact cost this struct's own header says it exists to
    ///    avoid, and reintroduces the two-snapshot window it names.
    /// 2. The call site's guards did not reach it. `grabbed` is forced `None`
    ///    while a Living menu is open, so a fallback keyed on `grabbed.is_none()`
    ///    fired *because* of the menu guard rather than being stopped by it.
    /// 3. One resolution means one answer. Two meant the cursor could promise a
    ///    grab the press path would not perform.
    pub chord: Option<(AreaId, Rect, interaction::Handle)>,
}

/// Resolves [`LivingPointer`] for `point`.
///
/// `chord_held` is passed in rather than read here because the modifier is
/// `placement.rs`'s to know about; this module answers questions about areas.
/// It is only consulted when nothing was grabbable, so the chord costs a lookup
/// exactly when it could change the answer.
pub(crate) fn living_pointer_at(app: &AppHandle, point: Point, chord_held: bool) -> LivingPointer {
    let monitors = monitor_rects();
    let bodies = LivingBodies::now();
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    let body = |area: &Area| bodies.take_input(area);
    if let Some((area, handle)) = guard.grab_test_with(point, &monitors, body) {
        return LivingPointer {
            grabbed: Some((area.id, area.bounds, handle)),
            hovered: Some(area.id),
            chrome_only: false,
            chord: None,
        };
    }
    // Same lock, same snapshot. `Handle::Body` because that is the grab the chord
    // grants and `living_lbutton_down` already turns it into a move.
    let chord = chord_held
        .then(|| guard.chord_move_test_with(point, body))
        .flatten()
        .map(|area| (area.id, area.bounds, interaction::Handle::Body));
    LivingPointer {
        grabbed: None,
        hovered: guard.hover_test(point, &monitors).map(|area| area.id),
        chrome_only: true,
        chord,
    }
}

/// The close control's rectangle for an area, against the current monitors.
pub(crate) fn close_control_of(bounds: Rect) -> Rect {
    interaction::close_control(bounds, &monitor_rects())
}

/// Commits a move or resize: the new bounds, plus a raise — manipulating an area
/// is exactly the §3.2a interaction that puts it on top of its tier.
///
/// A rejected `set_bounds` (unknown id, or an empty rectangle) leaves the area
/// untouched and skips the raise; there is nothing to raise if the gesture did
/// not apply.
pub(crate) fn move_area(app: &AppHandle, id: AreaId, bounds: Rect) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    let mut guard = lock(&store);
    guard.set_bounds(id, bounds) && guard.bring_to_front(id)
}

/// The event that asks the page to show the name field over an area.
const RENAME_EVENT: &str = "overlay://rename";

/// The payload of [`RENAME_EVENT`]: which area, and its name now.
#[derive(Serialize, Clone)]
pub struct RenamePayload {
    /// The area's id, for the page to place the field over it.
    pub id: u64,
    /// Its name now, to edit, or empty.
    pub name: String,
}

/// The area whose name the page is editing. Kept here so the page sends only
/// the text: it cannot name an area the menu did not ask it to.
static RENAMING: Mutex<Option<AreaId>> = Mutex::new(None);

/// Starts naming area `id` from its menu (the founder, 2026-11-03): the page
/// shows a field over it. Naming needs the keyboard, which the overlay has
/// while the user places areas, so it enters placing first if it is not there.
pub(crate) fn start_rename(app: &AppHandle, id: AreaId) {
    let name = {
        let store = app.state::<Mutex<AreaStore>>();
        let store = lock(&store);
        if store.get(id).is_none() {
            return;
        }
        store.name(id).unwrap_or_default().to_string()
    };
    *lock(&RENAMING) = Some(id);
    if !placement::is_placing() {
        summon(app);
    }
    if let Err(error) =
        crate::watch::emit_redraw(app, RENAME_EVENT, RenamePayload { id: id.get(), name })
    {
        crate::diagnostics::trouble("overlay: could not open the name field", &error);
    }
}

/// IPC surface: the page's name field was confirmed. Names the area the menu
/// asked about, or clears its name when `name` is blank; `cancel` closes the
/// field and changes nothing. Either way the field is done.
#[tauri::command]
pub fn overlay_rename_area(app: AppHandle, name: String, cancel: bool) -> Result<(), String> {
    let Some(id) = lock(&RENAMING).take() else {
        return Ok(());
    };
    if cancel {
        return Ok(());
    }
    let changed = {
        let store = app.state::<Mutex<AreaStore>>();
        lock(&store).set_name(id, &name)
    };
    if changed {
        emit_areas(&app)?;
    }
    Ok(())
}

/// Removes an area. Returns whether one was removed.
pub(crate) fn dismiss_area(app: &AppHandle, id: AreaId) -> bool {
    let removed = {
        let store = app.state::<Mutex<AreaStore>>();
        lock(&store).remove(id).is_some()
    };
    if removed {
        // The pinned capture goes with the area that displayed it — see
        // `captures`'s Lifetime note; a map that only grows is a leak the
        // 8-hour soak (M-20) would find and nothing else would.
        //
        // **`cancel_magnification` rather than `captures::forget`, and the
        // difference is a leak an independent review found.** `forget` alone
        // removes the pixels and leaves any magnify capture still in flight,
        // which then `insert`s for an id nothing will ever `remove` again, so
        // the bitmap and the PNG stay resident for the process lifetime, and it
        // is reachable by closing an area within ~300 ms of scrolling it. That
        // is precisely the growing map this comment names.
        crate::output::cancel_magnification(app, id);
        // The OCR bookkeeping goes the same way, and it is a smaller promise
        // than the line above: there is no cancellation, so a frame already in
        // the engine still runs to completion. What this drops is this module
        // holding a name for an area that is gone. `ocr::pump` asks whether the
        // area still exists before announcing anything, so the result itself is
        // discarded there rather than drawn on a dismissed rectangle.
        crate::ocr::forget(id);
        crate::sticky::forget(id);
        collapse_living_if_empty(app);
    }
    removed
}

/// Collapses `Living` to `Hidden` when the last area is dismissed there.
///
/// `overlay_state::next` collapses Living-without-areas on every *event*, but a
/// dismissal is not an event through the state machine — and the Living menu's
/// Dismiss row (ADR-0016) made "the last area disappears while Living" an
/// ordinary path rather than a keyboard corner case (`Delete` right after a
/// transition was the only way before). Without this, the overlay would sit in
/// a state the state machine says cannot exist: visible to the OS but showing
/// nothing, click-through everywhere, hook installed and poll running —
/// indistinguishable from hidden except in cost.
///
/// Lock order is state → store (via [`has_areas`]), the same order [`drive`]
/// uses; nothing takes them the other way around.
fn collapse_living_if_empty(app: &AppHandle) {
    let target = {
        let cell = app.state::<Mutex<OverlayState>>();
        let mut guard = lock(&cell);
        if *guard != OverlayState::Living || has_areas(app) {
            return;
        }
        *guard = OverlayState::Hidden;
        OverlayState::Hidden
    };
    if let Err(error) = apply(app, target) {
        crate::diagnostics::trouble(
            "overlay: could not apply state",
            &format_args!("{target:?}: {error}"),
        );
    }
    // A transition like any other as far as the first-run tour is concerned,
    // and it does not pass through `drive`, so it tells the tour itself.
    crate::first_run::on_state(app, target);
}

/// Pins an area to a stacking tier (ADR-0013).
pub(crate) fn set_area_layer(app: &AppHandle, id: AreaId, layer: Layer) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store).set_layer(id, layer)
}

/// An area's current bounds, for the output pipeline (task 1.9) to capture.
///
/// Read fresh at the moment Copy/Save is activated rather than carried from
/// the menu's own opening: the menu can stay open across pump ticks, and a
/// capture should target where the area is *now*, not where it was when the
/// menu was drawn. Since roadmap `1.47` that is a real case and not only
/// discipline: a sticky area moves with its window while its menu is open.
/// (This said "it cannot move while a menu is open today" until then.) It is
/// the same "read state at the point of action" rule [`overlay_dismiss_focused`]
/// already follows.
pub(crate) fn area_bounds(app: &AppHandle, id: AreaId) -> Option<Rect> {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store).get(id).map(|area| area.bounds)
}

/// Whether `id`'s body takes a press in Living, by `bodies`' rule. `false` for
/// an area that is gone.
pub(crate) fn area_takes_input(app: &AppHandle, id: AreaId, bodies: &LivingBodies) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    lock(&store)
        .get(id)
        .is_some_and(|area| bodies.take_input(area))
}

/// Hook route for `Ctrl+C` in Living (roadmap `1.46`, `ADR-0047` decision 5):
/// copies the OCR selection that is showing, and nothing else.
///
/// **Never everything an area read**, which is what Placement's `Ctrl+C` does
/// over an area with no selection (`overlay_ocr_copy_focused`). In Living the
/// key is taken from the user's own app only because a selection is showing; if
/// it has gone by the time this runs, the honest outcome is no copy, not a
/// different one. The topmost area with a selection wins when several have one,
/// which only a selection left over from Placement can produce: a press in
/// Living clears every selection it is away from.
pub(crate) fn ocr_copy_selection(app: &AppHandle) {
    let found = areas_top_down(app).into_iter().find_map(|(id, _)| {
        if !placement::reads_in_place(app, id) {
            return None;
        }
        crate::ocr::selected_text(id).map(|text| (id, text))
    });
    let Some((id, text)) = found else {
        return;
    };
    let started = std::time::Instant::now();
    let app = app.clone();
    std::thread::spawn(move || {
        crate::output::copy_text_to_clipboard(&app, id, &text, started);
    });
}

/// The monitor rectangles, cached.
///
/// Enumerating monitors is a Win32 round trip that allocates, and the placement
/// poll needs this list on **every tick** to snap and contain a dragged area —
/// 60 times a second, for a list that changes only when the user replugs a
/// display. So it is refreshed where the display configuration is already being
/// read ([`show`] and [`sync_bounds`], the two paths a display change reaches)
/// rather than polled.
/// **Holds whole [`Monitor`]s rather than bare rectangles**, so the change
/// detection below is as sharp as this source allows — see
/// [`refresh_monitor_cache`]. Bounds alone missed a scale-factor change at
/// identical bounds, which is a real reconfiguration.
static MONITOR_CACHE: Mutex<Vec<Monitor>> = Mutex::new(Vec::new());

/// Refreshes [`MONITOR_CACHE`] from the window's current monitor list, and
/// reports whether the list actually changed.
///
/// The return value exists for [`sync_bounds`]'s warm-session resync. Every
/// `apply_bounds` raises `Moved`/`Resized`, which route back here, so a real
/// display change produces a convergence pass behind it where nothing differs.
/// Acting on the change rather than on the event keeps the resync to one per
/// change (PR #28 review, finding B).
///
/// # What the gate saves, and what it cannot see — corrected 2026-07-31
///
/// **It saves an enumeration, not a rebuild.** The first version of this said a
/// rebuild "is not free — it blocks on each pump's handshake", which is true of
/// a rebuild and not of what this suppresses: on a no-op pass
/// [`warm::start`](uptake_capture::warm::start) *short-circuits* on its own
/// `covers` check and rebuilds nothing. What the gate removes from the
/// event-loop thread is one monitor enumeration and a `covers` walk per
/// convergence pass. Worth having on this thread; smaller than it read.
///
/// **And it is deliberately coarser than the thing it gates.** `covers` keys on
/// the Win32 **`HMONITOR` and bounds**; this keys on what Tauri reports, which
/// carries no handle. So a display **replaced at identical bounds and scale** —
/// a new `HMONITOR`, everything else equal — looks unchanged here and the
/// resync does not run. That is a gap this source cannot close, so it is stated
/// rather than papered over. It is bounded twice: `apply` calls
/// `sync_warm_sessions` unconditionally on the next state transition, and the
/// dead handle's pump exits and clears its retained frame, so the outcome is a
/// monitor stuck on the cold path until then — never one monitor's pixels
/// served as another's.
fn refresh_monitor_cache(window: &WebviewWindow) -> bool {
    let Ok(fresh) = monitors(window) else {
        // The list could not be read, so nothing is known to have changed and
        // the cache keeps what it had. Reporting `true` here would rebuild the
        // warm sessions on a failure to observe, which is the opposite of what
        // an unreadable list justifies.
        return false;
    };
    let mut cached = lock(&MONITOR_CACHE);
    if *cached == fresh {
        return false;
    }
    *cached = fresh;
    true
}

/// Perturbs one cached monitor's **scale factor, leaving its bounds alone**, so
/// the next [`refresh_monitor_cache`] sees a scale-only reconfiguration.
///
/// # Why this exists, and what it is honestly worth
///
/// `6e25555` widened [`MONITOR_CACHE`] from bare rectangles to whole
/// [`Monitor`]s precisely so a **scale change at identical bounds** would drive
/// the warm-session resync. Nothing verifies that. The owed rig check asked the
/// operator to change a monitor's DPI *while PLACEMENT is visible*, and
/// `UT-F-50` records that this **cannot be performed by any operator**:
/// entering PLACEMENT installs the global mouse hook and takes focus, so no
/// Windows display UI is reachable while the state under test is active. The
/// substitute an operator naturally reaches for, powering a monitor off, is not
/// a display-configuration change at all and returned a confident "everything
/// looked fine" on a check that never ran.
///
/// An unplug does not test it either: an unplug changes the bounds, so it would
/// have passed under the old bounds-keyed code and exercises nothing the
/// widening added.
///
/// **The fidelity, stated rather than left to be assumed.** The comparison
/// under test (`*cached == fresh`), the gate's return value, and the resync
/// behind it are all the real code on the real path. What is *not* exercised is
/// Windows raising the change and Tauri reporting a new scale factor — this
/// injects the difference at the cache instead. So a green here means "a
/// scale-only difference drives the resync", and it does **not** mean "a real
/// DPI change is observed". The second half has no route on this machine and is
/// recorded as still owed rather than quietly folded in.
///
/// Returns what it changed, for the caller to log, or `None` when the cache is
/// empty and there is nothing to perturb.
#[cfg(debug_assertions)]
pub(crate) fn dev_perturb_cached_scale() -> Option<(Rect, f64, f64)> {
    let mut cached = lock(&MONITOR_CACHE);
    let monitor = cached.first_mut()?;
    let was = monitor.scale_factor;
    // A value no real display reports, so a log line showing it cannot be
    // mistaken for a genuine reconfiguration by someone reading back later.
    let now = 3.5;
    monitor.scale_factor = now;
    Some((monitor.bounds, was, now))
}

/// The cached monitors with their scale factors, for a window that is sized
/// per monitor (the notification card, `crate::notice`).
pub(crate) fn monitors_cached() -> Vec<Monitor> {
    lock(&MONITOR_CACHE).clone()
}

/// The cached monitor rectangles, for snapping and containment.
///
/// Order is the cache's order, which is what makes an index from
/// [`monitor_at_point`] addressable against this list.
pub(crate) fn monitor_rects() -> Vec<Rect> {
    lock(&MONITOR_CACHE)
        .iter()
        .map(|monitor| monitor.bounds)
        .collect()
}

/// The bounds of the monitor containing `point`, for positioning per-monitor
/// chrome. Falls back to the whole virtual desktop when the point is on no
/// monitor at all — which happens in the dead zones between mismatched monitors,
/// where any answer is a guess and the desktop is at least never `None`.
pub(crate) fn monitor_bounds_at(app: &AppHandle, point: Point) -> Rect {
    monitor_metrics_at(app, point).0
}

/// [`monitor_bounds_at`] plus the monitor's scale factor, for chrome that has to
/// be sized as well as positioned.
///
/// The area menu needs both and resolving them separately would walk the monitor
/// cache twice on a path that ticks (`pump_menu`). The scale falls back to `1.0`
/// wherever the bounds fall back to the virtual desktop: in a dead zone there is
/// no monitor to ask, and a menu at the wrong size is a better failure than one
/// sized from a guess that could be any of four values.
pub(crate) fn monitor_metrics_at(app: &AppHandle, point: Point) -> (Rect, f64) {
    let fallback = Rect::new(point.x, point.y, 1, 1);
    let Ok(window) = overlay_window(app) else {
        return (fallback, 1.0);
    };
    let monitors = monitors(&window).unwrap_or_default();
    if let Some(monitor) = uptake_core::geometry::monitor_at(&monitors, point) {
        return (monitor.bounds, monitor.scale_factor);
    }
    (
        virtual_desktop_bounds(monitors.iter().map(|m| m.bounds)).unwrap_or(fallback),
        1.0,
    )
}

/// Creates an area of `kind` at the given physical bounds, returning its id and
/// stored rectangle, or `None` if nothing was created.
///
/// `kind` comes from the arming state (ADR-0018 §1) — `Default` when nothing is
/// armed. Task 1.6 shipped `Default` alone (R-17); 1.9b adds `Screenshot` as the
/// first type a gesture can actually select.
///
/// Two rejections, and they are different in kind. `AreaStore::create` refuses
/// an *empty* rectangle as a model invariant — a zero-pixel area could never be
/// drawn or dismissed. `interaction::is_placeable` refuses anything smaller than
/// `MIN_AREA_SPAN` as a *policy*: a click or a twitch of the hand should not
/// leave a sliver of an area behind, and a sliver has no room for the controls
/// that would remove it. The policy check runs first so the invariant stays the
/// last line of defence rather than the only one.
///
/// The placement hook calls this from the event-loop thread; it takes the store
/// lock only for the push.
pub(crate) fn create_area(
    app: &AppHandle,
    kind: AreaType,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Option<(AreaId, Rect)> {
    let bounds = Rect {
        origin: Point::new(x, y),
        size: Size::new(width, height),
    };
    if !interaction::is_placeable(bounds) {
        return None;
    }
    // A new OCR area starts with the user's default (roadmap 1.45). Set on
    // every new area, since the field is every area's and only OCR reads it.
    let default_behaviour = crate::settings::current().ocr_behaviour;
    let store = app.state::<Mutex<AreaStore>>();
    let id = {
        let mut guard = lock(&store);
        let id = guard.create(kind, bounds)?;
        guard.set_ocr_behaviour(id, default_behaviour);
        id
    };
    // A type that keeps working starts working the moment it is made
    // (`ADR-0053` decision 1), and the watcher sleeps, or has not started at
    // all, while nothing asks to be read: without this a new watch area would
    // say *watching* and never be read. After the store lock, like
    // `set_area_watch`.
    if kind.keeps_working() {
        crate::watch::wake(app);
    }
    // The bounds travel back with the id because the capture that follows a
    // Screenshot create needs the *stored* rectangle, not the one the caller
    // asked for. They are equal today; returning the store's answer means a
    // future clamp or snap in `create` cannot silently desynchronise the pin
    // from the pixels.
    Some((id, bounds))
}

const ACTIVE_MONITOR_EVENT: &str = "overlay://active-monitor";

/// The payload of `overlay://active-monitor`: which monitor holds the cursor.
///
/// Also the reply of [`overlay_active_monitor`], so the page has one shape for
/// this fact whether it was told or asked. Two shapes would be two decoders and
/// the second would drift.
#[derive(Serialize, Clone)]
pub struct ActiveMonitorPayload {
    /// An index into the `monitors` array of the last `overlay://state` — both
    /// come from [`monitor_rects`], so they address the same list. `null` when
    /// the cursor is in a dead zone between mismatched monitors, where any
    /// answer would be a guess.
    index: Option<usize>,
}

/// Which monitor contains `point`, as an index into [`monitor_rects`].
///
/// The scan is [`uptake_core::geometry::index_at`]'s. It was one of five copies
/// of that rule until 2026-08-09, and one `I-30` does not name — see that
/// function's own table, which is the single place the count lives. Dead zones
/// stay `None` here, because the caller is the placement badge and a badge on a
/// guessed monitor is worse than no badge.
pub(crate) fn monitor_index_at(point: Point) -> Option<usize> {
    uptake_core::geometry::index_at(monitor_rects(), point)
}

/// Tells the frontend which monitor the per-monitor placement chrome belongs on.
///
/// Emitted on change from the placement poll rather than folded into
/// `overlay://state`: the answer changes as the cursor crosses a monitor edge,
/// which is not a state transition, and re-emitting the whole state payload for
/// it would recompute geometry for a one-integer change.
pub(crate) fn emit_active_monitor(app: &AppHandle, index: Option<usize>) {
    if let Err(error) = app.emit(ACTIVE_MONITOR_EVENT, ActiveMonitorPayload { index }) {
        crate::diagnostics::trouble("overlay: could not emit the active monitor", &error);
    }
}

/// IPC surface: which monitor holds the cursor, asked for rather than waited on.
///
/// # Why this exists (`I-405`)
///
/// [`emit_active_monitor`] fires from the placement poll **only when the answer
/// changes**, and a hand launch enters Placement while the webview is still
/// loading (`ADR-0044`). So the first emission lands in a page that has not
/// registered its listener yet, and the next one waits for the cursor to cross a
/// monitor edge, which a cursor sitting still never does. The armed badge draws
/// on `activeMonitor` alone, so it stayed absent until the user pressed the
/// hotkey twice: leaving Placement clears the poll's memory of the monitor
/// (`PumpState::active_monitor`) and re-entering re-emits it.
///
/// # Why a read rather than a fourth emit from [`overlay_request_state`]
///
/// That command exists for this class and would be the tidier home for it. The
/// honest reason it is not used is that nothing in this repository can test a
/// `#[tauri::command]`'s emissions, and this row has already been "fixed" once
/// by a change that passed two independent reviews and did nothing on the rig.
/// The page reads two other current values on mount the same way
/// (`overlay_language`, `settings_read`), and a read is what the frontend suite
/// can hold a test against. The residue is real and is recorded rather than
/// hidden: the set of facts a fresh webview needs is still maintained by hand in
/// two places, and the next event added can be forgotten exactly as this one
/// was.
///
/// # The cursor is read from the window, not from the hook
///
/// [`crate::placement`]'s atomics are only current while the hook is installed,
/// and this is called on mount, which is before that is guaranteed. Same reason
/// and same call as [`overlay_dismiss_focused`]. A dead zone between mismatched
/// monitors stays `None` here, as it does on the event: the badge belongs on the
/// cursor's monitor, and a guessed monitor is worse than no badge.
#[tauri::command]
pub fn overlay_active_monitor(app: AppHandle) -> Result<ActiveMonitorPayload, String> {
    let window = overlay_window(&app)?;
    let position = window
        .cursor_position()
        .map_err(|e| format!("Could not read the cursor position: {e}"))?;
    let index = Point::from_physical_f64(position.x, position.y).and_then(monitor_index_at);
    Ok(ActiveMonitorPayload { index })
}

const FLASH_EVENT: &str = "overlay://flash";

/// The payload of `overlay://flash`: an action on this area just succeeded.
#[derive(Serialize, Clone)]
struct FlashPayload {
    id: u64,
    /// Distinguishes one flash from the next so the frontend can restart the
    /// animation. Two Copies in a row are two events with identical `id`, which
    /// a reactive framework would otherwise coalesce into no visible change at
    /// all — the failure being *silence*, which is the very thing this fixes.
    nonce: u64,
}

/// Acknowledges a completed user-initiated action by flashing its area.
///
/// **The success half of F-35.** That row records the failure half — a failed
/// Copy or Save reaches nobody once the app is not run from a console — and
/// concludes the deciding axis is *"did a user ask for this?"*. By that test a
/// *successful* Copy needs an answer just as much: the user pressed a menu row
/// and, until now, absolutely nothing happened on screen.
///
/// This is the cheap half. The clickable "Image saved — open folder" toast is
/// task 1.15's, with the rest of F-35: the overlay is `WS_EX_TRANSPARENT`, so a
/// toast cannot be a clickable DOM element and has to be drawn by the WebView
/// and hit-tested in Rust the way the area menu already is. Not hard, but not a
/// two-line change either.
pub(crate) fn emit_flash(app: &AppHandle, id: AreaId) {
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Err(error) = crate::watch::emit_redraw(
        app,
        FLASH_EVENT,
        FlashPayload {
            id: id.get(),
            nonce,
        },
    ) {
        crate::diagnostics::trouble("overlay: could not emit the flash", &error);
    }
}

/// The payload of `overlay://ocr`: one area's recognition state.
#[derive(Serialize, Clone)]
struct OcrPayload {
    id: u64,
    /// The state, as [`crate::ocr::Status`] names it on the wire.
    status: &'static str,
    /// The recognised text, or the reason there is none.
    ///
    /// One field for both because the frontend renders it in one place -- the
    /// area's own rectangle -- and `status` already says which it is. Two
    /// nullable fields would let a payload carry both or neither, which is two
    /// states nothing can draw.
    detail: Option<String>,
    /// The CHARACTERS, in reading order, when `status` is `text`; empty
    /// otherwise. Each carries the word it belongs to (roadmap `1.44`; the name
    /// `words` is kept from `1.41`, when each entry was a word).
    ///
    /// An area that reads **in place** (`ADR-0046`) draws a mark under each
    /// word, by grouping these on their word, and a selection band over some of
    /// them, so it needs to know where each sits. Frame-local, which for an OCR
    /// area is area-local: `(0, 0)` is the area's top-left when it was read.
    words: Vec<OcrWordPayload>,
}

/// One recognised CHARACTER, as the page draws it (roadmap `1.44`: before
/// it, one word; the event and type keep the word name so the page's contract
/// changed by one field rather than by a rename).
#[derive(Serialize, Clone)]
struct OcrWordPayload {
    /// The character, or the whole text of a word or block the engine could
    /// not split further.
    text: String,
    /// Which word it belongs to, from `0` across the area's reading. The page
    /// draws one mark per word, so it groups by this.
    word: u32,
    /// The visual line it sits on, from `0` at the top. The page draws one
    /// selection band per line, so it groups by this.
    line: u32,
    /// Its four corners, clockwise from the top-left, as `[x, y]` pairs in
    /// area-local physical pixels.
    outline: [[i32; 2]; 4],
}

/// The payload of `overlay://ocr-selection`: which characters of one area are
/// selected.
#[derive(Serialize, Clone)]
struct OcrSelectionPayload {
    id: u64,
    /// The first and last selected character, indices into that area's latest
    /// `words` (characters since roadmap `1.44`), in reading order; `None`
    /// when nothing is selected.
    range: Option<(u64, u64)>,
}

/// Announces `id`'s selection, so the page can draw its band.
pub(crate) fn emit_ocr_selection(app: &AppHandle, id: AreaId, range: Option<(usize, usize)>) {
    let range = range.map(|(first, last)| {
        (
            u64::try_from(first).unwrap_or(u64::MAX),
            u64::try_from(last).unwrap_or(u64::MAX),
        )
    });
    if let Err(error) = crate::watch::emit_redraw(
        app,
        OCR_SELECTION_EVENT,
        OcrSelectionPayload {
            id: id.get(),
            range,
        },
    ) {
        crate::diagnostics::trouble("overlay: could not emit the OCR selection", &error);
    }
}

/// Announces `id`'s OCR state, so the area can draw it.
///
/// Never returns an error: OCR reports progress several times per area, and a
/// caller that has to decide what to do about a failed emit at each of them
/// would either ignore it or log it, which is what this does once instead.
pub(crate) fn emit_ocr(
    app: &AppHandle,
    id: AreaId,
    status: crate::ocr::Status,
    detail: Option<String>,
    words: &[crate::ocr_words::PlacedChar],
) {
    let words = words
        .iter()
        .map(|unit| OcrWordPayload {
            text: unit.text.clone(),
            line: unit.line,
            word: unit.word,
            outline: unit.outline.map(|corner| [corner.x, corner.y]),
        })
        .collect();
    if let Err(error) = crate::watch::emit_redraw(
        app,
        OCR_EVENT,
        OcrPayload {
            id: id.get(),
            status: status.as_str(),
            detail,
            words,
        },
    ) {
        crate::diagnostics::trouble("overlay: could not emit the OCR state", &error);
    }
}

/// `raw` as an [`AreaId`], if an area with that id is still live.
///
/// **The identity check, not a convenience.** `AreaId` has no public
/// constructor, so a worker holding a raw number cannot fabricate one -- it has
/// to ask the store, which is the same discipline `captures::still_holds`
/// enforces for a pin (`I-61`). An area dismissed while its frame was in the
/// OCR worker answers `None`, and that is the ordinary case rather than an
/// error.
pub(crate) fn live_area_id(app: &AppHandle, raw: u64) -> Option<AreaId> {
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    guard
        .iter()
        .find(|area| area.id.get() == raw)
        .map(|area| area.id)
}

/// The payload of `overlay://pin`: one area's capture is ready to render.
#[derive(Serialize, Clone)]
struct PinPayload {
    id: u64,
    /// The URL to load it from — a `uptake-area://` address, **not** the bytes.
    /// See `captures`'s module docs for why the pixels do not travel over this
    /// bridge.
    ///
    /// **`None` means the area no longer has pinned pixels**, which is a
    /// message the frontend previously had no way to receive: it dropped a pin
    /// only when the area itself disappeared. Zoom needs the other case,
    /// because §3.4's floor returns a still-showing area to live screen.
    /// Carried on this event rather than a second one so that a clear and a
    /// re-pin cannot be delivered out of order.
    url: Option<String>,
}

/// Announces that `id`'s capture is pinned and available at its versioned URL.
///
/// Emitted rather than folded into `overlay://areas` because the two have
/// different timing: an area appears the instant the drag ends, and its capture
/// lands ~200 ms later. Making the area wait for its pixels would put a visible
/// hole where the user just dragged.
///
/// **Takes proof that the pixels still exist rather than an id and a version**
/// (`I-61`). A [`FreshPin`] can only come from `captures::still_holds`, so a
/// caller cannot announce a URL for pixels that have been forgotten without
/// first asking whether they have. See that type for why this is an argument
/// rather than a check the caller is trusted to perform.
///
/// **By value, and that is the second half of the guarantee.** A `&FreshPin`
/// makes the proof re-usable: one call to `still_holds` could answer for any
/// number of later emits, including emits after the pixels had gone, which is
/// `I-61` with an extra step rather than `I-61` fixed. Consuming it makes the
/// proof single-use, so each announcement is backed by its own question. The
/// type is deliberately neither `Copy` nor `Clone` for the same reason.
///
/// [`FreshPin`]: crate::captures::FreshPin
pub(crate) fn emit_pin(app: &AppHandle, pin: crate::captures::FreshPin) -> Result<(), String> {
    crate::watch::emit_redraw(
        app,
        PIN_EVENT,
        PinPayload {
            id: pin.id().get(),
            url: Some(crate::captures::pin_url(pin.id(), pin.version())),
        },
    )
    .map_err(|e| format!("Could not emit the pin: {e}"))
}

/// Announces that `id` has no pinned capture any more, so the area draws the
/// screen underneath again (§3.4's floor; see `output::clear_magnification`).
pub(crate) fn emit_unpin(app: &AppHandle, id: AreaId) -> Result<(), String> {
    crate::watch::emit_redraw(
        app,
        PIN_EVENT,
        PinPayload {
            id: id.get(),
            url: None,
        },
    )
    .map_err(|e| format!("Could not emit the unpin: {e}"))
}

/// Applies a type's ADR-0018 §6 after-create behaviour, on the event loop.
///
/// # `run_on_main_thread` does **not** defer when you are already on it
///
/// This function's first version called `app.run_on_main_thread` directly and
/// documented the hop as "queued rather than run inline, and that is the point".
/// **That is the opposite of what happens.** `tauri-runtime-wry`'s
/// `send_user_message` (2.11.4, `src/lib.rs:239`) begins:
///
/// ```text
/// if current_thread().id() == context.main_thread_id {
///   handle_user_message(...);   // executed inline, right here
/// } else {
///   context.proxy.send_event(message)   // actually queued
/// }
/// ```
///
/// The only caller is `placement::finish_gesture`, which runs inside the
/// `WH_MOUSE_LL` callback — and that callback runs on the thread that installed
/// the hook, which is the event-loop thread. So the identity test passes and the
/// closure ran **synchronously inside the mouse hook**, which is precisely what
/// the comment claimed it avoided.
///
/// What that actually cost, stated rather than implied: [`drive`] calls
/// [`apply`] unconditionally, even when `next` returns the state it was already
/// in — so every `Screenshot` create ran `apply(Placement)` in the hook, i.e.
/// `show` (which re-enumerates monitors into the cache), `placement::enter`
/// (inline for the same reason), a `window.inner_position()` Win32 call, and two
/// IPC emits. Nothing broke on the rig, and it stays far inside the 300 ms
/// `LowLevelHooksTimeout`. It still mattered twice over: that work lands inside
/// the mouse-up interval `quality-bars.md` §1 measures and task 1.9c has to
/// shrink, and the moment task 1.14 makes [`AfterCreate::ExitPlacement`]
/// reachable the inline path becomes `apply(Living)` →
/// `placement::enter_living` → `restore_system_cursors`, a **global**
/// `SPI_SETCURSORS` scheme reload that broadcasts `WM_SETTINGCHANGE`, executed
/// from within a low-level mouse hook. That is F-33's failure class exactly.
///
/// So the hop starts from a spawned thread, where the identity test fails and
/// the message is genuinely posted. One short-lived thread per area creation,
/// next to the capture thread `capture_on_create` already spawns.
pub(crate) fn area_created(app: &AppHandle, kind: AreaType) {
    let exits_placement = leaves_placement(kind);
    let app = app.clone();
    std::thread::spawn(move || {
        let handle = app.clone();
        if let Err(error) = app.run_on_main_thread(move || {
            // Before the transition, so a step that moves on for this area is
            // drawn by the emit the transition's own notification makes.
            crate::first_run::on_area_created(&handle, kind);
            drive(&handle, Event::AreaCreated { exits_placement });
        }) {
            crate::diagnostics::trouble(
                "overlay: could not apply the after-create transition",
                &error,
            );
        }
    });
}

/// Whether creating an area of `kind` hands the screen back (`ADR-0023`).
///
/// # Why the user's half is here and not in `uptake_core`
///
/// [`AreaType::after_create`] describes the *type*: what a Screenshot area is,
/// independent of who is using it. The setting describes the *user*. The core
/// crate has no settings and should not gain them for one row -- it is the
/// crate the area model is tested in, and a preference reaching into it would
/// make every one of those tests depend on a global.
///
/// So the type still answers `StayInPlacement` for everything, and this is the
/// one place the preference is added on top. ✅ **Roadmap 1.14 is what makes
/// [`AfterCreate::ExitPlacement`] reachable at all**, which the module docs on
/// [`area_created`] predicted and already guarded: that path runs through a
/// spawned thread precisely so this transition does not execute a global
/// `SPI_SETCURSORS` reload from inside a low-level mouse hook (`F-33`'s class).
///
/// **Screenshot only, deliberately.** The setting is worded *leave placing
/// after a screenshot*, and `ADR-0023` is about the screenshot gesture. A
/// Filter or an OCR area created while the switch is on stays in Placement,
/// because nothing has decided otherwise and widening a setting past its own
/// sentence is how a shipped default stops matching its record.
fn leaves_placement(kind: AreaType) -> bool {
    if kind.after_create() == AfterCreate::ExitPlacement {
        return true;
    }
    kind == AreaType::Screenshot && crate::settings::current().leave_placing_after_screenshot
}

/// Locks a mutex, treating poisoning as recoverable — the state under it is a
/// plain enum, valid after any panic, and architecture §5 forbids `unwrap`.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// IPC surface: the frontend returns a latency probe once its frame has painted.
///
/// Deliberately does no validation beyond existing: the value is one this
/// process minted moments earlier, and a nonsense one can only distort a debug
/// statistic. Rejecting it would be more code guarding less.
/// IPC surface, **debug builds only**: the frontend reports the
/// `devicePixelRatio` it actually laid out in, so both sides of the scale
/// boundary can be printed together.
///
/// See [`crate::dev_harness::log_scale`] for why. In short: `I-299` and the
/// independent review of `PR #65`. Rust cannot ask for this value -- ADR-0011
/// makes the WebView its sole authority and was written after tao's cached
/// per-window scale disagreed with it -- so the WebView has to volunteer it.
///
/// **This is a diagnostic, not a channel the menu may start reading.** Wiring
/// menu geometry to a value cached here would reintroduce exactly the staleness
/// ADR-0011 forbids; making that legitimate is an amendment to that ADR, not a
/// use of this endpoint.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn overlay_report_scale(app: AppHandle, dpr: f64) {
    let pairs: Vec<(Rect, f64)> = overlay_window(&app)
        .ok()
        .and_then(|window| monitors(&window).ok())
        .unwrap_or_default()
        .iter()
        .map(|monitor| (monitor.bounds, monitor.scale_factor))
        .collect();
    crate::dev_harness::log_scale(dpr, &pairs);
}

/// IPC surface (roadmap `1.58`): the page's word on which watching areas'
/// marks it can see, each as its id and the physical bounds it drew it at,
/// in the overlay state it drew in, with the generation it had drawn
/// ([`crate::watch::emit_redraw`]). See [`crate::watch::confirm`].
///
/// An unknown state name confirms nothing, which stops the reading rather
/// than guessing. `scale` is the page's `devicePixelRatio` as it drew
/// (`ADR-0011`: only the page knows it); the host grows the hover chrome's
/// CSS-pixel shadows by it (review of `#200`, round 5).
#[tauri::command]
pub fn overlay_confirm_marks(
    state: String,
    marks: Vec<ConfirmedMark>,
    generation: u64,
    scale: f64,
) {
    let state = match state.as_str() {
        "placement" => OverlayState::Placement,
        "living" => OverlayState::Living,
        _ => OverlayState::Hidden,
    };
    crate::watch::confirm(
        state,
        marks
            .into_iter()
            .map(|mark| {
                let [x, y, width, height] = mark.rect;
                (
                    mark.id,
                    Rect::new(
                        x,
                        y,
                        u32::try_from(width).unwrap_or(0),
                        u32::try_from(height).unwrap_or(0),
                    ),
                )
            })
            .collect(),
        generation,
        scale,
    );
}

/// One confirmed mark on the wire: `{ id, rect: [x, y, width, height] }`,
/// physical pixels, as the page received the area.
#[derive(serde::Deserialize)]
pub struct ConfirmedMark {
    id: u64,
    rect: [i32; 4],
}

#[tauri::command]
pub fn overlay_report_latency(probe: u64) {
    placement::record_latency(probe);
}

/// IPC surface: the frontend returns the freeze probe once every still has
/// decoded **and** the following frame has painted.
///
/// Separate from [`overlay_report_latency`] rather than sharing its collector:
/// the poll probe accumulates ~1,200 samples across a drag and reports a mean,
/// while a freeze is one event whose single number is the answer. Pooling them
/// would average two different rows of `quality-bars.md` §1 into one figure
/// belonging to neither.
///
/// **Debug builds only.** Nothing stamps a probe in release, so the command
/// used to compile to an empty body and register anyway — an endpoint that
/// existed for no reason (PR #28 review, finding D). It is now absent from a
/// release build entirely, along with its registration in `lib.rs`; verified by
/// searching the release binary for this function's name.
#[cfg(debug_assertions)]
#[tauri::command]
pub fn overlay_report_freeze_latency(probe: u64) {
    crate::freeze::record_paint_latency(probe);
}

/// IPC surface: `Esc` from the overlay emits this intent.
#[tauri::command]
pub fn overlay_escape(app: AppHandle) {
    escape(&app);
}

/// Parses a wire type name into an [`AreaType`], the inverse of
/// [`layer_name`]'s convention for [`Layer`].
///
/// Only the types a **direct key can arm** are accepted. The rest of
/// `AreaType` is modelled but has no gesture, and silently accepting a name
/// nothing can produce would turn a frontend typo into an area of a type the
/// app cannot render.
fn armable_type(name: &str) -> Option<AreaType> {
    match name {
        "screenshot" => Some(AreaType::Screenshot),
        // Filter is the second type to earn a gesture (PRODUCT-VISION §3.1,
        // key `F`). It is passive and pass-through by model default, so the
        // area draws a tint and the user keeps working underneath it.
        "filter" => Some(AreaType::Filter),
        // Upscale is the third (roadmap 1.24, key `U`). ⚠️ **It is NOT born
        // magnified, and it was between 1.24 and 1.29.** ADR-0031 reverses that
        // on the founder's verdict: the drag produces an area covering the same
        // region of screen at the same size, whose pixels are re-taken and
        // sharpened in place (`AreaType::sharpens`). Passive still, now by
        // ADR-0031's sequencing rather than ADR-0030's cost argument -- the live
        // loop is roadmap 1.30 and is gated on a rig judgement.
        "upscale" => Some(AreaType::Upscale),
        // Ocr is the fourth (roadmap 1.26, key `O`). The engine, its worker and
        // its models all shipped before this line existed and none of them had
        // a caller -- this is the gesture that makes them reachable. It is
        // interactive and passive by model default, so the area takes input and
        // draws its recognised text over the region rather than capturing
        // continuously.
        "ocr" => Some(AreaType::Ocr),
        // Watch is the fifth (roadmap 1.58, key `W`). It is created reading
        // nothing: watching is switched on from the area's own menu
        // (`ADR-0048`), so the gesture only places the frame.
        "watch" => Some(AreaType::Watch),
        _ => None,
    }
}

/// IPC surface: `Ctrl+Space` toggles the frozen view (task 1.9d, ADR-0026).
///
/// Returns `Ok` even when the toggle is ignored for being outside Placement.
/// **That is deliberate and is the opposite of `overlay_arm_type`'s choice
/// above**, because the two keys mean different things when they miss: arming
/// outside Placement is the frontend asking for something incoherent, while
/// `Ctrl+Space` outside Placement is a user pressing a key that simply does not
/// apply there. Surfacing the second as an IPC error would put a rejection in
/// the console every time someone taps it in Living, which is how a log stops
/// being read.
#[tauri::command]
pub fn overlay_toggle_freeze(app: AppHandle) {
    toggle_freeze(&app);
}

/// IPC surface: a direct key arms the type of the **next** drag (ADR-0018 §1).
///
/// Only meaningful in `Placement` — the state that has a next drag — and
/// rejected elsewhere rather than stored for later, because arming that
/// outlives the state it was set in is precisely the mode state ADR-0009 §3
/// deleted.
#[tauri::command]
pub fn overlay_arm_type(app: AppHandle, kind: String) -> Result<(), String> {
    let Some(kind) = armable_type(&kind) else {
        return Err(format!("{kind} is not an armable area type"));
    };
    let state = *lock(&app.state::<Mutex<OverlayState>>());
    if state != OverlayState::Placement {
        return Err("arming is only meaningful in placement".to_string());
    }
    placement::arm(kind);
    // Re-emit so the indicator picks up the new armed type; ADR-0018 §3 makes
    // the indicator the thing that buys down the cost of having mode state at
    // all, so arming without telling the frontend is the failure mode, not a
    // missing nicety.
    emit_state(&app, state)
}

/// IPC surface: `Delete` from the overlay dismisses the area under the cursor.
///
/// PRODUCT-VISION §4.3 asks for "`Delete` on the focused area". **Focused here
/// means the area under the cursor**, and that choice is deliberate rather than
/// a placeholder: it is the one definition where the user can see, before
/// pressing a key with no undo, exactly which area will go. A remembered
/// "last-touched" focus would let `Delete` remove something off-screen or on
/// another monitor. Keyboard-only focus that moves without a cursor is task
/// 1.16's (M-11); this is the mouse-adjacent half, and the close control is the
/// pure-pointer path.
///
/// With the cursor over empty overlay, `Delete` does nothing — deliberately not
/// "the topmost area", which would be a deletion the user never pointed at.
#[tauri::command]
pub fn overlay_dismiss_focused(app: AppHandle) -> Result<(), String> {
    let Some(area) = area_under_cursor(&app)? else {
        return Ok(());
    };
    if dismiss_area(&app, area.id) {
        placement::close_menu(&app);
        emit_areas(&app)?;
    }
    Ok(())
}

/// IPC surface and hook route: `P` while placing pauses the area under the
/// cursor, or resumes it if it is paused (`ADR-0053` decision 2).
///
/// The same "the area under the cursor" as [`overlay_dismiss_focused`], for
/// the same reason: the user sees which area the key acts on. Over empty
/// overlay, or over an area whose type has nothing to pause, it does nothing.
#[tauri::command]
pub fn overlay_toggle_held_focused(app: AppHandle) -> Result<(), String> {
    let Some(area) = area_under_cursor(&app)? else {
        return Ok(());
    };
    if set_area_held(&app, area.id, !area.held) {
        placement::close_menu(&app);
        emit_areas(&app)?;
    }
    Ok(())
}

/// The area under the cursor, the one a key like `Delete` acts on.
///
/// While the user places areas that is any area, a paused one too: placing
/// mode is where a paused area is drawn so that it can be removed. Outside
/// placing mode it is an area in sight only (roadmap `1.47`). The overlay can
/// still hold the keyboard there, and `Delete` over a spot where a hidden
/// area waits would remove something the user cannot see.
///
/// Read from the window rather than from the placement hook's last reported
/// position: the hook only reports while it is installed, so a key pressed
/// before the mouse has moved since entering Placement would act on a stale
/// point. `None` over empty overlay, which is deliberately not "the topmost
/// area": a key acts only on what the user is pointing at.
fn area_under_cursor(app: &AppHandle) -> Result<Option<AreaSummary>, String> {
    let window = overlay_window(app)?;
    let position = window
        .cursor_position()
        .map_err(|e| format!("Could not read the cursor position: {e}"))?;
    let Some(point) = Point::from_physical_f64(position.x, position.y) else {
        return Ok(None);
    };
    if placement::is_placing() {
        return Ok(area_at(app, point));
    }
    let store = app.state::<Mutex<AreaStore>>();
    let guard = lock(&store);
    Ok(guard.hit_test_in_sight(point).map(AreaSummary::of))
}

/// IPC surface and hook route for `Ctrl+C` in Placement (roadmap `1.41`).
///
/// Copies the OCR area under the cursor: its selection, or everything it read
/// when nothing is selected. Over any other area, or empty overlay, it does
/// nothing. The copy goes through the same path as OCR's automatic copy, so it
/// flashes the area the same way, and it is spawned for the same reason: the
/// clipboard is a global resource another process can hold.
#[tauri::command]
pub fn overlay_ocr_copy_focused(app: AppHandle) -> Result<(), String> {
    // Placement only (review of `#115`, round 1), and only from an area that is
    // OCR now. A selection is made in Living too since roadmap `1.46`, and
    // copied there by `ocr_copy_selection`, which never copies a whole area:
    // in Living the key is the user's app's unless a selection shows.
    if !placement::is_placing() {
        return Ok(());
    }
    // The OCR area under the cursor; failing that, the topmost area with a
    // visible selection. A selection drag follows the nearest character outside the
    // area and its handles hang below it, so the release can leave the cursor
    // off the area while the band is still drawn (review of `#115`, round 9).
    let under = area_under_cursor(&app)?
        .filter(|area| area.kind == AreaType::Ocr)
        .map(|area| area.id);
    let Some(id) = under.or_else(|| {
        areas_top_down(&app)
            .into_iter()
            .map(|(id, _)| id)
            .find(|&id| {
                placement::reads_in_place(&app, id) && crate::ocr::selection_of(id).is_some()
            })
    }) else {
        return Ok(());
    };
    // The selection only while it is drawn. A Rendered area shows no band, so
    // a selection made before the switch would copy text the user cannot see
    // is selected (review of `#115`, round 8); it copies all of it instead.
    let selection = placement::reads_in_place(&app, id);
    let Some(text) = crate::ocr::copy_text(id, selection) else {
        return Ok(());
    };
    let started = std::time::Instant::now();
    std::thread::spawn(move || {
        crate::output::copy_text_to_clipboard(&app, id, &text, started);
    });
    Ok(())
}

/// IPC surface and hook route for `Ctrl+A` in Placement (roadmap `1.41`):
/// selects all the text of the OCR area under the cursor.
#[tauri::command]
pub fn overlay_ocr_select_all_focused(app: AppHandle) -> Result<(), String> {
    if !placement::is_placing() {
        return Ok(());
    }
    let Some(area) = area_under_cursor(&app)? else {
        return Ok(());
    };
    if !placement::reads_in_place(&app, area.id) {
        return Ok(());
    }
    if let Some(range) = crate::ocr::select_all(area.id) {
        emit_ocr_selection(&app, area.id, Some(range));
    }
    Ok(())
}

/// IPC surface: the frontend requests the current state on mount.
///
/// A webview that loaded *after* the last transition (the startup show, which
/// `setup` can fire before the page has mounted, or a dev reload) would
/// otherwise render no indicator and no areas until the next change. This
/// re-emits both the current state and the area set so the overlay is correct
/// immediately.
///
/// ⚠️ **It is NOT the whole of what a fresh webview needs, and `I-405` is what
/// that cost.** Which monitor holds the cursor is the fourth fact, it was
/// missing from here for two months, and the page now asks for it separately
/// through [`overlay_active_monitor`]. See that function for why it is a read
/// rather than a fourth emit added here. **Anything added to the page's mount
/// sequence has two homes to consider, and nothing checks that the set is
/// complete.**
#[tauri::command]
pub fn overlay_request_state(app: AppHandle) -> Result<(), String> {
    let cell = app.state::<Mutex<OverlayState>>();
    let state = *lock(&cell);
    emit_state(&app, state)?;
    crate::first_run::emit(&app);
    emit_areas(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What roadmap `1.46` adds to each Living question, measured: building
    /// the [`LivingBodies`] snapshot (a settings read and a copy of the OCR
    /// ids that hold text), and asking the store with the body rule instead of
    /// the plain one. Twelve areas, the size of the store the property tests
    /// generate, half of them OCR.
    ///
    /// **What it leaves out, said rather than implied:** the Tauri state lookup
    /// and the store lock each Living question already paid before `1.46`, and
    /// the extra store reads of the selection-handle check, which run only on a
    /// press. A real press on the rig is the measurement of those, and the hook
    /// runs it inside `LowLevelHooksTimeout` (300 ms by default), against which
    /// the z-order walk already measured 2.77 ms in the worst case.
    ///
    /// Run with:
    /// `cargo test --release -p up-take --lib living_body_rule_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement, not a check: times the Living body rule"]
    fn living_body_rule_cost() {
        let mut store = AreaStore::new();
        for index in 0..12_i32 {
            let kind = if index % 2 == 0 {
                AreaType::Ocr
            } else {
                AreaType::Default
            };
            assert!(
                store
                    .create(kind, Rect::new(index * 40, index * 30, 300, 200))
                    .is_some()
            );
        }
        let monitors = [Rect::new(-3000, -3000, 8000, 8000)];
        let point = Point::new(250, 200);
        const ROUNDS: u32 = 200_000;

        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            std::hint::black_box(LivingBodies::now());
        }
        let snapshot = started.elapsed() / ROUNDS;

        let bodies = LivingBodies::now();
        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            std::hint::black_box(store.grab_test(std::hint::black_box(point), &monitors));
        }
        let plain = started.elapsed() / ROUNDS;
        let started = std::time::Instant::now();
        for _ in 0..ROUNDS {
            std::hint::black_box(store.grab_test_with(
                std::hint::black_box(point),
                &monitors,
                |area| bodies.take_input(area),
            ));
        }
        let with_rule = started.elapsed() / ROUNDS;
        println!(
            "\nLivingBodies::now  {snapshot:?}\ngrab_test          {plain:?}\ngrab_test_with     {with_rule:?}\n"
        );
    }

    #[test]
    fn the_leave_placing_setting_is_screenshot_only() {
        // The setting is worded "leave placing after a screenshot" and
        // ADR-0023 is about the screenshot gesture. Widening it to every type
        // would be a shipped default that no longer matches its record, so the
        // narrowness is asserted rather than left to the reader.
        //
        // This is the switch-OFF half. `settings::current()` returns the
        // defaults in a test process, because nothing calls `settings::init`,
        // and the switch-ON half would need a store a test can write --
        // `settings::save` writes to the real %APPDATA%. Recorded rather than
        // faked; the backlog row this change opens is where that sits.
        for kind in [
            AreaType::Default,
            AreaType::Screenshot,
            AreaType::Filter,
            AreaType::Ocr,
            AreaType::Upscale,
        ] {
            assert!(
                !leaves_placement(kind),
                "{kind:?} left placing with the setting off"
            );
        }
    }

    use crate::payload_keys::{assert_keys, assert_payload_coverage};

    /// Every payload this module emits, and the keys the frontend indexes it
    /// with (`I-67`).
    ///
    /// **Read as a wire contract, not as a list of Rust fields.** A `rename` or
    /// a `rename_all` is invisible to anything reading the struct definition and
    /// is the only thing that decides these strings, which is `UT-F-72`: the
    /// single `rename_all` in `src-tauri` could be deleted with every gate in
    /// the repository staying green. ⚠️ **Past tense on purpose. `#56` covered
    /// that one struct with a test, so deleting it goes red today** (measured
    /// 2026-08-22). The eleven payload types with no rename are the class that
    /// is still open, and this table is that class's cover.
    ///
    /// **Nothing in this module has a rename, and that is the fact being
    /// pinned.** [`STATE_PAYLOAD_KEYS`] includes `freeze_probe`, snake_case,
    /// because `+page.svelte` reads `event.payload.freeze_probe`. Adding a
    /// `rename_all` here to match `HoverPayload` would look like tidying,
    /// compile, and pass clippy -- and then **this table goes red**, which is
    /// the entire point of the table existing.
    ///
    /// ⚠️ **That last clause read "and break the freeze latency probe silently"
    /// until 2026-08-22, written into the doc comment of the constant that ends
    /// the silence.** Drilled at that date: adding `rename_all` to
    /// `StatePayload` fails `every_payload_this_module_emits_keeps_the_keys_the_
    /// frontend_reads`. The paragraph directly above this one was corrected in
    /// commit `8440d5c` and this one, four lines below it, was not -- the same
    /// neighbouring-instance miss that commit was itself fixing, and the sibling
    /// file warns the reader about by name. Found by the round-3 review.
    ///
    /// `state_payload_keys` in the old text was also not the identifier; it is
    /// `STATE_PAYLOAD_KEYS`, declared below.
    const STATE_PAYLOAD_KEYS: &[&str] = &[
        "state",
        "origin",
        "monitors",
        "armed",
        "frozen",
        "stills",
        "freeze_probe",
    ];

    #[test]
    fn an_area_is_sent_with_the_sticky_state_it_has() {
        // Roadmap 1.47. The page marks a sticky area and says "Paused" from
        // this field alone, so an area sent as `free` whatever it is leaves
        // the menu row ticked and the screen saying nothing.
        let mut store = AreaStore::new();
        let Some(id) = store.create(AreaType::Default, Rect::new(10, 20, 300, 200)) else {
            panic!("an area")
        };
        for state in [Sticky::Free, Sticky::Following, Sticky::Paused] {
            store.set_sticky(id, state);
            let Some(area) = store.get(id) else {
                panic!("the area")
            };
            let payload = payload_of(area, &[Rect::new(0, 0, 1920, 1080)], None);
            assert_eq!(payload.sticky, state);
            assert_eq!(payload.id, id.get());
            assert_eq!(payload.rect, (10, 20, 300, 200));
            // The menu reads the same field through the summary. A summary
            // that called every area free would never tick the row, and the
            // row's action would always be "stick", so nothing could be freed.
            assert_eq!(AreaSummary::of(area).sticky, state);
        }
    }

    #[test]
    fn the_sticky_state_reaches_the_page_in_the_spelling_the_page_compares() {
        // The page asks `sticky === 'following'` and `=== 'paused'`. The enum
        // travelling as `Following` would compare false everywhere, with no
        // error: no mark, no "Paused", and every test of the enum still green.
        for (state, word) in [
            (Sticky::Free, "free"),
            (Sticky::Following, "following"),
            (Sticky::Paused, "paused"),
        ] {
            let payload = AreaPayload {
                id: 1,
                rect: (0, 0, 10, 10),
                close: (0, 0, 18, 18),
                layer: "auto",
                kind: "default",
                ocr_behaviour: OcrBehaviour::InPlace,
                sticky: state,
                watch: Watch::Changes,
                held: false,
                watching: false,
                name: None,
                zoom: 1.0,
                bar: None,
            };
            let Ok(json) = serde_json::to_value(&payload) else {
                panic!("the payload serialises")
            };
            assert_eq!(json["sticky"], serde_json::json!(word));
        }
    }

    /// A watch area reads in Living too, and the page confirms its mark only
    /// inside a monitor from the state payload's list, so Living must carry
    /// the list (found at the rig, 2026-11-03).
    #[test]
    fn every_state_that_draws_areas_sends_the_monitors() {
        assert!(super::sends_monitors(OverlayState::Placement));
        assert!(super::sends_monitors(OverlayState::Living));
        assert!(!super::sends_monitors(OverlayState::Hidden));
    }

    #[test]
    fn every_payload_this_module_emits_keeps_the_keys_the_frontend_reads() {
        assert_keys(
            "StatePayload",
            &StatePayload {
                state: "placement",
                origin: (0, 0),
                monitors: Vec::new(),
                armed: None,
                frozen: false,
                stills: Vec::new(),
                freeze_probe: None,
            },
            STATE_PAYLOAD_KEYS,
        );
        let area = AreaPayload {
            id: 1,
            rect: (0, 0, 10, 10),
            close: (0, 0, 18, 18),
            layer: "auto",
            kind: "default",
            ocr_behaviour: OcrBehaviour::InPlace,
            sticky: Sticky::Paused,
            watch: Watch::Changes,
            held: false,
            watching: false,
            name: None,
            zoom: 1.0,
            bar: Some((0, -18, 10, 18)),
        };
        assert_keys(
            "AreaPayload",
            &area,
            &[
                "id",
                "rect",
                "close",
                "layer",
                "kind",
                "ocr_behaviour",
                "sticky",
                "watch",
                "held",
                "watching",
                "name",
                "zoom",
                "bar",
            ],
        );
        assert_keys(
            "RenamePayload",
            &RenamePayload {
                id: 1,
                name: "Download watcher".to_string(),
            },
            &["id", "name"],
        );
        assert_keys(
            "AreasPayload",
            &AreasPayload { areas: vec![area] },
            &["areas"],
        );
        assert_keys(
            "ActiveMonitorPayload",
            &ActiveMonitorPayload { index: Some(0) },
            &["index"],
        );
        assert_keys(
            "FlashPayload",
            &FlashPayload { id: 1, nonce: 7 },
            &["id", "nonce"],
        );
        assert_keys(
            "PinPayload",
            &PinPayload { id: 1, url: None },
            &["id", "url"],
        );
        assert_keys(
            "OcrPayload",
            &OcrPayload {
                id: 1,
                status: crate::ocr::Status::Text.as_str(),
                detail: Some("Total: 12".to_string()),
                words: Vec::new(),
            },
            &["id", "status", "detail", "words"],
        );
        assert_keys(
            "OcrWordPayload",
            &OcrWordPayload {
                text: "T".to_string(),
                word: 0,
                line: 0,
                outline: [[0, 0], [10, 0], [10, 5], [0, 5]],
            },
            &["text", "word", "line", "outline"],
        );
        assert_keys(
            "OcrSelectionPayload",
            &OcrSelectionPayload {
                id: 1,
                range: Some((0, 2)),
            },
            &["id", "range"],
        );
        assert_keys(
            "FreezeHidePayload",
            &FreezeHidePayload {
                token: 1,
                rects: vec![(0, 0, 1920, 1080)],
            },
            &["token", "rects"],
        );
        assert_keys(
            "FreezeRevealPayload",
            &FreezeRevealPayload { token: 1 },
            &["token"],
        );
    }

    /// `ADR-0053` decision 1: an area that keeps working starts working when
    /// it is made or converted, and the watcher only reads after a wake (it
    /// is started lazily and sleeps while nothing asks to be read). So each
    /// route that can bring such an area into being must wake it. Read from
    /// the source because the wake starts a real thread no unit test can
    /// watch; removing either call turns this red.
    #[test]
    fn every_route_that_makes_a_working_area_wakes_the_watcher() {
        let source = include_str!("overlay.rs");
        for name in [
            "fn create_area(",
            "fn convert_area(",
            "fn set_area_held(",
            "fn set_area_watch(",
        ] {
            let start = source
                .find(name)
                .unwrap_or_else(|| panic!("{name} is in overlay.rs"));
            let body = &source[start..];
            let end = body.find("\n}\n").unwrap_or(body.len());
            assert!(
                body[..end].contains("crate::watch::wake(app)"),
                "{name} must wake the watcher"
            );
        }
    }

    /// Roadmap `1.81`: switching an area's notifications off withdraws its
    /// cards, once the store has the choice, or a card could follow; and a
    /// change of anything else leaves the switch as the user has it (review of
    /// `#224`, round 8: a colour read in the background put it back on).
    #[test]
    fn switching_notifications_off_withdraws_the_areas_cards() {
        let store = Mutex::new(AreaStore::default());
        let bounds = Rect::new(0, 0, 100, 80);
        let id = lock(&store)
            .create(AreaType::Watch, bounds)
            .unwrap_or_else(|| unreachable!("an area with a size"));
        let shows = || lock(&store).get(id).map(|area| area.tuning.notifications);
        let withdrawn = std::cell::RefCell::new(Vec::new());
        let withdraw = |area| withdrawn.borrow_mut().push((area, shows()));
        let colour = |tuning: &mut uptake_core::watch::Tuning| tuning.colour = [1, 2, 3];
        assert!(change_tuning(&store, id, colour, withdraw));
        assert!(withdrawn.borrow().is_empty(), "still on");
        assert!(change_tuning(
            &store,
            id,
            |t| t.notifications = false,
            withdraw
        ));
        assert_eq!(*withdrawn.borrow(), [(id.get(), Some(false))]);
        // A colour that arrives after it.
        let colour = |tuning: &mut uptake_core::watch::Tuning| tuning.colour = [4, 5, 6];
        assert!(change_tuning(&store, id, colour, withdraw));
        assert_eq!(shows(), Some(false));
        // Only the switch going off withdraws, once.
        assert!(!change_tuning(&store, id, |_| {}, withdraw));
        assert_eq!(withdrawn.borrow().len(), 1);
    }

    /// The glue the test above leaves out, which needs a running app: the
    /// tuning update the panel's command goes through hands the store's
    /// change to the one that takes the area's cards back (review of `#224`,
    /// round 12); the panel's own half is tested in `panel.rs`.
    #[test]
    fn the_panels_switch_goes_through_the_update_that_withdraws() {
        let overlay = include_str!("overlay.rs");
        let start = overlay
            .find("pub(crate) fn update_area_tuning(")
            .unwrap_or_else(|| panic!("update_area_tuning is in overlay.rs"));
        let body = &overlay[start..];
        let body = &body[..body.find("\n}\n").unwrap_or(body.len())];
        assert!(body.contains("change_tuning("));
        assert!(body.contains("crate::notice::withdraw(app, area)"));
        assert!(body.contains("crate::watch::note_cards_withdrawn(id)"));
        // The note sits inside the condition: the condition exists, and the
        // note comes after it, before the closure's end.
        let condition = body
            .find("if crate::notice::withdraw(app, area) {")
            .unwrap_or_else(|| panic!("the refund is conditional"));
        let note = body
            .find("crate::watch::note_cards_withdrawn(id)")
            .unwrap_or_else(|| panic!("the watcher is told"));
        assert!(condition < note, "noted only when a card was waiting");
        assert!(
            body[condition..note].matches('}').count() == 0,
            "the note is inside the condition"
        );
    }

    #[test]
    fn no_payload_in_this_module_escapes_the_key_table() {
        // The completeness half, and the half a hand-maintained table cannot
        // supply for itself. A new `Serialize` struct here reaches the frontend
        // through a route `area-kinds.test.ts` says in its own doc it cannot
        // see, so the only thing that can notice one is a control that reads
        // this file. See `payload_keys` for why a regex is defensible as a
        // control when `I-67`'s constraint warns against one as a check.
        assert_payload_coverage(
            "overlay.rs",
            include_str!("overlay.rs"),
            &[
                "StatePayload",
                "AreaPayload",
                "AreasPayload",
                "ActiveMonitorPayload",
                "FlashPayload",
                "PinPayload",
                "OcrPayload",
                "OcrWordPayload",
                "OcrSelectionPayload",
                "FreezeHidePayload",
                "FreezeRevealPayload",
                "RenamePayload",
            ],
            &[],
        );
    }

    /// The overlay window is made by `setup`, not by Tauri from the config.
    ///
    /// `create` decides whether the window takes the keyboard focus as it is
    /// made (`I-457`), and that only holds if Tauri does not make the window
    /// first with its own default. The config also must not carry a `focus`
    /// value: `create` overrides it, so one there would only mislead a reader.
    #[test]
    fn the_overlay_window_is_made_by_setup_not_by_the_config() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap_or_default();
        let windows = config["app"]["windows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let overlay: Vec<_> = windows
            .iter()
            .filter(|window| window["label"] == WINDOW_LABEL)
            .collect();
        assert_eq!(overlay.len(), 1, "one window is the overlay");
        assert_eq!(overlay[0]["create"], false);
        assert!(
            overlay[0].get("focus").is_none(),
            "create decides the focus"
        );
        assert_eq!(overlay[0]["visible"], false, "and it is created hidden");
    }

    /// The termination property of the sync ↔ window-event cycle. Everything
    /// else in this module needs a real window; this one decision does not, and
    /// it is the one whose failure mode is an infinite loop.
    #[test]
    fn matching_bounds_are_never_rewritten() {
        let bounds = Rect::new(-1080, -1080, 5560, 2733);
        assert!(!needs_write(bounds, bounds));
    }

    /// The stray window of `I-451`: a desktop Windows draws a hidden window
    /// that is told `WDA_NONE`, whether or not it was ever shown
    /// (`affinity_write` says where that was measured). So that write always
    /// waits until the window is on screen.
    #[cfg(windows)]
    #[test]
    fn a_hidden_overlay_is_never_told_to_appear_in_recordings() {
        for shown_before in [false, true] {
            assert_eq!(
                affinity_write(true, false, shown_before),
                AffinityWrite::AfterShow,
                "hidden, shown before: {shown_before}"
            );
        }
    }

    /// ADR-0019: the exclusion is in force before the first visible frame. A
    /// rule that put it on after the show would let one frame of the overlay
    /// into somebody's recording.
    #[cfg(windows)]
    #[test]
    fn an_exclusion_is_never_written_after_the_overlay_appears() {
        for visible in [false, true] {
            for shown_before in [false, true] {
                assert_ne!(
                    affinity_write(false, visible, shown_before),
                    AffinityWrite::AfterShow,
                    "visible: {visible}, shown before: {shown_before}"
                );
            }
        }
    }

    /// The startup of a default install: the one write to a hidden window
    /// that Windows answers by drawing nothing, so it does not wait.
    #[cfg(windows)]
    #[test]
    fn a_window_never_shown_is_excluded_at_once() {
        assert_eq!(affinity_write(false, false, false), AffinityWrite::Now);
    }

    /// A window that was shown and hidden again answers a capture as a window
    /// on screen does once it is told to exclude itself, so that write waits
    /// for the show too.
    #[cfg(windows)]
    #[test]
    fn an_exclusion_on_a_window_hidden_again_waits_for_the_show() {
        assert_eq!(
            affinity_write(false, false, true),
            AffinityWrite::BeforeShow
        );
    }

    /// A visible window has nothing to wait for, whichever way the setting
    /// goes: the change in the settings window takes effect as it is made.
    #[cfg(windows)]
    #[test]
    fn a_visible_overlay_is_written_to_at_once() {
        for show_in_recordings in [false, true] {
            for shown_before in [false, true] {
                assert_eq!(
                    affinity_write(show_in_recordings, true, shown_before),
                    AffinityWrite::Now,
                    "show in recordings: {show_in_recordings}, shown before: {shown_before}"
                );
            }
        }
    }

    /// Stands in for the overlay window in the tests below: the two locks the
    /// real one has, and a record of what was done to the window, in order.
    #[cfg(windows)]
    struct FakeOverlay {
        excluded: RwLock<bool>,
        ledger: Mutex<AffinityLedger>,
        done: std::cell::RefCell<Vec<&'static str>>,
        /// Makes every write fail, as `SetWindowDisplayAffinity` does below
        /// Windows 10.0.19041.
        writes_fail: std::cell::Cell<bool>,
        /// Makes the show itself fail.
        show_fails: std::cell::Cell<bool>,
        troubles: std::cell::Cell<u32>,
    }

    #[cfg(windows)]
    impl FakeOverlay {
        fn new() -> Self {
            Self {
                excluded: RwLock::new(false),
                ledger: Mutex::new(AffinityLedger::new()),
                done: std::cell::RefCell::new(Vec::new()),
                writes_fail: std::cell::Cell::new(false),
                show_fails: std::cell::Cell::new(false),
                troubles: std::cell::Cell::new(0),
            }
        }

        fn write(&self, show_in_recordings: bool) -> Result<(), String> {
            if self.writes_fail.get() {
                return Err("the write failed".to_string());
            }
            self.done.borrow_mut().push(if show_in_recordings {
                "WDA_NONE"
            } else {
                "WDA_EXCLUDEFROMCAPTURE"
            });
            Ok(())
        }

        /// The setting is applied, as at startup or from the settings window.
        fn set(&self, show_in_recordings: bool, visible: bool) -> Result<(), String> {
            apply_setting(
                &self.excluded,
                &self.ledger,
                show_in_recordings,
                || Ok(visible),
                |setting| self.write(setting),
            )
        }

        /// The overlay is shown, as a summon does.
        fn show(&self) -> Result<(), String> {
            show_settling(
                &self.excluded,
                &self.ledger,
                || {
                    if self.show_fails.get() {
                        return Err("the show failed".to_string());
                    }
                    self.done.borrow_mut().push("show");
                    Ok(())
                },
                |setting| self.write(setting),
                |_| self.troubles.set(self.troubles.get() + 1),
            )
        }

        /// What was done to the window since the last look.
        fn done(&self) -> Vec<&'static str> {
            self.done.take()
        }

        fn excluded(&self) -> bool {
            *self.excluded.read().unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// `I-451` as the user met it: a hidden start with *Show UP-TAKE in screen
    /// recordings* on. Nothing is written to the hidden window. The first
    /// summon shows it and writes then, and later summons write nothing.
    #[cfg(windows)]
    #[test]
    fn a_hidden_start_with_recordings_on_writes_nothing_until_the_summon() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(true, false), Ok(()));
        assert_eq!(overlay.done(), Vec::<&str>::new());
        assert!(
            !overlay.excluded(),
            "in shot is the answer while it is owed"
        );

        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show", "WDA_NONE"]);
        assert!(!overlay.excluded());

        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show"], "an owed setting is written once");
    }

    /// The startup of a default install is unchanged: excluded before any
    /// show, and a show adds nothing.
    #[cfg(windows)]
    #[test]
    fn a_default_start_is_excluded_before_any_show() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(false, false), Ok(()));
        assert_eq!(overlay.done(), ["WDA_EXCLUDEFROMCAPTURE"]);
        assert!(overlay.excluded());

        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show"]);
        assert!(overlay.excluded());
    }

    /// The setting switched to "exclude" while the overlay is hidden after a
    /// summon: nothing is written to the hidden window, and at the next
    /// summon the exclusion goes on before the window does (ADR-0019).
    #[cfg(windows)]
    #[test]
    fn an_exclusion_owed_to_a_window_hidden_again_goes_on_before_it_appears() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(true, false), Ok(()));
        assert_eq!(overlay.show(), Ok(()));
        overlay.done();

        assert_eq!(overlay.set(false, false), Ok(()));
        assert_eq!(overlay.done(), Vec::<&str>::new());
        assert!(!overlay.excluded(), "not in force until it is written");

        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["WDA_EXCLUDEFROMCAPTURE", "show"]);
        assert!(overlay.excluded());
    }

    /// A setting applied while another is still owed replaces it. The one
    /// that matters is the first half: an exclusion written at once must not
    /// be undone by a `WDA_NONE` left over from before it.
    #[cfg(windows)]
    #[test]
    fn a_newer_setting_replaces_the_one_that_was_owed() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(true, false), Ok(()));
        assert_eq!(overlay.set(false, false), Ok(()));
        assert_eq!(overlay.done(), ["WDA_EXCLUDEFROMCAPTURE"]);
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show"]);
        assert!(overlay.excluded());

        // And the other way, on a window that has now been shown.
        assert_eq!(overlay.set(false, false), Ok(()));
        assert_eq!(overlay.set(true, false), Ok(()));
        assert_eq!(overlay.done(), Vec::<&str>::new());
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show", "WDA_NONE"]);
        assert!(!overlay.excluded());
    }

    /// A change made in the settings window while the overlay is up takes
    /// effect as it is made, both ways.
    #[cfg(windows)]
    #[test]
    fn a_setting_changed_while_the_overlay_is_up_is_written_at_once() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.show(), Ok(()));
        overlay.done();

        assert_eq!(overlay.set(false, true), Ok(()));
        assert_eq!(overlay.done(), ["WDA_EXCLUDEFROMCAPTURE"]);
        assert!(overlay.excluded());

        assert_eq!(overlay.set(true, true), Ok(()));
        assert_eq!(overlay.done(), ["WDA_NONE"]);
        assert!(!overlay.excluded());
    }

    /// Below Windows 10.0.19041 the write fails. At a show that is reported
    /// and the overlay still appears, with the flag saying it is in captures,
    /// so the freeze hides the drawing itself.
    #[cfg(windows)]
    #[test]
    fn a_write_that_fails_at_the_show_is_reported_and_the_overlay_still_appears() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.set(false, false), Ok(()));
        overlay.done();

        overlay.writes_fail.set(true);
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show"]);
        assert_eq!(overlay.troubles.get(), 1);
        assert!(!overlay.excluded());

        // The same for a `WDA_NONE` that fails after the show.
        overlay.writes_fail.set(false);
        assert_eq!(overlay.set(true, false), Ok(()));
        overlay.writes_fail.set(true);
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show"]);
        assert_eq!(overlay.troubles.get(), 2);
        assert!(!overlay.excluded());
    }

    /// A write that fails when the setting is applied is the caller's error,
    /// and the flag is left at "in shot".
    #[cfg(windows)]
    #[test]
    fn a_write_that_fails_at_once_is_returned_and_leaves_the_overlay_in_shot() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(false, false), Ok(()));
        assert!(overlay.excluded());

        overlay.writes_fail.set(true);
        assert!(overlay.set(false, true).is_err());
        assert!(!overlay.excluded());
    }

    /// A show that fails is the caller's error, and nothing that waits for a
    /// visible window is written to one that never appeared. The setting stays
    /// owed, and the window still counts as never shown.
    #[cfg(windows)]
    #[test]
    fn a_show_that_fails_is_returned_and_writes_nothing_after_it() {
        let overlay = FakeOverlay::new();
        assert_eq!(overlay.set(true, false), Ok(()));

        overlay.show_fails.set(true);
        assert!(overlay.show().is_err());
        assert_eq!(overlay.done(), Vec::<&str>::new());

        overlay.show_fails.set(false);
        assert_eq!(overlay.show(), Ok(()));
        assert_eq!(overlay.done(), ["show", "WDA_NONE"]);

        // Never shown, so an exclusion is still the write that does not wait.
        let overlay = FakeOverlay::new();
        overlay.show_fails.set(true);
        assert!(overlay.show().is_err());
        assert_eq!(overlay.set(false, false), Ok(()));
        assert_eq!(overlay.done(), ["WDA_EXCLUDEFROMCAPTURE"]);
    }

    /// A plain window with a caption, created hidden, that belongs to no
    /// framework. The overlay's own style bits, so Windows treats it alike.
    ///
    /// Placed far off every monitor, so a test that shows it draws nothing on
    /// anyone's screen (`I-462`): at (200, 200) every local `cargo test` put a
    /// captioned window on the desktop for about 2.5 s. Windows Graphics
    /// Capture answers for a window there as it does on a monitor.
    ///
    /// Not a tool window, although the overlay has no taskbar button either
    /// (`skipTaskbar`) and showing this one tells the shell about it twice per
    /// run. With `WS_EX_TOOLWINDOW`, the test failed in 2 of 3 runs on a
    /// workstation when it was the first in its process to ask Windows Graphics
    /// Capture, which a normal `cargo test` makes it (second review of `#141`).
    /// Why is not known.
    #[cfg(windows)]
    struct PlainWindow(windows_sys::Win32::Foundation::HWND);

    #[cfg(windows)]
    impl PlainWindow {
        fn new() -> Self {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, WS_CAPTION, WS_CLIPSIBLINGS, WS_SYSMENU,
            };
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let title: Vec<u16> = "UP-TAKE test window\0".encode_utf16().collect();
            // SAFETY: both strings end in a NUL and outlive the call, and every
            // handle argument is null, which the call accepts.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_CAPTION | WS_SYSMENU | WS_CLIPSIBLINGS,
                    30_000,
                    30_000,
                    320,
                    200,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null(), "the test window could not be created");
            Self(hwnd)
        }

        fn visible(&self) -> bool {
            // SAFETY: the handle is this value's own live window.
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.0) != 0 }
        }

        fn show(&self, show: bool) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
            };
            // SAFETY: the handle is this value's own live window.
            unsafe { ShowWindow(self.0, if show { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        }

        /// The display affinity Windows holds for the window, read back.
        fn affinity(&self) -> Option<u32> {
            let mut affinity = 0;
            // SAFETY: the handle is this value's own live window, and
            // `affinity` is a plain integer the call writes.
            let read = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity(
                    self.0,
                    &raw mut affinity,
                )
            };
            (read != 0).then_some(affinity)
        }

        /// Whether the compositor draws the window, asked the one way that
        /// can see it: Windows Graphics Capture accepts a window that is drawn
        /// and refuses a hidden one, whatever `IsWindowVisible` answers.
        fn drawn(&self) -> bool {
            use windows_capture::settings::GraphicsCaptureItemType;
            use windows_capture::window::Window;
            let item: Result<GraphicsCaptureItemType, _> =
                Window::from_raw_hwnd(self.0.cast()).try_into();
            item.is_ok()
        }

        /// Waits up to `within` for [`Self::drawn`] to answer `wanted`, running
        /// the window's messages meanwhile. `true` if it did.
        fn becomes(&self, wanted: bool, within: std::time::Duration) -> bool {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
            };
            let start = std::time::Instant::now();
            loop {
                // SAFETY: `message` is a plain struct the calls fill and read,
                // and it lives for the whole loop body.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    while PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                    {
                        TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                }
                if self.drawn() == wanted {
                    return true;
                }
                if start.elapsed() >= within {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }

        /// Whether the window is hidden now and for the whole of `during`.
        fn stays_hidden(&self, during: std::time::Duration) -> bool {
            !self.becomes(true, during)
        }
    }

    #[cfg(windows)]
    impl Drop for PlainWindow {
        fn drop(&mut self) {
            // SAFETY: the handle is this value's own window, destroyed once.
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
        }
    }

    /// The first row of the table in `affinity_write`'s docs, asked of the
    /// machine it runs on, with a window nobody touched as the control.
    ///
    /// **Ignored by default, because the answer depends on the machine.** A
    /// Windows 11 workstation (build 26200) draws the window told `WDA_NONE`.
    /// On 2026-10-13 GitHub's `windows-latest` runner, then Windows Server
    /// 2025, did not: this test failed there at its first assertion while the
    /// one below it passed, so that runner saw a visible window and drew no
    /// hidden one. That is one run of a runner GitHub is free to change, and
    /// nothing asks it again. The rule is written for the machines that do
    /// draw the window.
    ///
    /// Run it on a workstation when the rule is touched, or to learn whether
    /// a new Windows build still needs it. Nothing makes anyone do that:
    /// `cargo test -p up-take --lib windows_draws_a_hidden_window -- --ignored`
    #[cfg(windows)]
    #[test]
    #[ignore = "asks this machine's compositor, and not every machine draws the hidden window"]
    fn windows_draws_a_hidden_window_told_wda_none_and_not_one_told_to_exclude() {
        let second = std::time::Duration::from_secs(1);
        let untouched = PlainWindow::new();
        let told_none = PlainWindow::new();
        let told_exclude = PlainWindow::new();
        assert_eq!(write_affinity_to(told_none.0, true), Ok(()));
        assert_eq!(write_affinity_to(told_exclude.0, false), Ok(()));

        assert!(
            told_none.becomes(true, 3 * second),
            "a hidden window told WDA_NONE was not drawn: either this probe cannot see a drawn \
             window here, or Windows no longer does what `affinity_write` is written around"
        );
        assert!(untouched.stays_hidden(second));
        assert!(told_exclude.stays_hidden(second));
        for window in [&untouched, &told_none, &told_exclude] {
            assert!(
                !window.visible(),
                "IsWindowVisible answers false throughout"
            );
        }
    }

    /// `I-451` on a real window, from a default start to the setting switched
    /// both ways: what is applied while the window is hidden draws nothing,
    /// the next show writes it, and after a hide the window is hidden.
    ///
    /// **Each read of the affinity is taken where it can fail.** Windows
    /// answers 0, which is `WDA_NONE`, for a window that was shown and then
    /// hidden, whatever was written to it. So the read that looks for
    /// `WDA_NONE` is taken while the window is on screen, on a window that
    /// read as excluded a moment before. The first version read it after the
    /// hide, where it could only pass (review round 1 of `#138`).
    ///
    /// `stays_hidden` before the first show can only fail on a machine that
    /// draws a hidden window told `WDA_NONE` (the test above). On one that
    /// does, breaking the rule turns the affinity read before it red
    /// (*owed, not written*), every time it was tried. `stays_hidden` is a
    /// second net and not a reliable one: with that read taken out, it went red
    /// in some runs and not in others (2026-10-14, the window off every
    /// monitor, `I-462` and the second review of `#141`). The rest holds on any
    /// machine.
    #[cfg(windows)]
    #[test]
    fn the_rule_leaves_a_real_hidden_window_hidden() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
        let second = std::time::Duration::from_secs(1);
        let window = PlainWindow::new();
        let excluded = RwLock::new(false);
        let ledger = Mutex::new(AffinityLedger::new());
        let write = |setting| write_affinity_to(window.0, setting);
        let visible = || Ok(window.visible());
        let show = || {
            window.show(true);
            Ok(())
        };

        // A default start: excluded at once, on a window never shown.
        assert_eq!(
            apply_setting(&excluded, &ledger, false, visible, write),
            Ok(())
        );
        assert_eq!(window.affinity(), Some(WDA_EXCLUDEFROMCAPTURE));

        // The setting switched on while the window is hidden: owed, nothing
        // written, nothing drawn.
        assert_eq!(
            apply_setting(&excluded, &ledger, true, visible, write),
            Ok(())
        );
        assert_eq!(
            window.affinity(),
            Some(WDA_EXCLUDEFROMCAPTURE),
            "owed, not written"
        );
        assert!(window.stays_hidden(second));

        // The show writes it. Read while the window is on screen.
        assert_eq!(
            show_settling(&excluded, &ledger, show, write, |_| {}),
            Ok(())
        );
        assert!(window.visible());
        assert_eq!(window.affinity(), Some(WDA_NONE));
        assert!(window.becomes(true, 3 * second));

        window.show(false);
        assert!(window.becomes(false, 3 * second));
        assert!(window.stays_hidden(second));

        // Switched off again, on a window that has now been shown: owed until
        // the next show, which writes it before the window appears. A hidden
        // window that is told to exclude itself reads 17 at once, so this
        // read fails if the exclusion did not wait.
        assert_eq!(
            apply_setting(&excluded, &ledger, false, visible, write),
            Ok(())
        );
        assert_eq!(window.affinity(), Some(WDA_NONE), "owed, not written");
        assert_eq!(
            show_settling(&excluded, &ledger, show, write, |_| {}),
            Ok(())
        );
        assert_eq!(window.affinity(), Some(WDA_EXCLUDEFROMCAPTURE));
        window.show(false);
    }

    #[test]
    fn a_moved_origin_is_rewritten_even_when_the_size_is_unchanged() {
        // The rearrangement case: same virtual-desktop size, new origin. No
        // resize event fires anywhere, so this comparison is the only thing
        // that notices.
        let before = Rect::new(-1080, -1080, 5560, 2733);
        let after = Rect::new(0, -1080, 5560, 2733);
        assert!(needs_write(before, after));
    }

    #[test]
    fn a_resized_desktop_is_rewritten() {
        let before = Rect::new(0, 0, 2560, 1440);
        let after = Rect::new(0, 0, 4480, 1440);
        assert!(needs_write(before, after));
    }

    /// `type_name` and `armable_type` are hand-maintained inverses across a
    /// wire with no shared schema, and the frontend now styles areas on the
    /// result. A name that resolves to the wrong type would put one type's
    /// visual treatment on another, with nothing failing to say so.
    ///
    /// Both directions are pinned per pair rather than composed through an
    /// unwrap: the workspace denies `expect_used`, and a test module opting
    /// back out for one assertion widens the exemption further than the
    /// assertion is worth.
    #[test]
    fn every_armable_name_round_trips_through_type_name() {
        // `upscale` ADDED 2026-08-21 (roadmap 1.24). **The review of that
        // change drilled this gap:** mutating the arm to
        // `"upscale" => Some(AreaType::Screenshot)` -- pressing `U` and
        // getting a Screenshot area -- left all 329 Rust tests and all 75
        // vitest tests GREEN. `area-kinds.test.ts` does not close it either:
        // it compares extracted NAME SETS and never the variant, so it catches
        // a deleted arm and not a mis-mapped one.
        //
        // The refusing side of this same fact WAS updated in that commit and
        // this accepting side was not, which is OS-F100 in one function.
        for (name, kind) in [
            ("screenshot", AreaType::Screenshot),
            ("filter", AreaType::Filter),
            ("upscale", AreaType::Upscale),
            ("ocr", AreaType::Ocr),
            ("watch", AreaType::Watch),
        ] {
            assert_eq!(armable_type(name), Some(kind), "{name} must arm");
            assert_eq!(type_name(kind), name, "{name} must round trip");
        }
    }

    /// The half that matters. `armable_type` is the gate that stops a frontend
    /// typo becoming an area of a type the app cannot draw, so what it
    /// *refuses* is the property, and a widening that quietly accepted the
    /// other four would be invisible from the accepting side alone.
    #[test]
    fn a_modelled_type_with_no_gesture_is_still_refused() {
        // Two names have LEFT this list, each on the day its roadmap row
        // shipped: `upscale` on 2026-08-21 (roadmap 1.24) and `ocr` on
        // 2026-09-02 (roadmap 1.26). Both are armable now and refusing either
        // would be the defect. The list is still the WHOLE refused set rather
        // than a sample, which is the property the doc above names.
        for name in ["default", "record", "analysis"] {
            assert_eq!(armable_type(name), None, "{name} has no gesture yet");
        }
        assert_eq!(armable_type("Filter"), None, "the wire name is lowercase");
        assert_eq!(armable_type(""), None);
    }

    /// Every wire name, pinned, so a *rename* goes red on this side.
    ///
    /// **The other direction is covered as well, and it is covered elsewhere.**
    /// This doc said *"nothing checks it from the other side"* and *"this test
    /// cannot close that gap"*, which was true until `src/lib/area-kinds.test.ts`
    /// arrived: that test reads this function out of the source and asserts the
    /// frontend's `AreaKind` union lists exactly these names, so a ninth
    /// `AreaType` now fails there (`I-55`).
    ///
    /// Kept as two checks rather than folded into one, because they fail
    /// differently and both answers are useful: this one names the wrong string
    /// at the site that produced it, the other names the list that fell behind.
    #[test]
    fn every_area_type_has_its_wire_name_pinned() {
        for (kind, name) in [
            (AreaType::Default, "default"),
            (AreaType::Screenshot, "screenshot"),
            (AreaType::Record, "record"),
            (AreaType::Ocr, "ocr"),
            (AreaType::Upscale, "upscale"),
            (AreaType::Analysis, "analysis"),
            (AreaType::Filter, "filter"),
            (AreaType::Watch, "watch"),
        ] {
            assert_eq!(type_name(kind), name);
        }
    }
}

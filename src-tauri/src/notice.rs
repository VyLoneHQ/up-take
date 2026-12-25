//! UP-TAKE's own notification cards (`ADR-0054`).
//!
//! A watch area that notices a change says so in a card drawn by UP-TAKE, on
//! the main monitor, or on the area's own monitor if the user chose that
//! (`card_monitor`, `ADR-0054`'s amendment of 2026-11-05), at the anchor the
//! settings name: top centre by default, any of nine since roadmap `1.72`
//! ([`placement`]).
//! Not a Windows toast: at the
//! first real-screen test (2026-11-03) Windows accepted every toast and showed
//! none, and toasts are off on some PCs altogether. The cards show whatever
//! Windows' notification settings are, and follow UP-TAKE's own *Show
//! notifications* setting instead.
//!
//! # The stack
//!
//! The page (`src/routes/notice/+page.svelte`, its rules in
//! `src/lib/notice.ts`) keeps the cards as a stack, the founder's design of
//! 2026-11-03: a card for a new kind (another area, or another moment) goes on
//! top and pushes the others down; the same kind again while its card shows
//! counts up on that card and restarts its lifetime, where it is; each card
//! fades after its own lifetime (six seconds by default; the setting since
//! roadmap `1.72`, sent with each card as [`NoticePayload::linger_ms`]), and
//! the cards below move up into the gap.
//! [`NoticePayload::kind`] is what "the same kind" means.
//!
//! # The windows
//!
//! One window per monitor, labelled [`label_for`], made for its monitor's first
//! card and reused after: transparent, without a frame, always on top, out of
//! the taskbar, and **never focused**. It takes a click (to close a card) but
//! never the keyboard, so a card appearing while the user types does not take
//! their keystrokes. It follows the overlay's capture policy (`ADR-0019`): with
//! *Show UP-TAKE in screen recordings* off it is excluded from capture, which
//! also keeps it out of a watch area's own readings.
//!
//! The page sizes its window to its stack through [`notice_resize`]: at once
//! when the stack grows, and only after an exit animation when it shrinks, so
//! no card is clipped while it moves. A height of zero hides the window.
//!
//! # Handing cards over
//!
//! Cards wait in a queue per window until its page takes them
//! ([`notice_take`]); the event only says there is something to take. So a
//! card sent before the page has loaded is not lost, and no card is shown
//! twice. The text says which moment it was and never what an area read.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use uptake_core::geometry::{Monitor, Rect};

/// Every notification window's label starts with this;
/// `capabilities/notice.json` grants the pattern.
pub const LABEL_PREFIX: &str = "notice-";

/// The event that tells a page it has cards to take.
const NOTICE_EVENT: &str = "notice://ready";

/// The window's width in logical pixels; the page lays the stack out inside it.
const WIDTH: f64 = 392.0;

/// How far below the monitor's top edge the stack starts, in logical pixels.
const TOP_MARGIN: f64 = 12.0;

/// How many cards wait for a page at most. Far more than it shows (the page
/// keeps five); a page that never loads must not grow this without bound.
const QUEUE_LIMIT: usize = 32;

/// One card to show. The page writes it as `<name> // <area type> · <event>`,
/// or `<area type> · <event>` for an area with no name: the founder's format
/// of 2026-11-03, and the default for every card an area raises.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoticePayload {
    /// What makes two cards "the same": the area and the moment. A card of a
    /// kind already on show counts up there instead of adding a card.
    pub kind: String,
    /// The name the user gave the area, if any.
    pub name: Option<String>,
    /// The area's type, as the card says it ("Watch area").
    pub area_type: String,
    /// What happened, as the card says it ("changed").
    pub event: String,
    /// The type's colour in the legend (`#lib/tones`): `watch`, `filter`,
    /// `upscale`, `text` or `accent`. The card is drawn in it.
    pub tone: &'static str,
    /// The cards' theme by the setting: `system`, `light` or `dark`
    /// (roadmap `1.72`).
    pub theme: &'static str,
    /// The cards' size by the setting, in percent of the normal card.
    pub size_percent: u8,
    /// How long the card stays after its last event, in ms, by the setting.
    pub linger_ms: u32,
    /// Not a card: every card of the area goes, its notifications having been
    /// switched off ([`withdraw`], roadmap `1.81`). `kind` is then the start
    /// every kind of that area has. In the queue with the cards, so the page
    /// meets it in the order things happened.
    pub withdraws: bool,
}

/// What an area raises: everything a card needs, from whichever area type.
#[derive(Debug, Clone)]
pub struct Raised {
    /// The area's id, for [`kind_of`].
    pub area: u64,
    /// Where the area is, for the monitor the card goes on.
    pub bounds: Rect,
    /// Its name, if the user gave it one.
    pub name: Option<String>,
    /// Its type, as the card says it.
    pub area_type: &'static str,
    /// Its type's colour in the legend.
    pub tone: &'static str,
    /// A stable word for the moment, for [`kind_of`] ("changed").
    pub moment: String,
    /// The moment, as the card says it.
    pub event: String,
}

/// Cards waiting for their window's page, by window label.
static QUEUES: Mutex<Option<HashMap<String, Vec<NoticePayload>>>> = Mutex::new(None);

/// The window label for the monitor at `bounds`: one window, one stack, per
/// monitor. From the monitor's position, which is what tells two monitors
/// apart in the virtual desktop. Letters and digits only (`n` for a negative
/// coordinate), as a window label must be.
#[must_use]
pub fn label_for(bounds: Rect) -> String {
    let part = |value: i32| {
        if value < 0 {
            format!("n{}", value.unsigned_abs())
        } else {
            value.to_string()
        }
    };
    format!(
        "{LABEL_PREFIX}{}x{}",
        part(bounds.origin.x),
        part(bounds.origin.y)
    )
}

/// The card's kind for an area and a moment.
#[must_use]
pub fn kind_of(area: u64, moment: &str) -> String {
    format!("{area}:{moment}")
}

/// The moment of the card that says a new snapshot was taken.
pub const SNAPSHOT_TAKEN_MOMENT: &str = "snapshot-taken";

/// How much wider (and larger) a card is than the normal one, for a size in
/// percent: kept inside the slider's range, so a stale or hostile value from a
/// page cannot make a window of no width or of the whole desktop.
#[must_use]
pub fn size_factor(size_percent: u8) -> f64 {
    let (low, high) = crate::settings::NOTICE_SIZE_PERCENT;
    f64::from(size_percent.clamp(low, high)) / 100.0
}

/// Where the window goes for a stack `height_logical` tall, at the anchor
/// the settings name (roadmap `1.72`): along an edge it keeps [`TOP_MARGIN`]
/// from it, centred it is centred; a stack at the bottom grows upwards. Sized
/// for the monitor's scale and the cards' size. Physical pixels, as `(x, y,
/// width, height)`. The width and height are clamped to the monitor.
#[must_use]
pub fn placement(
    monitor: &Monitor,
    height_logical: f64,
    (up_down, across): (crate::settings::NoticeUpDown, crate::settings::NoticeAcross),
    size_percent: u8,
) -> (i32, i32, u32, u32) {
    use crate::settings::{NoticeAcross, NoticeUpDown};
    let scale = if monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    let bounds = monitor.bounds;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let width =
        ((WIDTH * size_factor(size_percent) * scale).round() as u32).min(bounds.size.width.max(1));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let height = ((height_logical.max(0.0) * scale).round() as u32).min(bounds.size.height);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let margin = (TOP_MARGIN * scale).round() as u32;
    // Room left over on each axis, and the margin kept only where it fits.
    let spare_x = bounds.size.width - width;
    let spare_y = bounds.size.height - height;
    let edge = |spare: u32| margin.min(spare);
    let x = match across {
        NoticeAcross::Left => edge(spare_x),
        NoticeAcross::Centre => spare_x / 2,
        NoticeAcross::Right => spare_x - edge(spare_x),
    };
    let y = match up_down {
        NoticeUpDown::Top => edge(spare_y),
        NoticeUpDown::Middle => spare_y / 2,
        NoticeUpDown::Bottom => spare_y - edge(spare_y),
    };
    #[allow(clippy::cast_possible_wrap)]
    (
        bounds.origin.x + x as i32,
        bounds.origin.y + y as i32,
        width,
        height,
    )
}

/// The monitor a card for an area at `bounds` goes on, by the setting: the
/// main monitor (the one at the desktop's origin, which is Windows' primary;
/// else the first), or the area's own ([`monitor_for`]). `None` with no
/// monitor at all.
#[must_use]
pub fn card_monitor(
    bounds: Rect,
    monitors: &[Monitor],
    on: crate::settings::NoticesOn,
) -> Option<Monitor> {
    match on {
        crate::settings::NoticesOn::MainMonitor => monitors
            .iter()
            .find(|monitor| {
                monitor
                    .bounds
                    .contains(uptake_core::geometry::Point::new(0, 0))
            })
            .or_else(|| monitors.first())
            .copied(),
        crate::settings::NoticesOn::AreasMonitor => monitor_for(bounds, monitors),
    }
}

/// The monitor that holds most of an area at `bounds`, else the first.
/// `None` with no monitor at all.
#[must_use]
pub fn monitor_for(bounds: Rect, monitors: &[Monitor]) -> Option<Monitor> {
    monitors
        .iter()
        .max_by_key(|monitor| {
            monitor.bounds.intersection(bounds).map_or(0, |shared| {
                u64::from(shared.size.width) * u64::from(shared.size.height)
            })
        })
        .copied()
}

/// The card for what an area raised.
#[must_use]
pub fn payload_of(raised: Raised) -> NoticePayload {
    let settings = crate::settings::current();
    NoticePayload {
        kind: kind_of(raised.area, &raised.moment),
        name: raised.name,
        area_type: raised.area_type.to_string(),
        event: raised.event,
        tone: raised.tone,
        theme: settings.notice_theme.name(),
        size_percent: settings.notice_size_percent,
        linger_ms: u32::from(settings.notice_seconds) * 1000,
        withdraws: false,
    }
}

/// The area id and moment of the sample card the settings window shows
/// while a card setting changes ([`preview`]). No real area has id 0, so no
/// real card is ever "the same kind" as the sample; the page replaces the
/// sample in place instead of counting it up (`SAMPLE_KIND` in
/// `src/lib/notice.ts`).
const SAMPLE_AREA: u64 = 0;
const SAMPLE_MOMENT: &str = "sample";

/// Where the last sample card went and when it goes, so the next one can take
/// it away if it is going to another monitor.
static SAMPLE_ON: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);

/// The sample card, made by the path a real card is made by ([`payload_of`]),
/// so its look cannot drift from a real card's.
#[must_use]
fn sample_raised(bounds: Rect) -> Raised {
    Raised {
        area: SAMPLE_AREA,
        bounds,
        name: Some(crate::strings::text(crate::strings::Text::NoticeSampleName).to_string()),
        area_type: crate::strings::text(crate::strings::Text::NoticeSampleBody),
        tone: "accent",
        moment: SAMPLE_MOMENT.to_string(),
        event: String::new(),
    }
}

/// Shows a sample card as the settings now say a real one would look and
/// where it would sit, replacing the sample already on show; it goes by itself
/// after the chosen time. `settings_bounds` is where the settings window is,
/// for *Show cards on* "the area's monitor". It goes through the queue and
/// the window a real card does, and nothing a real event does: no sound, no
/// history, no counter. Shown whether or not *Show notifications* is on,
/// because the user is choosing how the cards will look.
pub fn preview(app: &AppHandle, settings_bounds: Rect) {
    let settings = crate::settings::current();
    let Some(monitor) = card_monitor(
        settings_bounds,
        &crate::overlay::monitors_cached(),
        settings.notices_on,
    ) else {
        return;
    };
    let label = label_for(monitor.bounds);
    let card = payload_of(sample_raised(settings_bounds));
    let ends =
        std::time::Instant::now() + std::time::Duration::from_millis(u64::from(card.linger_ms));
    // A sample left on another monitor (the choice of monitor changed) is
    // sent away at once, so there is never one on each.
    let previous = SAMPLE_ON
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace((label.clone(), ends));
    if let Some((old, old_ends)) = previous
        && old != label
    {
        // Still queued there: take it out, so the window it was for shows
        // nothing, however the calls interleave with the main thread. Already
        // taken by its page: send it away with a one-millisecond card.
        let queued = drop_queued_sample(&old);
        if !queued
            && old_ends > std::time::Instant::now()
            && let (Some(_), Some(old_monitor)) = (app.get_webview_window(&old), monitor_of(&old))
        {
            let mut gone = card.clone();
            gone.linger_ms = 1;
            enqueue(&old, gone);
            wake_on_main(app, old, old_monitor);
        }
    }
    enqueue(&label, card);
    wake_on_main(app, label, monitor);
}

/// Whether any card waits in `label`'s queue.
fn has_queued(label: &str) -> bool {
    QUEUES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|queues| queues.get(label))
        .is_some_and(|queue| !queue.is_empty())
}

/// Takes the sample card out of `label`'s queue before its page has taken it
/// (review of `#198`, round 8): a sample queued for a window not yet made
/// would otherwise make that window when the main thread gets to it, after the
/// sample has moved to another monitor.
fn drop_queued_sample(label: &str) -> bool {
    let sample = kind_of(SAMPLE_AREA, SAMPLE_MOMENT);
    let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(queue) = queues.as_mut().and_then(|queues| queues.get_mut(label)) else {
        return false;
    };
    let before = queue.len();
    queue.retain(|card| card.kind != sample);
    queue.len() != before
}

/// Window work belongs on the main thread; callers may be on any.
fn wake_on_main(app: &AppHandle, label: String, monitor: Monitor) {
    let app_for_main = app.clone();
    let scheduled = app.run_on_main_thread(move || {
        if let Err(error) = wake_page(&app_for_main, &label, &monitor) {
            crate::diagnostics::trouble("notice: the card could not be shown", &error);
        }
    });
    if let Err(error) = scheduled {
        crate::diagnostics::trouble("notice: the card could not be scheduled", &error);
    }
}

/// Adds `card` to `label`'s queue, dropping the oldest card past
/// [`QUEUE_LIMIT`]. A withdrawal is never dropped: the page would go on
/// showing cards of an area whose notifications are off (review of `#224`,
/// round 2). Nor does one take a card's place in the limit (round 3); there
/// is at most one an area, so the queue stays bounded.
fn enqueue(label: &str, card: NoticePayload) {
    let mut queues = QUEUES.lock().unwrap_or_else(PoisonError::into_inner);
    let queue = queues
        .get_or_insert_with(HashMap::new)
        .entry(label.to_string())
        .or_default();
    queue.push(card);
    if queue.iter().filter(|card| !card.withdraws).count() > QUEUE_LIMIT
        && let Some(oldest) = queue.iter().position(|card| !card.withdraws)
    {
        queue.remove(oldest);
    }
}

/// Shows a card for what an area raised, unless the user switched UP-TAKE's
/// notifications off. Never blocks the caller on the page.
pub fn show(app: &AppHandle, raised: Raised) {
    if !crate::settings::current().notifications {
        return;
    }
    let Some(monitor) = card_monitor(
        raised.bounds,
        &crate::overlay::monitors_cached(),
        crate::settings::current().notices_on,
    ) else {
        return;
    };
    let label = label_for(monitor.bounds);
    enqueue(&label, payload_of(raised));
    // The watcher calls from its own thread.
    wake_on_main(app, label, monitor);
}

/// Takes area `area`'s cards out of `queue`; when a page may be showing some
/// (`on_page`), queues the word that they go. Says whether it took a card that
/// was still waiting, which no page had drawn.
fn withdraw_from(queue: &mut Vec<NoticePayload>, area: u64, on_page: bool) -> bool {
    let kinds = kind_of(area, "");
    // The confirmation of a new snapshot spent no burst's card (review of
    // `#224`, round 16), so it is not one that was taken back.
    let confirmation = kind_of(area, SNAPSHOT_TAKEN_MOMENT);
    let waiting = queue
        .iter()
        .any(|card| !card.withdraws && card.kind.starts_with(&kinds) && card.kind != confirmation);
    queue.retain(|card| !card.kind.starts_with(&kinds));
    if on_page {
        queue.push(NoticePayload {
            kind: kinds,
            name: None,
            area_type: String::new(),
            event: String::new(),
            tone: "accent",
            theme: "system",
            size_percent: 100,
            linger_ms: 1,
            withdraws: true,
        });
    }
    waiting
}

/// [`withdraw_from`] for every queue there is and every page in `pages`, by
/// window label. Says whether any queue held a card that was still waiting.
fn withdraw_everywhere(
    queues: &mut HashMap<String, Vec<NoticePayload>>,
    area: u64,
    pages: &[String],
) -> bool {
    for label in pages {
        queues.entry(label.clone()).or_default();
    }
    let mut waiting = false;
    for (label, queue) in queues {
        waiting |= withdraw_from(queue, area, pages.contains(label));
    }
    waiting
}

/// Takes every card of area `area` away, waiting or on screen: its
/// notifications were switched off, and off is none at all (the founder,
/// 2026-12-23, roadmap `1.81`). Every card window there is, not only those of
/// the monitors as they are now: a window made before the monitors were
/// rearranged keeps its label and its cards (review of `#224`, round 4).
/// Says whether a card was still waiting in a queue: one that no page had
/// drawn, which nobody saw.
pub fn withdraw(app: &AppHandle, area: u64) -> bool {
    let windows: Vec<_> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with(LABEL_PREFIX))
        .collect();
    let pages: Vec<String> = windows.iter().map(|(label, _)| label.clone()).collect();
    let waiting = withdraw_everywhere(
        QUEUES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new),
        area,
        &pages,
    );
    for (_, window) in windows {
        if let Err(error) = window.emit(NOTICE_EVENT, ()) {
            crate::diagnostics::trouble(
                "notice: a page could not be told that cards go",
                &error.to_string(),
            );
        }
    }
    waiting
}

/// Makes `label`'s window if it is not there yet (hidden: its page shows it
/// once it has sized itself), and tells its page there are cards to take.
fn wake_page(app: &AppHandle, label: &str, monitor: &Monitor) -> Result<(), String> {
    let window = match app.get_webview_window(label) {
        Some(window) => window,
        // Nothing queued (its sample was taken back, or its card already
        // taken): no window is made to show nothing.
        None if !has_queued(label) => return Ok(()),
        None => {
            let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("notice/".into()))
                .title("UP-TAKE")
                .transparent(true)
                .decorations(false)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .focusable(false)
                .visible(false)
                .build()
                .map_err(|error| format!("could not make the notice window: {error}"))?;
            place(
                &window,
                monitor,
                0.0,
                crate::settings::current().notice_size_percent,
            )?;
            window
        }
    };
    window
        .emit(NOTICE_EVENT, ())
        .map_err(|error| format!("could not wake the notice page: {error}"))
}

/// Each shown card window's last stack height and the card size its page
/// draws, by label, so a change of the anchor in the settings can move a
/// stack already on screen ([`reposition`], review of `#198`, round 2).
static SHOWN: Mutex<Option<HashMap<String, (f64, u8)>>> = Mutex::new(None);

/// Records `label` as shown at `at` (stack height and card size), or forgets
/// it with `None`.
fn set_shown(label: &str, at: Option<(f64, u8)>) {
    let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let shown = shown.get_or_insert_with(HashMap::new);
    match at {
        Some(at) => {
            shown.insert(label.to_string(), at);
        }
        None => {
            shown.remove(label);
        }
    }
}

/// Whether `label`'s window is on screen with cards.
fn is_shown(label: &str) -> bool {
    SHOWN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|shown| shown.contains_key(label))
}

/// Sizes and places `window` for a stack `height` logical pixels tall, drawn
/// at `size` by its page, at the anchor the settings name now; shows it
/// without focus, or hides it at zero.
fn place(
    window: &tauri::WebviewWindow,
    monitor: &Monitor,
    height: f64,
    size_percent: u8,
) -> Result<(), String> {
    let settings = crate::settings::current();
    let (x, y, width, physical_height) = placement(
        monitor,
        height,
        (settings.notice_up_down, settings.notice_across),
        size_percent,
    );
    if physical_height != 0 {
        set_shown(window.label(), Some((height, size_percent)));
    }
    if physical_height == 0 {
        return hide_shown(window);
    }
    // Listed before it is drawn there, so no reading sees it unlisted.
    own_window_at(window.label(), Rect::new(x, y, width, physical_height));
    window
        .set_size(tauri::PhysicalSize::new(width, physical_height))
        .map_err(|error| format!("could not size the notice window: {error}"))?;
    window
        .set_position(tauri::PhysicalPosition::new(x, y))
        .map_err(|error| format!("could not place the notice window: {error}"))?;
    #[cfg(windows)]
    {
        let hwnd = window
            .hwnd()
            .map_err(|error| format!("could not get the notice window handle: {error}"))?
            .0;
        let show_in_recordings = crate::settings::current().show_in_screen_recordings;
        if let Err(error) = crate::overlay::write_affinity_to(hwnd, show_in_recordings) {
            crate::diagnostics::trouble("notice: capture policy not applied", &error);
        }
        show_without_focus(hwnd);
    }
    #[cfg(not(windows))]
    window
        .show()
        .map_err(|error| format!("could not show the notice window: {error}"))?;
    Ok(())
}

/// Shows the window on top without activating it, so the program the user is
/// typing into keeps the keyboard. `WS_EX_NOACTIVATE` also keeps a click on
/// the card from activating it.
#[cfg(windows)]
fn show_without_focus(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    // SAFETY: `hwnd` is this process's live notice window, valid for the
    // duration of these calls, which only read and set its styles and z-order.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        #[allow(clippy::cast_possible_wrap)]
        let wanted = style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST) as isize;
        if wanted != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Hides a window that [`show_without_focus`] showed, the same way: with
/// `ShowWindow` itself. tao's own hide does nothing to it, because tao hides a
/// window only when its own record says it is visible, and a raw `ShowWindow`
/// leaves that record at hidden. So an emptied stack stayed on screen, clear
/// and topmost, where it could still be the window under the pointer
/// (`I-478`'s cause, measured by a drill against tao 0.37.1).
pub(crate) fn hide_shown(window: &tauri::WebviewWindow) -> Result<(), String> {
    own_window_gone(window.label());
    set_shown(window.label(), None);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        let hwnd = window
            .hwnd()
            .map_err(|error| format!("could not get the notice window handle: {error}"))?
            .0;
        // SAFETY: `hwnd` is this process's live window; this only hides it.
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        Ok(())
    }
    #[cfg(not(windows))]
    window
        .hide()
        .map_err(|error| format!("could not hide the notice window: {error}"))
}

/// *Show UP-TAKE in screen recordings* changed: gives every card window and
/// the settings panel on screen the new capture policy at once (review of `#160`, round 2). Each
/// card is given the policy when it is placed, so without this a card on
/// screen at the change kept the old one: in recordings after the user turned
/// that off, until the stack next moved.
///
/// Hidden windows are left alone and get the policy when next placed: a
/// hidden window told `WDA_NONE` is drawn by Windows (`I-451`).
#[cfg(windows)]
pub fn apply_capture_policy(app: &AppHandle, show_in_recordings: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let mut failed = Vec::new();
    for (label, window) in app.webview_windows() {
        if !(label.starts_with(LABEL_PREFIX) || label == crate::panel::LABEL) {
            continue;
        }
        let Ok(hwnd) = window.hwnd() else {
            continue;
        };
        // SAFETY: reads the visibility of this process's own live window.
        if unsafe { IsWindowVisible(hwnd.0) } == 0 {
            continue;
        }
        if let Err(error) = crate::overlay::write_affinity_to(hwnd.0, show_in_recordings) {
            failed.push(format!("{label}: {error}"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "capture policy not applied to {}",
            failed.join("; ")
        ))
    }
}

/// One of UP-TAKE's own windows outside the overlay (a card stack, the
/// settings panel): where it is, or where it was and since when.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OwnWindow {
    label: String,
    rect: Rect,
    gone_at: Option<std::time::Instant>,
}

/// Where UP-TAKE's own windows are, for a watch reading to leave them out of
/// its comparison (`I-480`, review of `#160`, round 1): with *Show UP-TAKE in
/// screen recordings* on they are in every capture, and a card over a watch
/// area read as a change could raise the next card.
static OWN_WINDOWS: Mutex<Vec<OwnWindow>> = Mutex::new(Vec::new());

/// How long a window's old place stays listed after it moves or hides: a
/// reading's frame can be older than the move by up to
/// `uptake_capture::warm::WATCH_FRAME_INTERVAL` (about 33 ms), and
/// a reading takes a moment more. A second leaves room for both.
const GONE_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// `label`'s window is now at `rect`, physical desktop pixels.
pub fn own_window_at(label: &str, rect: Rect) {
    let mut list = OWN_WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
    moved_to(&mut list, label, rect, std::time::Instant::now());
}

/// `label`'s window is hidden.
pub fn own_window_gone(label: &str) {
    let mut list = OWN_WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
    retire(&mut list, label, std::time::Instant::now());
}

/// Where UP-TAKE's own windows are, or were less than [`GONE_GRACE`] ago.
pub fn own_windows() -> Vec<Rect> {
    let mut list = OWN_WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
    listed(&mut list, std::time::Instant::now())
}

/// [`own_window_at`]'s rule: the old place is retired, unless it is the same.
fn moved_to(list: &mut Vec<OwnWindow>, label: &str, rect: Rect, now: std::time::Instant) {
    if list
        .iter()
        .any(|own| own.label == label && own.gone_at.is_none() && own.rect == rect)
    {
        return;
    }
    retire(list, label, now);
    list.push(OwnWindow {
        label: label.to_string(),
        rect,
        gone_at: None,
    });
}

fn retire(list: &mut [OwnWindow], label: &str, now: std::time::Instant) {
    for own in list
        .iter_mut()
        .filter(|own| own.label == label && own.gone_at.is_none())
    {
        own.gone_at = Some(now);
    }
}

/// Where UP-TAKE's own windows are on screen right now: [`own_windows`]
/// without the ones that have just gone.
pub fn own_windows_on_screen() -> Vec<Rect> {
    let list = OWN_WINDOWS.lock().unwrap_or_else(PoisonError::into_inner);
    list.iter()
        .filter(|own| own.gone_at.is_none())
        .map(|own| own.rect)
        .collect()
}

/// [`own_windows`]'s rule: drops what has been gone for [`GONE_GRACE`].
fn listed(list: &mut Vec<OwnWindow>, now: std::time::Instant) -> Vec<Rect> {
    list.retain(|own| {
        own.gone_at
            .is_none_or(|at| now.saturating_duration_since(at) < GONE_GRACE)
    });
    list.iter().map(|own| own.rect).collect()
}

/// Where the keyboard goes back to after a card's window took it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusBack {
    /// The overlay, while the user places areas: placing listens for its keys
    /// (`Esc`, the type letters) through the overlay's own window.
    Overlay,
    /// The window that had the keyboard when the pointer came onto the stack.
    Window(isize),
    /// Nothing known to give it back to.
    Nothing,
}

/// The rule, apart so it is tested: while placing, the overlay; otherwise the
/// window that had the keyboard before the pointer came onto the stack.
#[must_use]
pub const fn focus_back(placing: bool, before: Option<isize>) -> FocusBack {
    if placing {
        FocusBack::Overlay
    } else if let Some(window) = before {
        FocusBack::Window(window)
    } else {
        FocusBack::Nothing
    }
}

/// The window that had the keyboard when the pointer last came onto a stack,
/// as a raw handle (0 for none). Read by [`give_focus_back`].
static FOCUS_BEFORE: Mutex<isize> = Mutex::new(0);

/// IPC surface: the pointer came onto the stack. Remembers which window has
/// the keyboard, so a click on a card can give it back. The founder found the
/// gap at the rig, 2026-11-03: a click on a card while placing left placing
/// deaf to every key, `Esc` included, because the card's window had taken the
/// keyboard and the placement hook leaves a key alone while UP-TAKE has it.
#[tauri::command]
pub fn notice_hover(window: tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        // SAFETY: reads window-manager state only.
        let foreground = unsafe { GetForegroundWindow() } as isize;
        let own = window.hwnd().map_or(0, |hwnd| hwnd.0 as isize);
        if foreground != 0 && foreground != own {
            *FOCUS_BEFORE.lock().unwrap_or_else(PoisonError::into_inner) = foreground;
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// A card's window received the keyboard (a click on it): give the keyboard
/// back by [`focus_back`], and keep the stack above whatever took it back.
///
/// `ADR-0054`'s *Revisit if* names a card taking focus from the program
/// underneath. That fired at the founder's rig on 2026-11-03 and was answered
/// here and in the window's build (unfocusable, `WS_EX_NOACTIVATE`) without
/// changing the decision; the ADR records it.
pub fn give_focus_back(app: &AppHandle, window: &tauri::Window) {
    let placing = *app
        .state::<Mutex<crate::overlay_state::OverlayState>>()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        == crate::overlay_state::OverlayState::Placement;
    let before = match *FOCUS_BEFORE.lock().unwrap_or_else(PoisonError::into_inner) {
        0 => None,
        hwnd => Some(hwnd),
    };
    match focus_back(placing, before) {
        FocusBack::Overlay => {
            if let Some(overlay) = app.get_webview_window(crate::overlay::WINDOW_LABEL)
                && let Err(error) = overlay.set_focus()
            {
                crate::diagnostics::trouble(
                    "notice: could not give the overlay its keyboard back",
                    &error,
                );
            }
        }
        #[cfg(windows)]
        FocusBack::Window(hwnd) => {
            use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
            // SAFETY: a handle read from the window manager moments ago; a
            // window that has since closed makes the call fail harmlessly.
            unsafe {
                SetForegroundWindow(hwnd as windows_sys::Win32::Foundation::HWND);
            }
        }
        #[cfg(not(windows))]
        FocusBack::Window(_) => {}
        FocusBack::Nothing => {}
    }
    // Only a window that is showing cards comes back up: a hidden one stays so.
    #[cfg(windows)]
    if is_shown(window.label())
        && let Ok(hwnd) = window.hwnd()
    {
        show_without_focus(hwnd.0);
    }
}

/// The monitor a notice window belongs to, from its label.
fn monitor_of(label: &str) -> Option<Monitor> {
    crate::overlay::monitors_cached()
        .into_iter()
        .find(|monitor| label_for(monitor.bounds) == label)
}

/// What each notice window's page was handed by its latest first read (kinds
/// of cards, not the words that take them back): the page reads twice, and
/// skips a card of the first that a withdrawal in the second takes, never
/// drawing it.
static FIRST_READ: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

/// The areas whose card in `first` a withdrawal in `second` takes: the page
/// read both answers together and skipped that card, so nobody saw it. The
/// confirmation of a new snapshot spent no burst's card, so it is not one.
fn skipped_areas(first: &[String], second: &[NoticePayload]) -> Vec<u64> {
    let mut areas = Vec::new();
    for word in second.iter().filter(|card| card.withdraws) {
        let Some(area) = word
            .kind
            .strip_suffix(':')
            .and_then(|digits| digits.parse::<u64>().ok())
        else {
            continue;
        };
        let confirmation = kind_of(area, SNAPSHOT_TAKEN_MOMENT);
        if first
            .iter()
            .any(|kind| kind.starts_with(&word.kind) && *kind != confirmation)
            && !areas.contains(&area)
        {
            areas.push(area);
        }
    }
    areas
}

/// IPC surface: the cards waiting for the calling window's page, oldest
/// first. Taking them empties the queue. `second` is true for the page's
/// second read of one batch, which is where a card it already holds can be
/// skipped: that card is one nobody saw, and so gives back the burst's one
/// card, like one withdrawn while it waited.
#[tauri::command]
#[must_use]
pub fn notice_take(window: tauri::WebviewWindow, second: Option<bool>) -> Vec<NoticePayload> {
    let cards = QUEUES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|queues| queues.remove(window.label()))
        .unwrap_or_default();
    let skipped = {
        let mut reads = FIRST_READ.lock().unwrap_or_else(PoisonError::into_inner);
        let reads = reads.get_or_insert_with(HashMap::new);
        if second == Some(true) {
            let first = reads.remove(window.label()).unwrap_or_default();
            skipped_areas(&first, &cards)
        } else {
            reads.insert(
                window.label().to_string(),
                cards
                    .iter()
                    .filter(|card| !card.withdraws)
                    .map(|card| card.kind.clone())
                    .collect(),
            );
            Vec::new()
        }
    };
    if !skipped.is_empty() {
        let app = window.app_handle();
        let store = app.state::<Mutex<uptake_core::area::AreaStore>>();
        let store = store.lock().unwrap_or_else(PoisonError::into_inner);
        for area in store.iter().filter(|area| skipped.contains(&area.id.get())) {
            crate::watch::note_cards_withdrawn(area.id);
        }
    }
    cards
}

/// IPC surface: the page's stack is `height` logical pixels tall now, drawn
/// at `size_percent` (the size the page draws its cards in, so the window is
/// as wide as they are, review of `#198`, round 2); size the window to it, or
/// hide it at zero. No size is the setting's.
/// `async`, so it runs off the event-loop thread: a card's page asks for this
/// when a card is clicked away or expires, which can happen while the user is
/// dragging another window of ours in the event loop's own move loop.
#[tauri::command(async)]
pub fn notice_resize(
    window: tauri::WebviewWindow,
    height: f64,
    size_percent: Option<u8>,
) -> Result<(), String> {
    if !window.label().starts_with(LABEL_PREFIX) {
        return Err("not a notice window".to_string());
    }
    let Some(monitor) = monitor_of(window.label()) else {
        // Its monitor is gone: nothing to show it on.
        return hide_shown(&window);
    };
    let size_percent = size_percent.unwrap_or(crate::settings::current().notice_size_percent);
    place(&window, &monitor, height, size_percent)
}

/// Moves every card stack on screen to the anchor the settings name now, at
/// its last height and size: a stack shown while the user changes the
/// position moves with it rather than at its next card (review of `#198`,
/// round 2). Called after a settings save, as [`apply_capture_policy`] is.
pub fn reposition(app: &AppHandle) -> Result<(), String> {
    let shown: Vec<(String, (f64, u8))> = SHOWN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|shown| {
            shown
                .iter()
                .map(|(label, at)| (label.clone(), *at))
                .collect()
        })
        .unwrap_or_default();
    let mut failed = Vec::new();
    for (label, (height, size_percent)) in shown {
        let (Some(window), Some(monitor)) = (app.get_webview_window(&label), monitor_of(&label))
        else {
            continue;
        };
        if let Err(error) = place(&window, &monitor, height, size_percent) {
            failed.push(format!("{label}: {error}"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("cards not moved: {}", failed.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LABEL_PREFIX, NoticePayload, QUEUE_LIMIT, SAMPLE_AREA, SAMPLE_MOMENT, kind_of, label_for,
        monitor_for, payload_of, placement, sample_raised,
    };
    use crate::payload_keys::{assert_keys, assert_payload_coverage};
    use crate::settings::{NoticeAcross, NoticeUpDown};
    use uptake_core::geometry::{Monitor, Rect};

    fn monitor(x: i32, y: i32, width: u32, height: u32, scale: f64) -> Monitor {
        Monitor::new(Rect::new(x, y, width, height), scale)
    }

    /// The sample card is a card by the real path, of a kind no real card has
    /// (the page keeps `SAMPLE_KIND` in step: `src/lib/notice.ts`), with no
    /// event so the page draws no separator after its body.
    #[test]
    fn the_sample_card_is_of_its_own_kind_and_says_it_is_a_sample() {
        let card = payload_of(sample_raised(Rect::new(0, 0, 10, 10)));
        assert_eq!(card.kind, "0:sample");
        assert_eq!(card.kind, kind_of(SAMPLE_AREA, SAMPLE_MOMENT));
        assert_eq!(card.event, "");
        assert!(card.name.is_some_and(|name| !name.is_empty()));
        assert!(!card.area_type.is_empty());
        // A real area's id is never 0, so no real card is of this kind.
        assert_ne!(kind_of(1, SAMPLE_MOMENT), card.kind);
    }

    fn queued_kinds(label: &str) -> Vec<String> {
        super::QUEUES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|queues| queues.get(label))
            .map(|queue| queue.iter().map(|card| card.kind.clone()).collect())
            .unwrap_or_default()
    }

    /// Every way a card window is hidden forgets it in the shown registry, so
    /// a later re-anchor cannot show an empty window where a monitor came back
    /// (review of `#198`, round 9). The hide in `notice_resize` for a monitor
    /// that is gone does not pass `place`, so the forgetting is in `hide_shown`.
    #[test]
    fn hiding_a_card_window_forgets_it_as_shown() {
        let source = include_str!("notice.rs");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        let from = code.find("pub(crate) fn hide_shown(").unwrap_or(usize::MAX);
        assert!(from < usize::MAX, "`hide_shown` is in notice.rs");
        let body = &code[from..];
        let end = body
            .find(
                "
}
",
            )
            .unwrap_or(body.len());
        assert!(
            body[..end].contains("set_shown(window.label(), None)"),
            "`hide_shown` must forget the window in SHOWN"
        );
    }

    /// The registry holds a window only while it is shown.
    #[test]
    fn the_shown_registry_forgets_a_window_set_to_none() {
        super::set_shown("notice-test-shown", Some((40.0, 100)));
        assert!(super::is_shown("notice-test-shown"));
        super::set_shown("notice-test-shown", None);
        assert!(!super::is_shown("notice-test-shown"));
    }

    /// A wake for a window not yet made, with nothing queued, makes none.
    #[test]
    fn a_wake_with_nothing_queued_makes_no_window() {
        assert!(!super::has_queued("notice-test-empty"));
        super::enqueue(
            "notice-test-empty",
            payload_of(sample_raised(Rect::new(0, 0, 1, 1))),
        );
        assert!(super::has_queued("notice-test-empty"));
        assert!(super::drop_queued_sample("notice-test-empty"));
        assert!(!super::has_queued("notice-test-empty"));
        let source = include_str!("notice.rs");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        assert!(code.contains("None if !has_queued(label) => return Ok(())"));
    }

    /// Roadmap `1.81`: an area whose notifications are switched off leaves no
    /// card waiting, another area's stays (area 17 is not area 7), and a page
    /// that may show some is told after them.
    #[test]
    fn a_card_the_page_skipped_is_one_nobody_saw() {
        let word = |area: u64| {
            let mut card = payload_of(sample_raised(Rect::new(0, 0, 1, 1)));
            card.kind = super::kind_of(area, "");
            card.withdraws = true;
            card
        };
        let first = vec![
            super::kind_of(7, "changed"),
            super::kind_of(9, super::SNAPSHOT_TAKEN_MOMENT),
        ];
        // The second read takes area 7's card from the first: skipped.
        assert_eq!(super::skipped_areas(&first, &[word(7)]), vec![7]);
        // Another area's word, or no word, skips nothing.
        assert!(super::skipped_areas(&first, &[word(8)]).is_empty());
        assert!(super::skipped_areas(&first, &[]).is_empty());
        // A confirmation spent no card.
        assert!(super::skipped_areas(&first, &[word(9)]).is_empty());
        // Area 17 is not area 7 for a prefix.
        assert!(super::skipped_areas(&[super::kind_of(17, "changed")], &[word(7)]).is_empty());
    }

    #[test]
    fn withdrawing_an_area_takes_only_its_cards() {
        let card = |area: u64| {
            let mut raised = sample_raised(Rect::new(0, 0, 1, 1));
            raised.area = area;
            raised.moment = "changed".to_string();
            payload_of(raised)
        };
        let mut queue = vec![card(7), card(17), card(7)];
        assert!(super::withdraw_from(&mut queue, 7, false), "cards waited");
        assert_eq!(queue, vec![card(17)]);
        // None waiting: only the word to the page, which drew what it showed
        // and so has had its card seen.
        assert!(!super::withdraw_from(&mut queue, 7, true));
        // A card that only says a snapshot was taken is not one an event spent
        // the burst's card on.
        let mut confirmation = sample_raised(Rect::new(0, 0, 1, 1));
        confirmation.area = 9;
        confirmation.moment = super::SNAPSHOT_TAKEN_MOMENT.to_string();
        let mut lone = vec![payload_of(confirmation)];
        assert!(!super::withdraw_from(&mut lone, 9, false));
        assert!(lone.is_empty());
        // The word for the page is queued already: it is no card that waited.
        assert!(!super::withdraw_from(&mut queue, 7, true));
        assert_eq!(
            queue
                .iter()
                .map(|card| (card.kind.as_str(), card.withdraws))
                .collect::<Vec<_>>(),
            vec![("17:changed", false), ("7:", true)]
        );
    }

    /// Review of `#224`, round 4: a window at a place no monitor is at any
    /// more is told too, and cards waiting for a window never made go.
    #[test]
    fn a_withdrawal_reaches_every_queue_and_every_page() {
        let mut raised = sample_raised(Rect::new(0, 0, 1, 1));
        raised.area = 7;
        let card = payload_of(raised);
        let mut queues = std::collections::HashMap::from([
            ("notice-waiting".to_string(), vec![card.clone()]),
            ("notice-former".to_string(), vec![card]),
        ]);
        let pages = ["notice-former".to_string(), "notice-idle".to_string()];
        assert!(super::withdraw_everywhere(&mut queues, 7, &pages));
        assert!(queues["notice-waiting"].is_empty());
        for page in pages {
            let queue = &queues[&page];
            assert!(queue.len() == 1 && queue[0].withdraws, "{page}");
        }
    }

    /// Review of `#224`, round 2: a full queue drops its oldest card and
    /// never a withdrawal, which stays before the cards queued after it.
    /// Round 3: more withdrawals than the limit push out no card either.
    #[test]
    fn a_full_queue_keeps_its_withdrawals_and_its_cards() {
        let label = "notice-test-withdrawal";
        let card = payload_of(sample_raised(Rect::new(0, 0, 1, 1)));
        super::enqueue(label, card.clone());
        if let Some(queue) = super::QUEUES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
            .and_then(|queues| queues.get_mut(label))
        {
            for area in 100..140 {
                let _ = super::withdraw_from(queue, area, true);
            }
        }
        for number in 0..QUEUE_LIMIT + 5 {
            let mut numbered = card.clone();
            numbered.kind = format!("card {number}");
            super::enqueue(label, numbered);
        }
        // The first card and the first five numbered ones went, no other.
        let expected: Vec<String> = (100..140)
            .map(|area| format!("{area}:"))
            .chain((5..QUEUE_LIMIT + 5).map(|number| format!("card {number}")))
            .collect();
        assert_eq!(queued_kinds(label), expected);
    }

    /// A sample still queued for a monitor it has left (its window not yet
    /// made) is removed, so it can never show there (review of `#198`, round 8).
    #[test]
    fn a_sample_that_moved_away_is_not_left_queued_on_the_old_monitor() {
        let label = "notice-test-moved-away";
        let sample = payload_of(sample_raised(Rect::new(0, 0, 10, 10)));
        let mut real = sample.clone();
        real.kind = kind_of(7, "moment");
        super::enqueue(label, sample);
        super::enqueue(label, real);
        assert!(super::drop_queued_sample(label));
        assert!(!super::drop_queued_sample(label));
        let left = queued_kinds(label);
        assert_eq!(left, vec![kind_of(7, "moment")]);
    }

    /// The cards cross IPC to their page, so their keys are pinned (`I-67`).
    #[test]
    fn a_card_reaches_its_page_under_the_keys_it_reads() {
        assert_keys(
            "NoticePayload",
            &NoticePayload {
                kind: kind_of(7, "changed"),
                name: Some("Download watcher".to_string()),
                area_type: "Watch area".to_string(),
                event: "changed".to_string(),
                tone: "watch",
                theme: "system",
                size_percent: 100,
                linger_ms: 6000,
                withdraws: false,
            },
            &[
                "kind",
                "name",
                "area_type",
                "event",
                "tone",
                "theme",
                "size_percent",
                "linger_ms",
                "withdraws",
            ],
        );
        assert_payload_coverage(
            "notice.rs",
            include_str!("notice.rs"),
            &["NoticePayload"],
            &[],
        );
    }

    /// Its own windows, never the overlay's or the settings window: the
    /// overlay's window hooks key on the label.
    #[test]
    fn the_windows_are_not_the_overlay() {
        let label = label_for(Rect::new(0, 0, 10, 10));
        assert!(label.starts_with(LABEL_PREFIX));
        assert_ne!(label, crate::overlay::WINDOW_LABEL);
        assert_ne!(label, crate::settings_window::WINDOW_LABEL);
    }

    /// One window per monitor, told apart by position, in characters a window
    /// label accepts.
    #[test]
    fn each_monitor_gets_its_own_window() {
        assert_eq!(label_for(Rect::new(0, 0, 1920, 1080)), "notice-0x0");
        assert_eq!(
            label_for(Rect::new(-2560, -200, 2560, 1440)),
            "notice-n2560xn200"
        );
        assert_ne!(
            label_for(Rect::new(1920, 0, 1920, 1080)),
            label_for(Rect::new(0, 0, 1920, 1080))
        );
        assert!(
            label_for(Rect::new(-1, 3, 1, 1))
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        );
    }

    /// The founder's rig, 2026-11-03: a click on a card while placing took the
    /// keyboard from placing. It goes back to the overlay while placing, and
    /// otherwise to the window that had it.
    #[test]
    fn a_click_on_a_card_gives_the_keyboard_back() {
        use super::{FocusBack, focus_back};
        assert_eq!(focus_back(true, Some(42)), FocusBack::Overlay);
        assert_eq!(focus_back(true, None), FocusBack::Overlay);
        assert_eq!(focus_back(false, Some(42)), FocusBack::Window(42));
        assert_eq!(focus_back(false, None), FocusBack::Nothing);
    }

    /// The card carries the area's name, type, event and colour, and its kind
    /// from the area and the moment (the founder's format, 2026-11-03).
    #[test]
    fn a_raised_area_becomes_its_card() {
        let card = super::payload_of(super::Raised {
            area: 3,
            bounds: Rect::new(0, 0, 10, 10),
            name: Some("Download watcher".to_string()),
            area_type: "Watch area",
            tone: "watch",
            moment: "changed".to_string(),
            event: "changed".to_string(),
        });
        assert_eq!(card.kind, kind_of(3, "changed"));
        assert_eq!(card.name.as_deref(), Some("Download watcher"));
        assert_eq!(
            (card.area_type.as_str(), card.event.as_str(), card.tone),
            ("Watch area", "changed", "watch")
        );
    }

    /// The same area and moment is the same kind; anything else is not.
    #[test]
    fn a_kind_is_the_area_and_the_moment() {
        assert_eq!(kind_of(3, "changed"), kind_of(3, "changed"));
        assert_ne!(kind_of(3, "changed"), kind_of(4, "changed"));
        assert_ne!(kind_of(3, "changed"), kind_of(3, "settled"));
    }

    /// The default anchor, top centre (`ADR-0054` decision 2).
    const TOP_CENTRE: (NoticeUpDown, NoticeAcross) = (NoticeUpDown::Top, NoticeAcross::Centre);

    /// `ADR-0054` decision 2: top centre of the monitor, sized for its scale.
    #[test]
    fn the_stack_sits_at_the_top_centre_of_its_monitor() {
        let normal = 100;
        assert_eq!(
            placement(&monitor(0, 0, 1920, 1080, 1.0), 100.0, TOP_CENTRE, normal),
            (764, 12, 392, 100)
        );
        // A monitor left of the primary, at 150 %.
        assert_eq!(
            placement(
                &monitor(-2560, 0, 2560, 1440, 1.5),
                100.0,
                TOP_CENTRE,
                normal
            ),
            (-2560 + (2560 - 588) / 2, 18, 588, 150)
        );
        // Narrower than the stack, and a stack taller than the monitor: it
        // fills the monitor and stays on it (until roadmap 1.72 it kept its
        // 12 px from the top and ran 12 px past the bottom).
        assert_eq!(
            placement(&monitor(100, 0, 300, 400, 1.0), 900.0, TOP_CENTRE, normal),
            (100, 0, 300, 400)
        );
        // Zero hides.
        assert_eq!(
            placement(&monitor(0, 0, 1920, 1080, 1.0), 0.0, TOP_CENTRE, normal).3,
            0
        );
    }

    /// Roadmap `1.72`, the founder's choice of 2026-11-24: nine anchors, the
    /// corners, the edge centres and the centre, each 12 px (scaled) from the
    /// edges it is on; a stack at the bottom grows upwards from it.
    #[test]
    fn the_stack_sits_at_each_of_the_nine_anchors() {
        let screen = monitor(100, 50, 1920, 1080, 1.0);
        let at = |up_down, across| placement(&screen, 100.0, (up_down, across), 100);
        let (left, centre, right) = (100 + 12, 100 + (1920 - 392) / 2, 100 + 1920 - 392 - 12);
        let (top, middle, bottom) = (50 + 12, 50 + (1080 - 100) / 2, 50 + 1080 - 100 - 12);
        for (up_down, y) in [
            (NoticeUpDown::Top, top),
            (NoticeUpDown::Middle, middle),
            (NoticeUpDown::Bottom, bottom),
        ] {
            for (across, x) in [
                (NoticeAcross::Left, left),
                (NoticeAcross::Centre, centre),
                (NoticeAcross::Right, right),
            ] {
                assert_eq!(
                    at(up_down, across),
                    (x, y, 392, 100),
                    "{up_down:?} {across:?}"
                );
            }
        }
        // A taller stack at the bottom keeps its bottom edge and grows up.
        assert_eq!(
            placement(
                &screen,
                300.0,
                (NoticeUpDown::Bottom, NoticeAcross::Right),
                100
            )
            .1,
            50 + 1080 - 300 - 12
        );
    }

    /// Roadmap `1.72`: the size, in percent, scales the window's width; the
    /// page scales the cards inside it. A value outside the slider's range is
    /// kept inside it.
    #[test]
    fn the_size_scales_the_width() {
        let screen = monitor(0, 0, 1920, 1080, 1.0);
        let width = |percent| placement(&screen, 100.0, TOP_CENTRE, percent).2;
        assert_eq!(width(75), 294);
        assert_eq!(width(100), 392);
        assert_eq!(width(120), 470);
        assert_eq!(width(200), 784);
        assert_eq!(width(1), width(75), "below the range is its floor");
        assert_eq!(width(255), width(200), "above the range is its ceiling");
    }

    /// The cards go on the monitor that holds most of the area.
    #[test]
    fn a_card_follows_its_area_to_its_monitor() {
        let left = monitor(-1920, 0, 1920, 1080, 1.0);
        let right = monitor(0, 0, 1920, 1080, 1.25);
        let monitors = [left, right];
        assert_eq!(
            monitor_for(Rect::new(100, 100, 50, 50), &monitors),
            Some(right)
        );
        assert_eq!(
            monitor_for(Rect::new(-500, 100, 50, 50), &monitors),
            Some(left)
        );
        assert_eq!(
            monitor_for(Rect::new(-30, 0, 100, 10), &monitors),
            Some(right)
        );
        assert_eq!(monitor_for(Rect::new(0, 0, 10, 10), &[]), None);
    }

    /// The maintainer's rig, 2026-11-05: by default the cards go on the main
    /// monitor whichever monitor the area is on; the setting puts them on the
    /// area's own instead.
    #[test]
    fn the_cards_go_on_the_main_monitor_unless_set_otherwise() {
        use super::card_monitor;
        use crate::settings::NoticesOn;
        let left = monitor(-1920, 0, 1920, 1080, 1.0);
        let main = monitor(0, 0, 2560, 1440, 1.25);
        let above = monitor(0, -1080, 1920, 1080, 1.0);
        let monitors = [left, above, main];
        let on_left = Rect::new(-500, 100, 50, 50);
        assert_eq!(
            card_monitor(on_left, &monitors, NoticesOn::MainMonitor),
            Some(main)
        );
        assert_eq!(
            card_monitor(on_left, &monitors, NoticesOn::AreasMonitor),
            Some(left)
        );
        let on_above = Rect::new(100, -500, 50, 50);
        assert_eq!(
            card_monitor(on_above, &monitors, NoticesOn::MainMonitor),
            Some(main)
        );
        assert_eq!(
            card_monitor(on_above, &monitors, NoticesOn::AreasMonitor),
            Some(above)
        );
        // No monitor at the origin: the first.
        assert_eq!(
            card_monitor(on_left, &[left], NoticesOn::MainMonitor),
            Some(left)
        );
        assert_eq!(card_monitor(on_left, &[], NoticesOn::MainMonitor), None);
        assert_eq!(
            crate::settings::Settings::default().notices_on,
            NoticesOn::MainMonitor
        );
    }

    /// A page that never takes its cards cannot grow the queue without bound,
    /// and taking empties it in order.
    #[test]
    fn the_queue_is_bounded_and_keeps_the_newest() {
        let label = "notice-test-queue";
        for index in 0..QUEUE_LIMIT + 5 {
            super::enqueue(
                label,
                NoticePayload {
                    kind: index.to_string(),
                    name: None,
                    area_type: String::new(),
                    event: String::new(),
                    tone: "watch",
                    theme: "system",
                    size_percent: 100,
                    linger_ms: 6000,
                    withdraws: false,
                },
            );
        }
        let taken = super::QUEUES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
            .and_then(|queues| queues.remove(label))
            .unwrap_or_default();
        assert_eq!(taken.len(), QUEUE_LIMIT);
        assert_eq!(taken.first().map(|card| card.kind.as_str()), Some("5"));
        assert_eq!(
            taken.last().map(|card| card.kind.clone()),
            Some((QUEUE_LIMIT + 4).to_string())
        );
    }

    /// The card window is shown by a raw `ShowWindow`, which tao does not see,
    /// so tao's own hide would leave an emptied stack on screen (`I-478`).
    /// Every hide goes through `hide_shown`, whose only tao hide is for other
    /// systems; held by source because no test here can run a tao window.
    #[test]
    fn the_card_window_is_hidden_the_way_it_was_shown() {
        let source = include_str!("notice.rs");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        assert_eq!(
            code.matches(".hide()").count(),
            1,
            "only the non-Windows hide"
        );
        assert_eq!(
            code.matches("hide_shown(").count(),
            3,
            "the helper and its two calls"
        );
        let at = |needle: &str| code.find(needle).unwrap_or(usize::MAX);
        assert!(
            at("ShowWindow(hwnd, SW_HIDE)")
                < at("#[cfg(not(windows))]\n    window\n        .hide()")
        );
    }

    /// A watch reading leaves out where UP-TAKE's own windows are, and where
    /// they were for a moment after they move or hide, since a frame can be
    /// older than the move (`I-480`, review of `#160`, round 1).
    #[test]
    fn own_windows_stay_listed_for_a_moment_after_they_go() {
        use super::{GONE_GRACE, listed, moved_to, retire};
        let start = std::time::Instant::now();
        let (first, second) = (Rect::new(0, 0, 100, 40), Rect::new(0, 0, 100, 80));
        let mut list = Vec::new();
        moved_to(&mut list, "notice-1", first, start);
        moved_to(&mut list, "notice-1", first, start);
        assert_eq!(listed(&mut list, start), vec![first], "the same place once");
        moved_to(&mut list, "notice-1", second, start);
        assert_eq!(listed(&mut list, start), vec![first, second], "grown");
        retire(&mut list, "notice-1", start);
        assert_eq!(
            listed(&mut list, start + GONE_GRACE / 2),
            vec![first, second]
        );
        assert!(listed(&mut list, start + GONE_GRACE).is_empty(), "gone");
        assert!(list.is_empty(), "and forgotten");
    }

    /// Every way a card window is shown or hidden passes the list.
    #[test]
    fn placing_and_hiding_a_card_keep_the_list() {
        let source = include_str!("notice.rs");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        let at = |needle: &str| {
            let found = code.find(needle);
            assert!(found.is_some(), "`{needle}` is no longer in notice.rs");
            found.unwrap_or(usize::MAX)
        };
        assert!(at("own_window_at(window.label()") < at("show_without_focus(hwnd);\n"));
        assert!(at("own_window_gone(window.label());") < at("ShowWindow(hwnd, SW_HIDE)"));
    }

    /// Review of `#160`, round 2: turning *Show UP-TAKE in screen
    /// recordings* off reaches the cards on screen too, and only those shown.
    #[test]
    fn a_change_of_the_capture_setting_reaches_the_cards_on_screen() {
        let settings = include_str!("settings_window.rs");
        assert!(settings.contains(
            "crate::notice::apply_capture_policy(&app, settings.show_in_screen_recordings)"
        ));
        let source = include_str!("notice.rs");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        let body = code
            .split("pub fn apply_capture_policy(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap_or_default();
        assert!(body.contains("label.starts_with(LABEL_PREFIX) || label == crate::panel::LABEL"));
        assert!(body.contains("IsWindowVisible(hwnd.0) } == 0"));
        assert!(body.contains("write_affinity_to(hwnd.0, show_in_recordings)"));
    }
}

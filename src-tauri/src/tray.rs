//! System tray icon, menu, and the app's only quit path (roadmap task 1.5).
//!
//! PRODUCT-VISION.md §4.3 is explicit: `Esc` **never quits**, only hides —
//! quitting is a tray action, full stop. This module is therefore the only
//! place in the app that calls [`AppHandle::exit`].
//!
//! Which is exactly why a failure here is reported to the user, and since
//! task 1.15, logged as well. ⚠️ This said "rather than logged" until then;
//! corrected by round 1 of `PR #94`'s review, which found the sentence still
//! standing in a file that same change had edited. The overlay window is `visible: false`, `skipTaskbar: true` and
//! `decorations: false`. Since roadmap 1.34 a launch does show it, in
//! Placement, but the first `Esc` hands the screen back, and with no areas
//! that is Hidden. So a release build whose tray did not come up is, one
//! keypress after launch, a process with no tray, no taskbar entry, no window
//! and no quit command. ⚠️ This said the startup summon was debug-only, which
//! was true until 1.34 and made the same conclusion sound unconditional; it
//! now holds from the first `Esc` rather than from launch.
//! `eprintln!` reaches nobody there (`main.rs`
//! sets `windows_subsystem = "windows"`), which would leave that user with a
//! process they cannot close and no idea why. Same reasoning as
//! [`crate::hotkey::install`], and stronger: a hotkey conflict is
//! user-fixable, a missing tray is not.
//!
//! Since task 1.15 part 2 this module writes through
//! [`crate::diagnostics`] rather than to a console nobody is reading, so the
//! menu actions leave a trace in a release build too. The dialog on a failed
//! tray, above, is unchanged and is still the part a user sees.

use tauri::AppHandle;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use crate::{hotkey, overlay};

// Namespaced deliberately. `TrayIcon::register` pushes the `on_menu_event`
// handler into `AppManager`'s *global* menu-event listener list, so this
// closure is invoked for menu events from every menu in the app and matches on
// the raw id string alone. A bare `"quit"` added by a later menu would land in
// the `QUIT_ID` arm and exit the app; the `_ => {}` fallback cannot prevent
// that, because the collision is a match, not a miss.
//
// ✅ The candidate this named -- 1.14's settings UI -- has arrived, and it
// carries no native menu at all: the settings window draws its own controls in
// the WebView, so there is no second `MenuItem` anywhere in the app and the
// only ids in this list are the three below. The prediction was right about
// the hazard and wrong about where it would come from, so the rule stands and
// the example is struck: **namespace every id**, and the next native menu is
// still the one to watch.
const SHOW_ID: &str = "tray:show";
/// The icon itself, to find it again ([`show_recordings`]).
const ICON_ID: &str = "tray:icon";
const SETTINGS_ID: &str = "tray:settings";
const QUIT_ID: &str = "tray:quit";

/// Builds the tray icon and its menu, telling the user if it could not.
///
/// Never returns an error, and never fatal (architecture §5 class 3):
/// everything here is a bundling or OS-resource concern rather than a reason
/// to refuse to start with a working hotkey. See the module docs for why the
/// failure is surfaced rather than logged.
pub fn install(app: &AppHandle) {
    if let Err(error) = build(app) {
        report_failure(app, &error);
        return;
    }
    let recordings = crate::settings::current().show_in_screen_recordings;
    if let Err(error) = show_recordings(app, recordings) {
        crate::diagnostics::trouble("tray", &error);
    }
}

/// Tells the user the tray is unavailable, and how to close the app without it.
///
/// Non-blocking, for the same reason as [`crate::hotkey`]'s dialog: this runs
/// during `setup`, before the event loop starts, so a blocking dialog would
/// deadlock the startup it is reporting on.
fn report_failure(app: &AppHandle, error: &str) {
    use crate::strings::{self, Text};
    let detail = strings::fill(
        Text::TrayUnavailableDetail,
        &[("hotkey", hotkey::SUMMON_LABEL), ("error", error)],
    );
    // The tailored message above is this module's; the log-and-show mechanics
    // are shared with `hotkey` through `diagnostics` (task 1.15), which is the
    // half that was duplicated.
    crate::diagnostics::report_failure(
        app,
        "tray: could not create the tray icon",
        strings::text(Text::TrayUnavailableTitle),
        &detail,
    );
}

/// What the icon says when the pointer rests on it.
fn tooltip(recordings: bool) -> &'static str {
    if recordings {
        crate::strings::text(crate::strings::Text::TrayRecordings)
    } else {
        "UP-TAKE"
    }
}

/// What the icon was last made to say, once both its picture and its tooltip
/// did; `None` while a change is not known to have gone through.
static SHOWN: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// Shows on the tray icon whether *Show UP-TAKE in screen recordings* is on
/// (roadmap `1.78`, the founder, 2026-12-16: a dedicated indicator on the
/// icon, as OBS has). Nothing to do when it says so already, or without a
/// tray, which was reported at the start.
pub fn show_recordings(app: &AppHandle, on: bool) -> Result<(), String> {
    let (Some(tray), Some(icon)) = (app.tray_by_id(ICON_ID), app.default_window_icon()) else {
        return Ok(());
    };
    let mut shown = SHOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *shown == Some(on) {
        return Ok(());
    }
    *shown = None;
    let icon = if on {
        with_recording_dot(icon)
    } else {
        icon.clone().to_owned()
    };
    tray.set_icon(Some(icon))
        .and_then(|()| tray.set_tooltip(Some(tooltip(on))))
        .map_err(|e| format!("Could not change the tray icon: {e}"))?;
    *shown = Some(on);
    Ok(())
}

/// The dot's colour: a recording light's red.
const DOT: [u8; 3] = [229, 57, 53];

/// `icon` with a red dot in its lower right corner, cut out of the icon by a
/// clear ring so that it shows on any colour below it. Drawn, not a second
/// file, so it follows the icon. Its size is a share of the icon's, large
/// enough to be seen at 16 pixels, where it is about 7 wide.
fn with_recording_dot(icon: &Image<'_>) -> Image<'static> {
    let (width, height) = (icon.width(), icon.height());
    let side = f64::from(width.min(height));
    let radius = side * 0.22;
    let ring = side * 0.07;
    let (cx, cy) = (f64::from(width) - radius, f64::from(height) - radius);
    let mut rgba = icon.rgba().to_vec();
    for (at, pixel) in (0_u32..).zip(rgba.chunks_exact_mut(4)) {
        let (x, y) = (f64::from(at % width) + 0.5, f64::from(at / width) + 0.5);
        let away = (x - cx).hypot(y - cy);
        // How much of the pixel each disc covers, for smooth edges.
        let cover = |radius: f64| (radius - away + 0.5).clamp(0.0, 1.0);
        let dot = cover(radius);
        let kept = f64::from(pixel[3]) / 255.0 * (1.0 - cover(radius + ring));
        let alpha = dot + kept * (1.0 - dot);
        if alpha <= 0.0 {
            pixel.fill(0);
            continue;
        }
        for (channel, red) in pixel.iter_mut().zip(DOT) {
            let mixed = f64::from(red) * dot + f64::from(*channel) * kept * (1.0 - dot);
            *channel = (mixed / alpha).round() as u8;
        }
        pixel[3] = (alpha * 255.0).round() as u8;
    }
    Image::new_owned(rgba, width, height)
}

/// Builds the tray icon and its menu.
fn build(app: &AppHandle) -> Result<(), String> {
    use crate::strings::{self, Text};
    // Sourced from `bundle.icon` in tauri.conf.json — the same icon already
    // embedded for the window and the installer, so there is nothing new to
    // ship. `None` here means the config path is broken, which a menu item
    // can't fix either.
    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| "no default window icon is configured".to_string())?;

    let show = MenuItem::with_id(
        app,
        SHOW_ID,
        strings::fill(Text::TrayShow, &[("hotkey", hotkey::SUMMON_LABEL)]),
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Could not build the Show menu item: {e}"))?;
    // The tray is where Settings opens from (`UI-UX.md` section 3.3). It is
    // the only always-available surface: the overlay is hidden most of the
    // time, and when it is up it is a canvas rather than a chrome.
    let settings = MenuItem::with_id(
        app,
        SETTINGS_ID,
        strings::text(Text::TraySettings),
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Could not build the Settings menu item: {e}"))?;
    let quit = MenuItem::with_id(
        app,
        QUIT_ID,
        strings::text(Text::TrayQuit),
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Could not build the Quit menu item: {e}"))?;
    // Settings between Show and Quit, so the destructive item stays last.
    let menu = Menu::with_items(app, &[&show, &settings, &quit])
        .map_err(|e| format!("Could not build the tray menu: {e}"))?;

    TrayIconBuilder::with_id(ICON_ID)
        .icon(icon)
        .tooltip(tooltip(false))
        .menu(&menu)
        // Left click is freed for the show action below; right click (or the
        // platform's menu gesture) still opens the menu regardless of this
        // setting — it only governs the left button.
        .show_menu_on_left_click(false)
        // Each arm announces itself. None of these actions left a trace on
        // success before, which made a clean exit indistinguishable from any
        // other way the process could end, and a verification run was lost to
        // exactly that ambiguity. The Show arms are separated for the same
        // reason: the menu item and a left click reach the same
        // `overlay::summon` through different tauri callbacks, so one line is
        // what tells you which one fired.
        //
        // **These were `#[cfg(debug_assertions)] eprintln!` until task 1.15
        // part 2**, which is to say they answered that question for whoever
        // built the app and for nobody who runs it. The ambiguity is at its
        // worst in a release build on someone else's machine, where "did they
        // quit, or did it die?" is exactly what a log has to answer. Every
        // message here is a literal, so `uptake-log`'s privacy rule holds by
        // type rather than by care.
        .on_menu_event(|app, event| match event.id.as_ref() {
            SHOW_ID => {
                crate::diagnostics::note("tray: Show chosen from the menu");
                // Summon into Placement (ADR-0012), the same as a relaunch.
                overlay::summon(app);
            }
            SETTINGS_ID => {
                crate::diagnostics::note("tray: Settings chosen from the menu");
                crate::settings_window::open(app);
            }
            QUIT_ID => {
                // The last line the app logs. `app.exit(0)` unwinds through
                // `RunEvent::Exit`, so anything logged after this would be a
                // lie about the order.
                crate::diagnostics::note("tray: Quit chosen, exiting");
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // `Up` is the click completing (button released over the icon),
            // the conventional trigger for a tray icon's primary action.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                crate::diagnostics::note("tray: left click on the icon");
                overlay::summon(app);
            }
        })
        .build(app)
        .map_err(|e| format!("Could not create the tray icon: {e}"))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DOT, Image, with_recording_dot};

    /// Roadmap `1.78`: the dot is red and whole in the lower right corner,
    /// a clear ring parts it from the icon, and the rest of the icon is
    /// untouched, at the smallest size the tray shows and at the file's.
    #[test]
    fn the_recording_dot_sits_in_the_corner() {
        for side in [16_u32, 32, 256] {
            let blue = [20_u8, 90, 200, 255].repeat((side * side) as usize);
            let dotted = with_recording_dot(&Image::new_owned(blue, side, side));
            assert_eq!((dotted.width(), dotted.height()), (side, side));
            let at = |x: u32, y: u32| {
                let from = ((y * side + x) * 4) as usize;
                dotted.rgba()[from..from + 4].to_vec()
            };
            let centre = side * 3 / 4;
            assert_eq!(at(centre, centre), [DOT[0], DOT[1], DOT[2], 255]);
            assert_eq!(at(0, 0), [20, 90, 200, 255]);
            assert_eq!(at(side / 4, side / 2), [20, 90, 200, 255]);
            // Left of the dot, in the ring: less than half the icon shows.
            let clearest = (side / 4..centre).map(|x| at(x, centre)[3]).min();
            assert!(clearest < Some(64), "{side}: {clearest:?}");
        }
    }

    /// The icon follows the setting at the start and at every save, which
    /// needs a running app to try. Held by source, comments left out.
    #[test]
    fn the_icon_follows_the_setting() {
        let body = |source: &str, from: &str| -> String {
            let rest = source.split(from).nth(1).unwrap_or_default();
            let body = rest.split("\n}\n").next().unwrap_or_default();
            let code = |line: &&str| !line.trim_start().starts_with("//");
            body.lines().filter(code).collect::<Vec<_>>().join("\n")
        };
        let start = body(include_str!("tray.rs"), "\npub fn install(");
        assert!(start.contains("= crate::settings::current().show_in_screen_recordings;"));
        assert!(start.contains("show_recordings(app, recordings)"));
        let save = body(
            include_str!("settings_window.rs"),
            "\npub fn settings_write(",
        );
        // Four spaces in: at the function's own level, under no condition.
        assert!(save.contains(
            "\n    if let Err(error) = crate::tray::show_recordings(&app, settings.show_in_screen_recordings)"
        ));
    }
}

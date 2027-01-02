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
    // Built as the saved setting says, so the first registration is already
    // right (review of `#226`, round 2).
    let recordings = crate::settings::current().show_in_screen_recordings;
    if let Err(error) = build(app, recordings) {
        report_failure(app, &error);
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
/// (roadmap `1.78`): while it is, the icon is red. Nothing to do when it says so
/// already, or without a tray, which was reported at the start.
pub fn show_recordings(app: &AppHandle, on: bool) -> Result<(), String> {
    let (Some(tray), Some(icon)) = (app.tray_by_id(ICON_ID), app.default_window_icon()) else {
        return Ok(());
    };
    let mut shown = SHOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    change(
        &mut shown,
        on,
        |on| tray.set_icon(Some(icon_for(icon, on))),
        |on| tray.set_tooltip(Some(tooltip(on))),
    )
    .map_err(|e| format!("Could not change the tray icon: {e}"))
}

/// Makes the tray say `on`, its picture with `icon` and its words with
/// `tooltip`, unless `shown` says it does already; `shown` is `None` while a
/// change is not known to have gone through, both parts.
fn change<E>(
    shown: &mut Option<bool>,
    on: bool,
    icon: impl FnOnce(bool) -> Result<(), E>,
    tooltip: impl FnOnce(bool) -> Result<(), E>,
) -> Result<(), E> {
    if *shown == Some(on) {
        return Ok(());
    }
    *shown = None;
    icon(on)?;
    tooltip(on)?;
    *shown = Some(on);
    Ok(())
}

/// The picture the tray shows: `icon`, or in red while the setting is on.
fn icon_for(icon: &Image<'_>, on: bool) -> Image<'static> {
    if on {
        in_red(icon)
    } else {
        icon.clone().to_owned()
    }
}

/// The reds the icon turns: its darkest part and its lightest one.
const DARK_RED: [u8; 3] = [229, 57, 53];
const LIGHT_RED: [u8; 3] = [255, 138, 128];

/// How far apart the darkest and the lightest part must be, in thousandths of
/// a level of 255, for the
/// icon to count as having two tones. Below it the icon is one colour, which
/// turns one red (its soft edge is left out, so it does not tell pixels
/// apart). Any real difference is two tones, even a close one like 100 and 107.
const TWO_TONES: u32 = 1;

/// `icon` in red: its darker parts dark red, its lighter ones light red, its
/// shape as it was (the founder, 2026-12-25).
///
/// Made from whatever icon the app has, by how light each part is and not by
/// which colour, so that it carries over to the next icon without a second
/// file.
fn in_red(icon: &Image<'_>) -> Image<'static> {
    // In thousandths of a level: two tones a hair apart stay two (review of
    // `#226`, round 4).
    let lightness = |pixel: &[u8]| {
        299 * u32::from(pixel[0]) + 587 * u32::from(pixel[1]) + 114 * u32::from(pixel[2])
    };
    let mut rgba = icon.rgba().to_vec();
    // The soft edge is left out: what little colour it has says nothing. An
    // icon with no pixel past half opaque is measured by what it has.
    let cutoff = if rgba.chunks_exact(4).any(|pixel| pixel[3] >= 128) {
        128
    } else {
        1
    };
    let solid = || rgba.chunks_exact(4).filter(|pixel| pixel[3] >= cutoff);
    let darkest = solid().map(lightness).min().unwrap_or(0);
    let lightest = solid().map(lightness).max().unwrap_or(0);
    let span = lightest - darkest;
    for pixel in rgba.chunks_exact_mut(4) {
        let above = if span < TWO_TONES {
            0
        } else {
            lightness(pixel).clamp(darkest, lightest) - darkest
        };
        for (channel, (dark, light)) in pixel.iter_mut().zip(DARK_RED.into_iter().zip(LIGHT_RED)) {
            let step = u32::from(light - dark) * above / span.max(1);
            *channel = dark + step as u8;
        }
    }
    Image::new_owned(rgba, icon.width(), icon.height())
}

/// Builds the tray icon and its menu, for the recordings setting as `on`.
fn build(app: &AppHandle, on: bool) -> Result<(), String> {
    use crate::strings::{self, Text};
    // Sourced from `bundle.icon` in tauri.conf.json — the same icon already
    // embedded for the window and the installer, so there is nothing new to
    // ship. `None` here means the config path is broken, which a menu item
    // can't fix either.
    let icon = app
        .default_window_icon()
        .map(|icon| icon_for(icon, on))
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
        .tooltip(tooltip(on))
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

    // Icon and tooltip are both as `on` says, which later changes compare with.
    *SHOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(on);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{DARK_RED, Image, LIGHT_RED, change, in_red};

    /// An icon of these pixels in one row, turned red.
    fn reddened(pixels: &[[u8; 4]]) -> Vec<[u8; 4]> {
        let icon = Image::new_owned(pixels.concat(), pixels.len() as u32, 1);
        let red = in_red(&icon);
        assert_eq!((red.width(), red.height()), (icon.width(), icon.height()));
        red.rgba()
            .chunks_exact(4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
            .collect()
    }

    fn with_alpha(red: [u8; 3], alpha: u8) -> [u8; 4] {
        [red[0], red[1], red[2], alpha]
    }

    /// Roadmap `1.78`: the darkest part turns dark red and the lightest light
    /// red, whatever colours they had, and the shape is untouched.
    #[test]
    fn an_icon_of_two_tones_turns_two_reds() {
        for (dark, light) in [
            // Today's icon: teal and yellow.
            ([36_u8, 200, 219], [255_u8, 193, 49]),
            ([0, 0, 0], [255, 255, 255]),
            ([20, 40, 160], [150, 190, 255]),
        ] {
            assert_eq!(
                reddened(&[
                    with_alpha(dark, 255),
                    with_alpha(light, 255),
                    with_alpha(dark, 60),
                    with_alpha(light, 0),
                ]),
                [
                    with_alpha(DARK_RED, 255),
                    with_alpha(LIGHT_RED, 255),
                    with_alpha(DARK_RED, 60),
                    with_alpha(LIGHT_RED, 0),
                ]
            );
        }
    }

    #[test]
    fn a_tone_between_the_two_turns_a_red_between_them() {
        let grey = |tone: u8| [tone, tone, tone, 255];
        let red = reddened(&[grey(0), grey(128), grey(255)]);
        for (channel, (dark, light)) in DARK_RED.into_iter().zip(LIGHT_RED).enumerate() {
            assert!(dark < red[1][channel] && red[1][channel] < light);
        }
    }

    /// Review of `#226`, round 2: two tones that are close are still two.
    #[test]
    fn two_close_tones_turn_two_reds() {
        assert_eq!(
            reddened(&[
                with_alpha([100, 100, 100], 255),
                with_alpha([120, 120, 120], 255),
            ]),
            [with_alpha(DARK_RED, 255), with_alpha(LIGHT_RED, 255)]
        );
    }

    /// Review of `#226`, round 3: below the old cutoff of 8 two tones merged.
    #[test]
    fn tones_a_few_levels_apart_are_still_two() {
        assert_eq!(
            reddened(&[
                with_alpha([100, 100, 100], 255),
                with_alpha([107, 107, 107], 255),
            ]),
            [with_alpha(DARK_RED, 255), with_alpha(LIGHT_RED, 255)]
        );
    }

    /// Review of `#226`, round 3: the early return is observed through off,
    /// on, off, with a failed change kept from counting as shown.
    #[test]
    fn the_tray_is_set_once_per_change_and_a_failure_is_retried() {
        let mut shown = None;
        let mut icons = Vec::new();
        let mut words = Vec::new();
        for on in [false, false, true, true, false] {
            change::<String>(
                &mut shown,
                on,
                |on| {
                    icons.push(on);
                    Ok(())
                },
                |on| {
                    words.push(on);
                    Ok(())
                },
            )
            .unwrap_or_else(|_| unreachable!());
            assert_eq!(shown, Some(on));
        }
        // Both the picture and the words follow, through off, on, off.
        assert_eq!(icons, vec![false, true, false]);
        assert_eq!(words, vec![false, true, false]);
        // The words failing leaves it unknown, and the next call sets both.
        assert!(change(&mut shown, true, |_| Ok(()), |_| Err("no".to_string())).is_err());
        assert_eq!(shown, None);
        change::<String>(
            &mut shown,
            true,
            |on| {
                icons.push(on);
                Ok(())
            },
            |on| {
                words.push(on);
                Ok(())
            },
        )
        .unwrap_or_else(|_| unreachable!());
        assert_eq!((icons.len(), words.len()), (4, 4));
    }

    #[test]
    fn a_hair_apart_is_two_tones_and_a_faint_icon_has_them_too() {
        assert_eq!(
            reddened(&[
                with_alpha([100, 100, 100], 255),
                with_alpha([100, 100, 101], 255),
            ]),
            [with_alpha(DARK_RED, 255), with_alpha(LIGHT_RED, 255)]
        );
        assert_eq!(
            reddened(&[with_alpha([0, 0, 0], 127), with_alpha([255, 255, 255], 127)]),
            [with_alpha(DARK_RED, 127), with_alpha(LIGHT_RED, 127)]
        );
    }

    /// An icon of one colour turns one red, and its soft edge does not make a
    /// second tone of it.
    #[test]
    fn an_icon_of_one_colour_turns_one_red() {
        let red = reddened(&[[250, 250, 250, 255], [250, 250, 250, 255], [0, 0, 0, 40]]);
        assert_eq!(
            red,
            [
                with_alpha(DARK_RED, 255),
                with_alpha(DARK_RED, 255),
                with_alpha(DARK_RED, 40)
            ]
        );
    }

    #[test]
    fn an_empty_icon_stays_empty() {
        assert_eq!(reddened(&[[0, 0, 0, 0]])[0][3], 0);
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
        assert!(start.contains("build(app, recordings)"));
        // And the first registration is made as that says, not as off.
        let build = body(include_str!("tray.rs"), "\nfn build(");
        assert!(build.contains("icon_for(icon, on)"));
        assert!(build.contains(".tooltip(tooltip(on))"));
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

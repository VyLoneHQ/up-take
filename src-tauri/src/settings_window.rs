//! The settings window: opening it, and the four commands it speaks to Rust
//! with (roadmap 1.14, `UI-UX.md` section 3.2).
//!
//! # Why a second window and not a panel on the overlay
//!
//! The overlay is transparent, undecorated, click-through where an area is not,
//! and excluded from capture by default (the switch *Show UP-TAKE in screen
//! recordings* lifts that). A settings pane drawn inside it would inherit all
//! four, and the last one means that, with the default, a user could not
//! screenshot their own settings to ask a question about them. It is also the one surface that must survive
//! `Esc`, which the overlay's state machine uses to hand the screen back.
//!
//! # It is an ordinary window on purpose
//!
//! Resizable, in the taskbar, focusable, and **not** always-on-top. The overlay
//! is the special one; this is the product's ordinary face, and a settings
//! window that floated above every other application while you read a manual in
//! a browser would be a bug report. It is created hidden and shown once the
//! page reports itself ready, so nobody sees an unpainted frame.
//!
//! # What crosses the boundary, and what does not
//!
//! [`crate::settings`] knows nothing about Tauri, and this module knows nothing
//! about what a setting means. The effects a change has on a live app -- the
//! capture affinity, the Run key, the overlay repainting itself -- are applied
//! here in [`settings_write`], because they need an `AppHandle` and because
//! keeping them out of the store is what lets the store be tested without one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use tauri::utils::config::WindowEffectsConfig;
use tauri::window::Effect;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::settings::{FILTER_RANGE, NOTICE_SIZE_PERCENT, OPACITY_RANGE, Settings};
use uptake_core::geometry::Rect;

/// The settings window's Tauri label.
pub const WINDOW_LABEL: &str = "settings";

/// The event the overlay listens on so a saved appearance change is visible
/// without a restart.
const CHANGED_EVENT: &str = "settings://changed";

/// The window's size, from `UI-UX.md` section 3.2.
const SIZE: (f64, f64) = (900.0, 620.0);

/// Whether the acrylic backdrop applied to the window that is open.
///
/// Written by [`build`] and read by [`settings_facts`]. An atomic rather than
/// a value passed to the page, because the page asks for its facts on mount
/// and the window is built before the page exists.
static ACRYLIC: AtomicBool = AtomicBool::new(false);

/// The folders the user picked in [`settings_choose_folder`]'s dialog during
/// this run, which are the only new save folders [`settings_write`] accepts.
///
/// All of them and not the last one: a save already on its way may carry the
/// folder picked before it.
static PICKED_FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Held from the folder check to the store, so two writes never overlap: a
/// check made on settings that another write changes before this one is stored
/// would let a folder back that the other write took away.
static WRITING: Mutex<()> = Mutex::new(());

/// The smallest the window may be dragged to.
///
/// Not the same as [`SIZE`], and not absent: the sidebar is a fixed 196 px and
/// a row is a name, a description and a control on one line, so below roughly
/// this the description wraps under the control and the window stops being the
/// thing section 3.2 approved. Above it, more width is only more breathing
/// room, which is why there is no maximum.
const MINIMUM_SIZE: (f64, f64) = (720.0, 480.0);

/// Facts the window shows but cannot change.
///
/// Separate from [`Settings`] deliberately. A window that received these in the
/// same payload would invite a round trip that wrote them back, and two of them
/// -- the hotkey labels -- are exactly the rows this build shows read-only.
#[derive(Debug, Clone, Serialize)]
pub struct Facts {
    /// The summon shortcut, as the user reads it.
    pub summon_hotkey: String,
    /// The copy-this-monitor shortcut, as the user reads it.
    pub grab_hotkey: String,
    /// Where Save writes when no folder has been chosen, for the placeholder.
    pub default_save_directory: String,
    /// Whether the Run-key registration is actually present on this machine.
    ///
    /// Read from the registry rather than from the stored setting, so a user
    /// who removed the entry by hand, or whose profile was copied to another
    /// machine, sees what is true rather than what was last asked for.
    pub autostart_registered: bool,
    /// The lowest and highest an area's opacity may be set to.
    pub opacity_range: (u8, u8),
    /// The lowest and highest a Filter area's strength may be set to.
    pub filter_range: (u8, u8),
    /// The lowest and highest a card may be sized to, in percent of the
    /// normal card.
    pub notice_size_range: (u8, u8),
    /// What the Language setting's **Windows' language** choice resolves to.
    ///
    /// Sent so the window can re-render itself the moment the row is used,
    /// including when the choice is *Windows' language* -- which it cannot work
    /// out for itself and which is not the same as the language this process is
    /// running in once somebody has changed the setting.
    pub system_language: String,
    /// Whether the window's acrylic backdrop actually applied.
    ///
    /// **The page needs this and cannot find it out.** With acrylic the panel
    /// is deliberately translucent, because the blur behind it is what makes
    /// that readable; without it the same translucency IS the founder's
    /// complaint from the rig -- the apps underneath show through and the text
    /// is hard to read. So the page raises its own opacity when this is false,
    /// rather than the window betting on an effect that may not have applied.
    pub acrylic: bool,
}

/// Opens the settings window, or brings it to the front if it is already open.
///
/// Never returns an error to its caller: the tray menu and the overlay both
/// call this, and neither has anywhere useful to put one. A failure is logged
/// and reported through the same channel a failed tray is.
pub fn open(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        // Already open. `show` before `set_focus` because a minimised window
        // takes focus without becoming visible, which reads as the menu item
        // doing nothing.
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    if let Err(error) = build(app) {
        crate::diagnostics::trouble("settings: could not open the settings window", &error);
    }
}

fn build(app: &AppHandle) -> Result<(), String> {
    let window = WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::App("settings/".into()))
        .title(crate::strings::text(crate::strings::Text::SettingsTitle))
        .inner_size(SIZE.0, SIZE.1)
        .min_inner_size(MINIMUM_SIZE.0, MINIMUM_SIZE.1)
        // A slim title bar of our own (section 3.2), so the window belongs to
        // the same product as the overlay rather than to Windows.
        .decorations(false)
        // Transparent so the panel's own rounded corners are what the user
        // sees, rather than a dark rectangle behind them.
        .transparent(true)
        .resizable(true)
        .center()
        // Shown by the page once it has painted. A window created visible
        // shows one white frame before the stylesheet lands, which on a dark
        // panel is a flash bright enough to be the first thing anyone reports.
        .visible(false)
        .build()
        .map_err(|error| format!("could not create the settings window: {error}"))?;

    // The apps behind the window are blurred, so the panel can be translucent
    // and still be readable. **The founder's words on the rig, 2026-09-17:**
    // *"the apps underneath should be blured, if not then the user has a hard
    // time reading the text."*
    //
    // # Acrylic rather than Mica, and the difference matters here
    //
    // Mica samples the desktop WALLPAPER. Acrylic blurs what is actually
    // behind the window, which is what was asked for: the point is the text
    // on top of a browser staying readable, and Mica would leave that browser
    // as sharp as it was.
    //
    // # Why the result is recorded rather than assumed
    //
    // This can fail -- an older Windows, a machine with transparency effects
    // turned off in Settings, a remote session. The panel's translucency is
    // only safe BECAUSE of the blur, so a silently unapplied effect would give
    // the user exactly the unreadable window this is meant to fix, and worse
    // than before. The page reads [`Facts::acrylic`] and makes itself opaque
    // when it is false. Measured, not hoped for.
    let applied = window
        .set_effects(WindowEffectsConfig {
            effects: vec![Effect::Acrylic],
            state: None,
            radius: Some(6.0),
            color: None,
            // New in tauri-utils 2.10 (Tauri 2.12): interactive Liquid Glass,
            // which its own docs scope to macOS 27 and Liquid Glass effects
            // only. It does nothing to Windows' acrylic, so `false` is today's
            // behaviour, stated rather than left to a `Default` that does not
            // exist for this struct (I-442).
            interactive: false,
        })
        .is_ok();
    ACRYLIC.store(applied, Ordering::SeqCst);
    if !applied {
        crate::diagnostics::note(
            "settings: no acrylic backdrop on this machine; the window draws opaque instead",
        );
    }
    Ok(())
}

/// The settings as they stand.
#[tauri::command]
pub fn settings_read() -> Settings {
    crate::settings::current()
}

/// The settings as UP-TAKE ships them.
///
/// The Reset button asks for these rather than carrying its own list. A second
/// copy of the defaults on the page is a list that stops matching
/// `Settings::default` the first time one changes, and the user who pressed
/// Reset would be put back to something that was never shipped. Asked for by
/// the founder on the rig, 2026-09-17.
#[tauri::command]
pub fn settings_defaults() -> Settings {
    Settings::default()
}

/// The facts the window shows and cannot change.
#[tauri::command]
pub fn settings_facts(app: AppHandle) -> Facts {
    Facts {
        summon_hotkey: crate::hotkey::SUMMON_LABEL.to_string(),
        grab_hotkey: crate::hotkey::GRAB_LABEL.to_string(),
        default_save_directory: crate::output::save_directory(&app)
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        autostart_registered: crate::autostart::is_registered(),
        opacity_range: OPACITY_RANGE,
        filter_range: FILTER_RANGE,
        notice_size_range: NOTICE_SIZE_PERCENT,
        system_language: crate::strings::system_language().to_string(),
        acrylic: ACRYLIC.load(Ordering::SeqCst),
    }
}

/// Opens the folder Save writes to, in Explorer.
///
/// Creates it first. A button that opens nothing because nobody has saved yet
/// is a button that looks broken, and the directory is one `Save` away from
/// existing anyway -- `write_file` creates it on first use by the same rule.
///
/// # Errors
///
/// When the folder cannot be resolved or created, or the opener refuses it.
#[tauri::command]
pub fn settings_open_save_folder(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;

    let folder = crate::output::save_directory(&app)?;
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("could not create {}: {error}", folder.display()))?;
    app.opener()
        .open_path(folder.to_string_lossy(), None::<&str>)
        .map_err(|error| format!("could not open {}: {error}", folder.display()))
}

/// Opens one of the licence files the installer carries, from the Help pane's
/// Licence section (`I-443`, `LEGAL-AND-COMMERCE.md` section 3), in a window
/// that shows the text and cannot change it ([`crate::licence_window`]).
///
/// `async` because it makes a window: in a synchronous command that freezes
/// the whole app on Windows, as [`settings_write`] found first.
///
/// # Errors
///
/// When `which` names no licence file, when the file is not in this build, or
/// when the window cannot be created. The page shows each in words.
#[tauri::command(async)]
pub fn settings_open_licence(app: AppHandle, which: String) -> Result<(), String> {
    crate::licence_window::open(&app, &which)
}

/// Remembers a folder the user picked in the dialog.
fn remember_picked(folder: &Path) {
    let mut picked = PICKED_FOLDERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !picked.iter().any(|known| known == folder) {
        picked.push(folder.to_path_buf());
    }
}

/// Checks that the save folder in `wanted` is one the user chose: none (the
/// default), the one in `stored`, or one picked in the dialog during this run.
///
/// The page is handed the folder as text so that it can show it, and sends it
/// back with the rest of the settings. This is what makes the dialog, and not
/// the page, the thing that decides where pictures are written.
#[cfg(test)]
fn check_save_folder(wanted: &Settings, stored: &Settings) -> Result<(), String> {
    trusted_folder(wanted, stored).map(|_| ())
}

/// [`check_save_folder`], answering with the folder that is trusted: the
/// stored one or the picked one that matched, exactly as it was stored or
/// returned by the dialog, never the caller's spelling of it (`Path` equality
/// compares components, so two different strings can be equal). `None` for no
/// folder at all.
fn trusted_folder(wanted: &Settings, stored: &Settings) -> Result<Option<PathBuf>, String> {
    let Some(folder) = &wanted.save_directory else {
        return Ok(None);
    };
    if let Some(known) = stored
        .save_directory
        .as_ref()
        .filter(|known| *known == folder)
    {
        return Ok(Some(known.clone()));
    }
    if let Some(known) = PICKED_FOLDERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|known| *known == folder)
    {
        return Ok(Some(known.clone()));
    }
    Err(format!(
        "nothing was changed: {} was not picked with Choose a folder",
        folder.display()
    ))
}

/// The folder check and the store as one step, the one at a time
/// ([`WRITING`]): `current` reads the settings as they stand, `store` writes
/// the new ones. Returns the settings that were replaced and what `store`
/// said, or the refusal, in which case `store` was not called.
fn check_and_store(
    settings: &Settings,
    current: impl FnOnce() -> Settings,
    store: impl FnOnce(Settings) -> Result<(), String>,
) -> Result<(Settings, Result<(), String>), String> {
    let _one_at_a_time = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = current();
    let mut checked = settings.clone();
    // The trusted value is what is stored, not the caller's spelling of it.
    checked.save_directory = trusted_folder(settings, &previous)?;
    let stored = store(checked);
    Ok((previous, stored))
}

/// Stores `settings`, persists them, and applies the ones a running app can
/// change without a restart.
///
/// # A save folder nobody picked is refused
///
/// Before anything else, and with the whole write ([`check_and_store`], which
/// checks through [`trusted_folder`]).
///
/// # The order is the contract
///
/// The store is written **first**, so that every effect below reads the same
/// values the window just sent and a failure part-way through cannot leave the
/// app running on a mixture of old and new.
///
/// # What a partial failure does
///
/// Reports the first thing that went wrong and applies the rest anyway. The
/// alternative -- stopping at the first error -- would let a failed registry
/// write mean the user's opacity change silently did not happen either. Each
/// of these is independent, and the honest outcome is *this one did not work*
/// rather than *nothing worked and you are not sure which*.
///
/// # Errors
///
/// When the save folder is not one the user chose, the whole write is
/// rejected before any setting changes. Only three are accepted: the one
/// already stored (also from an earlier run), one picked in the dialog during
/// this run, and none (the default).
///
/// When the settings file could not be written, the Run key could not be
/// changed, or the capture affinity could not be applied. The message names
/// which, and the setting is in force for this run regardless.
///
/// A capture affinity that waits for the overlay's next show is not among
/// them. If that write fails, the show reports it to the log, and this command
/// returned long before.
#[tauri::command(async)]
pub fn settings_write(app: AppHandle, settings: Settings) -> Result<(), String> {
    let (previous, stored) =
        match check_and_store(&settings, crate::settings::current, crate::settings::save) {
            Ok(done) => done,
            Err(refusal) => {
                // The log gets a fixed line: the refusal names the folder text the
                // page sent, which is not the log's to hold.
                crate::diagnostics::trouble("settings", &"a save folder nobody picked was refused");
                return Err(refusal);
            }
        };
    let mut first_failure: Option<String> = None;
    let mut fail = |error: String| {
        crate::diagnostics::trouble("settings", &error);
        if first_failure.is_none() {
            first_failure = Some(error);
        }
    };

    if let Err(error) = stored {
        fail(error);
    }

    // The OCR behaviour is not applied to any area here. Since roadmap 1.45 it
    // is the default a NEW OCR area takes, and an existing area changes only
    // from its own menu (`overlay::set_area_ocr_behaviour`), which is where the
    // re-read on a switch to In place now lives.

    // Only when it changed. Writing the Run key on every save would mean a
    // user who never touches that switch still has their registry written
    // every time they move a slider.
    if settings.start_with_windows != previous.start_with_windows
        && let Err(error) = crate::autostart::apply(settings.start_with_windows)
    {
        fail(error);
    }

    #[cfg(windows)]
    if settings.show_in_screen_recordings != previous.show_in_screen_recordings {
        if let Err(error) =
            crate::overlay::apply_capture_exclusion(&app, settings.show_in_screen_recordings)
        {
            fail(error);
        }
        // The cards on screen too, or one would keep the old policy until it
        // next moves (review of `#160`, round 2).
        if let Err(error) =
            crate::notice::apply_capture_policy(&app, settings.show_in_screen_recordings)
        {
            fail(error);
        }
    }
    // At every save, not only when the setting changed: one that failed is
    // tried again (review of `#226`, round 1). It does nothing when the icon
    // already says it.
    if let Err(error) = crate::tray::show_recordings(&app, settings.show_in_screen_recordings) {
        fail(error);
    }

    // Roadmap 1.72: a card stack on screen moves to a new anchor at once
    // (review of #198, round 2), not at its next card.
    if (settings.notice_up_down, settings.notice_across)
        != (previous.notice_up_down, previous.notice_across)
        && let Err(error) = crate::notice::reposition(&app)
    {
        fail(error);
    }

    // The user is choosing how the cards look: show a sample card as the new
    // settings would draw a real one, in place of the one already showing.
    if card_look(&settings) != card_look(&previous)
        && let Some(window) = app.get_webview_window(WINDOW_LABEL)
        && let (Ok(at), Ok(size)) = (window.outer_position(), window.outer_size())
    {
        crate::notice::preview(&app, Rect::new(at.x, at.y, size.width, size.height));
    }

    // The overlay repaints on this: opacity and the Filter wash are CSS
    // custom properties on its page, and the page owns its own rendering
    // (ADR-0011). Emitted on every save rather than only on an appearance
    // change -- it is one small payload, and a rule about which fields matter
    // is a rule that goes stale the first time a field is added.
    let _ = app.emit(CHANGED_EVENT, &settings);

    first_failure.map_or(Ok(()), Err)
}

/// Asks the user for a folder, and returns it.
///
/// The folder is remembered here too, and [`settings_write`] takes no other
/// new one.
///
/// # Why the dialog is opened here rather than in the WebView
///
/// `lib.rs` registers `tauri-plugin-dialog` for Rust's use and notes that **no
/// frontend capability grants it**, so the WebView cannot open dialogs. That is
/// a deliberate narrowing of what a compromised page could do, and it is worth
/// one command to keep.
///
/// # Blocking, and why that is safe exactly here
///
/// `diagnostics::report_failure` documents the house rule -- dialogs never
/// block -- and the reason is the event loop: a modal opened during `setup`
/// deadlocks the startup it is reporting on. This command is declared `async`,
/// so it runs off the event-loop thread and waiting here blocks only the
/// invocation. **A plain `#[tauri::command]` runs ON that thread**: until
/// 2027-01-02 this was one, and the rest of UP-TAKE stood still for as long as
/// the dialog was open. It must never be called from `setup` or from a window
/// event, and nothing does.
#[tauri::command(async)]
pub fn settings_choose_folder(app: AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;

    answer(
        app.dialog()
            .file()
            .set_title(crate::strings::text(crate::strings::Text::SettingsTitle))
            .blocking_pick_folder()
            .map(|folder| folder.to_string()),
    )
}

/// What the command tells the page: the dialog's folder, remembered and given
/// back; nothing when the dialog was cancelled.
fn answer(folder: Option<String>) -> Option<String> {
    folder.map(|folder| picked(&folder))
}

/// What the dialog answered: remembered, and handed back unchanged for the
/// page to show and send with its next save.
fn picked(folder: &str) -> String {
    remember_picked(Path::new(folder));
    folder.to_string()
}

/// Arms the first-run tour to run again (`ADR-0043` decision 5).
///
/// Does **not** start the tour now: it is taught on the overlay, and the
/// settings window is not the overlay. It runs the next time the overlay
/// opens, which is what the window says.
///
/// # Both halves, because the first one alone was a lie
///
/// ⚠️ **This cleared the stored flag and stopped**, and
/// [`crate::first_run::init`] decides once at startup and returns early when
/// the tour is recorded as done. So in a process that had already run it,
/// nothing re-read the file and the tour did not appear -- while the window
/// said it would, on the next overlay open. Found by the independent review of
/// `PR #105`.
///
/// **The file is written first and the process armed second.** A failure
/// between the two leaves the tour armed on disk, which shows it once more than
/// asked; the other order loses the request entirely on a crash. And the
/// process is armed **only** when the file was written, so the window's message
/// and the stored state cannot disagree.
///
/// # Errors
///
/// For any reason [`crate::config::clear_first_run_completed`] gives.
#[tauri::command]
pub fn settings_replay_tour() -> Result<(), String> {
    crate::config::clear_first_run_completed()?;
    crate::first_run::restart();
    Ok(())
}

/// Closes the settings window.
///
/// The custom title bar draws its own close button, so the page needs a way to
/// say so. `close` rather than `hide`: the window is cheap to rebuild, and a
/// hidden one would keep a WebView alive for a surface most people open twice
/// a year.
#[tauri::command]
pub fn settings_close(app: AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let _ = window.close();
    }
}

/// Every setting that changes how a card looks or where it shows, so a change
/// to any of them shows the sample card. *Show notifications* is one: the
/// sample is shown with it off too, so toggling it is a card change (review of
/// `#198`, round 6).
fn card_look(
    settings: &crate::settings::Settings,
) -> (
    bool,
    crate::settings::NoticesOn,
    crate::settings::NoticeUpDown,
    crate::settings::NoticeAcross,
    crate::settings::NoticeTheme,
    u8,
    u8,
) {
    (
        settings.notifications,
        settings.notices_on,
        settings.notice_up_down,
        settings.notice_across,
        settings.notice_theme,
        settings.notice_size_percent,
        settings.notice_seconds,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Facts, MINIMUM_SIZE, SIZE, WINDOW_LABEL, answer, check_and_store, check_save_folder,
        picked, remember_picked,
    };
    use crate::payload_keys::{assert_keys, assert_payload_coverage};
    use crate::settings::Settings;
    use std::path::Path;

    fn saving_to(folder: Option<&str>) -> Settings {
        Settings {
            save_directory: folder.map(Into::into),
            ..Settings::default()
        }
    }

    #[test]
    fn a_save_folder_nobody_picked_is_refused() {
        let stored = saving_to(Some(r"D:\Shots"));
        for folder in [
            r"D:\Never picked",
            r"\\server\share",
            r"\\server@SSL\share",
            r"\\?\UNC\server\share",
            r"D:\Shots\..\Elsewhere",
            r"D:\Shots\Inside",
            r"Shots",
            "",
        ] {
            let refused = check_save_folder(&saving_to(Some(folder)), &stored);
            assert!(
                refused.is_err_and(|why| why.contains(folder)),
                "{folder:?} was accepted, or refused without its name"
            );
            // And with nothing stored, which is how UP-TAKE ships.
            assert!(check_save_folder(&saving_to(Some(folder)), &saving_to(None)).is_err());
        }
    }

    /// Review of `#228`, round 5: path equality compares components, so a
    /// spelling of the picked folder that is equal but not the same text passed
    /// the check and was stored as the caller wrote it.
    #[test]
    fn what_is_stored_is_the_trusted_folder_not_the_callers_spelling() {
        let picked_as = "pick5//dialog/folder";
        remember_picked(Path::new(picked_as));
        let spelled = "pick5/dialog//folder";
        assert_eq!(Path::new(picked_as), Path::new(spelled));
        assert_ne!(picked_as, spelled);
        let mut seen = None;
        let done = check_and_store(
            &saving_to(Some(spelled)),
            || saving_to(None),
            |settings| {
                seen = Some(settings.save_directory.clone());
                Ok(())
            },
        );
        assert!(done.is_ok());
        let stored = seen.flatten().map(|folder| folder.into_os_string());
        assert_eq!(
            stored.as_deref().and_then(|folder| folder.to_str()),
            Some(picked_as)
        );
    }

    #[test]
    fn the_stored_folder_and_the_default_are_accepted() {
        let stored = saving_to(Some(r"\\nas\pictures"));
        assert_eq!(check_save_folder(&stored, &stored), Ok(()));
        assert_eq!(check_save_folder(&saving_to(None), &stored), Ok(()));
        assert_eq!(
            check_save_folder(&saving_to(None), &saving_to(None)),
            Ok(())
        );
    }

    /// Every folder picked in this run, not only the last: the save that
    /// carries the first may still be on its way when the second is picked.
    #[test]
    fn each_folder_picked_in_the_dialog_is_accepted() {
        let picked = [r"E:\First pick", r"\\nas\second pick"];
        for folder in picked {
            assert!(check_save_folder(&saving_to(Some(folder)), &saving_to(None)).is_err());
            remember_picked(Path::new(folder));
        }
        for folder in picked {
            assert_eq!(
                check_save_folder(&saving_to(Some(folder)), &saving_to(None)),
                Ok(())
            );
        }
    }

    /// The two commands need a running app, so what ties them to the check is
    /// read from their source: the dialog's answer is remembered, and a refused
    /// folder stops the write before the settings are stored.
    #[test]
    #[allow(clippy::expect_used, reason = "a failed expect is a failed test")]
    fn the_commands_use_the_check() {
        let source = include_str!("settings_window.rs");
        let body = |name: &str| {
            let start = source.find(name).expect("the command is in this file");
            let rest = &source[start..];
            &rest[..rest.find("\n}").expect("the command ends")]
        };
        let write = body("pub fn settings_write(");
        assert!(write.contains("check_and_store("));
        assert!(write.contains("crate::settings::save"));
        assert!(body("fn check_and_store(").contains("trusted_folder("));
        assert!(body("pub fn settings_choose_folder(").contains("answer("));
    }

    /// Review of `#228`, round 6: what the dialog answered reaches the page,
    /// and a cancelled dialog reaches it as nothing.
    #[test]
    fn the_page_gets_the_folder_the_dialog_answered() {
        let chosen = r"G:\Answered by the dialog";
        assert_eq!(answer(Some(chosen.to_string())).as_deref(), Some(chosen));
        assert!(answer(None).is_none());
        let stored = saving_to(None);
        assert!(check_save_folder(&saving_to(Some(chosen)), &stored).is_ok());
    }

    /// A refused folder stops the write before anything is stored, and the
    /// folder the dialog returned is one that can be stored.
    #[test]
    fn a_refused_folder_stores_nothing_and_a_picked_one_is_stored() {
        let stored = std::cell::RefCell::new(None::<Settings>);
        let store = |settings: Settings| {
            *stored.borrow_mut() = Some(settings);
            Ok(())
        };
        let refused = check_and_store(
            &saving_to(Some(r"\\server\share\never picked")),
            || saving_to(None),
            store,
        );
        assert!(refused.is_err());
        assert!(stored.borrow().is_none(), "nothing was stored");
        let chosen = picked(r"G:\Chosen in the dialog");
        let done = check_and_store(&saving_to(Some(&chosen)), || saving_to(None), store);
        assert!(done.is_ok_and(|(_, saved)| saved.is_ok()));
        assert_eq!(
            stored
                .borrow()
                .as_ref()
                .and_then(|s| s.save_directory.clone()),
            Some(chosen.into())
        );
    }

    /// A write holds the lock from the check to the store, so a second one
    /// cannot read the settings in between (review of `#228`, round 2). Seen
    /// from inside the store step, on the production lock itself.
    #[test]
    fn a_write_holds_the_lock_from_the_check_to_the_store() {
        // Both steps, the read of the settings the check compares with and the
        // store, are seen from inside, on the production lock itself.
        let held_at_read = std::cell::Cell::new(false);
        let held_at_store = std::cell::Cell::new(false);
        let done = check_and_store(
            &saving_to(None),
            || {
                held_at_read.set(super::WRITING.try_lock().is_err());
                saving_to(None)
            },
            |_| {
                held_at_store.set(super::WRITING.try_lock().is_err());
                Ok(())
            },
        );
        assert!(done.is_ok());
        assert!(
            held_at_read.get(),
            "the settings were read without the lock"
        );
        assert!(held_at_store.get(), "the store ran without the lock");
    }

    /// The log gets a fixed line for a refusal, not the folder text.
    #[test]
    #[allow(clippy::expect_used, reason = "a failed expect is a failed test")]
    fn the_log_gets_no_folder_text() {
        let source = include_str!("settings_window.rs");
        let start = source.find("pub fn settings_write(").expect("it is here");
        let rest = &source[start..];
        let write = &rest[..rest.find("\n}").expect("it ends")];
        let refusal = write.find("return Err(refusal)").expect("it refuses");
        let logged = &write[..refusal];
        let line = logged.rfind("diagnostics::trouble(").expect("and logs");
        assert!(!logged[line..].contains("refusal"), "only a fixed line");
    }

    /// What the dialog answered is what the page gets back and what the
    /// check then accepts, so a picker that returned something else, or
    /// remembered something else, would break choosing a folder.
    #[test]
    fn the_folder_the_dialog_returns_is_the_folder_the_check_accepts() {
        let folder = r"F:\Picked in the dialog";
        assert!(check_save_folder(&saving_to(Some(folder)), &saving_to(None)).is_err());
        assert_eq!(picked(folder), folder);
        assert_eq!(
            check_save_folder(&saving_to(Some(folder)), &saving_to(None)),
            Ok(())
        );
    }

    /// Toggling *Show notifications* alone is a card change and shows the
    /// sample (review of `#198`, round 6, finding 1).
    #[test]
    fn toggling_show_notifications_alone_changes_the_card_look() {
        let on = crate::settings::Settings::default();
        let off = crate::settings::Settings {
            notifications: !on.notifications,
            ..on.clone()
        };
        assert_ne!(super::card_look(&on), super::card_look(&off));
        assert_eq!(super::card_look(&on), super::card_look(&on.clone()));
    }

    /// `settings_write` may make a card window (the sample card), and a
    /// synchronous Tauri command runs on the event-loop thread, where making a
    /// window inside a command freezes the whole app on Windows: no tray, no
    /// close button (the founder's rig, 2026-12-02, with a sample card on
    /// show). So it is declared `async`, which moves it off that thread and
    /// leaves the window to be made from a queued main-thread job.
    #[test]
    fn settings_write_does_not_run_on_the_event_loop_thread() {
        let code = include_str!("settings_window.rs");
        let at = code.find("pub fn settings_write(").unwrap_or(usize::MAX);
        assert!(at < usize::MAX, "`settings_write` is in this file");
        let before = &code[..at];
        let attribute = before.rfind("#[tauri::command").map(|from| &before[from..]);
        assert!(
            attribute.is_some_and(|text| text.starts_with("#[tauri::command(async)]")),
            "`settings_write` must be `#[tauri::command(async)]`"
        );
    }

    /// The same for the other two commands here that make a window or wait for
    /// one: a licence window (on the founder's rig, 2027-01-02, one press of
    /// *Open* in Help froze the whole app, *Quit* included) and the folder
    /// dialog.
    #[test]
    fn commands_that_open_something_do_not_run_on_the_event_loop_thread() {
        let code = include_str!("settings_window.rs");
        for name in ["settings_open_licence", "settings_choose_folder"] {
            let (before, _) = code
                .split_once(&format!("pub fn {name}("))
                .unwrap_or_else(|| panic!("`{name}` is in this file"));
            let attribute = before.rfind("#[tauri::command").map(|from| &before[from..]);
            assert!(
                attribute.is_some_and(|text| text.starts_with("#[tauri::command(async)]")),
                "`{name}` must be `#[tauri::command(async)]`"
            );
        }
    }

    /// The same for the card page's own window work: sizing and hiding a
    /// card's window (a click on a card, or its time running out) is not done
    /// on the event-loop thread, which may be inside a drag of the settings
    /// window at that moment.
    #[test]
    fn notice_resize_does_not_run_on_the_event_loop_thread() {
        let code = include_str!("notice.rs");
        let at = code.find("pub fn notice_resize(").unwrap_or(usize::MAX);
        assert!(at < usize::MAX, "`notice_resize` is in notice.rs");
        let before = &code[..at];
        let attribute = before.rfind("#[tauri::command").map(|from| &before[from..]);
        assert!(
            attribute.is_some_and(|text| text.starts_with("#[tauri::command(async)]")),
            "`notice_resize` must be `#[tauri::command(async)]`"
        );
    }

    #[test]
    fn the_window_is_not_the_overlay() {
        // Two labels, one process. `overlay::overlay_window` looks its window
        // up by label and `lib.rs`'s window-event hook returns early for any
        // other, so a collision here would send the settings window's move and
        // resize events into `sync_bounds` and have it fight the user's mouse.
        assert_ne!(WINDOW_LABEL, crate::overlay::WINDOW_LABEL);
    }

    #[test]
    fn the_window_cannot_be_dragged_smaller_than_its_layout() {
        assert!(MINIMUM_SIZE.0 < SIZE.0 && MINIMUM_SIZE.1 < SIZE.1);
        // The sidebar is a fixed 196px (UI-UX.md section 3.2); a minimum that
        // did not clear it with room for a row would let the window be resized
        // into something that cannot show a setting.
        assert!(MINIMUM_SIZE.0 > 196.0 * 2.0);
    }

    #[test]
    fn the_facts_reach_the_window_under_the_keys_it_reads() {
        assert_keys(
            "Facts",
            &Facts {
                summon_hotkey: "Win+Shift+U".to_string(),
                grab_hotkey: "Win+Shift+G".to_string(),
                default_save_directory: r"C:\Users\someone\Pictures\UP-TAKE".to_string(),
                autostart_registered: false,
                opacity_range: (10, 100),
                filter_range: (5, 60),
                notice_size_range: (75, 200),
                system_language: "en".to_string(),
                acrylic: true,
            },
            &[
                "summon_hotkey",
                "grab_hotkey",
                "default_save_directory",
                "autostart_registered",
                "opacity_range",
                "filter_range",
                "notice_size_range",
                "system_language",
                "acrylic",
            ],
        );
    }

    #[test]
    fn no_payload_in_this_module_escapes_the_key_table() {
        assert_payload_coverage(
            "settings_window.rs",
            include_str!("settings_window.rs"),
            &["Facts"],
            &[],
        );
    }
}

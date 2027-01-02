// Not `cfg(windows)`-gated, for the same reason `output` and `precapture`
// are not: the registration itself is Windows-only and is gated inside, while
// `launched_by_windows` is a command-line reading that `setup` calls
// unconditionally. The crate is Windows-only today.
mod autostart;
mod captures;
mod click_through;
mod config;
#[cfg(debug_assertions)]
mod dev_harness;
mod diagnostics;
mod first_run;
mod freeze;
mod hotkey;
mod licence_window;
mod notice;
mod ocr;
mod ocr_words;
mod output;
mod overlay;
mod overlay_state;
#[cfg(windows)]
mod overlay_wndproc;
mod panel;
mod picker;
mod picture_file;
// Test-only. `I-67`: a payload key reaches the frontend by a route no guard in
// this repository can see, so each module pins its own key sets and this holds
// the machinery they share.
#[cfg(test)]
mod payload_keys;
mod placement;
// Not `cfg(windows)`-gated, for the same reason `output` is not: it calls
// `uptake_capture::capture_region`, which is itself Windows-only, and the
// modules that consume it are unconditional. The crate is Windows-only today.
mod precapture;
mod settings;
mod settings_window;
// Test-only: where a block comment ends, for the tests that read this crate's
// own source. `sticky` and `placement` both strip comments and share it.
#[cfg(test)]
mod source_guard;
mod sticky;
mod strings;
mod tray;
mod watch;

use std::sync::Mutex;

use tauri::{Manager, RunEvent, WindowEvent};
use uptake_core::area::AreaStore;

/// Builds and runs the Tauri application.
///
/// Returns the startup error rather than handling it here, so the caller
/// decides how to exit. This matters: `std::process::exit` terminates without
/// unwinding, so no `Drop` implementation runs — and this app owns things whose
/// cleanup lives in destructors and in `RunEvent::Exit` hooks, reached only by
/// letting `.run()` below shut the event loop down normally.
///
/// **What this is *not* protecting against, so nobody re-derives it wrongly:**
/// the single-instance guard's OS mutex is safe either way. It is a named
/// kernel object, the system closes every handle when a process terminates, and
/// the object dies with its last handle — so the next launch's `CreateMutexW`
/// cannot see `ERROR_ALREADY_EXISTS` no matter how this one ended. The plugin
/// (2.5.5, the version in `Cargo.lock`; a later 2.x may differ, and the
/// conclusion does not depend on it) keeps the mutex in an `InstanceLock` resource that Tauri
/// drops in `AppHandle::cleanup_before_exit`, after the app's own exit
/// handler; that release is tidiness, not a correctness requirement, and a
/// stale lock blocking a relaunch is not a reachable state.
/// Do not write recovery code for it.
///
/// A *second* instance never gets here anyway: the guard's own setup hook calls
/// `std::process::exit(0)` itself, deliberately, before this crate's `setup`
/// closure — and therefore before `ClickThrough`, the hotkey or the tray exist
/// — so there is nothing of ours left unreleased at that point.
///
/// Not `.expect()` either: architecture.md §5 forbids unwrap/expect outside
/// tests, and the workspace lints enforce it. A panic in an always-on tray app
/// is a lost session.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> tauri::Result<()> {
    // Roadmap 1.35 gate 1's measurement switch, first so it precedes every
    // window: the overlay declared in `tauri.conf.json` is created on this
    // thread, and a window takes its DPI hosting behaviour from its thread at
    // creation. Off unless `UPTAKE_DEV_DPI_HOSTING` is set. See `dev_harness`.
    #[cfg(all(debug_assertions, windows))]
    dev_harness::apply_dpi_hosting();

    let mut builder = tauri::Builder::default();

    // Registered before every other plugin, deliberately: plugins initialize
    // in registration order and the guard's setup hook can call
    // `std::process::exit(0)` synchronously the moment it finds another
    // instance's mutex, so this ordering is what keeps a doomed second
    // process from spending any time on global-shortcut, dialog, or this
    // crate's own `setup` closure first.
    //
    // Debug-only escape hatch: this is also the only way M-9 (another app
    // already holding the hotkey) was tested — a second UP-TAKE instance
    // standing in for the other app. A guarded process never reaches
    // `hotkey::install`, so `UPTAKE_DEV_ALLOW_MULTIPLE` skips registering the
    // guard to keep that test possible. See `dev_harness`.
    #[cfg(debug_assertions)]
    let single_instance_disabled = dev_harness::single_instance_disabled();
    #[cfg(not(debug_assertions))]
    let single_instance_disabled = false;

    if !single_instance_disabled {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // A relaunch is the same signal as the hotkey — the user wants the
            // overlay, not a second process — so it gets the same response.
            //
            // Printed unconditionally in debug builds (not gated behind
            // `UPTAKE_DEV_RESHOW` like `dev_harness::log_summon`): this is the
            // only external signal that the guard's callback fired at all, and
            // the second process exits before it can log anything of its own.
            // ⚠️ NO LONGER `#[cfg(debug_assertions)]`, and that is a deliberate
            // behaviour change rather than a lint dodge. Release clippy caught
            // the re-export as unused, which is what surfaced the question.
            //
            // Judged per site, which is why part 2 of 1.15 exists rather than a
            // mechanical sweep: this event is a LITERAL with no screen content,
            // it is exactly what a support conversation wants ("it was already
            // running"), and it fires only on a relaunch attempt, so it cannot
            // flood the file. `I-42` is the record of release builds logging
            // almost nothing; this is one line in the other direction.
            diagnostics::note("single-instance: relaunch detected, summoning the overlay");
            overlay::summon(app);
        }));
    }

    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // The pinned-capture transport (task 1.9b).
        //
        // Registered with the **asynchronous** API, and the honest note is that
        // as used it buys nothing over the synchronous one. wry calls a custom
        // protocol handler from inside its `WebResourceRequested` handler, on the
        // WebView2 UI thread (`wry-0.55.1/src/webview2/mod.rs:955-1027`), and
        // responding inline as below keeps the lock and the copy on that thread.
        // This comment previously claimed the async form moved that work off the
        // request path; it does not, and only `responder.respond` from another
        // thread would.
        //
        // Left inline deliberately: the store holds **PNG** bytes, a few hundred
        // KB for a typical area rather than the tens of MB an earlier comment
        // here claimed (that figure is the *raw* BGRA size in `output.rs`), and
        // the versioned immutable URL means one fetch per capture, not one per
        // repaint. The async registration stays because it is the form that can
        // be made to defer without a signature change if a pin ever gets big
        // enough to need it.
        .register_asynchronous_uri_scheme_protocol(captures::SCHEME, |ctx, request, responder| {
            responder.respond(captures::serve(ctx, request));
        })
        // Used only from Rust: to report a failure (architecture §4) and to
        // choose an image file for a snapshot (roadmap 1.77). No frontend
        // capability grants it: the WebView can ask for the panel's command
        // that opens the file dialog, and for no dialog of its own.
        .plugin(tauri_plugin_dialog::init())
        // The freeze probe's IPC endpoint is registered in debug builds only.
        // Nothing stamps a probe in release, so the release form was an inert
        // endpoint with an empty body — harmless, but a command surface that
        // exists for no reason is still a command surface (PR #28 review,
        // finding D). Two lists rather than a `#[cfg]` inside the macro,
        // because `generate_handler!` takes a path list and does not expand
        // attributes on its items.
        //
        // **The frontend half still ships**: `reportFreezeLatency` and its
        // effect are in the release bundle, inert because `freeze_probe` is
        // always null. `debug_assertions` is a Rust concept and does not reach
        // TypeScript, so that is a stated limit rather than an oversight.
        .invoke_handler({
            #[cfg(debug_assertions)]
            {
                tauri::generate_handler![
                    overlay::overlay_escape,
                    overlay::overlay_arm_type,
                    overlay::overlay_toggle_freeze,
                    overlay::overlay_freeze_hidden,
                    overlay::overlay_report_latency,
                    overlay::overlay_confirm_marks,
                    overlay::overlay_report_freeze_latency,
                    overlay::overlay_report_scale,
                    overlay::overlay_dismiss_focused,
                    notice::notice_take,
                    notice::notice_resize,
                    notice::notice_hover,
                    overlay::overlay_rename_area,
                    panel::panel_view,
                    panel::panel_resize,
                    panel::panel_close,
                    panel::panel_set_name,
                    panel::panel_return_keyboard,
                    panel::panel_set_watch,
                    panel::panel_set_held,
                    panel::panel_set_tuning,
                    panel::panel_snapshot,
                    panel::panel_choose_snapshot,
                    picker::panel_pick_colour,
                    picker::panel_area_main_colour,
                    picker::picker_ready,
                    picker::picker_focus,
                    picker::picker_still,
                    picker::picker_pick,
                    picker::picker_cancel,
                    panel::panel_set_type,
                    panel::panel_set_ocr,
                    panel::panel_set_depth,
                    panel::panel_set_sticky,
                    panel::panel_set_on_resize,
                    panel::panel_set_click_through,
                    panel::panel_export,
                    overlay::overlay_toggle_held_focused,
                    overlay::overlay_ocr_copy_focused,
                    overlay::overlay_ocr_select_all_focused,
                    overlay::overlay_request_state,
                    overlay::overlay_active_monitor,
                    first_run::overlay_report_coach,
                    strings::overlay_language,
                    settings_window::settings_read,
                    settings_window::settings_write,
                    settings_window::settings_facts,
                    settings_window::settings_choose_folder,
                    settings_window::settings_replay_tour,
                    settings_window::settings_open_save_folder,
                    settings_window::settings_open_licence,
                    licence_window::licence_text,
                    settings_window::settings_defaults,
                    settings_window::settings_close
                ]
            }
            #[cfg(not(debug_assertions))]
            {
                tauri::generate_handler![
                    overlay::overlay_escape,
                    overlay::overlay_arm_type,
                    overlay::overlay_toggle_freeze,
                    overlay::overlay_freeze_hidden,
                    overlay::overlay_report_latency,
                    overlay::overlay_confirm_marks,
                    overlay::overlay_dismiss_focused,
                    notice::notice_take,
                    notice::notice_resize,
                    notice::notice_hover,
                    overlay::overlay_rename_area,
                    panel::panel_view,
                    panel::panel_resize,
                    panel::panel_close,
                    panel::panel_set_name,
                    panel::panel_return_keyboard,
                    panel::panel_set_watch,
                    panel::panel_set_held,
                    panel::panel_set_tuning,
                    panel::panel_snapshot,
                    panel::panel_choose_snapshot,
                    picker::panel_pick_colour,
                    picker::panel_area_main_colour,
                    picker::picker_ready,
                    picker::picker_focus,
                    picker::picker_still,
                    picker::picker_pick,
                    picker::picker_cancel,
                    panel::panel_set_type,
                    panel::panel_set_ocr,
                    panel::panel_set_depth,
                    panel::panel_set_sticky,
                    panel::panel_set_on_resize,
                    panel::panel_set_click_through,
                    panel::panel_export,
                    overlay::overlay_toggle_held_focused,
                    overlay::overlay_ocr_copy_focused,
                    overlay::overlay_ocr_select_all_focused,
                    overlay::overlay_request_state,
                    // BOTH lists, and that is the whole of the care this needs:
                    // a command registered only in the debug list is a feature
                    // that works for whoever built it and is absent from the
                    // product (`ADR-0044` decision 3 is the same rule about
                    // startup). `I-405` is itself a defect nothing but a real
                    // launch could see, so shipping its fix to debug only would
                    // be the joke the row is about.
                    overlay::overlay_active_monitor,
                    first_run::overlay_report_coach,
                    strings::overlay_language,
                    settings_window::settings_read,
                    settings_window::settings_write,
                    settings_window::settings_facts,
                    settings_window::settings_choose_folder,
                    settings_window::settings_replay_tour,
                    settings_window::settings_open_save_folder,
                    settings_window::settings_open_licence,
                    licence_window::licence_text,
                    settings_window::settings_defaults,
                    settings_window::settings_close
                ]
            }
        })
        .on_window_event(|window, event| {
            // A card's window never keeps the keyboard (ADR-0054): a click on
            // a card hands it straight back, or placing goes deaf to `Esc`.
            if window.label().starts_with(notice::LABEL_PREFIX)
                && matches!(event, WindowEvent::Focused(true))
            {
                notice::give_focus_back(window.app_handle(), window);
                return;
            }
            if window.label() != overlay::WINDOW_LABEL {
                return;
            }
            // The overlay rises to the top whenever it takes focus; the
            // settings panel goes back above it (roadmap 1.60).
            if matches!(event, WindowEvent::Focused(true)) {
                panel::raise(window.app_handle());
            }
            // Each of these can invalidate the overlay's fit — tao's
            // WM_DPICHANGED handler rescales the window's physical size, which
            // sync_bounds must undo. sync_bounds is self-converging, so the
            // events raised by its own corrections come back here and find
            // nothing to do.
            if matches!(
                event,
                WindowEvent::Moved(_)
                    | WindowEvent::Resized(_)
                    | WindowEvent::ScaleFactorChanged { .. }
            ) && let Err(error) = overlay::sync_bounds(window.app_handle())
            {
                diagnostics::trouble("overlay: could not re-sync after a window event", &error);
            }
        })
        .setup(|app| {
            // FIRST, before anything that might want to report a failure.
            // Task 1.15: everything below this line can use `tracing`; nothing
            // above it can, which is why there is nothing above it.
            //
            // A failure here is deliberately not fatal and is reported through
            // the channel that still works -- see `diagnostics::init`.
            // `init` logs its own success, including the log path -- see its
            // docs. Only the failure needs handling here, and it cannot be
            // logged, because the thing that failed is the log.
            if let Err(error) = diagnostics::init() {
                #[allow(
                    clippy::print_stderr,
                    reason = "the thing that failed IS the log, so logging this would be circular. One of the two sinks task 1.15 part 2 deliberately leaves on stderr"
                )]
                {
                    eprintln!(
                        "diagnostics: no log file this run ({error}); continuing, because a capture tool that will not start without its own log is worse than one without a log"
                    );
                }
            }

            // Recorded here because `setup` runs on the event-loop thread, so
            // this is the identity every later summon is compared against.
            #[cfg(debug_assertions)]
            dev_harness::record_main_thread();
            // Says whether the gesture probe is armed, on both paths — `I-11`.
            // Beside the other startup announcements rather than inside the poll
            // thread, so it lands before the operator has done anything and
            // cannot be mistaken for a response to a gesture.
            #[cfg(debug_assertions)]
            dev_harness::announce_pacing();
            // Scheduled from setup rather than from a state transition: the
            // check it drives has to fire *while PLACEMENT is up*, and the
            // operator is the one who gets there — a timer started at launch is
            // what gives them time to. Off unless the variable is set.
            #[cfg(debug_assertions)]
            dev_harness::schedule_monitor_perturb(app.handle());
            // The user's settings, before anything reads one (roadmap 1.14).
            // `init` pushes the freeze scope and the display format into
            // `freeze`'s atomics as it loads, so the two announcements below
            // report a value that is already in force rather than one they are
            // about to set.
            //
            // ⚠️ **Before `first_run::init` and before the summon**, both of
            // which now read a setting: the tour decides whether to run and the
            // summon decides whether to happen at all.
            settings::init();
            // Decided once, right after the settings load, and used twice: the
            // overlay window takes the keyboard at creation only when it is about
            // to be shown (`I-457`), and the summon at the end of setup happens on
            // the same answer. `tauri.conf.json` marks the window `create: false`
            // so that this is the one place it is made.
            let starts_placing = autostart::starts_placing(
                autostart::launched_by_windows(std::env::args()),
                settings::current().hand_launch_state,
            );
            overlay::create(app.handle(), starts_placing)?;
            // Read once, here, so the answer cannot change under a running
            // Placement — a setting that flipped between `sync_warm_sessions`
            // starting the sessions and `freeze` consulting them would leak
            // four held sessions. Still an environment variable: 1.9f's warm
            // path is settings-gated in the roadmap and is NOT one of the
            // rows `UI-UX.md` section 4 inventories, so giving it a
            // control here would be inventing a row that window's own rule
            // forbids. Recorded rather than decided in passing.
            freeze::init_warm_capture();
            // The display format and the freeze scope are both settings now.
            // These two calls say which value is in force and where it came
            // from, so a rig log still names the condition that produced its
            // numbers, which is the whole of what the old `init_*` pair was
            // protecting (`UT-F-46`).
            freeze::announce_display_format();
            freeze::announce_freeze_scope();
            // NOT under `cfg(debug_assertions)`, unlike the three `dev_harness`
            // calls above, and that is the whole point of `I-42`: the build this
            // switch exists for is the release build, whose log otherwise
            // reports only the actions that missed the bar. It announces on both
            // paths, and the unarmed line is the one that matters.
            output::init_report_verbosity();
            // State must be managed and the poll thread parked before the
            // first `overlay::show`, which activates the poll.
            app.manage(click_through::ClickThrough::new());
            click_through::spawn_poll_thread(app.handle().clone());
            // The overlay's interaction state (ADR-0012), managed before the
            // first summon so `drive` always has it to read.
            app.manage(Mutex::new(overlay_state::OverlayState::Hidden));
            // The area store (ADR-0009, task 1.6b), managed before the first
            // summon: `has_areas` reads it to decide whether Living is real, and
            // the placement hook writes it when a drag creates one.
            app.manage(Mutex::new(AreaStore::new()));
            // The pinned captures a Screenshot area renders (task 1.9b). Managed
            // here rather than lazily because the URI scheme handler is live from
            // the first frame and reads it on every request.
            app.manage(Mutex::new(captures::CaptureStore::default()));
            // Chain a system-cursor restore onto the panic hook before anything
            // can override the cursor, so a panic while placing does not leave
            // every app showing the crosshair. See `placement`.
            placement::install_panic_guard();
            // Sticky areas (roadmap 1.47). This only remembers the handle:
            // the thread that follows windows starts with the first area
            // that is made sticky, and never for a user who has none.
            sticky::init(app.handle());
            // Clear any cursor override a *previous* run left behind. The system
            // cursor is global and survives a hard kill (ADR-0014 accepts that),
            // so without this the user keeps a crosshair everywhere until they
            // reload their cursor scheme — and, worse, this process would take
            // that crosshair for the genuine cursor when it snapshots the set it
            // restores from. Cheap, and it makes a crashed run self-repairing.
            placement::clear_cursor_residue();
            // Display-configuration changes reach a *visible* overlay only
            // through WM_DISPLAYCHANGE, which tao does not surface — the
            // native hook is the M-6 subscription (task 1.3).
            //
            // Logged rather than propagated: `?` here would refuse to start the
            // whole app over a degraded subscription. What is actually lost is
            // narrow — `show` still re-fits the overlay, and the Moved/Resized/
            // ScaleFactorChanged hook above still drives `sync_bounds`; only a
            // display change arriving while the overlay is already visible goes
            // unnoticed. Architecture §5 class 3: log with context, keep the app
            // alive.
            #[cfg(windows)]
            if let Err(error) = overlay_wndproc::install(app.handle()) {
                diagnostics::trouble(
                    "display-watch: display changes while the overlay is visible will not be tracked",
                    &error,
                );
            }
            // ADR-0019: excluded from every capture API unless the user has
            // asked otherwise. Not fatal: a failed call degrades to "the
            // overlay is visible in captures" (decision 4), which is worse than
            // the norm but not a reason to refuse to start.
            //
            // ⚠️ **No longer one-time**, and the word is struck rather than
            // quietly dropped: roadmap 1.14 ships the *Show UP-TAKE in screen
            // recordings* switch ADR-0019 always named, so the affinity follows
            // that setting. With the setting on, nothing is written here: the
            // overlay is still hidden, and the write waits for its first show
            // (`overlay::affinity_write` has the reason). What is unchanged is
            // the default and the reasoning behind it: off, so the overlay is
            // excluded until the user says otherwise.
            #[cfg(windows)]
            if let Err(error) =
                overlay::apply_capture_exclusion(app.handle(), settings::current().show_in_screen_recordings)
            {
                diagnostics::trouble("overlay", &error);
            }
            // Registered before the tray: architecture §4's mitigation is
            // telling the user a failed registration, and that still holds
            // even if the tray itself fails to build right after — the two
            // failures are independent and neither should hide the other.
            // Never fatal — see `hotkey::install`.
            hotkey::install(app.handle());
            // The tray is now the only quit path (PRODUCT-VISION §4.3) as well
            // as a second way to summon the overlay. Never fatal — but not
            // silent either: losing the tray in a release build leaves a
            // process with no window, no taskbar entry and no way to quit, so
            // `tray::install` reports its own failure to the user the way
            // `hotkey::install` does rather than logging into a void. See the
            // `tray` module docs.
            tray::install(app.handle());
            // Whether this session runs the first-run tour (roadmap 1.18). Before
            // the summon below, so the summon's own transition is the tour's
            // first event and the coach is on screen with the overlay.
            first_run::init();
            // A hand launch enters Placement, in every build (roadmap 1.34,
            // ADR-0044 decisions 1 and 3). This used to sit under
            // `#[cfg(debug_assertions)]`, so `pnpm tauri dev` landed in
            // Placement and an installed build landed in Hidden with only a
            // tray icon: the one startup a user gets was the one no developer
            // saw (`I-354`). It stays last in `setup`, after the hotkey and the
            // tray, which are the two ways back up once Esc has put the overlay
            // away.
            //
            // It also agrees with a relaunch now: the single-instance callback
            // above already summons, so launching UP-TAKE gives the same answer
            // whether or not it was running.
            //
            // ADR-0044 in full, since roadmap 1.14. A launch *with Windows*
            // stays Hidden, recognised **only** by an argument the autostart
            // registration itself passes and never inferred from the
            // environment (decision 2), which is why this reads the command
            // line rather than asking Windows whether it started us. `I-391`
            // closed: `autostart` writes the registration and puts that
            // argument in it.
            //
            // The hand-launch case is a setting now, defaulting to Placing
            // (`UI-UX.md` section 4). A user who has chosen Hidden gets the
            // same startup an autostart does; the argument still decides
            // whether this *is* a hand launch, and the setting decides only
            // what a hand launch does.
            if starts_placing {
                overlay::summon(app.handle());
            }
            Ok(())
        })
        // `build` + `run` rather than `run(context)` alone, to reach
        // `RunEvent::Exit`: a graceful shutdown (the tray Quit) must restore the
        // system cursors the placement layer may have overridden. A *hard* kill
        // runs none of this — see the `placement` module docs.
        .build({
            // Bound here, in a block of its own, purely to scope the waiver
            // below to this one macro.
            //
            // ⚠️ **This is NOT one of UP-TAKE's stderr sinks.** `generate_context!`
            // is Tauri's macro and its EXPANSION contains an `eprintln!`, which
            // clippy attributes to the call site: the ban task 1.15 part 2 added
            // fires on code nobody here wrote and cannot change. Worth knowing
            // before widening any macro ban: a third-party macro can put a
            // banned call in your crate, and the lint names your line for it.
            #[allow(
                clippy::print_stderr,
                reason = "the eprintln is inside tauri's generate_context! expansion, not ours (task 1.15 part 2)"
            )]
            let context = tauri::generate_context!();
            context
        })?
        .run(|_app, event| {
            if let RunEvent::Exit = event {
                placement::teardown();
            }
        });
    Ok(())
}

/// Every command the pages can call, by name.
///
/// Naming them here is what makes a grant necessary: Tauri then writes an
/// `allow-<command>` permission for each one, and refuses a call from a window
/// whose file in `capabilities/` does not list it. With no list, every command
/// is open to every window.
///
/// A new command therefore goes in three places: here, in `lib.rs`'s two
/// handler lists, and in the capability of each window whose page calls it.
/// `src/lib/window-grants.test.ts` fails until the three agree.
const COMMANDS: &[&str] = &[
    "licence_text",
    "notice_hover",
    "notice_resize",
    "notice_take",
    "overlay_active_monitor",
    "overlay_arm_type",
    "overlay_confirm_marks",
    "overlay_dismiss_focused",
    "overlay_escape",
    "overlay_freeze_hidden",
    "overlay_language",
    "overlay_ocr_copy_focused",
    "overlay_ocr_select_all_focused",
    "overlay_rename_area",
    "overlay_report_coach",
    "overlay_report_freeze_latency",
    "overlay_report_latency",
    "overlay_report_scale",
    "overlay_request_state",
    "overlay_toggle_freeze",
    "overlay_toggle_held_focused",
    "panel_area_main_colour",
    "panel_choose_snapshot",
    "panel_close",
    "panel_export",
    "panel_pick_colour",
    "panel_resize",
    "panel_return_keyboard",
    "panel_set_click_through",
    "panel_set_depth",
    "panel_set_held",
    "panel_set_name",
    "panel_set_ocr",
    "panel_set_on_resize",
    "panel_set_sticky",
    "panel_set_tuning",
    "panel_set_type",
    "panel_set_watch",
    "panel_snapshot",
    "panel_view",
    "picker_cancel",
    "picker_focus",
    "picker_pick",
    "picker_ready",
    "picker_still",
    "settings_choose_folder",
    "settings_close",
    "settings_defaults",
    "settings_facts",
    "settings_open_licence",
    "settings_open_save_folder",
    "settings_read",
    "settings_replay_tour",
    "settings_write",
];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(error) = tauri_build::try_build(attributes) {
        // What `tauri_build::build` does with the same error.
        println!("{error:#}");
        std::process::exit(1);
    }
}

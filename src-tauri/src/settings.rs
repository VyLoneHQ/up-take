//! Every setting the user can change, and the one place the rest of the app
//! asks what they chose (roadmap 1.14).
//!
//! The values live in `config.toml` beside the first-run tour's state
//! ([`crate::config`]); this module holds them in memory, hands them to the
//! settings window over IPC, and pushes the ones with a fast-path reader into
//! the atomics those readers already use.
//!
//! # The inventory is a document, not a guess
//!
//! `UI-UX.md` section 4 is the check-list this module is built against: one row
//! per setting, each with the decision that put it there. It is deliberately
//! the authority rather than the roadmap's prose, because that prose has
//! already been wrong about its own count once -- it said three settings while
//! the code and `ADR-0026`'s third amendment both said four.
//!
//! **Three of section 4's rows are not here, and their absence is
//! recorded rather than silent.** *Keep the picture from when it was placed* is
//! roadmap `1.42` and not built yet. The other two are the hotkey rows. A rebindable shortcut
//! needs a control that captures a keystroke, and section 3.2 allows three
//! control shapes -- a toggle, a segmented choice, a slider -- and says that
//! needing a fourth is a sign the setting does not belong in this window. Those
//! two rows are shown read-only here and the question is the founder's.
//!
//! # Why the settings are a snapshot rather than a lock the readers hold
//!
//! [`current`] clones. The alternative is handing out a guard, and the readers
//! are the click-through poll, the placement hook and the freeze path -- three
//! places where holding a lock across a capture is how a frame gets missed.
//! The values are a dozen bytes; the copy is cheaper than the contention.
//!
//! # A setting that a hot path reads does not read it from here
//!
//! [`crate::freeze`] keeps its own atomics for the freeze scope and the display
//! format, because they are consulted per frame and per keypress. This module
//! **pushes** into them on load and on every change, so there is still one
//! place the value is decided and one place it is stored. That is the same
//! arrangement those atomics already had with their environment variables, with
//! the source swapped -- which is what each of their doc comments said 1.14
//! would do.
//!
//! # The environment variables still win, and that is deliberate
//!
//! `UPTAKE_FREEZE_FORMAT` and `UPTAKE_FREEZE_ALL_MONITORS` override the stored
//! setting when they are set to a value those readers accept. They are how the
//! rig measures a named format without clicking through a window, `output.rs`
//! documents the first as a supported override, and a measurement run that
//! silently took a stored setting instead would be `UT-F-46` again. The
//! override announces itself on startup, as it always has.

use std::path::PathBuf;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

/// Where an area's opacity may sit, as a percentage.
///
/// The floor is not zero: an area at 0 % is invisible, has no border to grab
/// and no chrome to right-click, so it cannot be recovered except from
/// Placement. `ADR-0015` makes the chrome the area's handle, and a slider that
/// can strand an area contradicts it.
pub const OPACITY_RANGE: (u8, u8) = (10, 100);

/// Where a Filter area's strength may sit, as a percentage.
///
/// The ceiling is not 100 % for the reason the type exists: a Filter area is
/// something the user goes on working underneath (`ADR-0038`), and a wash dense
/// enough to hide the content is a Default area with extra steps.
pub const FILTER_RANGE: (u8, u8) = (5, 60);

/// Which state a launch by hand lands in (`ADR-0044` decision 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HandLaunchState {
    /// The overlay comes up in Placement. The shipped default, roadmap 1.34.
    #[default]
    Placing,
    /// The overlay stays hidden, as a launch with Windows does.
    Hidden,
}

/// Which monitor UP-TAKE's notification cards appear on (`ADR-0054`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoticesOn {
    /// The main monitor, whichever monitor the area is on. The default: the
    /// maintainer's rig, 2026-11-05 (*"the notifications should always show
    /// ONLY on the "main" monitor"*).
    #[default]
    MainMonitor,
    /// The monitor that holds most of the area that raised the card.
    AreasMonitor,
}

/// Where on its monitor the card stack sits, up and down (roadmap `1.72`).
/// With [`NoticeAcross`], one of the nine anchors the founder chose on
/// 2026-11-24 (*"Position + basic style"*): the corners, the edge centres and
/// the centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoticeUpDown {
    /// Along the top edge. The default (`ADR-0054` decision 2: top centre).
    #[default]
    Top,
    /// Centred up and down.
    Middle,
    /// Along the bottom edge; the stack grows upwards from it.
    Bottom,
}

/// Where on its monitor the card stack sits, left and right (roadmap `1.72`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoticeAcross {
    /// Along the left edge.
    Left,
    /// Centred left and right. The default (`ADR-0054` decision 2).
    #[default]
    Centre,
    /// Along the right edge.
    Right,
}

/// The cards' theme (roadmap `1.72`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoticeTheme {
    /// Light or dark as Windows' app mode is. The default (`ADR-0054`
    /// decision 2).
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

impl NoticeTheme {
    /// The name the card page reads.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// How large a card is, as a percentage of the normal card: the range the
/// slider offers and a hand-edited value is kept in (roadmap `1.72`). The
/// founder's rig, 2026-12-02: *"maybe make the size adjustment more precise
/// and customizable with a slider."*
pub const NOTICE_SIZE_PERCENT: (u8, u8) = (75, 200);

/// The size a card has by default, and had since `ADR-0054`.
pub const NOTICE_SIZE_NORMAL: u8 = 100;

/// What a settings file with no `notice_size_percent` key reads as, outside
/// [`NOTICE_SIZE_PERCENT`] so it cannot be a number anyone wrote. `clamped`
/// turns it into the legacy word's percent, or the normal size.
const NOTICE_SIZE_UNSET: u8 = 0;

fn notice_size_unset() -> u8 {
    NOTICE_SIZE_UNSET
}

/// What the three named sizes of the first `1.72` builds mean as a percent,
/// for a settings file written before the slider: the scales those builds
/// drew them at. `None` for any other word.
#[must_use]
pub fn legacy_notice_size_percent(name: &str) -> Option<u8> {
    match name {
        "small" => Some(85),
        "normal" => Some(NOTICE_SIZE_NORMAL),
        "large" => Some(120),
        _ => None,
    }
}

/// How long a card stays after its last event, in seconds: the range a
/// hand-edited value is kept in (roadmap `1.72`). The panel offers 3, 6 and
/// 15, three as a segmented choice may hold.
pub const NOTICE_SECONDS: (u8, u8) = (2, 30);

/// Which monitors a freeze covers (`ADR-0026`'s third amendment).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FreezeCovers {
    /// The monitor the cursor is on. The default, and the narrower of the two.
    #[default]
    ThisMonitor,
    /// Every monitor.
    EveryMonitor,
}

/// How a held picture is encoded on the display path (`ADR-0027`).
///
/// Named for what the user is choosing rather than for the file format, which
/// is `UI-UX.md` section 3.2's rule: the ordinary Windows user is the first
/// user, and JPEG against PNG is not the choice they are making. `ADR-0027` is
/// satisfied either way, because PNG stays reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HeldPictureQuality {
    /// JPEG. Measured at 26-37 ms against PNG's 68-294 ms.
    #[default]
    Fast,
    /// PNG. Lossless, and slower on a dense screen.
    Exact,
}

/// How an OCR area shows what it read (`ADR-0046`). **Since roadmap `1.45` the
/// setting is only what a NEW OCR area starts with**: each area then has its
/// own, chosen from its right-click menu (`ADR-0046` decision 9). The type is
/// the area model's, re-exported here so the setting and the area cannot come
/// to name one choice two ways, and its wire names are unchanged.
pub use uptake_core::area::OcrBehaviour;

/// Which language the interface is shown in (roadmap 1.38).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Whatever Windows' display language resolves to. The default.
    #[default]
    System,
    /// English.
    English,
    /// German.
    German,
}

impl Language {
    /// The catalogue code this choice forces, or `None` to let Windows decide.
    #[must_use]
    pub const fn code(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::English => Some("en"),
            Self::German => Some("de"),
        }
    }
}

/// Everything the user can change.
///
/// `#[serde(default)]` on the struct and on every field is what makes an older
/// `config.toml` readable: a file written before a setting existed simply has
/// no key for it, and reads back as that setting's default. It is also why
/// adding a row here does not need a schema bump -- see [`crate::config`]'s
/// module docs, which say so from the other side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // ---- General -------------------------------------------------------
    /// Whether UP-TAKE starts with Windows. Off by default: a tool that reads
    /// the screen asks rather than assumes (`OPEN-QUESTIONS.md` `Q-14`).
    pub start_with_windows: bool,
    /// Which state a launch by hand lands in.
    pub hand_launch_state: HandLaunchState,
    /// Whether UP-TAKE shows its own notification cards (`ADR-0054`), such as
    /// a watch area's. On by default: a watch area exists to tell the user,
    /// and this card is the only way it does. Windows' notification settings
    /// do not affect it; this does.
    pub notifications: bool,
    /// Which monitor the cards appear on: the main one by default, or each
    /// area's own (his rig, 2026-11-05: *"maybe as a dedicated option"*).
    pub notices_on: NoticesOn,
    /// Where on that monitor the cards sit, up and down (roadmap `1.72`).
    pub notice_up_down: NoticeUpDown,
    /// Where on that monitor the cards sit, left and right (roadmap `1.72`).
    pub notice_across: NoticeAcross,
    /// The cards' theme (roadmap `1.72`).
    pub notice_theme: NoticeTheme,
    /// How large a card is, in percent of the normal card (roadmap `1.72`),
    /// within [`NOTICE_SIZE_PERCENT`].
    /// A file with no such key reads as [`NOTICE_SIZE_UNSET`] until
    /// `clamped` settles it, so an explicit 100 can be told from an absent one.
    #[serde(default = "notice_size_unset")]
    pub notice_size_percent: u8,
    /// The word the first `1.72` builds stored for the size (`small`,
    /// `normal`, `large`), read only to carry it over to
    /// [`Self::notice_size_percent`] and never written or sent again.
    #[serde(rename = "notice_size", skip_serializing)]
    pub legacy_notice_size: Option<String>,
    /// How long a card stays after its last event, in seconds (roadmap
    /// `1.72`); six, as since `ADR-0054`, by default.
    pub notice_seconds: u8,

    // ---- Capture -------------------------------------------------------
    /// Where Save writes. `None` means `Pictures\UP-TAKE`, resolved at the
    /// moment of the save rather than stored, so a user whose Pictures folder
    /// moves is not left pointing at the old one.
    pub save_directory: Option<PathBuf>,
    /// Whether taking a screenshot leaves Placement (`ADR-0023` section 2).
    pub leave_placing_after_screenshot: bool,
    /// Whether a Screenshot area writes its picture to disk as it is drawn.
    ///
    /// **Off by default, and the default is the decision.** `output.rs`'s own
    /// docs say Save is "a separate, explicit action (PRODUCT-VISION section 8)
    /// -- does not also touch the clipboard", and a screen-reading tool that
    /// writes files unasked is the behaviour that sentence exists to refuse.
    /// On, it is the user saying they want the other thing, which is what a
    /// setting is for. Asked for by the founder on the rig, 2026-09-17.
    pub auto_save_screenshots: bool,
    /// Which monitors a freeze covers.
    pub freeze_covers: FreezeCovers,
    /// How a held picture is encoded on the display path.
    pub held_picture_quality: HeldPictureQuality,
    /// Whether the overlay appears in screen recordings (`ADR-0019`).
    pub show_in_screen_recordings: bool,

    // ---- Appearance ----------------------------------------------------
    /// How solid an area looks, as a percentage.
    pub area_opacity_percent: u8,
    /// How strong a Filter area's wash is, as a percentage.
    pub filter_strength_percent: u8,
    /// Which language the interface is shown in.
    pub language: Language,

    // ---- OCR -----------------------------------------------------------
    /// How a new OCR area shows what it read. Each area keeps its own after
    /// that (roadmap `1.45`).
    pub ocr_behaviour: OcrBehaviour,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            hand_launch_state: HandLaunchState::Placing,
            notifications: true,
            notices_on: NoticesOn::MainMonitor,
            notice_up_down: NoticeUpDown::Top,
            notice_across: NoticeAcross::Centre,
            notice_theme: NoticeTheme::System,
            notice_size_percent: NOTICE_SIZE_NORMAL,
            legacy_notice_size: None,
            notice_seconds: 6,
            save_directory: None,
            leave_placing_after_screenshot: false,
            auto_save_screenshots: false,
            freeze_covers: FreezeCovers::ThisMonitor,
            held_picture_quality: HeldPictureQuality::Fast,
            show_in_screen_recordings: false,
            area_opacity_percent: 40,
            filter_strength_percent: 16,
            language: Language::System,
            ocr_behaviour: OcrBehaviour::InPlace,
        }
    }
}

impl Settings {
    /// Brings every value inside the range this build accepts.
    ///
    /// Applied on read as well as on write, because the file is a text file a
    /// user may edit by hand and a slider position of 250 is not a reason to
    /// refuse to start. Nothing here can fail: an out-of-range number is
    /// clamped to the nearer end rather than reset to the default, so a
    /// hand-edited 200 becomes the maximum rather than jumping back to 40.
    fn clamped(mut self) -> Self {
        // A file from before the slider names a size in words. It stands in
        // for the percent only when no percent was written, so a file that
        // has both keeps the number (even 100), and a save drops the word.
        let word = self
            .legacy_notice_size
            .take()
            .and_then(|word| legacy_notice_size_percent(&word));
        if self.notice_size_percent == NOTICE_SIZE_UNSET {
            self.notice_size_percent = word.unwrap_or(NOTICE_SIZE_NORMAL);
        }
        self.notice_size_percent = self
            .notice_size_percent
            .clamp(NOTICE_SIZE_PERCENT.0, NOTICE_SIZE_PERCENT.1);
        self.notice_seconds = self
            .notice_seconds
            .clamp(NOTICE_SECONDS.0, NOTICE_SECONDS.1);
        self.area_opacity_percent = self
            .area_opacity_percent
            .clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
        self.filter_strength_percent = self
            .filter_strength_percent
            .clamp(FILTER_RANGE.0, FILTER_RANGE.1);
        self
    }
}

/// The live settings. Written at startup and on every save.
static CURRENT: RwLock<Option<Settings>> = RwLock::new(None);

/// The settings as they stand.
///
/// Returns the defaults before [`init`] has run and if the lock is poisoned.
/// Both are deliberate: a poisoned lock means a writer panicked, and a capture
/// tool that stops capturing because a settings write panicked is worse than
/// one that goes on with the shipped defaults.
#[must_use]
pub fn current() -> Settings {
    CURRENT
        .read()
        .ok()
        .and_then(|held| held.clone())
        .unwrap_or_default()
}

/// Loads the settings from the file and pushes them to their fast-path readers.
///
/// Never fails. A file that cannot be read is [`crate::config::Loaded`]'s
/// problem and reads as absent, which here means the shipped defaults -- the
/// same rule the first-run tour follows, and for the same reason: nothing about
/// a settings file is a reason to refuse to start.
pub fn init() {
    let loaded = crate::config::path().map(|path| crate::config::load_from(&path));
    let settings = loaded
        .as_ref()
        .map_or_else(Settings::default, crate::config::Loaded::settings)
        .clamped();
    store(&settings);
    publish(&settings);
}

/// Replaces the settings in memory.
fn store(settings: &Settings) {
    if let Ok(mut held) = CURRENT.write() {
        *held = Some(settings.clone());
    }
}

/// Pushes the settings that have a fast-path reader into it.
///
/// Called on load and after every save, so the two stores cannot disagree.
/// **The environment overrides are applied inside `freeze`'s own functions**,
/// not here, so a rig run keeps the variable's value across a settings save --
/// which is the whole point of them winning.
fn publish(settings: &Settings) {
    crate::freeze::set_freeze_scope(settings.freeze_covers);
    crate::freeze::set_display_format(settings.held_picture_quality);
}

/// Stores `settings`, writes them to the settings file, and publishes them.
///
/// # Errors
///
/// When the file cannot be written, or was written by a newer UP-TAKE. **The
/// in-memory copy is updated either way**, so a save that could not reach the
/// disk still takes effect for this run and the user is told why it will not
/// survive a restart. The alternative -- refusing the change because it cannot
/// be persisted -- makes a read-only profile directory mean no settings at all.
pub fn save(settings: Settings) -> Result<(), String> {
    let settings = settings.clamped();
    store(&settings);
    publish(&settings);
    let path = crate::config::path().ok_or_else(|| {
        "APPDATA is not set, so there is nowhere to save the settings".to_string()
    })?;
    crate::config::write_settings_at(&path, &settings)
}

#[cfg(test)]
mod tests {
    use super::{
        FILTER_RANGE, FreezeCovers, HandLaunchState, HeldPictureQuality, Language,
        NOTICE_SIZE_PERCENT, NoticeAcross, NoticeTheme, NoticeUpDown, NoticesOn, OPACITY_RANGE,
        OcrBehaviour, Settings,
    };
    use crate::payload_keys::{assert_keys, assert_payload_coverage};

    #[test]
    fn the_defaults_are_the_inventorys_defaults() {
        // `UI-UX.md` section 4, one assertion per row. The table is the
        // check-list, so a default changed in the code without a decision is a
        // red test rather than a surprise on someone's machine.
        let settings = Settings::default();
        assert!(!settings.start_with_windows, "Q-14: off");
        assert_eq!(settings.hand_launch_state, HandLaunchState::Placing);
        assert!(settings.notifications, "ADR-0054: on");
        // Roadmap 1.72: top centre, following Windows, normal size, 6 s
        // (ADR-0054 decisions 2 and 5).
        assert_eq!(settings.notice_up_down, NoticeUpDown::Top);
        assert_eq!(settings.notice_across, NoticeAcross::Centre);
        assert_eq!(settings.notice_theme, NoticeTheme::System);
        assert_eq!(settings.notice_size_percent, 100);
        assert_eq!(settings.notice_seconds, 6);
        assert_eq!(
            settings.save_directory, None,
            "None means Pictures\\UP-TAKE"
        );
        assert!(!settings.leave_placing_after_screenshot, "ADR-0023 s2: off");
        assert!(
            !settings.auto_save_screenshots,
            "PRODUCT-VISION s8: Save is explicit, so this is off"
        );
        assert_eq!(settings.freeze_covers, FreezeCovers::ThisMonitor);
        assert_eq!(settings.held_picture_quality, HeldPictureQuality::Fast);
        assert!(!settings.show_in_screen_recordings, "ADR-0019: off");
        assert_eq!(settings.area_opacity_percent, 40);
        assert_eq!(settings.filter_strength_percent, 16);
        assert_eq!(settings.language, Language::System);
        assert_eq!(
            settings.ocr_behaviour,
            OcrBehaviour::InPlace,
            "ADR-0046: in place is the default, the founder's decision"
        );
    }

    #[test]
    fn a_hand_edited_number_is_clamped_to_the_nearer_end_not_reset() {
        let clamped = Settings {
            area_opacity_percent: 250,
            filter_strength_percent: 0,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(clamped.area_opacity_percent, OPACITY_RANGE.1);
        assert_eq!(clamped.filter_strength_percent, FILTER_RANGE.0);
    }

    #[test]
    fn an_opacity_of_zero_cannot_be_stored_because_it_strands_the_area() {
        // ADR-0015 makes the chrome the handle. A slider that reaches zero
        // makes an area unrecoverable outside Placement, which is why the
        // floor is a constant rather than a nicety.
        let clamped = Settings {
            area_opacity_percent: 0,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(clamped.area_opacity_percent, OPACITY_RANGE.0);
        assert!(OPACITY_RANGE.0 > 0, "the floor must not be zero");
    }

    #[test]
    fn a_language_choice_forces_a_code_and_system_does_not() {
        assert_eq!(Language::System.code(), None);
        assert_eq!(Language::English.code(), Some("en"));
        assert_eq!(Language::German.code(), Some("de"));
    }

    #[test]
    fn the_settings_reach_the_window_under_the_keys_it_reads() {
        // `Settings` crosses IPC to the settings window, so its wire names are
        // pinned here (`I-67`). Snake case, verbatim: eleven of the twelve
        // payload types in this crate are, and the one that is not carries a
        // `rename_all` that is load-bearing and tested where it lives.
        assert_keys(
            "Settings",
            &Settings::default(),
            &[
                "start_with_windows",
                "hand_launch_state",
                "notifications",
                "notices_on",
                "notice_up_down",
                "notice_across",
                "notice_theme",
                "notice_size_percent",
                "notice_seconds",
                "save_directory",
                "leave_placing_after_screenshot",
                "auto_save_screenshots",
                "freeze_covers",
                "held_picture_quality",
                "show_in_screen_recordings",
                "area_opacity_percent",
                "filter_strength_percent",
                "language",
                "ocr_behaviour",
            ],
        );
    }

    #[test]
    fn every_enum_reaches_the_window_as_the_word_the_window_matches_on() {
        // The window compares against these strings. A `rename_all` removed
        // here would send `ThisMonitor` and the segmented control would match
        // nothing -- green everywhere else, and the control silently blank.
        assert_eq!(
            serde_json::to_string(&FreezeCovers::ThisMonitor).unwrap_or_default(),
            "\"this_monitor\""
        );
        assert_eq!(
            serde_json::to_string(&NoticesOn::MainMonitor).unwrap_or_default(),
            "\"main_monitor\""
        );
        assert_eq!(
            serde_json::to_string(&NoticesOn::AreasMonitor).unwrap_or_default(),
            "\"areas_monitor\""
        );
        // Roadmap 1.72's four choices, every value the window offers.
        for (value, word) in [
            (serde_json::to_string(&NoticeUpDown::Top), "top"),
            (serde_json::to_string(&NoticeUpDown::Middle), "middle"),
            (serde_json::to_string(&NoticeUpDown::Bottom), "bottom"),
            (serde_json::to_string(&NoticeAcross::Left), "left"),
            (serde_json::to_string(&NoticeAcross::Centre), "centre"),
            (serde_json::to_string(&NoticeAcross::Right), "right"),
            (serde_json::to_string(&NoticeTheme::System), "system"),
            (serde_json::to_string(&NoticeTheme::Light), "light"),
            (serde_json::to_string(&NoticeTheme::Dark), "dark"),
        ] {
            assert_eq!(value.unwrap_or_default(), format!("\"{word}\""));
        }
        // And the names the card page reads are the same words.
        assert_eq!(NoticeTheme::Light.name(), "light");
        assert_eq!(
            serde_json::to_string(&HeldPictureQuality::Fast).unwrap_or_default(),
            "\"fast\""
        );
        assert_eq!(
            serde_json::to_string(&HandLaunchState::Placing).unwrap_or_default(),
            "\"placing\""
        );
        assert_eq!(
            serde_json::to_string(&Language::German).unwrap_or_default(),
            "\"german\""
        );
        assert_eq!(
            serde_json::to_string(&OcrBehaviour::InPlace).unwrap_or_default(),
            "\"in_place\""
        );
    }

    #[test]
    fn no_payload_in_this_module_escapes_the_key_table() {
        assert_payload_coverage(
            "settings.rs",
            include_str!("settings.rs"),
            &["Settings"],
            &[
                (
                    "HandLaunchState",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "FreezeCovers",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "NoticesOn",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "NoticeUpDown",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "NoticeAcross",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "NoticeTheme",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "HeldPictureQuality",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
                (
                    "Language",
                    "a field of Settings, covered by its key table and its wire-name test",
                ),
            ],
        );
    }

    #[test]
    fn the_card_size_is_kept_inside_its_range() {
        let low = Settings {
            notice_size_percent: 10,
            ..Settings::default()
        }
        .clamped();
        let high = Settings {
            notice_size_percent: 250,
            ..Settings::default()
        }
        .clamped();
        assert_eq!(low.notice_size_percent, NOTICE_SIZE_PERCENT.0);
        assert_eq!(high.notice_size_percent, NOTICE_SIZE_PERCENT.1);
    }

    /// A file written by a build that named the size in words keeps its look:
    /// the word becomes the percent those builds drew it at, once, and is
    /// neither sent nor written again.
    #[test]
    fn a_size_named_in_words_becomes_its_percent() {
        for (word, percent) in [("small", 85), ("normal", 100), ("large", 120)] {
            let read: Settings = toml::from_str(&format!(
                "notice_size = \"{word}\"
"
            ))
            .unwrap_or_default();
            assert_eq!(read.legacy_notice_size.as_deref(), Some(word));
            let carried = read.clamped();
            assert_eq!(carried.notice_size_percent, percent, "{word}");
            assert_eq!(carried.legacy_notice_size, None);
            let written = toml::to_string(&carried).unwrap_or_default();
            assert!(!written.contains("notice_size ="), "{written}");
            assert!(written.contains("notice_size_percent"));
        }
        // A number that is already there wins over the word; a word nobody
        // knows changes nothing.
        let both: Settings = toml::from_str(
            "notice_size = \"small\"
notice_size_percent = 150
",
        )
        .unwrap_or_default();
        assert_eq!(both.clamped().notice_size_percent, 150);
        let odd: Settings = toml::from_str(
            "notice_size = \"huge\"
",
        )
        .unwrap_or_default();
        assert_eq!(odd.clamped().notice_size_percent, 100);
    }

    /// An explicit 100 % is a number the user wrote, and beats the word an
    /// older build left beside it (review of `#198`, round 7): the word stands
    /// in only when no percent was ever written.
    #[test]
    fn an_explicit_normal_percent_beats_the_legacy_word() {
        let explicit: Settings = toml::from_str(
            "notice_size = \"small\"
notice_size_percent = 100
",
        )
        .unwrap_or_default();
        assert_eq!(explicit.clamped().notice_size_percent, 100);
        let absent: Settings = toml::from_str(
            "notice_size = \"small\"
",
        )
        .unwrap_or_default();
        assert_eq!(absent.clamped().notice_size_percent, 85);
        let neither: Settings = toml::from_str("").unwrap_or_default();
        assert_eq!(neither.clamped().notice_size_percent, 100);
    }
}

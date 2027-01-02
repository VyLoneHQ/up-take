//! The host half of watch areas (roadmap `1.58`, `ADR-0048`): reading each
//! watching area's region when its screen changes and raising UP-TAKE's own notification
//! card (`ADR-0054`, `crate::notice`) when what it shows changes, stops
//! changing, shows a colour the user chose, or, over a progress bar, is full and reaches the area's own
//! percentages (roadmap `1.61`).
//!
//! The rule for *what counts* as a change is `uptake_core::watch`, which needs
//! no screen and is tested there. This module takes the readings and says so.
//!
//! # When it reads, and when it does not
//!
//! `ADR-0048` admits an area that reads its own region repeatedly on four
//! conditions, and three of them are held here:
//!
//! - **Switched on per area, off by default.** An area is read only when
//!   `Area::is_watching` says so: a watch area, switched on, and drawn. Every
//!   area starts `Off` (`uptake_core::area`).
//! - **Visibly marked while it reads.** The page draws the *watching* mark
//!   from the same `Area::is_watching`, sent in the area payload, so the two
//!   answer one question once. Nothing is read while the overlay is hidden,
//!   because the mark is hidden with it.
//! - **Local.** A reading is reduced to the average brightness of each 4 by
//!   4 pixel square of its region (`uptake_core::watch::CELL`, roadmap
//!   `1.61`), which is the region's greyscale picture at a quarter of its
//!   size: about 130,000 values for an area the size of a 1080p monitor. The
//!   detector keeps up to two such readings, the last still one and the last
//!   one. **An area that looks for a snapshot** keeps that snapshot at full
//!   detail, every pixel's brightness and colour (roadmap `1.77`), with a
//!   picture of the same size with each square's average colour, and
//!   between two searches the last reading it searched, and a second one
//!   while a search of it is unfinished, each with its brightness and
//!   colour at every pixel, in memory only (`uptake_core::watch`'s
//!   introduction says how). **An area that looks for a colour** reads each square's average
//!   colour too, red, green and blue; it compares that reading with its
//!   colour and drops it, keeping only whether the colour was there (and the
//!   colour and settings it looks for), which outlives the watcher across a
//!   change of the overlay state. Nothing is written,
//!   logged or sent; the notification says which moment it was, never what
//!   was read. ⚠️ **What is held in between is larger than a reading:** while
//!   any area reads, a capture session on each monitor under one keeps that
//!   monitor's newest frame as a GPU texture (`uptake_capture::warm`). A
//!   reading copies only its area's part on the GPU, averaged down to a
//!   small picture or, where UP-TAKE's own drawing is left out of it, whole,
//!   and reads back just that; the copy is dropped with the reading. Only
//!   the areas' parts are read; the whole frame is what the session holds. `ADR-0048` forecloses a whole-screen *watcher*,
//!   which this is not, but it is the reason a held frame stays in memory and
//!   is never written anywhere.
//!
//! The fourth, *the user placed it*, is true of every area.
//!
//! **The mark stays on screen while a reading is taken.** The capture does not
//! step UP-TAKE's drawing aside, unlike every other capture (`output.rs`,
//! `capture_for_watch`): the area's border and mark are left in the picture
//! and left out of the comparison ([`own_drawing`]).
//!
//! **An area whose mark is not wholly on a monitor does not read** ([`mark`],
//! [`mark_on_screen`]). The mark sits in the area's top left corner (top
//! right until 2026-11-10, the maintainer's choice), and an
//! area may hang off the desktop or into a gap between monitors; the capture
//! would still read the part that is on screen while the mark is drawn
//! nowhere, which is `ADR-0048`'s first *Revisit if* (review of `#154`,
//! round 3). Checked against the area's top left corner, which holds the
//! mark because the page clips the mark to the area (rounds 15 and 16).
//!
//! **Each of these is asked again right before each capture**, not once a
//! pass, so an overlay hidden or a move started partway through a pass stops
//! the readings that follow it.
//!
//! **An area being moved or resized does not read**, because the page draws
//! it as a preview without its mark, and its readings start again from a
//! fresh baseline when the gesture ends.
//!
//! **The page confirms the mark** ([`confirm`], the founder's choice of
//! 2026-10-31). Every check above asks the host's own state, and rounds 2 to
//! 19 of the review of `#154` each found another way for the mark to be
//! unseen while those checks passed (UP-TAKE backlog `I-475`). `ADR-0048`'s
//! *Revisit if* asked for the mark to be enforced by the reader rather than
//! by the page; the founder chose a different mechanism (its amendment of
//! 2026-10-31): the page measures, and the reader reads only on its word.
//! The page measures each watching mark once it is laid out (not once it is
//! painted: the host cannot see a paint), counting as covering everything it
//! draws after the mark and a freeze's hidden monitors. An area is read only
//! while the page's latest word, at most [`CONFIRMATION_LIFETIME`] old and
//! measured after the last thing the host sent that changes what the page
//! draws (it echoes that event's generation, [`emit_redraw`]), says its mark
//! is seen at the bounds and in the overlay state being read. That closes:
//!
//! - the host ahead of the page, both ways: a mark appearing (switching
//!   watching on, a sticky area resuming, a move ending; round 7) and a mark
//!   going (a menu, a hover's controls or another area drawn over it; rounds
//!   20 and 21);
//! - anything the page draws over the mark (rounds 14 and 20);
//! - the mark clipped away on a small area, at any scaling (rounds 17, 18);
//! - the mark reaching past the host's corner in a long language (round 19);
//! - a freeze's or another capture's step-aside, which reaches the page as a
//!   hide that voids the word, after which the page leaves those marks out
//!   (round 5).
//!
//! ⚠️ **What stays open is timing**, and remains `I-475`'s. The page's word,
//! the host's check before a reading and the frame the reading uses are three
//! moments:
//!
//! - a change between the check and the frame read back, a few milliseconds,
//!   is not seen by the check;
//! - the frame is a held session's newest, which can be up to
//!   `warm::WATCH_FRAME_INTERVAL` (about 33 ms) older than the
//!   check, and can
//!   come from between the page's layout and its paint (rounds 12 and 20). A
//!   watcher made or started again waits one pass before its first reading
//!   ([`Watcher`]), which keeps such a frame out of a baseline, not out of
//!   every reading.
//!
//! ⚠️ **And what the page cannot see**, also `I-475`'s: a window Windows draws
//! above UP-TAKE's overlay (a notification toast, this feature's own among
//! them; the Start menu; another always-on-top program) can cover the mark
//! while the page, which measures only its own drawing, still says it is
//! seen (review of `#154`, round 24). Not probed on a real screen.
//!
//! ⚠️ **With *Show UP-TAKE in screen recordings* on, UP-TAKE's own drawing
//! is in every reading, and only the border, the mark and the hover
//! chrome that reaches into the area (the close control and the grab bar,
//! with their shadows) are left out
//! ([`hover_chrome`]).**
//! The largest other part, Placement's darkened edges, comes and goes with
//! the overlay state, so every watcher starts again from a fresh baseline
//! when the state changes (review of `#154`, round 2). The area's name label
//! comes and goes with its name, so a rename starts its watcher again too
//! ([`Target::label`], `I-480`). What is left: a menu, a selection box or
//! another area's flash drawn over a watched region while the user works
//! there can count as a change. A notification card or the settings panel
//! over one does not: UP-TAKE lists where its own windows are and a reading
//! leaves their cells out of the comparison ([`unknown_under`], `I-480`).
//! The setting is off by default.
//!
//! # Cost
//!
//! **Event-driven, the maintainer's design of 2026-11-05** (UP-TAKE roadmap
//! `1.58`, *as responsive as possible without impacting UP-TAKE and PC
//! performance*). Capture sessions are held on the monitors under watching
//! areas (`uptake_capture::warm::watch_hold`), at most about 30 frames a
//! second (`warm::WATCH_FRAME_INTERVAL`), each reporting where it changed. A
//! frame whose dirty regions touch a watch area wakes the thread
//! (`warm::on_watch_frame`); any other frame wakes nobody. A reading copies
//! only the area's own part on the GPU, never the whole monitor: usually
//! averaged down there to a small picture (`warm::watch_capture_small`), and
//! read whole (`warm::watch_capture_region`) when UP-TAKE's own drawing is
//! painted out of it, when the area spans monitors, or when the small read
//! fails. After each reading
//! its area rests in proportion to what it cost, the areas sharing one
//! budget, so the thread spends at most [`BUDGET`] of one core however busy
//! the screen, and an area that costs much does not hold up the others
//! ([`paced`]).
//!
//! - **A still screen sends no frames and costs nothing**; the thread looks
//!   again every [`IDLE`] in case a change was missed. The exception is a
//!   snapshot search that stopped at its cap (`uptake_core`'s
//!   `watch::detail`): it goes on until it is answered, within [`BUDGET`].
//! - **Measured, 2026-11-10, with 4-pixel cells** (roadmap `1.61`; the
//!   maintainer's private planning workspace, `Projects/UP-TAKE/evidence/
//!   1.61-watch-dot-cost/`, which holds the runs, the stand-in dot and the
//!   harness, `1.58-watch-events/watch_events.rs` there, which runs this
//!   loop without the app; not in this repository; the watcher's harness on a still,
//!   dark backdrop over the area, 30 s a case): one 600 by 400 area, 0.05 %
//!   to 0.25 % of a core while nothing changes (no reads at all; the spread
//!   is the harness's own idle passes); an area as large as a monitor,
//!   0.61 % on the full read. **The
//!   watching dot matters more than the read:** a dot animated all the time
//!   woke its area about 12 times a second even with UP-TAKE kept out of
//!   captures, and cost 1.7 % to 3.1 % (over `quality-bars.md` §1's 2 %
//!   target per live area, under its 5 % hard fail); one short pulse every
//!   5 s cost 0.35 % to 0.8 %, which is why the dot pulses and does not
//!   breathe. **Not measured yet: the whole watcher, reads included, on a
//!   busy screen held at 30 frames a second for a long time** (`I-474`). The
//!   capture sessions' own share at 30 frames a second, without reads, is
//!   measured ([`BUDGET`]'s note).
//! - Measured before `1.61`, with at most 16 by 16 cells
//!   (`evidence/1.58-watch-events/`, 2026-11-05): an ordinary desktop sent 3
//!   to 11 frames a second on the primary monitor, about 2 to 3 % of the
//!   screen each; 0.34 % of a core for one area, 0.43 % for five, 1.69 % for
//!   an area as large as a monitor, and 2.49 % to 2.59 % for that area read
//!   whole. Those figures are for the old grid and are kept as history.
//! - Earlier routes, measured in workspace `evidence/1.58-watch-cost/`: held
//!   sessions read whole every two seconds, 0.13 % of a core for one area
//!   and for five on a still screen; a capture built per reading, 7.3 % for
//!   one area. That second route is now only the fallback for a monitor WGC
//!   cannot hold, which the governor paces by its cost.
//!
//! The sessions are let go whenever nothing can be read (switched off,
//! paused, overlay hidden).
//!
//! # The thread
//!
//! One thread, started the first time any area is switched to watching and
//! never stopped. While no watch area is switched on it waits on a condition
//! variable and costs nothing; [`wake`] is what moves it. While one is
//! switched on but none can be read, it looks once per [`LOOK`]: a paused
//! sticky area follows its window again, or the overlay comes back, with
//! nothing to wake the thread, so it has to look. Round 1 of the review of
//! `#154` found it asleep for good after a pause. While a change is settling
//! it reads every [`SETTLE_POLL`], frames or not, since the calm that ends a
//! change sends no frames.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use uptake_core::area::{Area, AreaId, AreaStore, AreaType};
use uptake_core::geometry::Rect;
use uptake_core::watch::{
    ColourMemory, Detector, Event, EventGate, Fingerprint, Tuning, Watch, leave_out,
};

use crate::overlay_state::OverlayState;

use crate::strings::{Text, text};

/// **The watcher is event-driven** (the maintainer's design of 2026-11-05: *as
/// responsive as possible without impacting UP-TAKE and PC performance*). It
/// sleeps until a frame whose dirty regions touch a watch area arrives
/// (`uptake_capture::warm::on_watch_frame`), so a change is seen within about a
/// frame, and a still screen costs nothing (but for a snapshot search under
/// way, the module docs). Until then it read every half
/// second, and before 2026-11-03 every two seconds.
///
/// With nothing to wake it, it still looks again after this long: a frame the
/// capture lost, or a change its dirty regions missed, is read then, or after
/// the governor's rest when a pass costs more ([`rest_after`]).
pub const IDLE: Duration = Duration::from_secs(2);

/// While a change is settling, how often it reads with no frame arriving: the
/// calm that ends a change is only seen by reading through it, so a *stopped
/// changing* comes this long after the calm it waits for, or after the
/// governor's rest when a pass costs more than about a millisecond
/// ([`rest_after`]).
pub const SETTLE_POLL: Duration = Duration::from_millis(50);

/// One is switched on and none can be read now (paused, the overlay hidden):
/// how soon it looks again, since nothing wakes the thread when that changes.
pub const LOOK: Duration = Duration::from_millis(500);

/// With nothing ringing sooner, how long until a watcher made or started
/// again reads, and until one whose monitor has no frame held yet, or whose
/// mark the page has not confirmed, is looked at again. A frame or the page's
/// word can end the wait earlier; the bound that keeps a fresh baseline newer
/// than the reason it started again is the governor's one-frame floor
/// ([`Watcher::fresh`], [`rest_after`]), not this.
pub const FRESH_WAIT: Duration = Duration::from_millis(66);

const _: () = assert!(
    FRESH_WAIT.as_nanos() >= 2 * uptake_capture::warm::WATCH_FRAME_INTERVAL.as_nanos(),
    "the wait with nothing ringing spans at least two frames"
);

/// The share of one core the watcher's own thread may spend: `quality-bars.md`
/// §1's 2 % per live area, for all of them together. After each reading its
/// area rests until their time together is no more than this share
/// ([`paced`]). The held
/// sessions' frames cost on top of it, outside the governor: about 0.3 to
/// 0.4 % of a core measured at 30 frames a second, the sessions alone and no
/// reads (the private planning workspace's `evidence/1.58-watch-events/`;
/// the whole watcher on such a screen is not measured, `I-474`).
pub const BUDGET: f64 = 0.02;

/// How long to rest after a pass that took `spent`: long enough that the pass
/// was at most [`BUDGET`] of the time, and never less than a frame. Measured
/// on the wall clock, which counts waits on the GPU as spent: it errs on the
/// side of reading less.
#[must_use]
pub fn rest_after(spent: Duration) -> Duration {
    let share = spent.mul_f64(1.0 / BUDGET - 1.0);
    share.max(uptake_capture::warm::WATCH_FRAME_INTERVAL)
}

/// When an area may be read again ([`paced`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pace {
    /// What its last reading cost, the rest of that pass included.
    cost: Duration,
    /// Not before this, on the host's clock ([`Host::clock`]).
    due: Duration,
}

/// Gives every area read in the pass that just ended (`read`, each with what
/// its own reading cost) the time it may be read again, and returns how long
/// the loop rests now. `spent` is what the whole pass cost, `now` the host's
/// clock.
///
/// **Each area rests for itself.** Until 2026-12-25 the whole loop rested 49
/// times what the pass had cost, so one area searching for a snapshot kept
/// every other from being read for seconds (the founder's hands-on pass:
/// missing cards). [`BUDGET`] still holds for all areas together: it is
/// shared out by the square root of what each costs, which is the split that
/// keeps the areas' waits, added up, the shortest. With areas that cost the
/// same, each is read as often as before.
///
/// What the pass spent outside the readings is counted to each area read,
/// so at least once. A pass that read none is followed by the plain rest
/// ([`rest_after`]).
fn paced(
    paces: &mut HashMap<AreaId, Pace>,
    read: &[(AreaId, Duration)],
    watching: &[AreaId],
    spent: Duration,
    now: Duration,
) -> Duration {
    paces.retain(|id, _| watching.contains(id));
    let readings: Duration = read.iter().map(|(_, cost)| *cost).sum();
    let other = spent.saturating_sub(readings);
    for (id, cost) in read {
        let cost = *cost + other;
        paces.insert(*id, Pace { cost, due: now });
    }
    let root = |pace: &Pace| pace.cost.as_secs_f64().sqrt();
    let roots: f64 = paces.values().map(root).sum();
    for (id, _) in read {
        if let Some(pace) = paces.get_mut(id) {
            // One reading each `cost / share`, the reading itself included.
            let every = root(pace) * roots / BUDGET;
            pace.due = now + Duration::from_secs_f64(every).saturating_sub(pace.cost);
        }
    }
    // Nothing to do before the first of them may be read, when all rest.
    let resting = watching
        .iter()
        .map(|id| {
            paces
                .get(id)
                .map_or(Duration::ZERO, |pace| pace.due.saturating_sub(now))
        })
        .min()
        .unwrap_or_default();
    let least = if read.is_empty() {
        rest_after(spent)
    } else {
        uptake_capture::warm::WATCH_FRAME_INTERVAL
    };
    resting.max(least)
}

/// How wide a band along each edge of the area is left out of a reading, in
/// physical pixels: the border, 1.5 CSS pixels, at up to 250 % scaling.
const EDGE: u32 = 4;

/// The corner left out for the *watching* mark, in physical pixels: a dot
/// of 6 CSS pixels, 1 in from the corner, so 7 CSS pixels each way, at up to
/// about 340 % scaling. Until 2026-11-10 the mark was the word *watching*
/// beside the dot, and this corner was 240 by 40 to hold it; the maintainer's
/// rig pass found an area as small as two letters could not show the word,
/// so its mark was never seen and it never read. The page clips the mark to
/// the area and measures the mark it drew ([`confirm`]), so a scaling past
/// this corner is caught there (review of `#154`, round 19).
const MARK: (u32, u32) = (24, 24);

/// Whether the thread exists, and whether it has been woken since it last
/// looked.
struct Bell {
    started: bool,
    rung: bool,
}

static BELL: Mutex<Bell> = Mutex::new(Bell {
    started: false,
    rung: false,
});
static RINGING: Condvar = Condvar::new();

fn bell() -> std::sync::MutexGuard<'static, Bell> {
    BELL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells the watcher that what it should watch may have changed, starting it
/// the first time. Called when an area's [`Watch`] is set.
pub fn wake(app: &AppHandle) {
    let mut bell = bell();
    bell.rung = true;
    if !bell.started {
        let app = app.clone();
        match std::thread::Builder::new()
            .name("uptake-watch".into())
            .spawn(move || run(&app))
        {
            Ok(_) => bell.started = true,
            Err(error) => crate::diagnostics::trouble(
                "watch: could not start the watcher, so no watch area will notify",
                &error,
            ),
        }
    }
    RINGING.notify_one();
}

/// Rung by a frame that touched a watch area (`warm::on_watch_frame`), on the
/// capture's own thread: it only signals.
fn ring() {
    let mut bell = bell();
    bell.rung = true;
    RINGING.notify_one();
}

/// Waits until [`wake`] rings, or `timeout` passes when there is one.
fn wait(timeout: Option<Duration>) {
    let mut bell = bell();
    match timeout {
        None => {
            while !bell.rung {
                bell = RINGING.wait(bell).unwrap_or_else(PoisonError::into_inner);
            }
        }
        Some(timeout) if !bell.rung => {
            bell = RINGING
                .wait_timeout(bell, timeout)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        Some(_) => {}
    }
    bell.rung = false;
}

/// One area to read: where, and what for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    id: AreaId,
    bounds: Rect,
    watch: Watch,
    /// The name UP-TAKE draws inside the area, as [`label_of`] keeps it. With
    /// *Show UP-TAKE in screen recordings* on, that label is in the reading,
    /// so a new name is new pixels: the watcher starts again from a fresh
    /// baseline rather than reporting its own label as a change (`I-480`).
    label: u64,
    /// How it reads and reports (roadmap `1.65`). A change of this alone
    /// keeps the watcher's baseline: it changes nothing in the reading.
    tuning: Tuning,
}

/// What [`Target::label`] keeps of an area's name: enough to tell a new name
/// from the old one.
fn label_of(name: Option<&str>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// The target an area is read as.
fn target_of(store: &AreaStore, area: &Area) -> Target {
    Target {
        id: area.id,
        bounds: area.bounds,
        watch: area.watch,
        label: label_of(store.name(area.id)),
        tuning: area.tuning,
    }
}

/// What the store says now: the areas to read, and whether any watch area is
/// switched on at all, readable or not. Takes the store lock for the copy and
/// nothing else.
fn look(app: &AppHandle) -> (Vec<Target>, bool) {
    let store = app.state::<Mutex<AreaStore>>();
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    let switched_on = store
        .iter()
        .any(|area| area.kind == AreaType::Watch && !area.held);
    let targets = store
        .iter()
        .filter(|area| area.is_watching())
        .map(|area| target_of(&store, area))
        .collect();
    (targets, switched_on)
}

/// The snapshot areas the store holds, reading or not: a paused or switched
/// off area keeps its snapshot for when it reads again (review of `#211`,
/// round 1).
fn snapshot_areas(app: &AppHandle) -> Vec<AreaId> {
    let store = app.state::<Mutex<AreaStore>>();
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    store
        .iter()
        .filter(|area| area.kind == AreaType::Watch && area.watch == Watch::Snapshot)
        .map(|area| area.id)
        .collect()
}

/// Whether `target` is still what the store holds and still reads: switched
/// on, unmoved, not renamed, not paused. Checked right before its capture.
fn still_watching(app: &AppHandle, target: Target) -> bool {
    let store = app.state::<Mutex<AreaStore>>();
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    store
        .get(target.id)
        .is_some_and(|area| area.is_watching() && same_but_tuning(target_of(&store, area), target))
}

/// Whether `now` is `then` but for its tuning: a change of tuning alone (the
/// Notifications switch among them) keeps the watcher's baseline and gate, as
/// the pass says when it meets the new tuning, so the check right before a
/// capture does not throw them away (review of `#224`, round 14).
fn same_but_tuning(now: Target, then: Target) -> bool {
    Target {
        tuning: then.tuning,
        ..now
    } == then
}

fn overlay_state(app: &AppHandle) -> OverlayState {
    let state = app.state::<Mutex<OverlayState>>();
    *state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The page's latest word on which watching marks it can see (roadmap
/// `1.58`, `ADR-0048`'s amendment of 2026-10-31: the page measures, the
/// reader waits for its word).
///
/// The page measures each watching area's mark once laid out: its dot wholly
/// inside the badge, on a monitor, under nothing the page draws above it
/// (`COVERS`: other areas and their controls among them) and not under a
/// freeze's mask (`src/lib/mark-check.ts`). It sends the areas whose mark is seen, with the
/// bounds it drew them at and the overlay state it drew in, after every change
/// and every second. An area is read only while the latest word names it at
/// its present bounds, in the present state, and is no older than
/// [`CONFIRMATION_LIFETIME`]: a page that stopped answering stops the reading.
///
/// What it closes and what stays open (timing) is in the module docs, under
/// *The page confirms the mark*.
struct Confirmation {
    state: OverlayState,
    marks: Vec<(u64, Rect)>,
    /// The generation the page had drawn when it measured ([`emit_redraw`]).
    generation: u64,
    /// The page's `devicePixelRatio` as it drew: how many of the reading's
    /// pixels one CSS pixel of its drawing is. Only the page knows it
    /// (`ADR-0011`), and its chrome's shadows are in CSS pixels
    /// ([`hover_chrome`]; review of `#200`, round 5).
    scale: f64,
    at: Instant,
}

static CONFIRMED: Mutex<Option<Confirmation>> = Mutex::new(None);

/// How many times the host has sent the page something that changes what it
/// draws ([`emit_redraw`]). The page echoes the number it has drawn, and a
/// word counts only while it echoes this one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The event that tells the page which generation it has just been sent.
pub const DRAWN_EVENT: &str = "overlay://drawn";

/// The payload of [`DRAWN_EVENT`].
#[derive(Clone, serde::Serialize)]
struct DrawnPayload {
    generation: u64,
}

/// Sends the page an event that can change what it draws (areas, state, a
/// menu, hover, a pin, the coach, a freeze's hide), and then the generation
/// that event begins.
///
/// **Exact, not timed** (review of `#154`, round 21, which found round 20's
/// 250 ms settle assumed a word in flight arrives within it). The generation
/// moves before the event, so every word the page measured before it echoes
/// an older number and stops counting at once. The page learns the new number
/// only from [`DRAWN_EVENT`], sent after the event, so the page has handled
/// the change, and Svelte has applied it, before it can echo the number.
///
/// **On the main thread, always** (round 23). An emit made on the main thread
/// reaches the page at once; one made on any other thread is queued behind
/// the event loop (`tauri-runtime-wry`'s `send_user_message`, and this
/// repository's `overlay::emit_areas` doc), so a worker's earlier redraw
/// could reach the page after the main thread's later one, under any lock. So
/// the whole redraw, generation included, runs on the main thread:
/// `run_on_main_thread` runs it there at once when called there, and queues
/// it otherwise. Redraws then take their numbers in the order the page
/// receives them, and a word that echoes the current generation describes
/// the page after the latest change.
///
/// From another thread this returns before the event is sent, and an emit
/// that fails there is not reported to the caller: a page left one
/// generation behind reads nothing, which errs on the side of reading less.
pub fn emit_redraw<S: serde::Serialize + Clone + Send + 'static>(
    app: &AppHandle,
    event: &'static str,
    payload: S,
) -> tauri::Result<()> {
    let on_main = app.clone();
    app.run_on_main_thread(move || {
        in_order(
            || {
                let _ = on_main.emit(event, payload);
            },
            |generation| {
                let _ = on_main.emit(DRAWN_EVENT, DrawnPayload { generation });
            },
        );
    })
}

/// Held across a whole [`in_order`], so two redraws cannot interleave (round
/// 22). Every redraw runs on the main thread ([`emit_redraw`]), which already
/// serialises them; this keeps [`in_order`] correct for any caller, and its
/// test. No Rust code listens to these events, so nothing sent under it calls
/// back into it.
static REDRAWING: Mutex<()> = Mutex::new(());

/// [`emit_redraw`]'s order, apart so it is tested without a window: the
/// generation moves, then the event is sent, then the new generation is, all
/// under [`REDRAWING`].
fn in_order<T>(event: impl FnOnce() -> T, drawn: impl FnOnce(u64)) -> T {
    let _one_at_a_time = REDRAWING.lock().unwrap_or_else(PoisonError::into_inner);
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let sent = event();
    drawn(generation);
    sent
}

/// How long a confirmation stands. The page sends one every second while any
/// mark is seen, so three missed in a row stop the reading.
pub const CONFIRMATION_LIFETIME: Duration = Duration::from_secs(3);

/// Records the page's latest confirmation ([`Confirmation`]). A scale that is
/// not a positive finite number confirms nothing: the host would not know how
/// far the page's shadows reach.
pub fn confirm(state: OverlayState, marks: Vec<(u64, Rect)>, generation: u64, scale: f64) {
    let (state, marks) = if scale.is_finite() && scale > 0.0 {
        (state, marks)
    } else {
        (OverlayState::Hidden, Vec::new())
    };
    *CONFIRMED.lock().unwrap_or_else(PoisonError::into_inner) = Some(Confirmation {
        state,
        marks,
        generation,
        scale,
        at: Instant::now(),
    });
    // A mark just seen is an area that can read now: wake the watcher rather
    // than leave it to its next look (review of `#162`, round 1).
    ring();
}

/// Whether the latest confirmation, as of `now`, says `target`'s mark is
/// seen, and if so the page's scale in that same confirmation: one read of
/// one word, so the scale a reading is masked with is the one the page drew
/// the mark at (review of `#209`, round 4: read apart, a newer word could
/// confirm the mark while the reading used the older scale).
fn mark_seen(target: Target, state: OverlayState, now: Instant) -> Option<f64> {
    let current = GENERATION.load(Ordering::SeqCst);
    CONFIRMED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|word| seen_by(word, target, state, now, current))
        .map(|word| word.scale)
}

/// [`mark_seen`]'s rule, apart so it is tested without the shared store.
fn seen_by(
    word: &Confirmation,
    target: Target,
    state: OverlayState,
    now: Instant,
    current: u64,
) -> bool {
    word.state == state
        && word.generation == current
        && now.saturating_duration_since(word.at) <= CONFIRMATION_LIFETIME
        && word
            .marks
            .iter()
            .any(|&(id, bounds)| id == target.id.get() && bounds == target.bounds)
}

/// What the thread does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// No watch area is switched on: wait for [`wake`], however long.
    Sleep,
    /// One is switched on and none can be read now (paused, or the overlay
    /// is hidden): look again in [`LOOK`], because nothing wakes the
    /// thread when that changes.
    Look,
    /// Read the readable ones.
    Read,
}

/// The thread's one decision, apart so it can be tested. Round 1 of the
/// review of `#154` found the thread asleep for good after a pause, and
/// round 2 found the fix held by no test.
const fn next(switched_on: bool, readable: bool, showing: bool) -> Next {
    if !switched_on {
        Next::Sleep
    } else if readable && showing {
        Next::Read
    } else {
        Next::Look
    }
}

/// What one area's watcher remembers between readings.
struct Watcher {
    target: Target,
    detector: Detector,
    /// Whether the last reading failed, so a failure that lasts (an area left
    /// on a monitor that was unplugged) is logged once and not every
    /// pass.
    failing: bool,
    /// Made, or started again, in this pass: it reads from the next pass on.
    ///
    /// A reading comes from a held session's newest frame, which can be up to
    /// [`uptake_capture::warm::WATCH_FRAME_INTERVAL`] older than the checks
    /// made before it. A baseline taken in the pass that started a watcher
    /// again (the overlay state changed, the setting flipped, a move ended)
    /// could still show what came before, and the next reading would report
    /// that as a change (review of `#154`, round 12). Its next pass comes
    /// at least one frame interval later, since the governor always rests
    /// that long ([`rest_after`]'s floor, which its test holds), so the frame
    /// read is newer than the reason it started again; and [`FRESH_WAIT`]
    /// later when nothing rings sooner and the governor's rest is shorter
    /// (review of `#159`, round 1; restated on the review of `#162`, rounds 1
    /// and 5).
    ///
    /// ⚠️ **Assumed, not measured:** that WGC, held at
    /// `WATCH_FRAME_INTERVAL`, delivers a frame within that interval of a
    /// change on screen. Nothing here probes frame age under the throttle
    /// (round 13); UP-TAKE backlog `I-474` carries it.
    fresh: bool,
    /// The size of the picture its baseline came from. A reading can come by
    /// another route (the small picture averaged on the GPU, the area's own
    /// rectangle, a capture of its own), and the routes' pictures differ in
    /// size and so in every cell; a reading of another size re-anchors the
    /// detector ([`Detector::rebase_at`]) rather than reporting the route as a
    /// change, and a change under way still ends with *stopped changing*
    /// (review of `#162`, rounds 5 and 6). A change made in the very reading
    /// that switched route cannot be told from the switch and is not
    /// reported.
    picture: Option<uptake_core::geometry::Size>,
    /// The area's tuning applied to its events: the minimum gap, then which
    /// become a card (roadmap `1.65`).
    gate: EventGate,
    /// When it last read, for its sampling rate ([`Tuning::sample_wait`]).
    read_at: Option<Duration>,
}

/// The parts of a reading that are UP-TAKE's own drawing, in the reading's
/// pixels: a band along each edge for the border, and the top left corner
/// for the *watching* mark. `bounds` is the area, `taken` the rectangle the
/// capture returned, which is `bounds` clamped to the desktop.
fn own_drawing(bounds: Rect, taken: Rect) -> [Rect; 5] {
    let (dx, dy) = (
        bounds.origin.x - taken.origin.x,
        bounds.origin.y - taken.origin.y,
    );
    let (width, height) = (bounds.size.width, bounds.size.height);
    let right = dx + i32::try_from(width).unwrap_or(i32::MAX);
    let bottom = dy + i32::try_from(height).unwrap_or(i32::MAX);
    let edge = i32::try_from(EDGE).unwrap_or(0);
    [
        Rect::new(dx, dy, width, EDGE),
        Rect::new(dx, bottom - edge, width, EDGE),
        Rect::new(dx, dy, EDGE, height),
        Rect::new(right - edge, dy, EDGE, height),
        Rect::new(dx, dy, MARK.0.min(width), MARK.1.min(height)),
    ]
}

/// Whether UP-TAKE's own drawing is in captures (*Show UP-TAKE in screen
/// recordings*, `ADR-0019`).
fn in_captures() -> bool {
    crate::settings::current().show_in_screen_recordings
}

/// What a reading leaves out. Nothing while UP-TAKE is kept out of captures,
/// which is the default (`ADR-0019`): its drawing is not in the reading, and
/// leaving the corner out anyway cost every area its mark's corner.
/// With *Show UP-TAKE in screen recordings* on, [`own_drawing`], except the
/// mark's corner when that would leave nothing to read: an area no wider
/// than the corner and no taller than it read solid black and could never
/// notify while it said *watching* (review of `#154`, round 8). The mark is
/// still, so leaving it in costs no false change.
fn left_out(
    bounds: Rect,
    taken: Rect,
    overlay_in_captures: bool,
    monitors: &[Rect],
    scale: f64,
) -> Vec<Rect> {
    if !overlay_in_captures {
        return Vec::new();
    }
    let parts = own_drawing(bounds, taken);
    // Decided on the picture actually taken, which is `bounds` clamped to
    // the desktop: an area hanging off an edge keeps only part of itself
    // (review of `#154`, round 10, after round 8 decided it on `bounds`).
    let picture = Rect::new(0, 0, taken.size.width, taken.size.height);
    let inside = Rect::new(
        bounds.origin.x - taken.origin.x + i32::try_from(EDGE).unwrap_or(0),
        bounds.origin.y - taken.origin.y + i32::try_from(EDGE).unwrap_or(0),
        bounds.size.width.saturating_sub(2 * EDGE),
        bounds.size.height.saturating_sub(2 * EDGE),
    )
    .intersection(picture);
    let mut left = match inside {
        // Nothing inside the border is on screen: leave it all in, since the
        // border is as still as the mark.
        None => return Vec::new(),
        Some(inside) if parts[4].intersection(inside) == Some(inside) => parts[..4].to_vec(),
        Some(_) => parts.to_vec(),
    };
    // A piece of hover chrome that would leave nothing to read stays in, as
    // the mark's corner does above: a tiny area keeps something.
    if let Some(inside) = inside {
        for chrome in hover_chrome(bounds, taken, monitors, scale) {
            left.push(chrome);
            if !leaves_something(inside, &left) {
                left.pop();
            }
        }
    }
    left
}

/// Whether a whole fingerprint cell of the picture is inside `inside` and
/// outside every rectangle of `left`. A reading hides every cell any part of
/// `left` touches ([`Fingerprint::of_region`]), and the cells of a full read
/// are [`uptake_core::watch::CELL`]-pixel squares from the picture's top
/// left, so a lone pixel left is not enough: a colour area with no cell left
/// could never see its colour (the independent review of `#209`, round 1).
/// Only asked of a small area's picture; a larger one is taken to have
/// something.
fn leaves_something(inside: Rect, left: &[Rect]) -> bool {
    if u64::from(inside.size.width) * u64::from(inside.size.height) > 40_000 {
        return true;
    }
    let cell = i32::try_from(uptake_core::watch::CELL).unwrap_or(4);
    let (x1, y1) = (
        inside.origin.x + i32::try_from(inside.size.width).unwrap_or(0),
        inside.origin.y + i32::try_from(inside.size.height).unwrap_or(0),
    );
    // The first cell wholly inside, on each side.
    let first = |at: i32| (at.max(0) + cell - 1) / cell * cell;
    let (left_x, top_y) = (first(inside.origin.x), first(inside.origin.y));
    (top_y..=y1 - cell)
        .step_by(cell.unsigned_abs() as usize)
        .any(|y| {
            (left_x..=x1 - cell)
                .step_by(cell.unsigned_abs() as usize)
                .any(|x| {
                    let square = Rect::new(x, y, cell.unsigned_abs(), cell.unsigned_abs());
                    !left.iter().any(|part| part.intersection(square).is_some())
                })
        })
}

/// The parts of the hover chrome that reach into the area, in the reading's
/// pixels, each grown by its shadow's reach ([`SHADOW_REACH`] CSS pixels,
/// times the page's `scale`).
///
/// - **An area of [`uptake_core::interaction::CHROME_INSIDE_SPAN`] or more**
///   carries the close control inside, in its top right corner.
/// - **A smaller area carries its chrome outside, and it still reaches in**:
///   the close control is placed one pixel into the area on purpose
///   (`interaction::close_control`), and its shadow reaches further. So the
///   control is placed as the page places it, from the monitors. The grab bar
///   sits clear of the area, but its shadow (`0 1px 3px`) reaches in. A small
///   area's resize band straddles its border (ADR-0056) and is not drawn, so
///   it adds nothing here.
///
/// The pointer entering or leaving an area draws and removes them, so with
/// *Show UP-TAKE in screen recordings* on they are in the picture and the
/// hover alone was a change of the screen (the founder's rig pass of
/// 2026-12-02: *"When hovering a watch area the watch event triggers"*).
/// They are left out always rather than only while hovered: the page's hover
/// word reaches the host later than the page paints it, so a rectangle that
/// waited for it would still raise the first and last frame. A real change
/// under them is the only thing this costs, and the rest of the area still
/// shows it.
///
/// The pieces' rectangles are physical pixels, placed by Rust; their shadows
/// are CSS pixels, drawn by the page at its own `devicePixelRatio`. So each
/// piece is grown by [`SHADOW_REACH`] times `scale` on every side, rounded up:
/// 8 physical pixels at 200 %, where a fixed 4 left half the shadow in the
/// reading (the independent review of `#200`, rounds 1, 2 and 5).
fn hover_chrome(bounds: Rect, taken: Rect, monitors: &[Rect], scale: f64) -> Vec<Rect> {
    let mut chrome = vec![uptake_core::interaction::close_control(bounds, monitors)];
    chrome.extend(uptake_core::interaction::grab_bar(bounds, monitors));
    let reach = shadow_reach(scale);
    chrome
        .into_iter()
        .map(|part| {
            Rect::new(
                part.origin.x - taken.origin.x - reach,
                part.origin.y - taken.origin.y - reach,
                part.size.width + 2 * reach.unsigned_abs(),
                part.size.height + 2 * reach.unsigned_abs(),
            )
        })
        .collect()
}

/// How far the hover chrome's shadows reach past their rectangles, in CSS
/// pixels: `.close` and `.grab-bar` are drawn with `0 1px 3px` (a 3 px blur
/// and a 1 px drop), rounded up.
const SHADOW_REACH: f64 = 4.0;

/// [`SHADOW_REACH`] in the reading's pixels at the page's `scale`. A scale
/// that is not a positive finite number is never confirmed ([`confirm`]); 1
/// stands in for it here.
fn shadow_reach(scale: f64) -> i32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    // At most 64: no display scale reaches 16 times.
    (SHADOW_REACH * scale).ceil().clamp(1.0, 64.0) as i32
}

/// The parts of a reading that lie under UP-TAKE's own windows, in the
/// reading's pixels: `windows` in desktop pixels, cut to `taken`, the
/// rectangle the capture returned. With *Show UP-TAKE in screen recordings*
/// on, a notification card or the settings panel over a watch area is in its
/// reading; those parts are
/// unknown to the comparison rather than a change, or a card could raise the
/// next card (`I-480`, review of `#160`, round 1).
fn unknown_under(windows: &[Rect], taken: Rect) -> Vec<Rect> {
    windows
        .iter()
        .filter_map(|window| window.intersection(taken))
        .map(|part| {
            Rect::new(
                part.origin.x - taken.origin.x,
                part.origin.y - taken.origin.y,
                part.size.width,
                part.size.height,
            )
        })
        .collect()
}

/// Where the *watching* mark can be, in desktop pixels: the area's top left
/// corner, [`MARK`] in size or the area's own size when that is smaller.
///
/// The host's own first check, before the page's word ([`confirm`]): an area
/// whose corner is off every monitor is not read, whatever the page says. It
/// is not the whole of the check, and cannot be (rounds 15, 16 and 19): the
/// page clips the mark to the area (`+page.svelte`, `.watch-badge`, pinned by
/// `watch-badge-css.test.ts`) and measures the mark it drew.
fn mark(bounds: Rect) -> Rect {
    Rect::new(
        bounds.origin.x,
        bounds.origin.y,
        MARK.0.min(bounds.size.width),
        MARK.1.min(bounds.size.height),
    )
}

/// Whether the whole of `mark` is on one monitor, so the user can see it.
fn mark_on_screen(mark: Rect, monitors: &[Rect]) -> bool {
    monitors
        .iter()
        .any(|monitor| mark.intersection(*monitor) == Some(mark))
}

/// What the reading loop asks of the app, apart so the loop itself can be
/// tested with a stand-in (UP-TAKE backlog `I-473`: rounds 6 to 10 of the
/// review of `#154` each found a defect in this loop's glue, which no test
/// held).
trait Host {
    /// The areas to read, and whether any watch area is switched on.
    fn look(&mut self) -> (Vec<Target>, bool);
    /// Every snapshot area the store holds, reading or not.
    fn snapshot_areas(&mut self) -> Vec<AreaId>;
    /// The overlay state, and whether UP-TAKE's drawing is in captures.
    fn state(&mut self) -> (OverlayState, bool);
    /// The area a move or resize is under way on, if any.
    fn in_gesture(&mut self) -> Option<AreaId>;
    /// What was noted about areas since the last pass ([`take_notes`]).
    fn notes(&mut self) -> Notes;
    /// Area `id`'s stored snapshot was taken ([`keep_stored`]) or dropped
    /// ([`forget_stored`]): a panel open on it shows what there is now.
    fn snapshot_changed(&mut self, _id: AreaId) {}
    /// Whether `target` is still what the store holds and still reads.
    fn still_watching(&mut self, target: Target) -> bool;
    /// Whether the page's latest confirmation says `target`'s mark is seen,
    /// at these bounds and in `state` ([`confirm`]), and if so the page's
    /// `devicePixelRatio` in that same word ([`Confirmation::scale`]).
    fn mark_seen(&mut self, target: Target, state: OverlayState) -> Option<f64>;
    /// Every monitor's rectangle.
    fn monitors(&mut self) -> Vec<Rect>;
    /// Keeps capture sessions held on the monitors under `regions`, and
    /// starts a pass: frames read in the last pass are not reused.
    fn hold(&mut self, regions: &[Rect]);
    /// Lets every held session go: nothing will be read for a while.
    fn release(&mut self);
    /// The pass is over: drop what it read.
    fn end_pass(&mut self);
    /// One reading of `bounds`, or `None` while a monitor it covers has no
    /// frame held yet (nothing to read this time). `whole`: the reading needs
    /// the full picture, since UP-TAKE's own drawing is in captures and is
    /// painted out of it; otherwise it may be a small picture averaged down
    /// on the GPU, which is all a fingerprint needs.
    fn capture(
        &mut self,
        bounds: Rect,
        whole: bool,
    ) -> Result<Option<uptake_capture::CapturedRegion>, String>;
    /// The time a reading is made at, on a clock that only moves forward, for
    /// the detector's calm (`Detector::observe_at`). Asked once a pass.
    fn now(&mut self) -> Duration;
    /// The clock readings are timed by, and an area's rest ([`Pace`]).
    fn clock(&mut self) -> Duration;
    /// Where UP-TAKE's own windows outside the overlay are, or were a moment
    /// ago (`crate::notice::own_windows`), desktop pixels.
    fn own_windows(&mut self) -> Vec<Rect>;
    /// A reading failed; logged once until one succeeds.
    fn trouble(&mut self, error: &str);
    /// Raises the notification for `event`, for the area `id` at `bounds`.
    /// Says whether a card was queued: not if the area's notifications went
    /// off after the pass began.
    fn notify(&mut self, event: Event, id: AreaId, bounds: Rect) -> bool;
    /// The snapshot the user asked area `id` for was taken: the area's
    /// flash says so, and a card while the area's notifications are on
    /// ([`snapshot_taken`]).
    fn snapshot_taken(&mut self, id: AreaId, bounds: Rect);
}

/// How an area was read from a held session, for [`Troubles`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Route {
    /// Averaged down on the GPU (`warm::watch_capture_small`).
    Small,
    /// Its own rectangle from the GPU (`warm::watch_capture_region`).
    Region,
    /// A monitor it covers cannot be held: read by a capture of its own.
    Unheld,
}

/// Which areas are failing on which route, so a lasting fault is logged once
/// for that area and route, and again only after that same read has
/// succeeded (review of `#162`, rounds 1 to 3: first nothing was logged, then
/// one flag for every area and route let any success re-arm it, and a fault
/// confined to one route logged on every reading).
#[derive(Debug, Default)]
struct Troubles {
    failing: std::collections::HashSet<(Rect, Route)>,
}

impl Troubles {
    /// The read of `bounds` by `route` failed: whether to log it.
    fn failed(&mut self, bounds: Rect, route: Route) -> bool {
        self.failing.insert((bounds, route))
    }

    /// The read of `bounds` by `route` worked.
    fn worked(&mut self, bounds: Rect, route: Route) {
        self.failing.remove(&(bounds, route));
    }
}

/// The app itself.
struct AppHost<'a> {
    app: &'a AppHandle,
    /// The origin of [`Host::now`].
    started: Instant,
    /// Reads that are failing, logged once each.
    troubles: Troubles,
}

impl AppHost<'_> {
    fn failed(&mut self, bounds: Rect, route: Route, error: &str) {
        if self.troubles.failed(bounds, route) {
            let what = match route {
                Route::Unheld => {
                    "watch: a monitor this area covers cannot be held, so it is read by a capture of its own (said once)"
                }
                Route::Small | Route::Region => {
                    "watch: reading this area from a held capture session failed; reading it another way (said once until that read works again)"
                }
            };
            crate::diagnostics::trouble(what, &error);
        }
    }
}

impl Host for AppHost<'_> {
    fn look(&mut self) -> (Vec<Target>, bool) {
        look(self.app)
    }
    fn snapshot_areas(&mut self) -> Vec<AreaId> {
        snapshot_areas(self.app)
    }
    fn hold(&mut self, regions: &[Rect]) {
        let _ = uptake_capture::warm::watch_hold(regions);
    }
    fn release(&mut self) {
        uptake_capture::warm::watch_release();
    }
    fn end_pass(&mut self) {}
    fn now(&mut self) -> Duration {
        self.started.elapsed()
    }
    fn clock(&mut self) -> Duration {
        self.started.elapsed()
    }
    fn state(&mut self) -> (OverlayState, bool) {
        (overlay_state(self.app), in_captures())
    }
    fn in_gesture(&mut self) -> Option<AreaId> {
        crate::placement::area_in_gesture()
    }
    fn notes(&mut self) -> Notes {
        take_notes()
    }
    fn snapshot_changed(&mut self, id: AreaId) {
        if crate::panel::open_area() == Some(id) {
            crate::panel::refresh(self.app);
        }
    }
    fn still_watching(&mut self, target: Target) -> bool {
        still_watching(self.app, target)
    }
    fn mark_seen(&mut self, target: Target, state: OverlayState) -> Option<f64> {
        mark_seen(target, state, Instant::now())
    }
    fn monitors(&mut self) -> Vec<Rect> {
        crate::overlay::monitor_rects()
    }
    fn capture(
        &mut self,
        bounds: Rect,
        whole: bool,
    ) -> Result<Option<uptake_capture::CapturedRegion>, String> {
        let desktop = crate::overlay::monitor_rects();
        // Averaged down on the GPU and read back at one texel per 4-pixel
        // fingerprint cell (`1.61`): when nothing has to be painted out and
        // the area is on one monitor.
        if !whole {
            match uptake_capture::warm::watch_capture_small(bounds, &desktop) {
                Ok(small) => {
                    self.troubles.worked(bounds, Route::Small);
                    return Ok(small);
                }
                // Spanning monitors is not a fault: the region read below.
                Err(error) if error == uptake_capture::warm::NOT_ON_ONE_MONITOR => {}
                // Nor is a monitor that cannot be held: said once below.
                Err(error) if error == uptake_capture::warm::UNSERVABLE => {}
                Err(error) => self.failed(bounds, Route::Small, &error),
            }
        }
        // Otherwise only the area's own rectangle, copied on the GPU from the held
        // sessions and read back alone. A monitor whose session is still
        // warming up has nothing to read yet; one that cannot be held at all
        // falls back to a capture of its own, which the governor then paces
        // by what it costs.
        match uptake_capture::warm::watch_capture_region(bounds, &desktop) {
            Ok(read) => {
                self.troubles.worked(bounds, Route::Region);
                Ok(read)
            }
            Err(error) => {
                let route = if error == uptake_capture::warm::UNSERVABLE {
                    Route::Unheld
                } else {
                    Route::Region
                };
                self.failed(bounds, route, &error);
                crate::output::capture_for_watch(bounds).map(Some)
            }
        }
    }
    fn own_windows(&mut self) -> Vec<Rect> {
        crate::notice::own_windows()
    }
    fn trouble(&mut self, error: &str) {
        crate::diagnostics::trouble(
            "watch: a reading could not be taken (said once until one is)",
            &error,
        );
    }
    fn notify(&mut self, event: Event, id: AreaId, bounds: Rect) -> bool {
        notify(self.app, event, id, bounds)
    }
    fn snapshot_taken(&mut self, id: AreaId, bounds: Rect) {
        snapshot_taken(self.app, id, bounds);
    }
}

/// What the loop remembers between passes.
#[derive(Default)]
struct Memory {
    /// When each area may be read again ([`paced`]).
    paces: HashMap<AreaId, Pace>,
    /// The areas read in this pass and what each reading cost.
    read: Vec<(AreaId, Duration)>,
    /// The areas watching in this pass.
    watching: Vec<AreaId>,
    /// Each area's watcher, with the target it was made for: an area that
    /// moved, was resized or was given another choice starts again from a
    /// fresh baseline rather than reporting its own move as a change.
    watchers: HashMap<AreaId, Watcher>,
    /// The overlay state and the setting at the last pass.
    last_state: Option<(OverlayState, bool)>,
    /// The page's scale in the last word that confirmed a mark, as its bits:
    /// what is left out of a reading grows with it ([`hover_chrome`]).
    last_scale: Option<u64>,
    /// The monitors at the last pass: they place a small area's hover chrome
    /// ([`uptake_core::interaction::close_control`]).
    last_monitors: Option<Vec<Rect>>,
    /// What each colour watcher let go for a reason that is not the screen
    /// knew, with the target it was made for: the next watcher for the same
    /// target takes it up, so a colour still showing does not notify again
    /// (review of `#194`, round 7).
    colours: HashMap<AreaId, (Target, ColourMemory)>,
    /// Each snapshot area's snapshot and which one it is
    /// (`Tuning::snapshot`), kept apart from the watchers: they start again
    /// whenever the overlay state changes or the area is moved or resized,
    /// and a snapshot that went with them was taken again from whatever the
    /// area showed next, so the picture the user took was never looked for
    /// (the founder's rig pass, 2026-12-02). Held in memory only, as decided
    /// 2026-12-01.
    snapshots: HashMap<AreaId, KeptSnapshot>,
    /// The snapshot areas whose user asked for a new snapshot, by choosing
    /// what the area watches, that is not taken yet: taking it is shown
    /// ([`Host::snapshot_taken`], roadmap `1.80`). The panel's *Take a new
    /// snapshot* needs no entry here: it changes the snapshot's number,
    /// which the kept snapshot it replaces tells.
    asked: std::collections::HashSet<AreaId>,
}

/// Keeps what `watcher`'s colour detector knows, if it has one.
fn keep_colour(
    colours: &mut HashMap<AreaId, (Target, ColourMemory)>,
    id: AreaId,
    watcher: &Watcher,
) {
    if let Some(known) = watcher.detector.colour_memory() {
        colours.insert(id, (watcher.target, known));
    }
}

/// A snapshot as the panel shows it (roadmap `1.77`, the founder's choice of
/// 2026-12-17, *"Stored picture"*).
struct Stored {
    /// Which capture of the area it is (`Tuning::snapshot`).
    number: u32,
    /// Its own for each capture, whichever area's: the panel names the
    /// picture it wants by it, so it is never given another area's, or an
    /// earlier one that had the same number (review of `#221`, round 1).
    serial: u32,
    reference: uptake_core::watch::Reference,
}

/// Each snapshot area's stored snapshot: a copy of what the loop keeps
/// ([`KeptSnapshot`]), set when a snapshot is taken and dropped with it, or
/// already when the area is given another choice ([`note_watch_chosen`]). In
/// memory only, like the snapshot.
static STORED: Mutex<Option<HashMap<AreaId, Stored>>> = Mutex::new(None);

/// A snapshot was taken for area `id`: the panel shows it from now on. Not
/// one taken while the area was given another choice: the next pass drops it
/// ([`note_watch_chosen`]), also when the area is back on *Snapshot* by then
/// (review of `#221`, round 3). Nor one from a capture during which a picture
/// was chosen from a file: that is the area's snapshot, taken up by the next
/// pass (review of `#225`, round 2). Returns whether it was kept.
fn keep_stored(id: AreaId, number: u32, reference: &uptake_core::watch::Reference) -> bool {
    // Held to the end, as [`note_watch_chosen`] does, so that it drops the
    // picture or is seen here.
    let notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    if notes.as_ref().is_some_and(|notes| {
        let other = |(chosen, _): &(u32, _)| *chosen != number;
        notes.rechosen.contains(&id) || notes.chosen.get(&id).is_some_and(other)
    }) {
        return false;
    }
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    STORED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(
            id,
            Stored {
                number,
                serial,
                reference: reference.clone(),
            },
        );
    true
}

/// Drops area `id`'s stored snapshot. Returns whether it had one.
fn forget_stored(id: AreaId) -> bool {
    STORED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .is_some_and(|stored| stored.remove(&id).is_some())
}

/// The serial of area `id`'s stored snapshot, if it has the one it looks for,
/// `number` (`Tuning::snapshot`): once a new one is asked for, the last one is
/// looked for no more.
pub(crate) fn stored_snapshot(id: AreaId, number: u32) -> Option<u32> {
    let stored = STORED.lock().unwrap_or_else(PoisonError::into_inner);
    let stored = stored.as_ref()?.get(&id)?;
    (stored.number == number).then_some(stored.serial)
}

/// Whether area `id`'s stored snapshot, if it is the one `tuning` names, would
/// still count as there with the largest part of what stands out in it gone
/// ([`uptake_core::watch::Reference::misses_its_largest_part`]).
pub(crate) fn stored_snapshot_misses_its_largest_part(id: AreaId, tuning: Tuning) -> bool {
    let reference = {
        let stored = STORED.lock().unwrap_or_else(PoisonError::into_inner);
        stored
            .as_ref()
            .and_then(|stored| stored.get(&id))
            .filter(|stored| stored.number == tuning.snapshot)
            .map(|stored| stored.reference.clone())
    };
    // Asked with the lock let go: it reads the whole snapshot.
    reference.is_some_and(|reference| reference.misses_its_largest_part(tuning))
}

/// The stored snapshot with this serial as a picture, if an area still has it
/// and it has pixels.
pub(crate) fn stored_snapshot_picture(serial: u32) -> Option<uptake_core::bitmap::RgbaBitmap> {
    let stored = STORED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = stored.as_ref()?.values();
    all.find(|one| one.serial == serial)?.reference.picture()
}

/// What happened to areas between two passes of the loop, noted by the code
/// that did it and taken by the next pass ([`take_notes`]). The loop looks at
/// the store only now and then, and sleeps for seconds between passes, so
/// what it would have to catch in the act is noted instead (review of
/// `#211`, round 3: a move made between two passes, and a change of what a
/// paused area watches, were never seen).
#[derive(Debug, Default)]
struct Notes {
    /// Areas the user moved somewhere else or resized (`placement`'s move
    /// and resize gestures).
    moved_or_resized: std::collections::HashSet<AreaId>,
    /// Areas whose choice of what to watch changed.
    rechosen: std::collections::HashSet<AreaId>,
    /// Snapshots given from an image file ([`choose_snapshot`]), each with
    /// the number it has (`Tuning::snapshot`).
    chosen: HashMap<AreaId, (u32, uptake_core::watch::Reference)>,
    /// Areas whose cards were taken back because their notifications went
    /// off, whatever the state is by the next pass: a card withdrawn while
    /// queued was never seen, so it has not used up the burst's one.
    withdrawn: std::collections::HashSet<AreaId>,
}

static NOTES: Mutex<Option<Notes>> = Mutex::new(None);

/// The user moved or resized area `id`, by a drag that left its place.
/// For a snapshot area this counts as its snapshot gone (the founder,
/// 2026-12-15, `CQ-20261210-9239`: *"Yes, a move counts"*; and 2026-12-16,
/// `CQ-20261215-859e`: *"Resize counts too"*).
pub(crate) fn note_moved_or_resized(id: AreaId) {
    let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    notes
        .get_or_insert_with(Notes::default)
        .moved_or_resized
        .insert(id);
}

/// What area `id` watches changed: a snapshot it kept is not looked for
/// again, also when it is a snapshot area again by the next pass.
pub(crate) fn note_watch_chosen(id: AreaId) {
    let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    let notes = notes.get_or_insert_with(Notes::default);
    notes.rechosen.insert(id);
    notes.chosen.remove(&id);
    // At once, not on the loop's next pass, which a paused area can wait for
    // while its panel is already back on Snapshot (review of `#221`, round 1).
    let _ = forget_stored(id);
}

/// Makes `reference`, a picture from a file, the snapshot area `id` looks for
/// (roadmap `1.77`). Returns whether it did: not once the area is gone or no
/// longer a snapshot area, which can happen while the file is being chosen.
/// `jpeg`: the file is one ([`with_chosen_snapshot`]).
pub(crate) fn choose_snapshot(
    app: &AppHandle,
    id: AreaId,
    reference: uptake_core::watch::Reference,
    jpeg: bool,
) -> bool {
    {
        let store = app.state::<Mutex<AreaStore>>();
        let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(tuning) = store
            .get(id)
            .filter(|area| area.kind == AreaType::Watch && area.watch == Watch::Snapshot)
            .map(|area| area.tuning)
        else {
            return false;
        };
        let tuning = with_chosen_snapshot(tuning, jpeg);
        store.set_tuning(id, tuning);
        // Under the store's lock: the loop, which reads the store first and
        // the notes after it, never sees the new number without its picture,
        // for which it would take one from the screen. Nothing locks the
        // store while it holds the notes.
        let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
        notes
            .get_or_insert_with(Notes::default)
            .chosen
            .insert(id, (tuning.snapshot, reference));
    }
    wake(app);
    true
}

/// Area `id`'s cards were taken back, its notifications having gone off.
pub(crate) fn note_cards_withdrawn(id: AreaId) {
    let mut notes = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    notes
        .get_or_insert_with(Notes::default)
        .withdrawn
        .insert(id);
}

/// An area's settings once a picture from a file is its snapshot: a new
/// number, and for a JPEG, whose compression changes the pixels it stores,
/// *Allow small differences* turned on. No other file changes that switch,
/// and the user may turn it off again.
fn with_chosen_snapshot(tuning: Tuning, jpeg: bool) -> Tuning {
    Tuning {
        snapshot: tuning.snapshot.wrapping_add(1),
        small_differences: tuning.small_differences || jpeg,
        ..tuning
    }
}

/// Everything noted since the last pass took it.
fn take_notes() -> Notes {
    NOTES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default()
}

/// What a snapshot area's watcher knew, kept by the loop across the
/// watcher's restarts (the overlay's state, the setting, a move or a
/// resize): the snapshot and whether it showed at the last reading
/// ([`Detector::snapshot_showing`]).
#[derive(Debug, Clone)]
struct KeptSnapshot {
    number: u32,
    reference: uptake_core::watch::Reference,
    showing: Option<uptake_core::watch::Judgement>,
    /// Whether the user has moved or resized the area since it was last
    /// read ([`note_moved_or_resized`]).
    moved_or_resized: bool,
}

impl KeptSnapshot {
    /// Before a fresh watcher is given the snapshot: the user MOVING or
    /// RESIZING the area counts as the snapshot gone, so finding it after
    /// the gesture always notifies, also when the area was dragged off the
    /// picture and straight back, or resized away and back, where no reading
    /// happened in between (the founder, 2026-12-15, `CQ-20261210-9239`:
    /// *"Yes, a move counts"*; 2026-12-16, `CQ-20261215-859e`: *"Resize
    /// counts too"*, which replaces round 2's rule that a resize keeps the
    /// judgement). An area following its window keeps it, which is no
    /// gesture of the user's, and so does a press that never changes the
    /// area.
    fn arrive(&mut self, tuning: Tuning) {
        if std::mem::take(&mut self.moved_or_resized) {
            self.showing = Some(uptake_core::watch::Judgement {
                similarity_permille: tuning.similarity_permille,
                ignore_background: tuning.ignore_background,
                small_differences: tuning.small_differences,
                showing: false,
            });
        }
    }
}

/// A new detector for `target`, taking up what a colour watcher let go for
/// the same area, place and choice knew. Only the tuning and the label (the
/// area's name, drawn by UP-TAKE and left out of a colour reading) may
/// differ: the detector treats a changed closeness or share as a slider
/// step.
fn resumed(kept: Option<(Target, ColourMemory)>, target: Target) -> Detector {
    let mut detector = Detector::for_watch(target.watch);
    if let Some((was, known)) = kept
        && (Target {
            tuning: target.tuning,
            label: target.label,
            ..was
        }) == target
    {
        detector.resume_colour(known);
    }
    detector
}

/// Keeps what every colour watcher knows, then lets them all go.
fn clear_keeping_colours(
    watchers: &mut HashMap<AreaId, Watcher>,
    colours: &mut HashMap<AreaId, (Target, ColourMemory)>,
) {
    for (id, watcher) in watchers.drain() {
        keep_colour(colours, id, &watcher);
    }
}

fn run(app: &AppHandle) {
    let mut host = AppHost {
        app,
        started: Instant::now(),
        troubles: Troubles::default(),
    };
    let mut memory = Memory::default();
    uptake_capture::warm::on_watch_frame(ring);
    loop {
        let (rest, timeout) = turn(&mut host, &mut memory);
        std::thread::sleep(rest);
        wait(timeout.map(|timeout| timeout.saturating_sub(rest)));
    }
}

/// One turn of the loop: a pass, then how long to rest, and how long to wait
/// from the pass's end at most ([`pass`]). The governor: areas rest in
/// proportion to what their readings cost ([`paced`]), and the frames that
/// arrive while the loop rests ring once for all of them.
fn turn(host: &mut impl Host, memory: &mut Memory) -> (Duration, Option<Duration>) {
    let began = host.clock();
    let timeout = pass(host, memory);
    let now = host.clock();
    let spent = now.saturating_sub(began);
    let rest = paced(
        &mut memory.paces,
        &std::mem::take(&mut memory.read),
        &memory.watching,
        spent,
        now,
    );
    (rest, timeout)
}

/// One pass over the watching areas. Returns how long to wait before the
/// next: `None` means until [`wake`] rings.
fn pass(host: &mut impl Host, memory: &mut Memory) -> Option<Duration> {
    let watchers = &mut memory.watchers;
    let colours = &mut memory.colours;
    let snapshots = &mut memory.snapshots;
    let asked = &mut memory.asked;
    let (targets, switched_on) = host.look();
    memory.read.clear();
    memory.watching = targets.iter().map(|target| target.id).collect();
    // Before anything returns early: a paused area's snapshot is settled
    // here too, whether anything reads or not (review of `#211`, round 3).
    // A snapshot is kept while its area is a snapshot area, whether it reads
    // or not (round 1: kept only for the areas reading, a paused area lost
    // it whenever another area read), and not once what the area watches
    // was chosen again.
    let notes = host.notes();
    let snapshot_areas = host.snapshot_areas();
    let gone: Vec<AreaId> = snapshots
        .keys()
        .filter(|id| !snapshot_areas.contains(id) || notes.rechosen.contains(id))
        .copied()
        .collect();
    for id in &gone {
        snapshots.remove(id);
    }
    for id in &gone {
        if forget_stored(*id) {
            host.snapshot_changed(*id);
        }
    }
    // Chosen again is asked for, while it is a snapshot area: one chosen
    // away to another choice takes none.
    asked.extend(notes.rechosen.iter().copied());
    asked.retain(|id| snapshot_areas.contains(id));
    // Its watcher too: an area switched to another choice and back between
    // two passes has the same target as before, so its watcher would keep
    // the old snapshot and give it back (review of `#211`, round 4).
    for id in &notes.rechosen {
        if let Some(watcher) = watchers.remove(id) {
            keep_colour(colours, *id, &watcher);
        }
    }
    // A picture from a file is the area's snapshot from now on, taken up by
    // its watcher as one it had before ([`Detector::restore_snapshot`]).
    for (id, (number, reference)) in &notes.chosen {
        if snapshot_areas.contains(id) {
            keep_stored(*id, *number, reference);
            snapshots.insert(
                *id,
                KeptSnapshot {
                    number: *number,
                    reference: reference.clone(),
                    showing: None,
                    moved_or_resized: false,
                },
            );
            host.snapshot_changed(*id);
        }
    }
    // Cards taken back: the burst's one card is given back, also when the
    // notifications are on again by now (review of `#224`, round 14).
    for id in &notes.withdrawn {
        if let Some(watcher) = watchers.get_mut(id) {
            watcher.gate.refund();
        }
    }
    // A moved or resized snapshot area starts again, so its fresh watcher is
    // given the snapshot as gone ([`KeptSnapshot::arrive`]): an area dragged
    // or resized away and straight back between two passes is where it was,
    // and its watcher
    // would otherwise keep judging it as before.
    for id in &notes.moved_or_resized {
        if let Some(kept) = snapshots.get_mut(id) {
            kept.moved_or_resized = true;
            if let Some(watcher) = watchers.remove(id) {
                keep_colour(colours, *id, &watcher);
            }
        }
    }
    // What UP-TAKE draws over the screen, and whether a reading sees it
    // and leaves it out: a change of either changes every reading
    // without the screen changing, so every watcher starts again
    // (the overlay state, round 2; the setting, round 9).
    let state = host.state();
    if memory.last_state != Some(state) {
        clear_keeping_colours(watchers, colours);
        memory.last_state = Some(state);
    }
    // The monitors too, which place a small area's chrome, and (below, with
    // each area's mark) the page's scale: every input of what a reading
    // leaves out ([`left_out`]) is the area's bounds and choice (a new
    // target), the picture taken (its size, in the detector), the setting
    // (the state above), the scale and the monitors. A change of any of them
    // changes the reading without the screen (review of `#209`, rounds 2
    // to 4).
    let screens = host.monitors();
    if memory.last_monitors.as_ref() != Some(&screens) {
        clear_keeping_colours(watchers, colours);
        memory.last_monitors = Some(screens.clone());
    }
    match next(
        switched_on,
        !targets.is_empty(),
        state.0 != OverlayState::Hidden,
    ) {
        Next::Sleep => {
            clear_keeping_colours(watchers, colours);
            host.release();
            return None;
        }
        Next::Look => {
            clear_keeping_colours(watchers, colours);
            host.release();
            return Some(LOOK);
        }
        Next::Read => {}
    }
    host.hold(
        &targets
            .iter()
            .map(|target| target.bounds)
            .collect::<Vec<_>>(),
    );
    let moving: Option<AreaId> = host.in_gesture();
    let at = host.now();
    // What the next wait must be at most: a watcher waiting for its first
    // frame, or a change settling, cannot wait for the next event.
    let mut soon: Option<Duration> = None;
    watchers.retain(|id, _| Some(*id) != moving && targets.iter().any(|target| target.id == *id));
    colours.retain(|id, _| targets.iter().any(|target| target.id == *id));
    for target in targets {
        // Read from the store just before its new picture was given: its old
        // snapshot is gone, and one taken now would put it back over the
        // picture. The next pass, already rung for, has both.
        if notes
            .chosen
            .get(&target.id)
            .is_some_and(|(number, _)| *number != target.tuning.snapshot)
        {
            soon = Some(FRESH_WAIT);
            continue;
        }
        // Asked again right before each capture, not only once a pass: a
        // pass reads its areas one after another, each capture taking up
        // to a few hundred milliseconds, and the overlay can be hidden, a
        // move started or watching switched off between two of them
        // (review of `#154`, round 4). A capture already under way cannot
        // be stopped; this keeps the window to that one.
        let now = host.state();
        let gesture_now = host.in_gesture();
        let still = host.still_watching(target);
        let monitors = host.monitors();
        // The mark on a monitor by the host's geometry, AND seen by the page's
        // latest confirmation for these bounds in this overlay state.
        let on_monitor = mark_on_screen(mark(target.bounds), &monitors);
        let seen = host.mark_seen(target, state.0);
        let shown = on_monitor && seen.is_some();
        // The scale of the word that confirmed this mark: a new one starts
        // every watcher again, as a new overlay state does, since what a
        // reading leaves out grows with it (review of `#209`, rounds 2
        // and 4).
        let scale = seen.unwrap_or(1.0);
        if seen.is_some() && memory.last_scale != Some(scale.to_bits()) {
            clear_keeping_colours(watchers, colours);
            memory.last_scale = Some(scale.to_bits());
        }
        let gestures = [moving, gesture_now];
        // The monitors are read again here, and a change since the pass began
        // ends the pass as an overlay state change does: the next one starts
        // the watchers again before anything is compared, rather than this
        // one comparing a reading masked for the new monitors with a
        // baseline masked for the old (review of `#209`, round 3).
        let unchanged = now == state && monitors == screens;
        match gate(target.id, unchanged, gestures, still, shown) {
            Gate::Stop => break,
            Gate::Skip => {
                // Not read, and read again from a fresh baseline: soon, since
                // what it waits for (the page's word on its mark, a move
                // ending) rings nothing reliably, and a change made in the
                // wait would become its baseline (review of `#162`, round 1).
                // A bar that only lost the page's word on its mark (watching,
                // nothing moving, the same overlay state) keeps the bar it
                // learned and waits for its page to come back instead, or for
                // the area to hold still five seconds (`RELEARN_AFTER`,
                // `I-493`): learned again at once, it learned Win+Shift+S's
                // darkened screen as the empty bar (the maintainer's rig trace
                // of `#178`, 2026-11-20).
                // The mark on a monitor by the host's geometry, and only the
                // page's word missing: a mark off every monitor is a real
                // change and starts again (review of `#178`, round 14).
                let only_unconfirmed = now == state
                    && !gestures.contains(&Some(target.id))
                    && still
                    && on_monitor
                    && !shown;
                match watchers.get_mut(&target.id) {
                    Some(watcher)
                        if only_unconfirmed
                            && watcher.target == target
                            && watcher.detector.holds() =>
                    {
                        watcher.detector.hold();
                    }
                    _ => {
                        if let Some(watcher) = watchers.remove(&target.id) {
                            keep_colour(colours, target.id, &watcher);
                        }
                    }
                }
                soon = Some(FRESH_WAIT);
                continue;
            }
            Gate::Read => {}
        }
        let watcher = watchers.entry(target.id).or_insert_with(|| Watcher {
            target,
            detector: resumed(colours.remove(&target.id), target),
            failing: false,
            fresh: true,
            picture: None,
            gate: EventGate::default(),
            read_at: None,
        });
        if watcher.target != target {
            // Only the tuning changed: nothing in the reading did, so the
            // watcher keeps its baseline and its gate.
            let tuning_only = Target {
                tuning: target.tuning,
                ..watcher.target
            } == target;
            let was = watcher.target;
            watcher.target = target;
            if !tuning_only {
                // A colour watcher renamed keeps what it knew: its label is
                // its own drawing, left out of a colour reading (review of
                // `#194`, round 8). Moved, resized or another choice: anew.
                let kept = watcher.detector.colour_memory().map(|known| (was, known));
                watcher.detector = resumed(kept, target);
                watcher.gate = EventGate::default();
                watcher.fresh = true;
            }
        }
        if watcher.fresh {
            watcher.fresh = false;
            soon = Some(FRESH_WAIT);
            continue;
        }
        // Its sampling rate (roadmap `1.65`): not read again until its step
        // has passed, and woken then whatever rings.
        if let Some(wait) = target.tuning.sample_wait(watcher.read_at, at) {
            soon = Some(soon.map_or(wait, |sooner| sooner.min(wait)));
            continue;
        }
        // Its own rest ([`paced`]). The pass was rung for, perhaps by a change
        // in this very area, so it is read as soon as it may be.
        let reading_from = host.clock();
        if let Some(pace) = memory.paces.get(&target.id)
            && reading_from < pace.due
        {
            let wait = pace.due.saturating_sub(reading_from);
            soon = Some(soon.map_or(wait, |sooner| sooner.min(wait)));
            continue;
        }
        watcher.read_at = Some(at);
        let reading = match host.capture(target.bounds, state.1 || target.watch == Watch::Snapshot)
        {
            Ok(None) => {
                // No frame held yet for a monitor it covers: try again soon.
                let cost = host.clock().saturating_sub(reading_from);
                memory.read.push((target.id, cost));
                soon = Some(FRESH_WAIT);
                continue;
            }
            Ok(Some(mut captured)) => {
                watcher.failing = false;
                let own = left_out(target.bounds, captured.rect, state.1, &monitors, scale);
                // Only while UP-TAKE is in captures: with the setting off a
                // card is not in the picture and what is under it is read as
                // it is, so a change there is reported at once (review of
                // `#160`, round 3; round 2 hid it always, which kept such a
                // change from ever showing). A card on screen when the setting
                // is turned off is given the new policy at once
                // (`notice::apply_capture_policy`).
                let mut hidden = if state.1 {
                    unknown_under(&host.own_windows(), captured.rect)
                } else {
                    Vec::new()
                };
                // One of UP-TAKE's own windows over the area, apart from its
                // own border and mark: a bar is not learned from this reading
                // (review of `#179`, round 6).
                let windowed = !hidden.is_empty();
                // A bar reads its lines end to end, and the border painted
                // black down both ends would never fill: for the bar mode
                // UP-TAKE's own drawing is unknown, not black (roadmap
                // `1.61`). Every other choice compares it black, as before.
                // The colour mode likewise: a black border would read as a
                // black colour appearing.
                if matches!(target.watch, Watch::Fills | Watch::Colour | Watch::Snapshot) {
                    hidden.extend(own);
                } else {
                    leave_out(&mut captured.bitmap, &own);
                }
                let size = uptake_core::geometry::Size::new(
                    captured.bitmap.width(),
                    captured.bitmap.height(),
                );
                let switched = watcher.picture.is_some_and(|was| was != size);
                watcher.picture = Some(size);
                // The region's own size: the GPU route reads it averaged down
                // to one texel per cell, and the cells are the region's.
                // Colour is kept only by an area that looks for a colour or
                // a snapshot; every other reading is greyscale, as the
                // privacy note says (`uptake_core::watch`, roadmap `1.61`).
                let fingerprint =
                    Fingerprint::of_region(&captured.bitmap, captured.rect.size, &hidden).map(
                        |print| {
                            let print = print.under_own_window(windowed);
                            if target.watch == Watch::Colour {
                                print
                            } else if target.watch == Watch::Snapshot {
                                // Searched at every pixel offset, not only
                                // at the cell grid's.
                                print.without_colour().with_pixels(
                                    &captured.bitmap,
                                    captured.rect.size,
                                    &hidden,
                                )
                            } else {
                                print.without_colour()
                            }
                        },
                    );
                if switched {
                    // Another route: re-anchored, not compared (round 6).
                    if let Some(fingerprint) = fingerprint {
                        watcher.detector.rebase_at(fingerprint, at);
                    }
                    None
                } else {
                    fingerprint
                }
            }
            Err(error) => {
                if !watcher.failing {
                    host.trouble(&error);
                }
                watcher.failing = true;
                None
            }
        };
        // The area's tolerance (roadmap `1.61`) and, for *Notify when it
        // stops changing*, its calm, as they are now: the panel may have
        // moved them since the last reading.
        watcher.detector.tune(target.watch, target.tuning);
        // After the tuning, which a fresh detector takes from the area: the
        // kept snapshot and whether it showed, judged at that similarity
        // (`I-511`, [`Detector::restore_snapshot`]).
        if watcher.detector.wants_snapshot()
            && let Some(kept) = snapshots.get_mut(&target.id)
            && kept.number == target.tuning.snapshot
        {
            kept.arrive(target.tuning);
            watcher
                .detector
                .restore_snapshot(kept.number, kept.reference.clone(), kept.showing);
        }
        let event = reading.and_then(|reading| watcher.detector.observe_at(reading, at));
        let cost = host.clock().saturating_sub(reading_from);
        memory.read.push((target.id, cost));
        if let Some((number, taken)) = watcher.detector.snapshot() {
            let showing = watcher.detector.snapshot_showing();
            match snapshots.get_mut(&target.id) {
                Some(kept) if kept.number == number => kept.showing = showing,
                _ if !keep_stored(target.id, number, taken) => {}
                _ => {
                    let replaced = snapshots.insert(
                        target.id,
                        KeptSnapshot {
                            number,
                            reference: taken.clone(),
                            showing,
                            moved_or_resized: false,
                        },
                    );
                    host.snapshot_changed(target.id);
                    // A new snapshot the user asked for, by the panel's
                    // button (a kept one of another number is replaced) or
                    // by choosing what the area watches. One taken because
                    // the app started has nothing to replace and was not
                    // asked for, and is not shown. `|` and not `||`: the
                    // request is used up either way.
                    if replaced.is_some() | asked.remove(&target.id) {
                        host.snapshot_taken(target.id, target.bounds);
                    }
                }
            }
        }
        if let Some(event) = event
            && target.watch.notifies(event)
            && watcher.gate.admit(target.tuning, at).notifies
        {
            // A card the switch refused was not shown, so it does not use up
            // the burst's one (review of `#224`, round 12).
            if !host.notify(event, target.id, target.bounds) {
                watcher.gate.refund();
            }
        }
        if watcher.detector.is_settling() {
            soon = Some(soon.map_or(SETTLE_POLL, |wait| wait.min(SETTLE_POLL)));
        }
        // A covered bar waiting to be learned again is read when that is due,
        // not at the next idle look (review of `#179`, round 7).
        if let Some(due) = watcher.detector.relearn_due_in(at) {
            let due = due.max(SETTLE_POLL);
            soon = Some(soon.map_or(due, |wait| wait.min(due)));
        }
    }
    host.end_pass();
    Some(soon.unwrap_or(IDLE))
}

/// What the loop does with one area right before its capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// The overlay state changed: end the pass.
    Stop,
    /// Leave this area unread and start it again from a fresh baseline; or,
    /// for a bar that only lost the page's word on its mark, keep what it
    /// learned and hold it ([`Detector::hold`]).
    Skip,
    /// Take the reading.
    Read,
}

/// The decision before each capture, apart so it can be tested. `gestures`
/// holds the area under a move or resize at the start of the pass and the
/// one under a move or resize now; both are asked, because one user can
/// release one area and press another within a pass. Round 6 of the review
/// of `#154` found the second never asked once the first was set.
fn gate<Id: PartialEq + Copy>(
    id: Id,
    state_unchanged: bool,
    gestures: [Option<Id>; 2],
    still_watching: bool,
    mark_on_screen: bool,
) -> Gate {
    if !state_unchanged {
        Gate::Stop
    } else if gestures.contains(&Some(id)) || !still_watching || !mark_on_screen {
        Gate::Skip
    } else {
        Gate::Read
    }
}

/// Shows UP-TAKE's own card for `event` (`ADR-0054`), on the monitor the
/// user's setting picks for the area at `bounds` (`notice::card_monitor`). Says which moment it was and never what the area read.
///
/// Not a Windows toast any more: at the first real-screen test Windows
/// accepted every toast and showed none.
fn notify(app: &AppHandle, event: Event, id: AreaId, bounds: Rect) -> bool {
    let (moment, label) = card_moment(event);
    with_card(app.state::<Mutex<AreaStore>>().inner(), id, |name| {
        crate::notice::show(app, raised(id, bounds, name, moment, label));
    })
}

/// Runs `card` with area `id`'s name if the area shows notification cards at
/// this moment (roadmap `1.81`): not once its switch is off, whatever it was
/// when this pass began, and not once the area is gone. `card` runs under the
/// store's lock, so a card is queued either before the switch goes off, and
/// then taken back with the area's others (`notice::withdraw`), or not at all
/// (review of `#224`, round 1).
fn with_card(store: &Mutex<AreaStore>, id: AreaId, card: impl FnOnce(Option<String>)) -> bool {
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    if store.get(id).is_some_and(|area| area.tuning.notifications) {
        card(store.name(id).map(str::to_string));
        true
    } else {
        false
    }
}

/// What area `id` raises for its card.
fn raised(
    id: AreaId,
    bounds: Rect,
    name: Option<String>,
    moment: String,
    event: String,
) -> crate::notice::Raised {
    crate::notice::Raised {
        area: id.get(),
        bounds,
        name,
        area_type: text(Text::NoticeTypeWatch),
        tone: "watch",
        moment,
        event,
    }
}

/// Shows that area `id` took the snapshot its user asked for: the flash a
/// Copy or a Save plays, always, and a card `<name> // Watch area · snapshot
/// taken` while its notifications are on (the founder, 2026-12-16, roadmap
/// `1.80`, and 2026-12-23, `1.81`).
fn snapshot_taken(app: &AppHandle, id: AreaId, bounds: Rect) {
    show_taken(
        app.state::<Mutex<AreaStore>>().inner(),
        id,
        || crate::overlay::emit_flash(app, id),
        |name| {
            let event = text(Text::NoticeSnapshotTaken).into();
            crate::notice::show(
                app,
                raised(
                    id,
                    bounds,
                    name,
                    crate::notice::SNAPSHOT_TAKEN_MOMENT.into(),
                    event,
                ),
            );
        },
    );
}

/// [`snapshot_taken`]'s rule: the flash always, the card only while the
/// area's notifications are on, since off means no card at all (the founder's
/// decisions of 2026-12-23, roadmap `1.81`).
fn show_taken(
    store: &Mutex<AreaStore>,
    id: AreaId,
    flash: impl FnOnce(),
    card: impl FnOnce(Option<String>),
) {
    flash();
    with_card(store, id, card);
}

/// The card's moment for `event` and the words it says. Each percentage of
/// a bar is its own moment (`reached-20`), so a card at 50% is a new card
/// above the one at 20%, not a count on it (roadmap `1.61`).
fn card_moment(event: Event) -> (String, String) {
    match event {
        Event::Changed => ("changed".into(), text(Text::NoticeChanged).into()),
        Event::Settled => ("settled".into(), text(Text::NoticeSettled).into()),
        Event::Filled => ("filled".into(), text(Text::NoticeFilled).into()),
        Event::Reached(percent) => (
            format!("reached-{percent}"),
            crate::strings::fill(Text::NoticeReached, &[("n", &percent.to_string())]),
        ),
        Event::Appeared => ("appeared".into(), text(Text::NoticeAppeared).into()),
        Event::Matched => ("matched".into(), text(Text::NoticeMatched).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{EDGE, Gate, MARK, Next, gate, left_out, mark, mark_on_screen, next, own_drawing};

    const MONITOR: [Rect; 1] = [Rect::new(0, 0, 1920, 1080)];

    /// The reading loop itself, against a stand-in for the app
    /// (UP-TAKE backlog `I-473`). Each test is one route a review of `#154`
    /// found; each goes red if its line in [`pass`] is undone.
    mod the_loop {
        use super::super::{
            CONFIRMATION_LIFETIME, Confirmation, Host, Memory, Notes, Target, pass, seen_by,
        };
        use crate::overlay_state::OverlayState;
        use std::collections::VecDeque;
        use std::time::{Duration, Instant};
        use uptake_capture::CapturedRegion;
        use uptake_core::area::{AreaId, AreaStore, AreaType};
        use uptake_core::bitmap::RgbaBitmap;
        use uptake_core::geometry::{Rect, Size};
        use uptake_core::watch::{Event, Watch};

        struct Fake {
            targets: Vec<Target>,
            /// The page's scale ([`Host::mark_seen`]).
            scale: f64,
            state: (OverlayState, bool),
            /// A picture chosen from a file while the next capture runs.
            chosen_in_capture: Option<(AreaId, (u32, uptake_core::watch::Reference))>,
            /// Applied to `state` right after the first capture of a pass.
            state_after_capture: Option<(OverlayState, bool)>,
            /// What `in_gesture` answers, in order; then `None`.
            gestures: VecDeque<Option<AreaId>>,
            still: bool,
            /// What the page's confirmation says.
            seen: bool,
            monitor: Rect,
            /// The monitor becomes this after that many more calls of
            /// `monitors`: a display change in the middle of a pass.
            monitor_later: Option<(u32, Rect)>,
            /// The grey level the screen shows.
            level: u8,
            captured: Vec<Rect>,
            notified: Vec<Event>,
            /// How many cards the host refuses next, as if the area's
            /// notifications went off after the pass began, and the events
            /// it refused.
            refuse: u32,
            refused: Vec<Event>,
            /// The areas whose asked-for snapshot was shown as taken.
            taken: Vec<AreaId>,
            /// What the loop last asked to hold sessions for.
            held: Vec<Rect>,
            /// How many times it let them go.
            released: usize,
            /// One of UP-TAKE's own windows on screen, and the grey it shows,
            /// desktop pixels; listed by `own_windows`.
            card: Option<(Rect, u8)>,
            /// The area's hover chrome drawn into the picture (its close
            /// control), and the grey it shows, desktop pixels: only while the
            /// setting puts UP-TAKE in captures, and not one of its windows.
            chrome: Option<(Rect, u8)>,
            /// The clock `now` gives: one reading step a pass.
            clock: Duration,
            /// How many more captures find no frame held yet.
            unready: usize,
            /// Whether each capture asked for the full picture.
            whole: Vec<bool>,
            /// The size of the picture captures return, when not the area's.
            picture: Option<Size>,
            /// A small part of the screen showing another grey, desktop
            /// pixels: a change to some of an area and not all of it.
            patch: Option<(Rect, u8)>,
            /// Another grey drawn under [`Self::patch`]: a progress bar's
            /// empty track, so the page around it differs from the bar.
            track: Option<(Rect, u8)>,
            /// Win+Shift+S: every pixel left of this desktop x darkened to
            /// six tenths, the rest shown bright as a selection shows it.
            dim_left_of: Option<i32>,
            /// Snapshot areas the store holds that do not read: paused.
            resting: Vec<AreaId>,
            /// What [`Host::notes`] answers next.
            notes: Notes,
            /// The areas `snapshot_changed` was told of, in order.
            changed: Vec<AreaId>,
            /// What [`Host::clock`] answers, and how far a capture of an area
            /// at these bounds moves it on.
            ticks: Duration,
            costs: Vec<(Rect, Duration)>,
        }

        impl Fake {
            fn new(targets: Vec<Target>) -> Self {
                Self {
                    targets,
                    state: (OverlayState::Living, false),
                    chosen_in_capture: None,
                    state_after_capture: None,
                    gestures: VecDeque::new(),
                    still: true,
                    seen: true,
                    scale: 1.0,
                    monitor: Rect::new(0, 0, 1920, 1080),
                    monitor_later: None,
                    level: 200,
                    captured: Vec::new(),
                    notified: Vec::new(),
                    refuse: 0,
                    refused: Vec::new(),
                    taken: Vec::new(),
                    held: Vec::new(),
                    released: 0,
                    card: None,
                    chrome: None,
                    clock: Duration::ZERO,
                    unready: 0,
                    whole: Vec::new(),
                    picture: None,
                    patch: None,
                    track: None,
                    dim_left_of: None,
                    resting: Vec::new(),
                    notes: Notes::default(),
                    changed: Vec::new(),
                    ticks: Duration::ZERO,
                    costs: Vec::new(),
                }
            }
        }

        impl Host for Fake {
            fn look(&mut self) -> (Vec<Target>, bool) {
                (self.targets.clone(), !self.targets.is_empty())
            }
            fn snapshot_areas(&mut self) -> Vec<AreaId> {
                self.targets
                    .iter()
                    .filter(|target| target.watch == Watch::Snapshot)
                    .map(|target| target.id)
                    .chain(self.resting.iter().copied())
                    .collect()
            }
            fn state(&mut self) -> (OverlayState, bool) {
                self.state
            }
            fn in_gesture(&mut self) -> Option<AreaId> {
                self.gestures.pop_front().flatten()
            }
            fn snapshot_changed(&mut self, id: AreaId) {
                self.changed.push(id);
            }
            fn notes(&mut self) -> Notes {
                std::mem::take(&mut self.notes)
            }
            fn still_watching(&mut self, _target: Target) -> bool {
                self.still
            }
            fn mark_seen(&mut self, _target: Target, _state: OverlayState) -> Option<f64> {
                self.seen.then_some(self.scale)
            }
            fn monitors(&mut self) -> Vec<Rect> {
                if let Some((calls, monitor)) = &mut self.monitor_later {
                    if *calls == 0 {
                        self.monitor = *monitor;
                        self.monitor_later = None;
                    } else {
                        *calls -= 1;
                    }
                }
                vec![self.monitor]
            }
            fn hold(&mut self, regions: &[Rect]) {
                self.held = regions.to_vec();
            }
            fn release(&mut self) {
                self.held.clear();
                self.released += 1;
            }
            fn end_pass(&mut self) {}
            fn now(&mut self) -> Duration {
                self.clock += uptake_core::watch::READING_STEP;
                self.clock
            }
            fn clock(&mut self) -> Duration {
                self.ticks
            }
            fn capture(
                &mut self,
                bounds: Rect,
                whole: bool,
            ) -> Result<Option<CapturedRegion>, String> {
                let cost = self.costs.iter().find(|(at, _)| *at == bounds);
                self.ticks += cost.map_or(Duration::ZERO, |(_, cost)| *cost);
                self.captured.push(bounds);
                self.whole.push(whole);
                if self.unready > 0 {
                    self.unready -= 1;
                    return Ok(None);
                }
                if let Some((id, chosen)) = self.chosen_in_capture.take() {
                    // For this pass's own look at the notes, and the next's.
                    crate::watch::NOTES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .get_or_insert_with(crate::watch::Notes::default)
                        .chosen
                        .insert(id, chosen.clone());
                    self.notes.chosen.insert(id, chosen);
                }
                if let Some(state) = self.state_after_capture.take() {
                    self.state = state;
                }
                let rect = bounds
                    .intersection(self.monitor)
                    .ok_or_else(|| "off screen".to_owned())?;
                let mut pixels = [self.level, self.level, self.level, 255]
                    .repeat(usize::try_from(rect.size.width * rect.size.height).unwrap_or(0));
                for (patch, grey) in [self.track, self.patch].into_iter().flatten() {
                    let Some(part) = patch.intersection(rect) else {
                        continue;
                    };
                    let width = i32::try_from(rect.size.width).unwrap_or(0);
                    for y in
                        part.origin.y..part.origin.y + i32::try_from(part.size.height).unwrap_or(0)
                    {
                        for x in part.origin.x
                            ..part.origin.x + i32::try_from(part.size.width).unwrap_or(0)
                        {
                            let at = usize::try_from(
                                ((y - rect.origin.y) * width + (x - rect.origin.x)) * 4,
                            )
                            .unwrap_or(0);
                            if let Some(pixel) = pixels.get_mut(at..at + 3) {
                                pixel.copy_from_slice(&[grey, grey, grey]);
                            }
                        }
                    }
                }
                if let Some(edge) = self.dim_left_of {
                    let width = i32::try_from(rect.size.width).unwrap_or(0);
                    for (at, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                        let x = rect.origin.x + i32::try_from(at).unwrap_or(0) % width.max(1);
                        if x < edge {
                            for channel in &mut pixel[..3] {
                                *channel = *channel / 10 * 6;
                            }
                        }
                    }
                }
                // The card, drawn into the picture as a capture would show it:
                // only while the setting puts UP-TAKE in captures.
                if self.state.1
                    && let Some((card, grey)) = self.card
                    && let Some(part) = card.intersection(rect)
                {
                    for y in
                        part.origin.y..part.origin.y + i32::try_from(part.size.height).unwrap_or(0)
                    {
                        for x in part.origin.x
                            ..part.origin.x + i32::try_from(part.size.width).unwrap_or(0)
                        {
                            let at = usize::try_from(
                                ((y - rect.origin.y) * i32::try_from(rect.size.width).unwrap_or(0)
                                    + (x - rect.origin.x))
                                    * 4,
                            )
                            .unwrap_or(0);
                            if let Some(pixel) = pixels.get_mut(at..at + 3) {
                                pixel.copy_from_slice(&[grey, grey, grey]);
                            }
                        }
                    }
                }
                // The hover chrome, drawn into the picture as a capture would
                // show it while the setting puts UP-TAKE in captures.
                if self.state.1
                    && let Some((chrome, grey)) = self.chrome
                    && let Some(part) = chrome.intersection(rect)
                {
                    for y in
                        part.origin.y..part.origin.y + i32::try_from(part.size.height).unwrap_or(0)
                    {
                        for x in part.origin.x
                            ..part.origin.x + i32::try_from(part.size.width).unwrap_or(0)
                        {
                            let at = usize::try_from(
                                ((y - rect.origin.y) * i32::try_from(rect.size.width).unwrap_or(0)
                                    + (x - rect.origin.x))
                                    * 4,
                            )
                            .unwrap_or(0);
                            if let Some(pixel) = pixels.get_mut(at..at + 3) {
                                pixel.copy_from_slice(&[grey, grey, grey]);
                            }
                        }
                    }
                }
                // Another route's picture: another size, the same grey.
                if let Some(size) = self.picture {
                    let pixels = [self.level, self.level, self.level, 255]
                        .repeat(usize::try_from(size.width * size.height).unwrap_or(0));
                    let bitmap =
                        RgbaBitmap::from_pixels(size, pixels).ok_or_else(|| "bitmap".to_owned())?;
                    return Ok(Some(CapturedRegion { rect, bitmap }));
                }
                let bitmap =
                    RgbaBitmap::from_pixels(Size::new(rect.size.width, rect.size.height), pixels)
                        .ok_or_else(|| "bitmap".to_owned())?;
                Ok(Some(CapturedRegion { rect, bitmap }))
            }
            fn own_windows(&mut self) -> Vec<Rect> {
                self.card.map(|(card, _)| card).into_iter().collect()
            }
            fn trouble(&mut self, _error: &str) {}
            fn notify(&mut self, event: Event, _id: AreaId, _bounds: Rect) -> bool {
                if self.refuse > 0 {
                    self.refuse -= 1;
                    self.refused.push(event);
                    return false;
                }
                self.notified.push(event);
                true
            }
            fn snapshot_taken(&mut self, id: AreaId, _bounds: Rect) {
                self.taken.push(id);
            }
        }

        fn targets(bounds: &[Rect]) -> Vec<Target> {
            targets_for(bounds, Watch::Changes)
        }

        fn targets_for(bounds: &[Rect], watch: Watch) -> Vec<Target> {
            let mut store = AreaStore::new();
            bounds
                .iter()
                .filter_map(|bounds| {
                    store.create(AreaType::Watch, *bounds).map(|id| Target {
                        id,
                        bounds: *bounds,
                        watch,
                        label: crate::watch::label_of(None),
                        tuning: uptake_core::watch::Tuning::default(),
                    })
                })
                .collect()
        }

        /// The founder's rig, 2026-11-03 (`I-480`): with *Show UP-TAKE in
        /// screen recordings* on, renaming a watch area told him it changed,
        /// because its new label is new pixels in the reading. A renamed area
        /// is a new target, read from a fresh baseline: the label is not a
        /// change, and a real change after it still is.
        #[test]
        fn renaming_a_watch_area_is_not_a_change_of_its_screen() {
            let mut store = AreaStore::new();
            let bounds = Rect::new(100, 100, 600, 400);
            let Some(id) = store.create(AreaType::Watch, bounds) else {
                panic!("an area");
            };
            let target = |store: &AreaStore| {
                store
                    .get(id)
                    .map(|area| crate::watch::target_of(store, area))
                    .unwrap_or_else(|| panic!("the area"))
            };
            let before = target(&store);
            assert!(store.set_name(id, "Download"));
            let renamed = target(&store);
            assert_ne!(before, renamed, "a new name is a new target");
            assert!(!store.set_name(id, "Download"), "unchanged");
            assert_eq!(renamed, target(&store), "the same name is not");

            let mut fake = Fake::new(vec![before]);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            // The rename: the label's pixels arrive with the new target.
            fake.targets = vec![renamed];
            fake.level = 20;
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "its own label is no change");
            fake.level = 200;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed], "still watching");
        }

        /// Review of `#224`, round 12: the pass is told a card is wanted by the
        /// area's tuning, and the switch can go off after that and before the
        /// card is queued. The host then queues none, and the burst's one card
        /// (*Once*) must not be spent on it: switched back on inside the
        /// burst, the next event shows it.
        #[test]
        fn a_card_the_switch_refused_does_not_use_up_the_bursts_one() {
            let mut list = targets_for(&[Rect::new(100, 100, 300, 200)], Watch::Changes);
            list[0].tuning.notify = uptake_core::watch::Notify::Once;
            list[0].tuning.calm_ms = u32::MAX;
            list[0].tuning.gap_ms = 0;
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.refuse = 1;
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.refused, vec![Event::Changed], "asked for, refused");
            assert!(fake.notified.is_empty());
            // Still, then changing again inside the same burst.
            run(&mut fake, &mut memory, 12);
            fake.level = 200;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed], "the card still due");
        }

        /// Review of `#224`, rounds 13 and 14: the switch going off takes back a
        /// card still queued, so what nobody saw has not used up the burst's
        /// one (*Once*): back on inside the burst, with no pass between the
        /// two clicks, the next event shows it.
        #[test]
        fn switching_off_gives_the_bursts_one_card_back() {
            let mut list = targets_for(&[Rect::new(100, 100, 300, 200)], Watch::Changes);
            list[0].tuning.notify = uptake_core::watch::Notify::Once;
            list[0].tuning.calm_ms = u32::MAX;
            list[0].tuning.gap_ms = 0;
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed], "the burst's card");
            fake.notified.clear();
            // Off and on again between two passes: no pass sees it off, and
            // the withdrawal is noted for the watcher.
            fake.notes.withdrawn.insert(fake.targets[0].id);
            run(&mut fake, &mut memory, 12);
            fake.level = 200;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed], "shown again");
        }

        /// Review of `#224`, round 14: the check right before a capture does
        /// not call a watcher stale for a change of tuning alone, which would
        /// throw its baseline and gate away; moved, resized or renamed does.
        #[test]
        fn the_check_before_a_capture_ignores_a_change_of_tuning_alone() {
            let target = targets_for(&[Rect::new(100, 100, 300, 200)], Watch::Changes)[0];
            let mut off = target;
            off.tuning.notifications = false;
            assert!(super::super::same_but_tuning(off, target));
            let mut moved = target;
            moved.bounds = Rect::new(101, 100, 300, 200);
            assert!(!super::super::same_but_tuning(moved, target));
            let mut other = target;
            other.watch = Watch::Colour;
            assert!(!super::super::same_but_tuning(other, target));
            // And the check uses it.
            let source = include_str!("watch.rs");
            let start = source.find("fn still_watching(app").unwrap_or(usize::MAX);
            assert!(start < usize::MAX);
            let rest = &source[start..];
            let body = &rest[..rest.find("\n}").unwrap_or(rest.len())];
            assert!(body.contains("same_but_tuning(target_of(&store, area), target)"));
        }

        fn run(fake: &mut Fake, memory: &mut Memory, passes: usize) {
            for _ in 0..passes {
                let _ = pass(fake, memory);
            }
        }

        /// The founder's rig pass of 2026-12-02: *"The snapshot feature doesn't
        /// seem to work at all."* The reference lived in the area's watcher,
        /// and the loop drops every watcher whenever the overlay state or the
        /// recordings setting changes (and on a resize), so the next reading
        /// became the new "snapshot": whatever the area showed then. Taken
        /// with the mark on screen, then the overlay changing state, the
        /// mark's return was never a match. Through the loop, so it is the
        /// loop's memory that is under test.
        #[test]
        fn a_snapshot_survives_the_watchers_starting_again() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let mut fake = Fake::new(list);
            let mark = Rect::new(150, 130, 90, 60);
            fake.patch = Some((mark, 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            // The overlay changes state: every watcher starts again.
            fake.state = (OverlayState::Living, true);
            fake.patch = None;
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            fake.patch = Some((mark, 40));
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
            // Roadmap `1.80`: nothing was asked for, so no snapshot is shown
            // as taken, at the start or after the watchers started again
            // (review of `#217`, round 1).
            assert!(fake.taken.is_empty(), "{:?}", fake.taken);
        }

        /// The founder's live check of 2026-12-02 (`104129e`): with UP-TAKE in
        /// captures its own border and mark are left out of every reading,
        /// and the snapshot must still be found at the original spot and at
        /// other pixel offsets of the larger area. The picture is a mark on
        /// the page, inside the area: a page with nothing on it is never a
        /// snapshot (the founder's rig pass of 2026-12-16).
        #[test]
        fn a_snapshot_is_found_with_the_overlay_in_captures() {
            for (dx, dy) in [(0, 0), (10, 320), (60, 133)] {
                let bounds = Rect::new(100, 100, 168, 168);
                let mut list = targets_for(&[bounds], Watch::Snapshot);
                list[0].tuning.snapshot = 1;
                let mut fake = Fake::new(list);
                fake.state = (OverlayState::Living, true);
                let mark = Rect::new(130, 130, 80, 80);
                fake.patch = Some((mark, 40));
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 4);
                fake.targets[0].bounds = Rect::new(100, 100, 250, 520);
                fake.patch = None;
                run(&mut fake, &mut memory, 4);
                assert!(fake.notified.is_empty(), "{:?}", fake.notified);
                let back = Rect::new(130 + dx, 130 + dy, 80, 80);
                fake.patch = Some((back, 40));
                run(&mut fake, &mut memory, 3);
                assert_eq!(fake.notified, vec![Event::Matched], "back at +{dx},+{dy}");
            }
        }

        /// The founder's rig pass of 2026-12-10 (`I-511`): he moved the area
        /// off the picture he had taken and back onto it, and no card came.
        /// Each change of the area's bounds restarts its watcher, so the
        /// reading back on the picture was a first reading, which says
        /// nothing. Whether the snapshot showed is kept with it, so the return
        /// is a match. The bounds change here with no move noted, as when an
        /// area follows its window (a move or resize by the user is
        /// [`a_move_or_resize_of_the_area_counts_as_its_snapshot_gone`]), so
        /// a change that keeps the picture in view is no news.
        #[test]
        fn the_area_carried_off_its_snapshot_and_back_is_a_match() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            // Not the default similarity: a fresh watcher takes it from the
            // area, and what was kept must be judged against it.
            list[0].tuning.similarity_permille = 970;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.targets[0].bounds = Rect::new(700, 500, 300, 200);
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            fake.targets[0].bounds = bounds;
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
            // Carried a little, with no move noted, the picture still in it:
            // no news.
            fake.targets[0].bounds = Rect::new(104, 102, 300, 200);
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
        }

        /// Review of `#211`, round 1, finding 1: snapshots were kept only for
        /// the areas reading, so pausing one while another read dropped its
        /// snapshot, and it took whatever it showed when it read again. A
        /// paused area keeps it: its picture gone while paused and back
        /// after is a match.
        #[test]
        fn a_paused_area_keeps_its_snapshot() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds, Rect::new(900, 100, 300, 200)], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let mut fake = Fake::new(list);
            let mark = Rect::new(150, 130, 90, 60);
            fake.patch = Some((mark, 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            // Paused, while the other area goes on reading.
            let paused = fake.targets.remove(0);
            fake.resting = vec![paused.id];
            run(&mut fake, &mut memory, 4);
            fake.patch = None;
            fake.targets.insert(0, paused);
            fake.resting.clear();
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            fake.patch = Some((mark, 40));
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
        }

        /// The founder's answer of 2026-12-15 (`CQ-20261210-9239`): he dragged
        /// the area off his picture and straight back, no reading happened in
        /// between, and no card came. A move of the area counts as the
        /// snapshot gone, so finding it after the move notifies, though the
        /// area ends where it began. A resize counts too, whatever size it
        /// ends at (his answer of 2026-12-16, `CQ-20261215-859e`: *"Resize
        /// counts too"*); a press that never changes the area does not.
        #[test]
        fn a_move_or_resize_of_the_area_counts_as_its_snapshot_gone() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let id = list[0].id;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            // Dragged away and back: only the gesture and its note are seen.
            fake.gestures = std::iter::repeat_n(Some(id), 6).collect();
            fake.notes.moved_or_resized.insert(id);
            run(&mut fake, &mut memory, 3);
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
            // Dragged away and back wholly between two passes (review of
            // `#211`, round 3): no gesture is seen, only the note.
            fake.patch = None;
            run(&mut fake, &mut memory, 3);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched, Event::Matched]);
            fake.notes.moved_or_resized.insert(id);
            run(&mut fake, &mut memory, 4);
            assert_eq!(
                fake.notified,
                vec![Event::Matched, Event::Matched, Event::Matched]
            );
            fake.notified.clear();
            // Pressed and held without changing it: a gesture, and no note.
            // No news.
            fake.gestures = std::iter::repeat_n(Some(id), 6).collect();
            run(&mut fake, &mut memory, 3);
            run(&mut fake, &mut memory, 3);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            // Resized away and back to the same size: a gesture and its
            // note. The snapshot is found again, so a card.
            fake.gestures = std::iter::repeat_n(Some(id), 6).collect();
            fake.notes.moved_or_resized.insert(id);
            run(&mut fake, &mut memory, 3);
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
            fake.notified.clear();
            // Made larger by a resize, the picture still in it: a card.
            fake.gestures = std::iter::repeat_n(Some(id), 6).collect();
            fake.notes.moved_or_resized.insert(id);
            run(&mut fake, &mut memory, 3);
            fake.targets[0].bounds = Rect::new(100, 100, 400, 300);
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
        }

        /// Roadmap `1.77`, *Stored picture*: the snapshot the loop keeps is
        /// the one the panel is given, from the moment it is taken, with the
        /// panel told; and it goes when the area no longer looks for it.
        #[test]
        fn the_panel_is_given_the_snapshot_the_loop_keeps() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            // Its own id: the store is shared with the other tests.
            list[0].id = serde_json::from_str("9177001").unwrap_or_else(|_| unreachable!("an id"));
            let id = list[0].id;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            assert_eq!(crate::watch::stored_snapshot(id, 1), None);
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.changed, vec![id], "told once");
            // A new one asked for: the panel is not given the last one.
            assert_eq!(crate::watch::stored_snapshot(id, 2), None);
            let serial =
                crate::watch::stored_snapshot(id, 1).unwrap_or_else(|| unreachable!("stored"));
            let picture = crate::watch::stored_snapshot_picture(serial)
                .unwrap_or_else(|| unreachable!("a picture with pixels"));
            let kept = memory.snapshots[&id]
                .reference
                .picture()
                .unwrap_or_else(|| unreachable!("kept"));
            assert_eq!(picture.pixels(), kept.pixels());
            let reference = memory.snapshots[&id].reference.clone();
            // Another choice: the snapshot goes, and so does the panel's.
            fake.notes.rechosen.insert(id);
            fake.targets.clear();
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.changed, vec![id, id], "told that it went");
            assert_eq!(crate::watch::stored_snapshot(id, 1), None);
            assert!(crate::watch::stored_snapshot_picture(serial).is_none());
            // Taken again under the same number: another picture to ask for.
            crate::watch::keep_stored(id, 1, &reference);
            let again = crate::watch::stored_snapshot(id, 1);
            assert!(again.is_some_and(|again| again != serial), "{again:?}");
            // The panel is answered with the open area's only, not with
            // another area's that is kept too, nor once it is closed.
            let other: AreaId = serde_json::from_str("9177021").unwrap_or(id);
            crate::watch::keep_stored(other, 1, &reference);
            let others = crate::watch::stored_snapshot(other, 1).unwrap_or(serial);
            assert!(crate::watch::stored_snapshot_picture(others).is_some());
            let shown = |current, asked| crate::panel::png_shown(current, asked);
            let whole = crate::output::encode_png(&picture);
            assert!(whole.as_ref().is_ok_and(|png| !png.is_empty()));
            assert_eq!(shown(again, again.unwrap_or(serial)), whole);
            assert_eq!(shown(again, others), Ok(Vec::new()));
            assert_eq!(shown(None, others), Ok(Vec::new()));
            assert_eq!(shown(Some(serial), serial), Ok(Vec::new()));
            // And dropped as soon as the choice changes, before any pass.
            crate::watch::note_watch_chosen(id);
            assert_eq!(crate::watch::stored_snapshot(id, 1), None);
            // Also when a capture under way then finishes.
            crate::watch::keep_stored(id, 1, &reference);
            assert_eq!(crate::watch::stored_snapshot(id, 1), None);
        }

        /// A JPEG chosen as the snapshot turns *Allow small differences* on,
        /// also after the user turned it off; a PNG leaves it as it is, and
        /// nothing but the snapshot's number changes besides.
        #[test]
        fn a_chosen_jpeg_allows_small_differences() {
            use crate::watch::with_chosen_snapshot;
            let off = uptake_core::watch::Tuning {
                snapshot: 4,
                ignore_background: true,
                ..uptake_core::watch::Tuning::default()
            };
            assert!(!off.small_differences, "off as made");
            let png = with_chosen_snapshot(off, false);
            assert_eq!(png, uptake_core::watch::Tuning { snapshot: 5, ..off });
            let on = uptake_core::watch::Tuning {
                snapshot: 6,
                small_differences: true,
                ..off
            };
            assert_eq!(with_chosen_snapshot(png, true), on);
            // Then a PNG: still on.
            assert!(with_chosen_snapshot(on, false).small_differences);
        }

        /// The panel is told that the largest part of a snapshot could go
        /// unnoticed by the area's own settings, and of the snapshot it looks
        /// for only.
        #[test]
        fn a_snapshot_too_full_for_its_largest_part_is_told_of() {
            // Forty marks of 4 by 4 px, each on its own, on a plain page.
            let pixels = (0..80 * 50)
                .flat_map(|at| {
                    let mark = at % 80 % 10 < 4 && at / 80 % 10 < 4;
                    let grey = if mark { 40 } else { 200 };
                    [grey, grey, grey, 255]
                })
                .collect();
            let picture = uptake_core::bitmap::RgbaBitmap::from_pixels(
                uptake_core::geometry::Size::new(80, 50),
                pixels,
            )
            .unwrap_or_else(|| unreachable!("a picture"));
            let reference = uptake_core::watch::Reference::from_picture(&picture)
                .unwrap_or_else(|| unreachable!("a snapshot"));
            let id: AreaId =
                serde_json::from_str("9177041").unwrap_or_else(|_| unreachable!("an id"));
            let told = |snapshot, similarity_permille| {
                crate::watch::stored_snapshot_misses_its_largest_part(
                    id,
                    uptake_core::watch::Tuning {
                        snapshot,
                        similarity_permille,
                        ..uptake_core::watch::Tuning::default()
                    },
                )
            };
            assert!(!told(1, 950), "none stored");
            crate::watch::keep_stored(id, 1, &reference);
            assert!(told(1, 950), "one in forty can go");
            assert!(!told(1, 990), "a stricter setting sees it go");
            assert!(!told(2, 950), "a new one was asked for");
        }

        /// Roadmap `1.77`, *Choose an image...*: a picture from a file is what
        /// the area looks for from then on, in place of the snapshot it took,
        /// and is what the panel shows; also when the pass that hears of it
        /// read the area just before, when it was chosen during the capture
        /// that would have been the area's own snapshot, and when the area is
        /// paused. On the screen already then, it is reported once it has
        /// gone and come back.
        #[test]
        fn a_chosen_picture_is_the_areas_snapshot() {
            // What the fake screen shows: a square of one grey on another.
            let (page, mark) = (90_u8, 40_u8);
            let pixels = (0..60 * 40)
                .flat_map(|at| {
                    let (x, y) = (at % 60, at / 60);
                    let inside = (10..50).contains(&x) && (10..30).contains(&y);
                    let grey = if inside { mark } else { page };
                    [grey, grey, grey, 255]
                })
                .collect();
            let size = uptake_core::geometry::Size::new(60, 40);
            let picture = uptake_core::bitmap::RgbaBitmap::from_pixels(size, pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            let reference = uptake_core::watch::Reference::from_picture(&picture)
                .unwrap_or_else(|| unreachable!("the square stands out"));
            for (case, late) in [("9177011", false), ("9177012", true)] {
                let mut list = targets_for(&[Rect::new(100, 100, 300, 200)], Watch::Snapshot);
                list[0].tuning.snapshot = 1;
                list[0].id = serde_json::from_str(case).unwrap_or_else(|_| unreachable!("an id"));
                let id = list[0].id;
                let mut fake = Fake::new(list);
                fake.level = page;
                fake.patch = Some((Rect::new(200, 200, 20, 60), 200));
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 4);
                assert!(crate::watch::stored_snapshot(id, 1).is_some(), "its own");
                fake.notes.chosen.insert(id, (2, reference.clone()));
                if late {
                    // This pass still has the area as it was.
                    run(&mut fake, &mut memory, 1);
                }
                fake.targets[0].tuning.snapshot = 2;
                run(&mut fake, &mut memory, 3);
                let stored = crate::watch::stored_snapshot(id, 2)
                    .and_then(crate::watch::stored_snapshot_picture);
                assert_eq!(stored.as_ref(), Some(&picture), "late: {late}");
                assert!(fake.notified.is_empty(), "{:?}", fake.notified);
                // What it took itself is looked for no more; the picture is.
                fake.patch = Some((Rect::new(300, 220, 40, 20), mark));
                run(&mut fake, &mut memory, 3);
                assert_eq!(fake.notified.len(), 1, "late: {late}");
            }
            for (case, paused) in [("9177013", true), ("9177014", false)] {
                let mut list = targets_for(&[Rect::new(100, 100, 300, 200)], Watch::Snapshot);
                list[0].tuning.snapshot = 1;
                list[0].id = serde_json::from_str(case).unwrap_or_else(|_| unreachable!("an id"));
                let id = list[0].id;
                let mut fake = Fake::new(list);
                fake.level = page;
                fake.patch = Some((Rect::new(300, 220, 40, 20), mark));
                let mut memory = Memory::default();
                if paused {
                    run(&mut fake, &mut memory, 4);
                    let mut target = fake.targets.remove(0);
                    fake.resting = vec![id];
                    fake.notes.chosen.insert(id, (2, reference.clone()));
                    run(&mut fake, &mut memory, 1);
                    assert!(crate::watch::stored_snapshot(id, 2).is_some(), "at once");
                    target.tuning.snapshot = 2;
                    fake.targets.push(target);
                    fake.resting.clear();
                } else {
                    fake.chosen_in_capture = Some((id, (2, reference.clone())));
                    while fake.chosen_in_capture.is_some() {
                        run(&mut fake, &mut memory, 1);
                    }
                    assert_eq!(crate::watch::stored_snapshot(id, 1), None, "not its own");
                    assert!(fake.changed.is_empty(), "{:?}", fake.changed);
                    fake.targets[0].tuning.snapshot = 2;
                }
                run(&mut fake, &mut memory, 3);
                let stored = crate::watch::stored_snapshot(id, 2)
                    .and_then(crate::watch::stored_snapshot_picture);
                assert_eq!(stored.as_ref(), Some(&picture), "paused: {paused}");
                assert!(fake.notified.is_empty(), "already there: {paused}");
                fake.patch = None;
                run(&mut fake, &mut memory, 3);
                fake.patch = Some((Rect::new(300, 220, 40, 20), mark));
                run(&mut fake, &mut memory, 3);
                assert_eq!(fake.notified.len(), 1, "back: {paused}");
            }
        }

        /// Review of `#211`, round 3, finding 3: with every area paused the
        /// loop returned before it settled the kept snapshots, so a paused
        /// area switched to another choice and back to *Snapshot* was given
        /// its old snapshot. What it watches chosen again, the next reading is
        /// its snapshot.
        #[test]
        fn a_snapshot_area_chosen_again_while_paused_takes_a_new_snapshot() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let id = list[0].id;
            let mut fake = Fake::new(list);
            let mark = Rect::new(150, 130, 90, 60);
            fake.patch = Some((mark, 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            // Paused, the only area; another choice and back to Snapshot.
            let paused = fake.targets.remove(0);
            fake.resting = vec![id];
            fake.notes.rechosen.insert(id);
            run(&mut fake, &mut memory, 2);
            // It shows something else now, and reads again.
            fake.patch = None;
            fake.targets.push(paused);
            fake.resting.clear();
            run(&mut fake, &mut memory, 4);
            fake.patch = Some((mark, 40));
            run(&mut fake, &mut memory, 3);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
        }

        /// Review of `#211`, round 4: the same while the area reads. Switched
        /// away and back between two passes, its target is as it was, so its
        /// watcher kept the old snapshot.
        #[test]
        fn a_reading_snapshot_area_chosen_again_takes_a_new_snapshot() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let id = list[0].id;
            let mut fake = Fake::new(list);
            let mark = Rect::new(150, 130, 90, 60);
            fake.patch = Some((mark, 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.notes.rechosen.insert(id);
            fake.patch = None;
            run(&mut fake, &mut memory, 4);
            fake.patch = Some((mark, 40));
            run(&mut fake, &mut memory, 3);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
        }

        /// Roadmap `1.80`: a snapshot the user asked for is shown once, when it
        /// is taken. The one taken because the loop started (the app
        /// starting) is not, nor is reading on with the same snapshot.
        #[test]
        fn only_a_snapshot_asked_for_by_the_button_is_shown_as_taken() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let id = list[0].id;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            assert!(fake.taken.is_empty(), "{:?}", fake.taken);
            // *Take a new snapshot*: the next number.
            fake.targets[0].tuning.snapshot = 2;
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.taken, vec![id]);
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.taken, vec![id]);
        }

        /// Roadmap `1.81`: a taken snapshot always flashes its area, and shows
        /// its card only while the area's notifications are on, by the switch
        /// as it stands then. The same for a card of an event, and an area
        /// that is gone shows none.
        #[test]
        fn a_card_goes_by_the_areas_switch_and_the_flash_does_not() {
            use crate::watch::{Mutex, PoisonError, Tuning, show_taken, with_card};
            let bounds = Rect::new(0, 0, 100, 100);
            let mut store = AreaStore::new();
            let (Some(id), Some(gone)) = (
                store.create(AreaType::Watch, bounds),
                store.create(AreaType::Watch, bounds),
            ) else {
                panic!("two areas")
            };
            assert!(store.remove(gone).is_some());
            let store = Mutex::new(store);
            let shown = |id| {
                let (mut flashes, mut cards, mut events) = (0, 0, 0);
                show_taken(&store, id, || flashes += 1, |_| cards += 1);
                with_card(&store, id, |_| events += 1);
                (flashes, cards, events)
            };
            let switch = |on| {
                let tuning = Tuning {
                    notifications: on,
                    ..Tuning::default()
                };
                store
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .set_tuning(id, tuning)
            };
            assert_eq!(shown(id), (1, 1, 1));
            assert!(switch(false));
            assert_eq!(shown(id), (1, 0, 0));
            assert!(switch(true));
            assert_eq!(shown(id), (1, 1, 1));
            assert_eq!(shown(gone), (1, 0, 0));
        }

        /// Roadmap `1.80`: choosing *Notify when it looks like a snapshot*
        /// is asking for one too, also while the area is paused, where it
        /// is shown when the area reads again and takes it.
        #[test]
        fn a_snapshot_asked_for_by_choosing_it_is_shown_when_taken() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let id = list[0].id;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.notes.rechosen.insert(id);
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.taken, vec![id]);
            // Paused, then chosen again: nothing is taken until it reads.
            let paused = fake.targets.remove(0);
            fake.resting = vec![id];
            fake.notes.rechosen.insert(id);
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.taken, vec![id]);
            fake.targets.push(paused);
            fake.resting.clear();
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.taken, vec![id, id]);
        }

        /// Roadmap `1.80`: an area chosen away from snapshots takes none, so
        /// nothing is shown, and that request does not wait for a later
        /// snapshot.
        #[test]
        fn an_area_chosen_away_from_snapshots_shows_no_snapshot_taken() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Changes);
            let id = list[0].id;
            list[0].tuning.snapshot = 1;
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            fake.notes.rechosen.insert(id);
            run(&mut fake, &mut memory, 4);
            assert!(fake.taken.is_empty(), "{:?}", fake.taken);
            assert!(memory.asked.is_empty(), "{:?}", memory.asked);
        }

        /// The same through a resize: the area made larger keeps its snapshot
        /// (his decision, 2026-12-02), which is then found at another offset.
        #[test]
        fn a_snapshot_survives_the_area_being_made_larger() {
            let bounds = Rect::new(100, 100, 300, 200);
            let mut list = targets_for(&[bounds], Watch::Snapshot);
            list[0].tuning.snapshot = 1;
            let mut fake = Fake::new(list);
            fake.patch = Some((Rect::new(150, 130, 90, 60), 40));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.targets[0].bounds = Rect::new(100, 100, 600, 400);
            fake.patch = None;
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            fake.patch = Some((Rect::new(400, 300, 90, 60), 40));
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Matched]);
        }

        /// Review of `#160`, round 1 (`I-480`): with *Show UP-TAKE in screen
        /// recordings* on, a card over a watch area is in its reading. Its
        /// coming, changing and going is no change, so a card cannot raise the
        /// next card. Round 2: the same with the setting off, since a card
        /// placed before the setting was turned off can still be in the
        /// picture.
        #[test]
        fn a_card_over_a_watch_area_is_no_change_of_its_screen() {
            let card = Rect::new(300, 100, 200, 60);
            for in_captures in [true, false] {
                let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
                fake.state = (OverlayState::Living, in_captures);
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 2);
                for grey in [30, 120, 250] {
                    fake.card = Some((card, grey));
                    run(&mut fake, &mut memory, 2);
                }
                fake.card = None;
                run(&mut fake, &mut memory, 4);
                assert!(fake.notified.is_empty(), "{in_captures}: its own card");
                fake.level = 20;
                run(&mut fake, &mut memory, 1);
                assert_eq!(fake.notified, vec![Event::Changed], "{in_captures}");
            }
        }

        /// The founder's rig pass (2026-12-02): hovering a watch area raised
        /// its event. With *Show UP-TAKE in screen recordings* on, the close
        /// control the hover draws inside a large area is in the picture, so
        /// the pointer entering and leaving was a change of the screen. It is
        /// UP-TAKE's own drawing and no change; a real change still is one.
        #[test]
        fn hovering_a_watch_area_is_no_change_of_its_screen() {
            let bounds = Rect::new(100, 100, 600, 400);
            let close =
                uptake_core::interaction::close_control(bounds, &[Rect::new(0, 0, 1920, 1080)]);
            for in_captures in [true, false] {
                let mut fake = Fake::new(targets(&[bounds]));
                fake.state = (OverlayState::Living, in_captures);
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 2);
                // The pointer enters: the control appears. Then it leaves.
                // The control and its shadow, which reaches 4 px past it.
                fake.chrome = Some((
                    Rect::new(
                        close.origin.x - 4,
                        close.origin.y - 4,
                        close.size.width + 8,
                        close.size.height + 8,
                    ),
                    30,
                ));
                run(&mut fake, &mut memory, 4);
                fake.chrome = None;
                run(&mut fake, &mut memory, 4);
                assert!(fake.notified.is_empty(), "{in_captures}: hover chrome");
                fake.level = 20;
                run(&mut fake, &mut memory, 1);
                assert_eq!(fake.notified, vec![Event::Changed], "{in_captures}");
            }
        }

        /// Review of `#200`, round 2: an area below 50 px carries its chrome
        /// outside, but the close control is placed one pixel into it and its
        /// shadow reaches further, so hovering such an area was still a
        /// change of its screen.
        #[test]
        fn hovering_a_small_watch_area_is_no_change_of_its_screen() {
            let bounds = Rect::new(100, 100, 40, 30);
            let close = uptake_core::interaction::close_control(bounds, &super::MONITOR);
            assert!(
                Rect::new(
                    close.origin.x - 4,
                    close.origin.y - 4,
                    close.size.width + 8,
                    close.size.height + 8
                )
                .intersection(bounds)
                .is_some(),
                "vacuous unless the control's shadow reaches the area"
            );
            let mut fake = Fake::new(targets(&[bounds]));
            fake.state = (OverlayState::Living, true);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.chrome = Some((
                Rect::new(
                    close.origin.x - 4,
                    close.origin.y - 4,
                    close.size.width + 8,
                    close.size.height + 8,
                ),
                30,
            ));
            run(&mut fake, &mut memory, 4);
            fake.chrome = None;
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "hover chrome of a small area");
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// Grows `part` by `by` pixels on every side.
        fn grown(part: Rect, by: i32) -> Rect {
            Rect::new(
                part.origin.x - by,
                part.origin.y - by,
                part.size.width + 2 * by.unsigned_abs(),
                part.size.height + 2 * by.unsigned_abs(),
            )
        }

        /// Paints `chrome` into a quiet small area's readings for a while,
        /// then takes it away: whether that raised an event.
        fn hover_raises_an_event(bounds: Rect, chrome: Rect, scale: f64) -> bool {
            let mut fake = Fake::new(targets(&[bounds]));
            fake.state = (OverlayState::Living, true);
            fake.scale = scale;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.chrome = Some((chrome, 30));
            run(&mut fake, &mut memory, 4);
            fake.chrome = None;
            run(&mut fake, &mut memory, 4);
            !fake.notified.is_empty()
        }

        /// Review of `#200`, round 5, finding 1: the chrome's shadows are CSS
        /// pixels, so at 200 % they reach twice as far into the reading. The
        /// close control's and the grab bar's, each with its full reach at
        /// 200 %, raise no event; the same paint at 100 % does (it reaches past
        /// what 100 % leaves out), so the test can go red.
        #[test]
        fn hover_shadows_are_left_out_at_the_pages_scale() {
            let bounds = Rect::new(100, 100, 40, 30);
            let close = uptake_core::interaction::close_control(bounds, &super::MONITOR);
            assert!(
                !hover_raises_an_event(bounds, grown(close, 8), 2.0),
                "close"
            );
            assert!(
                hover_raises_an_event(bounds, grown(close, 8), 1.0),
                "control"
            );
            // The bar shows on hover over any area, and over a large one it
            // sits right on its edge.
            let large = Rect::new(100, 300, 600, 400);
            let Some(bar) = uptake_core::interaction::grab_bar(large, &super::MONITOR) else {
                panic!("an area has a grab bar");
            };
            assert!(!hover_raises_an_event(large, grown(bar, 8), 2.0), "bar");
            assert!(hover_raises_an_event(large, grown(bar, 8), 1.0), "control");
        }

        /// The independent review of `#209`, round 1: on a small colour area
        /// at 125 %, the hover pieces left out could cover every fingerprint
        /// cell while single pixels stayed, so the colour could never be
        /// seen. The guard keeps a whole cell, and the colour appearing is
        /// reported.
        #[test]
        fn a_small_colour_area_keeps_a_cell_to_see_its_colour() {
            let mut list = targets_for(&[Rect::new(100, 100, 32, 32)], Watch::Colour);
            list[0].tuning.colour = [20, 20, 20];
            let mut fake = Fake::new(list);
            fake.state = (OverlayState::Living, true);
            fake.scale = 1.25;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "not showing yet");
            fake.level = 20;
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared]);
        }

        /// Review of `#209`, round 2: the page's scale changing changes what
        /// a reading leaves out, which is not a change of the screen. A real
        /// change after it still is.
        #[test]
        fn a_change_of_the_pages_scale_is_no_change_of_the_screen() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            fake.state = (OverlayState::Living, true);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.scale = 2.0;
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "the scale alone");
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// The monitors changing moves a small area's close control (here
        /// from its left, off the old monitor's edge, to its right), which
        /// is no change of the screen either.
        #[test]
        fn a_change_of_the_monitors_is_no_change_of_the_screen() {
            let bounds = Rect::new(1876, 100, 40, 30);
            let narrow = [Rect::new(0, 0, 1920, 1080)];
            let wide = [Rect::new(0, 0, 2560, 1440)];
            assert_ne!(
                uptake_core::interaction::close_control(bounds, &narrow),
                uptake_core::interaction::close_control(bounds, &wide),
                "vacuous unless the control moves"
            );
            let mut fake = Fake::new(targets(&[bounds]));
            fake.state = (OverlayState::Living, true);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            fake.monitor = wide[0];
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "the monitors alone");
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// Review of `#209`, round 3: the monitors changing between the
        /// pass's first look and the area's own read ends the pass, so the
        /// next one starts again; the new chrome's place is not compared with
        /// the old baseline.
        #[test]
        fn a_change_of_the_monitors_inside_a_pass_is_no_change_of_the_screen() {
            let bounds = Rect::new(1876, 100, 40, 30);
            let mut fake = Fake::new(targets(&[bounds]));
            fake.state = (OverlayState::Living, true);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            // The next pass's first look sees the old monitor, its area's
            // read the new one.
            fake.monitor_later = Some((1, Rect::new(0, 0, 2560, 1440)));
            run(&mut fake, &mut memory, 4);
            assert!(fake.notified.is_empty(), "the monitors alone");
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// Review of `#160`, round 3: with the setting off (the default) the
        /// card is not in the picture, so what is under it is still read, and
        /// a change there is reported at once.
        #[test]
        fn with_up_take_out_of_captures_a_change_under_a_card_is_seen() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.card = Some((Rect::new(100, 100, 600, 400), 250));
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// The event-driven loop (2026-11-05): after a pass it waits for the
        /// next frame, at most [`IDLE`]; [`FRESH_WAIT`] while a watcher waits
        /// for its first frame; [`SETTLE_POLL`] while a change settles, since
        /// the calm sends no frames; [`LOOK`] while nothing can be read.
        #[test]
        fn each_pass_says_how_long_the_next_may_wait() {
            use super::super::{FRESH_WAIT, IDLE, LOOK, SETTLE_POLL};
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            assert_eq!(pass(&mut fake, &mut memory), Some(FRESH_WAIT), "new");
            fake.unready = 1;
            assert_eq!(
                pass(&mut fake, &mut memory),
                Some(FRESH_WAIT),
                "no frame yet"
            );
            assert_eq!(pass(&mut fake, &mut memory), Some(IDLE), "baseline, calm");
            fake.level = 20;
            assert_eq!(pass(&mut fake, &mut memory), Some(SETTLE_POLL), "changed");
            assert_eq!(fake.notified, vec![Event::Changed]);
            // The fake clock steps half a second a pass, longer than the
            // re-arm: the next pass ends the change.
            assert_eq!(pass(&mut fake, &mut memory), Some(IDLE), "settled");
            fake.seen = false;
            fake.still = false;
            fake.targets.clear();
            assert_eq!(pass(&mut fake, &mut memory), None, "nothing switched on");
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            fake.state = (OverlayState::Hidden, false);
            assert_eq!(
                pass(&mut fake, &mut Memory::default()),
                Some(LOOK),
                "hidden"
            );
        }

        /// A reading asks for the full picture exactly when UP-TAKE's own
        /// drawing is in captures, since it is painted out of the full-size
        /// picture first; otherwise the small one averaged down on the GPU
        /// will do (review of `#162`, round 1: no test held the routing).
        #[test]
        fn a_reading_asks_for_the_full_picture_only_when_drawing_is_left_out() {
            for in_captures in [false, true] {
                let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
                fake.state = (OverlayState::Living, in_captures);
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 3);
                assert!(!fake.whole.is_empty(), "read");
                assert!(
                    fake.whole.iter().all(|&whole| whole == in_captures),
                    "{in_captures}"
                );
            }
        }

        /// Review of `#162`, round 1: an area skipped by its gate (its mark not
        /// yet confirmed, say) is looked at again soon, not after the idle
        /// wait, or a change made meanwhile becomes its baseline.
        #[test]
        fn an_area_waiting_for_its_mark_is_looked_at_again_soon() {
            use super::super::FRESH_WAIT;
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            fake.seen = false;
            assert_eq!(pass(&mut fake, &mut Memory::default()), Some(FRESH_WAIT));
        }

        /// Review of `#162`, round 3: a failing read is logged once for its
        /// area and route, not again until that same read works; another
        /// area's success, or another route's, does not re-arm it.
        #[test]
        fn a_failing_read_is_logged_once_per_area_and_route() {
            use super::super::{Route, Troubles};
            let (a, b) = (Rect::new(0, 0, 10, 10), Rect::new(50, 0, 10, 10));
            let mut troubles = Troubles::default();
            assert!(troubles.failed(a, Route::Small), "first: logged");
            troubles.worked(a, Route::Region);
            troubles.worked(b, Route::Small);
            assert!(!troubles.failed(a, Route::Small), "not re-armed by others");
            assert!(troubles.failed(a, Route::Region), "another route: its own");
            troubles.worked(a, Route::Small);
            assert!(
                troubles.failed(a, Route::Small),
                "after it worked: logged again"
            );
            assert!(troubles.failed(b, Route::Unheld));
            assert!(!troubles.failed(b, Route::Unheld));
        }

        /// Review of `#162`, round 6: a route switch while a change settles
        /// still ends with *stopped changing*.
        #[test]
        fn a_route_switch_keeps_a_settling_change() {
            let mut fake = Fake::new(targets_for(
                &[Rect::new(100, 100, 600, 400)],
                Watch::Settles,
            ));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            fake.picture = Some(Size::new(38, 25));
            let passes = 4 * usize::try_from(Watch::Settles.settle_readings()).unwrap_or(0);
            run(&mut fake, &mut memory, passes);
            assert_eq!(fake.notified, vec![Event::Settled]);
        }

        /// Review of `#162`, round 5: a reading by another route gives a
        /// picture of another size, every cell different on a still screen;
        /// the watcher starts again from it instead of reporting a change.
        #[test]
        fn a_reading_by_another_route_is_no_change() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 3);
            fake.picture = Some(Size::new(38, 25));
            fake.level = 120;
            run(&mut fake, &mut memory, 3);
            fake.picture = None;
            fake.level = 200;
            run(&mut fake, &mut memory, 3);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed], "still watching");
        }

        /// The governor: a pass that took `t` is followed by a rest of 49 `t`,
        /// so the watcher spends at most 2 % of a core, and never less than a
        /// frame.
        #[test]
        fn the_watcher_rests_in_proportion_to_what_it_spent() {
            use super::super::{BUDGET, rest_after};
            let frame = uptake_capture::warm::WATCH_FRAME_INTERVAL;
            assert_eq!(rest_after(Duration::ZERO), frame);
            assert_eq!(rest_after(Duration::from_micros(100)), frame);
            let spent = Duration::from_millis(10);
            let rest = rest_after(spent);
            assert_eq!(rest, Duration::from_millis(490));
            let share = spent.as_secs_f64() / (spent + rest).as_secs_f64();
            assert!((share - BUDGET).abs() < 1e-9);
        }

        /// The working case: a baseline, then a change of the screen notifies.
        #[test]
        fn a_change_of_the_screen_notifies() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            assert!(fake.notified.is_empty(), "still screen");
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }

        /// Sessions are held for the areas being read, and let go as soon as
        /// nothing can be read: switched off, or the overlay hidden.
        #[test]
        fn sessions_are_held_only_while_reading() {
            let bounds = Rect::new(100, 100, 600, 400);
            let mut fake = Fake::new(targets(&[bounds]));
            let mut memory = Memory::default();
            let _ = pass(&mut fake, &mut memory);
            assert_eq!(fake.held, vec![bounds]);
            fake.state = (OverlayState::Hidden, false);
            let _ = pass(&mut fake, &mut memory);
            assert_eq!((fake.held.len(), fake.released), (0, 1), "hidden");
            fake.state = (OverlayState::Living, false);
            let _ = pass(&mut fake, &mut memory);
            fake.targets.clear();
            let _ = pass(&mut fake, &mut memory);
            assert_eq!((fake.held.len(), fake.released), (0, 2), "switched off");
        }

        /// Round 12: a watcher made in a pass does not read until the next,
        /// so its baseline is newer than whatever made it.
        #[test]
        fn a_new_watcher_reads_from_the_next_pass() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            let _ = pass(&mut fake, &mut memory);
            assert_eq!(fake.captured.len(), 0);
            let _ = pass(&mut fake, &mut memory);
            assert_eq!(fake.captured.len(), 1);
            fake.state = (OverlayState::Placement, false);
            let _ = pass(&mut fake, &mut memory);
            assert_eq!(fake.captured.len(), 1, "started again: waits a pass");
        }

        /// Runs the loop's own turns for `time` on a screen that never
        /// rests, resting as the loop does, and says how often each of the
        /// two areas was read.
        fn readings(fake: &mut Fake, time: Duration) -> [usize; 2] {
            let mut memory = Memory::default();
            let (began, asked) = (fake.ticks, fake.captured.len());
            while fake.ticks < began + time {
                let (rest, _) = crate::watch::turn(fake, &mut memory);
                fake.ticks += rest;
            }
            let read = &fake.captured[asked..];
            let of = |area: Rect| read.iter().filter(|&&at| at == area).count();
            [of(fake.targets[0].bounds), of(fake.targets[1].bounds)]
        }

        /// The founder's hands-on pass of 2026-12-25, *"missing cards"*: one
        /// area whose readings cost much no longer keeps the others from
        /// being read, and all of them together stay within the budget.
        #[test]
        fn an_expensive_area_does_not_hold_up_a_cheap_one() {
            let (dear, cheap) = (Rect::new(0, 0, 600, 400), Rect::new(700, 0, 90, 60));
            let mut fake = Fake::new(targets_for(&[dear, cheap], Watch::Changes));
            let (dear_cost, cheap_cost) = (Duration::from_millis(300), Duration::from_millis(1));
            fake.costs = vec![(dear, dear_cost), (cheap, cheap_cost)];
            let time = Duration::from_secs(600);
            let [dears, cheaps] = readings(&mut fake, time);
            // Together, before: once each 15 seconds, 40 times.
            assert!(cheaps > 400, "the cheap one was read {cheaps} times");
            assert!(dears >= 35, "the dear one was read {dears} times");
            let spent = dear_cost * dears as u32 + cheap_cost * cheaps as u32;
            let most = time.mul_f64(crate::watch::BUDGET) + dear_cost;
            assert!(spent <= most, "{spent:?} spent of {most:?}");
        }

        /// Areas that cost the same are read as often as when the whole loop
        /// rested for all of them.
        #[test]
        fn equal_areas_are_read_as_often_as_before() {
            let (one, two) = (Rect::new(0, 0, 90, 60), Rect::new(700, 0, 90, 60));
            let mut fake = Fake::new(targets_for(&[one, two], Watch::Changes));
            let cost = Duration::from_millis(5);
            fake.costs = vec![(one, cost), (two, cost)];
            let read = readings(&mut fake, Duration::from_secs(50));
            // A pass of 10 ms and its rest: half a second.
            assert!(
                read.iter().all(|times| (95..=101).contains(times)),
                "{read:?}"
            );
        }

        /// A change in an area that rests is read as soon as it may be, also
        /// when nothing rings again.
        #[test]
        fn an_area_that_rests_is_read_when_its_rest_ends() {
            let (dear, cheap) = (Rect::new(0, 0, 600, 400), Rect::new(700, 0, 90, 60));
            let mut fake = Fake::new(targets_for(&[dear, cheap], Watch::Changes));
            fake.costs = vec![(dear, Duration::from_millis(20))];
            let mut memory = Memory::default();
            let mut due = None;
            for _ in 0..4 {
                let (rest, timeout) = crate::watch::turn(&mut fake, &mut memory);
                fake.ticks += rest;
                let left = memory.paces.get(&fake.targets[0].id).map(|pace| pace.due);
                if let Some(at) = left.filter(|at| *at > fake.ticks) {
                    due = Some((at, timeout));
                }
            }
            let Some((at, Some(timeout))) = due else {
                panic!("the dear area never rested: {due:?}");
            };
            assert!(timeout < crate::watch::IDLE, "{timeout:?} until {at:?}");
        }

        /// Review of `#194`, round 8: renaming a colour watch area does not
        /// report its colour again; a real absence and return still does.
        #[test]
        fn renaming_a_colour_watch_area_does_not_report_its_colour_again() {
            let mut store = AreaStore::new();
            let bounds = Rect::new(100, 100, 600, 400);
            let Some(id) = store.create(AreaType::Watch, bounds) else {
                panic!("an area");
            };
            let target = |store: &AreaStore| {
                let mut target = store
                    .get(id)
                    .map(|area| crate::watch::target_of(store, area))
                    .unwrap_or_else(|| panic!("the area"));
                target.watch = Watch::Colour;
                target.tuning.colour = [20, 20, 20];
                target
            };
            let before = target(&store);
            assert!(store.set_name(id, "Build"));
            let renamed = target(&store);
            assert_ne!(before, renamed);
            let mut fake = Fake::new(vec![before]);
            fake.level = 20;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared], "at start");
            fake.targets = vec![renamed];
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared], "renamed");
            fake.level = 200;
            run(&mut fake, &mut memory, 4);
            fake.level = 20;
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared, Event::Appeared]);
        }

        /// Review of `#194`, round 7: a colour watcher let go for a reason that
        /// is not the screen (the overlay state changing, the page's word on
        /// its mark missing after a slider step) hands what it knew to the
        /// next, so a colour still showing does not notify again. A colour that
        /// really goes and comes back still does.
        #[test]
        fn a_colour_still_showing_is_not_reported_again_after_a_reset() {
            let mut list = targets_for(&[Rect::new(100, 100, 600, 400)], Watch::Colour);
            list[0].tuning.colour = [20, 20, 20];
            let mut fake = Fake::new(list);
            fake.level = 20;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared], "at start");
            // Placement and back.
            fake.state = (OverlayState::Placement, false);
            run(&mut fake, &mut memory, 4);
            fake.state = (OverlayState::Living, false);
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared], "a mode change");
            // A slider step, and the page's word missing for a pass.
            fake.targets[0].tuning.closeness_permille = 60;
            fake.seen = false;
            run(&mut fake, &mut memory, 2);
            fake.seen = true;
            run(&mut fake, &mut memory, 4);
            assert_eq!(
                fake.notified,
                vec![Event::Appeared],
                "unconfirmed after a slider step"
            );
            // Control: gone, then back.
            fake.level = 200;
            run(&mut fake, &mut memory, 4);
            fake.level = 20;
            run(&mut fake, &mut memory, 4);
            assert_eq!(fake.notified, vec![Event::Appeared, Event::Appeared]);
        }

        /// Round 14: an area that moved between two passes (a sticky area
        /// following its window, a move that ended) starts again: it waits a
        /// pass, then takes a new baseline, and its move is not a change.
        #[test]
        fn an_area_that_moved_starts_again() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            assert_eq!(fake.captured.len(), 1, "the baseline");
            fake.targets[0].bounds = Rect::new(300, 200, 600, 400);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.captured.len(), 1, "waits a pass after the move");
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified.len(), 0, "{:?}", fake.notified);
            // And it reads again: a watcher that never forgot the old place
            // would start again every pass and never read (round 15).
            assert!(fake.captured.len() > 1, "{:?}", fake.captured);
        }

        /// The page's word names the area at its bounds, in the state being
        /// read, and is fresh; otherwise the mark is not seen.
        #[test]
        fn the_pages_word_must_match_and_be_fresh() {
            let list = targets(&[Rect::new(100, 100, 600, 400), Rect::new(800, 100, 600, 400)]);
            let (one, other) = (list[0], list[1]);
            let at = Instant::now();
            let word = Confirmation {
                state: OverlayState::Living,
                marks: vec![(one.id.get(), one.bounds)],
                generation: 7,
                scale: 1.0,
                at,
            };
            assert!(seen_by(&word, one, OverlayState::Living, at, 7));
            assert!(
                !seen_by(&word, other, OverlayState::Living, at, 7),
                "not named"
            );
            assert!(
                !seen_by(&word, one, OverlayState::Placement, at, 7),
                "another state"
            );
            let moved = Target {
                bounds: Rect::new(110, 100, 600, 400),
                ..one
            };
            assert!(
                !seen_by(&word, moved, OverlayState::Living, at, 7),
                "other bounds"
            );
            let late = at + CONFIRMATION_LIFETIME + Duration::from_millis(1);
            assert!(
                !seen_by(&word, one, OverlayState::Living, late, 7),
                "too old"
            );
            assert!(seen_by(
                &word,
                one,
                OverlayState::Living,
                at + CONFIRMATION_LIFETIME,
                7
            ));
            // Round 21: a word measured before the latest redraw echoes an
            // older generation, however late it arrives.
            assert!(
                !seen_by(&word, one, OverlayState::Living, at, 8),
                "measured before the latest redraw"
            );
        }

        /// Rounds 20, 21, 24 and 25: every host message that can change what
        /// the page draws goes through `emit_redraw`, which moves the
        /// generation. The events are every `*_EVENT` constant in the crate
        /// but those named as not redrawing, each with its reason, so a new
        /// event is held here until someone says why it does not redraw. The
        /// scan reads every source file but this one, for every way of
        /// emitting, naming an event by its constant or by its text.
        #[test]
        fn every_message_that_redraws_the_page_moves_the_generation() {
            const NOT_REDRAWING: [(&str, &str); 6] = [
                (
                    "FREEZE_REVEAL_EVENT",
                    "only shows more; a mark it reveals is confirmed after",
                ),
                (
                    "ACTIVE_MONITOR_EVENT",
                    "moves the armed badge, drawn before every area",
                ),
                (
                    "CHANGED_EVENT",
                    "settings: area border and wash alpha, never the mark",
                ),
                ("DRAWN_EVENT", "the generation itself, sent by emit_redraw"),
                (
                    "NOTICE_EVENT",
                    "the notice card's own window (ADR-0054), not the overlay page",
                ),
                (
                    "PANEL_EVENT",
                    "the settings panel's own window (1.60), not the overlay page",
                ),
            ];
            const SENDS: [&str; 4] = [".emit(", "emit_to(", "emit_filter(", "Emitter::emit("];
            let floor = |text: &str, mut at: usize| {
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
            let Ok(listing) = std::fs::read_dir(&dir) else {
                panic!("{} is readable", dir.display())
            };
            let mut sources: Vec<(String, String)> = Vec::new();
            for path in listing.flatten().map(|entry| entry.path()) {
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let Ok(source) = std::fs::read_to_string(&path) else {
                    panic!("{} is readable", path.display())
                };
                sources.push((name, source));
            }
            assert!(
                sources.len() > 10,
                "read {} files; the scan has stopped seeing the crate",
                sources.len()
            );
            // Every `const NAME_EVENT: &str = "text";` in the crate.
            let mut declared: Vec<(String, String)> = Vec::new();
            for (_, source) in &sources {
                for line in source.lines() {
                    let line = line.trim_start().trim_start_matches("pub ");
                    let Some(rest) = line.strip_prefix("const ") else {
                        continue;
                    };
                    let Some((name, value)) = rest.split_once(": &str = ") else {
                        continue;
                    };
                    if name.ends_with("_EVENT") {
                        declared.push((name.to_owned(), value.trim_end_matches(';').to_owned()));
                    }
                }
            }
            for (exempt, _) in NOT_REDRAWING {
                assert!(
                    declared.iter().any(|(name, _)| name == exempt),
                    "{exempt} is exempt and no longer declared"
                );
            }
            let events: Vec<(String, String)> = declared
                .into_iter()
                .filter(|(name, _)| !NOT_REDRAWING.iter().any(|(exempt, _)| exempt == name))
                .collect();
            assert!(
                events.len() >= 11,
                "found {} redrawing events",
                events.len()
            );
            let mut through = 0;
            for (name, source) in sources.iter().filter(|(name, _)| name != "watch.rs") {
                for send in SENDS {
                    for (at, _) in source.match_indices(send) {
                        let end = floor(source, (at + 200).min(source.len()));
                        let after = &source[at..end];
                        assert!(
                            !events.iter().any(|(constant, text)| {
                                after.contains(constant.as_str()) || after.contains(text.as_str())
                            }),
                            "{name}: `{send}` at byte {at} sends a redrawing event past emit_redraw"
                        );
                    }
                }
                through += source.matches("crate::watch::emit_redraw(").count();
            }
            assert!(
                through >= 14,
                "found {through}; the scan has stopped seeing them"
            );
        }

        /// Round 23: a redraw's order is the page's only if every redraw runs
        /// on the main thread, where an emit reaches the page at once; one
        /// made elsewhere is queued and can arrive after a later one. No
        /// window here to run it on, so the source is held instead.
        #[test]
        fn a_redraw_runs_on_the_main_thread() {
            let source = include_str!("watch.rs");
            let Some(start) = source.find("pub fn emit_redraw<") else {
                panic!("emit_redraw is where it was");
            };
            let Some(length) = source[start..].find(
                "
}
",
            ) else {
                panic!("emit_redraw ends");
            };
            let body = &source[start..start + length];
            assert!(body.contains("app.run_on_main_thread(move ||"), "{body}");
            assert!(body.contains("in_order("), "{body}");
        }

        /// Serialises the tests that move the process-wide generation, so one
        /// cannot move it under another's assertions.
        static GENERATION_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

        /// Round 21: the generation moves before the event, so a word measured
        /// before it no longer counts, and is announced only after it, so the
        /// page cannot echo it before it has the change.
        #[test]
        fn the_generation_moves_before_the_event_and_is_told_after() {
            use super::super::{GENERATION, in_order};
            use std::sync::atomic::Ordering;
            let _serial = GENERATION_TESTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = GENERATION.load(Ordering::SeqCst);
            let mut steps = Vec::new();
            let during = in_order(
                || GENERATION.load(Ordering::SeqCst),
                |told| steps.push(told),
            );
            assert!(during > before, "moved before the event was sent");
            assert_eq!(steps, vec![during], "told after, the same number");
        }

        /// Round 22: redraws from several threads at once still reach the
        /// page as event, then its number, one redraw at a time, with numbers
        /// rising, and the last number the page hears is the host's.
        #[test]
        fn redraws_from_many_threads_reach_the_page_in_order() {
            use super::super::{GENERATION, in_order};
            use std::sync::atomic::Ordering;
            use std::sync::{Arc, Mutex};
            #[derive(Debug, PartialEq)]
            enum Sent {
                Event(u64),
                Drawn(u64),
            }
            let _serial = GENERATION_TESTS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let window = Arc::new(Mutex::new(Vec::new()));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let window = Arc::clone(&window);
                    std::thread::spawn(move || {
                        for _ in 0..500 {
                            in_order(
                                || {
                                    let now = GENERATION.load(Ordering::SeqCst);
                                    window
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .push(Sent::Event(now));
                                },
                                |told| {
                                    window
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .push(Sent::Drawn(told));
                                },
                            );
                        }
                    })
                })
                .collect();
            for thread in threads {
                assert!(thread.join().is_ok());
            }
            let sent = window
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut last = 0;
            for pair in sent.chunks(2) {
                let [Sent::Event(during), Sent::Drawn(told)] = pair else {
                    panic!("a redraw was split by another: {pair:?}");
                };
                assert_eq!(during, told, "the event and its number belong together");
                assert!(*told > last, "numbers reach the page rising");
                last = *told;
            }
            assert_eq!(
                last,
                GENERATION.load(Ordering::SeqCst),
                "the page ends on the host's"
            );
        }

        /// The page reads `generation` from the drawn event (`DrawnPayload` in
        /// `overlay-state.ts`), and nothing else in this module goes to it.
        #[test]
        fn the_drawn_payload_is_the_key_the_page_reads() {
            use crate::payload_keys::{assert_keys, assert_payload_coverage};
            assert_keys(
                "DrawnPayload",
                &super::super::DrawnPayload { generation: 3 },
                &["generation"],
            );
            assert_payload_coverage("watch.rs", include_str!("watch.rs"), &["DrawnPayload"], &[]);
        }

        /// An area whose mark the page has not confirmed is not read.
        #[test]
        fn an_area_whose_mark_is_not_seen_is_not_read() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            let _ = pass(&mut fake, &mut memory);
            fake.seen = false;
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.captured.len(), 0);
        }

        /// Nothing switched on: the loop sleeps until woken.
        #[test]
        fn nothing_switched_on_sleeps_until_woken() {
            let mut fake = Fake::new(Vec::new());
            assert_eq!(pass(&mut fake, &mut Memory::default()), None);
            assert!(fake.captured.is_empty());
        }

        /// Round 6: one area moving when the pass began, another pressed
        /// during it. The second is asked about fresh and not read.
        #[test]
        fn an_area_pressed_during_a_pass_is_not_read() {
            let list = targets(&[Rect::new(100, 100, 600, 400), Rect::new(800, 100, 600, 400)]);
            let (first, second) = (list[0].id, list[1].id);
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            // A first pass makes both watchers; a watcher does not read in the
            // pass that made it, so without it this test could not fail
            // (review of `#154`, round 13).
            let _ = pass(&mut fake, &mut memory);
            // At the start of the pass `first` is moving; before the first
            // area, still `first`; before the second, `second` is pressed.
            fake.gestures = VecDeque::from([Some(first), Some(first), Some(second)]);
            let _ = pass(&mut fake, &mut memory);
            assert!(fake.captured.is_empty(), "{:?}", fake.captured);
        }

        /// Round 4: the overlay hidden partway through a pass stops the
        /// readings after it.
        #[test]
        fn a_state_change_during_a_pass_stops_it() {
            let mut fake = Fake::new(targets(&[
                Rect::new(100, 100, 600, 400),
                Rect::new(800, 100, 600, 400),
            ]));
            let mut memory = Memory::default();
            let _ = pass(&mut fake, &mut memory);
            fake.state_after_capture = Some((OverlayState::Hidden, false));
            let _ = pass(&mut fake, &mut memory);
            assert_eq!(fake.captured.len(), 1);
        }

        /// An area the store no longer has watching is not read.
        #[test]
        fn an_area_no_longer_watching_is_not_read() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            let _ = pass(&mut fake, &mut memory);
            fake.still = false;
            let _ = pass(&mut fake, &mut memory);
            assert!(fake.captured.is_empty());
        }

        /// Round 9: flipping *Show UP-TAKE in screen recordings* changes what
        /// a reading leaves out, which is not a change of the screen.
        #[test]
        fn flipping_show_in_recordings_is_not_a_change() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.state = (OverlayState::Living, true);
            run(&mut fake, &mut memory, 5);
            assert!(fake.notified.is_empty(), "{:?}", fake.notified);
        }

        /// Round 3: an area whose mark corner is on no monitor is not read,
        /// though part of the area is on screen. The corner is the top left
        /// since 2026-11-10, so the area hangs off the desktop's left edge.
        #[test]
        fn an_area_whose_mark_is_off_screen_is_not_read() {
            let mut fake = Fake::new(targets(&[Rect::new(-300, 100, 600, 400)]));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            assert_eq!(fake.captured.len(), 0);
        }

        /// An area set to notify when the screen settles stays quiet when it
        /// starts changing, and speaks when it settles.
        #[test]
        fn an_area_notifies_only_the_moment_it_was_set_to() {
            let list = targets_for(&[Rect::new(100, 100, 600, 400)], Watch::Settles);
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified.len(), 0);
            // One reading more than the settle count, since a pass may land
            // on the reading that only starts the still run.
            let settle = usize::try_from(Watch::Settles.settle_readings()).unwrap_or(usize::MAX);
            run(&mut fake, &mut memory, settle + 1);
            assert_eq!(fake.notified, vec![Event::Settled]);
        }

        /// Roadmap `1.61`, the bar mode: an area over a bar says nothing while
        /// the bar fills and one thing when it is full. With *Show UP-TAKE in
        /// screen recordings* on, so the area's own border lies down both
        /// ends of the bar: painted black there, as the other choices compare
        /// it, the ends would never fill and the bar would never be full.
        ///
        /// Checked frame by frame, not only as the events of the whole run
        /// (review of `#170`, round 3): an event one frame early is a wrong
        /// event. ⚠️ **On an area drawn tightly over the bar with the setting
        /// on, the border covers the bar's last 4 pixels**, on screen as in
        /// the reading, so the bar is full when the last line UP-TAKE can
        /// see is filled: at 194 of 200 pixels here. The next test is the
        /// remedy the bar mode's doc gives, page around the bar. (Without
        /// the setting the bar is full at 198 of 200, as it said 200 until
        /// 2026-11-19, and 194 where it said 196: a last line half covered
        /// is as full as a bar ending in a border of its own colour can be
        /// told from.)
        #[test]
        fn a_bar_area_notifies_once_the_bar_is_full() {
            for (in_captures, full_at) in [(false, 198), (true, 194)] {
                let bounds = Rect::new(100, 100, 200, 40);
                let mut list = targets_for(&[bounds], Watch::Fills);
                list[0].tuning.marks = [50, 0, 0, 0];
                let mut fake = Fake::new(list);
                fake.state = (OverlayState::Living, in_captures);
                fake.level = 40;
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 2);
                for filled in [
                    40, 80, 110, 160, 192, 193, 194, 196, 197, 198, 199, 200, 200,
                ] {
                    let before = fake.notified.len();
                    fake.patch = Some((Rect::new(100, 100, filled, 40), 200));
                    run(&mut fake, &mut memory, 1);
                    // 50% is reported once the bar has held it for half a
                    // second ([`MARK_CALM`]): the pass after the one that
                    // reached it, at the fake's half-second clock.
                    let expected = match filled {
                        160 => vec![Event::Reached(50)],
                        _ if filled == full_at && before == 1 => vec![Event::Filled],
                        _ => Vec::new(),
                    };
                    assert_eq!(
                        fake.notified[before..],
                        expected[..],
                        "{in_captures}, {filled} pixels"
                    );
                }
            }
        }

        /// The maintainer's rig trace of `#178`, 2026-11-20, through the loop
        /// (review of `#178`, round 15): Win+Shift+S darkens the screen, the
        /// page stops confirming the area's mark for a pass, and a selection
        /// is dragged from the right past the bar's start. The bar is kept and
        /// held over the skip, so nothing is reported until the fill really
        /// reaches 50%. Drilled: with the hold branch switched off, every skip
        /// starts the area again, it learns the darkened screen as the bar,
        /// and this run reports neither 50% nor the full bar.
        #[test]
        fn a_bar_area_keeps_its_bar_over_a_skip_during_a_snip() {
            let bounds = Rect::new(100, 100, 216, 56);
            let mut list = targets_for(&[bounds], Watch::Fills);
            list[0].tuning.marks = [50, 0, 0, 0];
            let mut fake = Fake::new(list);
            fake.level = 40;
            fake.track = Some((Rect::new(108, 108, 200, 40), 120));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.patch = Some((Rect::new(108, 108, 40, 40), 200));
            run(&mut fake, &mut memory, 2);
            // The snip: the screen darkens and the mark goes unconfirmed for
            // a pass.
            fake.dim_left_of = Some(i32::MAX);
            fake.seen = false;
            run(&mut fake, &mut memory, 1);
            fake.seen = true;
            run(&mut fake, &mut memory, 2);
            // A selection dragged in from the right, past the bar's start.
            for edge in (100..=316).rev().step_by(8) {
                fake.dim_left_of = Some(edge);
                run(&mut fake, &mut memory, 2);
            }
            assert_eq!(fake.notified, Vec::<Event>::new(), "during the snip");
            // Esc, and the fill goes on.
            fake.dim_left_of = None;
            for filled in [40, 40, 80, 110, 160, 160, 200, 200] {
                fake.patch = Some((Rect::new(108, 108, filled, 40), 200));
                run(&mut fake, &mut memory, 1);
            }
            assert_eq!(fake.notified, vec![Event::Reached(50), Event::Filled]);
        }

        /// Review of `#179`, round 6, through the loop: a card already over
        /// part of a bar area when it starts reading (UP-TAKE in captures, so
        /// what lies under the card is unknown). The bar is not learned until
        /// the card goes, then read whole: 50% and full.
        #[test]
        fn a_bar_area_is_not_learned_under_a_card() {
            let bounds = Rect::new(100, 100, 216, 56);
            let mut list = targets_for(&[bounds], Watch::Fills);
            list[0].tuning.marks = [50, 0, 0, 0];
            list[0].tuning.direction = uptake_core::watch::Direction::LeftToRight;
            let mut fake = Fake::new(list);
            fake.state = (OverlayState::Living, true);
            fake.level = 40;
            fake.track = Some((Rect::new(108, 108, 200, 40), 120));
            fake.card = Some((Rect::new(200, 90, 140, 80), 90));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 3);
            fake.card = None;
            run(&mut fake, &mut memory, 2);
            for filled in [40, 80, 110, 160, 160, 196, 198, 199, 200, 200] {
                fake.patch = Some((Rect::new(108, 108, filled, 40), 200));
                run(&mut fake, &mut memory, 1);
            }
            assert_eq!(fake.notified, vec![Event::Reached(50), Event::Filled]);
        }

        /// Review of `#179`, round 7: a bar area whose page changed for good
        /// asks to be read when its relearn is due, not at the two-second idle
        /// look, so it is learned again at five seconds, not about six.
        #[test]
        fn a_bar_area_waiting_to_relearn_is_read_when_it_is_due() {
            use super::super::IDLE;
            let bounds = Rect::new(100, 100, 216, 56);
            let mut list = targets_for(&[bounds], Watch::Fills);
            list[0].tuning.marks = [50, 0, 0, 0];
            list[0].tuning.direction = uptake_core::watch::Direction::LeftToRight;
            let mut fake = Fake::new(list);
            fake.level = 40;
            fake.track = Some((Rect::new(108, 108, 200, 40), 120));
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            // The page changes for good, and holds still.
            fake.level = 80;
            let waits: Vec<_> = (0..12)
                .filter_map(|_| pass(&mut fake, &mut memory))
                .collect();
            assert!(
                waits
                    .iter()
                    .any(|wait| *wait < IDLE && *wait > Duration::ZERO),
                "asked to be read when the relearn is due: {waits:?}"
            );
        }

        /// The maintainer's rig pass of 2026-11-11: an area drawn with page
        /// around the bar. The border falls on the page, and the bar is full
        /// at its last line, to a pixel, whether or not UP-TAKE is in captures.
        #[test]
        fn a_bar_area_with_page_around_it_is_full_at_its_last_line() {
            for in_captures in [false, true] {
                let bounds = Rect::new(100, 100, 216, 56);
                let mut list = targets_for(&[bounds], Watch::Fills);
                list[0].tuning.marks = [50, 0, 0, 0];
                let mut fake = Fake::new(list);
                fake.state = (OverlayState::Living, in_captures);
                fake.level = 40;
                fake.track = Some((Rect::new(108, 108, 200, 40), 120));
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 2);
                for filled in [40, 80, 110, 160, 196, 197, 198, 199, 200, 200] {
                    let before = fake.notified.len();
                    fake.patch = Some((Rect::new(108, 108, filled, 40), 200));
                    run(&mut fake, &mut memory, 1);
                    let expected = match filled {
                        160 => vec![Event::Reached(50)],
                        198 if before == 1 => vec![Event::Filled],
                        _ => Vec::new(),
                    };
                    assert_eq!(
                        fake.notified[before..],
                        expected[..],
                        "{in_captures}, {filled} pixels"
                    );
                }
            }
        }

        /// A bar that has reached a percentage and not yet held it for half a
        /// second is waiting on readings, and a still screen sends no frames:
        /// the loop asks to be woken in [`SETTLE_POLL`], not [`IDLE`], and
        /// the card comes without another frame (2026-11-19).
        #[test]
        fn a_bar_waiting_out_a_percentage_is_read_without_a_frame() {
            use super::super::{IDLE, SETTLE_POLL};
            let bounds = Rect::new(100, 100, 200, 40);
            let mut list = targets_for(&[bounds], Watch::Fills);
            list[0].tuning.marks = [50, 0, 0, 0];
            list[0].tuning.direction = uptake_core::watch::Direction::LeftToRight;
            let mut fake = Fake::new(list);
            fake.level = 40;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.patch = Some((Rect::new(100, 100, 110, 40), 200));
            assert_eq!(
                pass(&mut fake, &mut memory),
                Some(SETTLE_POLL),
                "50% reached, held for half a second first"
            );
            assert!(fake.notified.is_empty());
            // No frame changed since: the same picture, the next reading.
            assert_eq!(pass(&mut fake, &mut memory), Some(IDLE));
            assert_eq!(fake.notified, vec![Event::Reached(50)]);
        }

        /// The card for each of the bar's moments: the full bar, and each
        /// percentage its own card, so 50% does not count up on 20%.
        #[test]
        fn each_bar_moment_is_its_own_card() {
            let (filled, words) = crate::watch::card_moment(Event::Filled);
            assert_eq!((filled.as_str(), words.as_str()), ("filled", "bar full"));
            let (twenty, words) = crate::watch::card_moment(Event::Reached(20));
            assert_eq!(
                (twenty.as_str(), words.as_str()),
                ("reached-20", "reached 20%")
            );
            let (fifty, _) = crate::watch::card_moment(Event::Reached(50));
            assert_ne!(twenty, fifty);
            assert_eq!(crate::watch::card_moment(Event::Changed).0, "changed");
        }

        /// Roadmap `1.74`: with the direction found by itself, a bar that
        /// jumps once to 55% and holds is taken after a second of leading
        /// ([`uptake_core::watch::Direction::Auto`]), and the loop keeps
        /// reading a still screen until it is, then the card comes.
        #[test]
        fn an_auto_bar_that_jumps_and_holds_is_read_without_a_frame() {
            use super::super::SETTLE_POLL;
            let bounds = Rect::new(100, 100, 200, 40);
            let mut list = targets_for(&[bounds], Watch::Fills);
            list[0].tuning.marks = [50, 0, 0, 0];
            let mut fake = Fake::new(list);
            fake.level = 40;
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.patch = Some((Rect::new(100, 100, 110, 40), 200));
            assert_eq!(pass(&mut fake, &mut memory), Some(SETTLE_POLL));
            for _ in 0..4 {
                let _ = pass(&mut fake, &mut memory);
            }
            assert_eq!(fake.notified, vec![Event::Reached(50)]);
        }

        /// The bar mode and its settings are kept as the store keeps the rest:
        /// they read back as themselves, and a tuning saved before them reads
        /// with their defaults: since roadmap `1.74` the direction found by
        /// itself.
        #[test]
        fn the_bar_mode_and_its_tuning_round_trip() {
            use uptake_core::watch::{Direction, MARKS, Tuning};
            let tuning = Tuning {
                direction: Direction::BottomToTop,
                marks: [20, 50, 0, 0],
                ..Tuning::default()
            };
            let json = serde_json::to_string(&(Watch::Fills, tuning)).unwrap_or_default();
            assert!(json.contains("\"fills\""), "{json}");
            assert!(json.contains("\"bottom_to_top\""), "{json}");
            let back: Result<(Watch, Tuning), _> = serde_json::from_str(&json);
            assert_eq!(back.ok(), Some((Watch::Fills, tuning)));
            let old: Result<Tuning, _> = serde_json::from_str(r#"{"notify":"each","calm_ms":200}"#);
            assert_eq!(
                old.ok().map(|tuning| (tuning.direction, tuning.marks)),
                Some((Direction::Auto, [0; MARKS]))
            );
            // Roadmap 1.61's colour mode: a tuning saved before it reads with
            // its defaults, and the mode and its fields cross whole.
            let old: Result<Tuning, _> = serde_json::from_str(r#"{"notify":"each"}"#);
            assert_eq!(
                old.ok().map(|tuning| (
                    tuning.colour,
                    tuning.closeness_permille,
                    tuning.colour_from_area
                )),
                Some((
                    uptake_core::watch::COLOUR_DEFAULT,
                    uptake_core::watch::CLOSENESS_PERMILLE_DEFAULT,
                    false
                ))
            );
            let colour = Tuning {
                colour: [12, 34, 56],
                closeness_permille: 250,
                colour_from_area: true,
                ..Tuning::default()
            };
            let snapshot = Tuning {
                similarity_permille: 800,
                snapshot: 3,
                ..Tuning::default()
            };
            let json = serde_json::to_string(&(Watch::Snapshot, snapshot)).unwrap_or_default();
            let back: Result<(Watch, Tuning), _> = serde_json::from_str(&json);
            assert_eq!(back.ok(), Some((Watch::Snapshot, snapshot)));
            let json = serde_json::to_string(&(Watch::Colour, colour)).unwrap_or_default();
            assert!(json.contains(r#""colour""#), "{json}");
            let back: Result<(Watch, Tuning), _> = serde_json::from_str(&json);
            assert_eq!(back.ok(), Some((Watch::Colour, colour)));
        }

        /// Roadmap `1.65`: an area with a sampling rate of one reading a
        /// second reads every other pass at the fake's half-second clock,
        /// and one set to no notifications reports a change to no card.
        #[test]
        fn an_areas_tuning_spaces_its_readings_and_silences_its_cards() {
            let mut list = targets(&[Rect::new(100, 100, 600, 400)]);
            list[0].tuning.sample_ms = 1_000;
            let mut fake = Fake::new(list.clone());
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 1); // fresh: no reading
            run(&mut fake, &mut memory, 10);
            assert_eq!(fake.captured.len(), 5, "one reading a second");

            list[0].tuning = uptake_core::watch::Tuning {
                notifications: false,
                ..uptake_core::watch::Tuning::default()
            };
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert!(fake.notified.is_empty(), "no card");
        }

        /// The maintainer's rig, 2026-11-10: *Notify when it stops changing*
        /// said nothing. A bar grows across a 600 by 400 area for five
        /// seconds and stops: one notification, that it settled.
        #[test]
        fn a_bar_that_fills_and_stops_says_it_settled() {
            let list = targets_for(&[Rect::new(100, 100, 600, 400)], Watch::Settles);
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            for step in 1..=10_u32 {
                fake.patch = Some((Rect::new(120, 280, 40 * step, 20), 20));
                run(&mut fake, &mut memory, 1);
            }
            assert!(fake.notified.is_empty(), "nothing while it moves");
            let settle = usize::try_from(Watch::Settles.settle_readings()).unwrap_or(usize::MAX);
            run(&mut fake, &mut memory, settle + 2);
            assert_eq!(fake.notified, vec![Event::Settled]);
        }

        /// The maintainer, 2026-11-10: *Notify when it stops changing* follows
        /// the area's own setting. With a calm of one second, a change that
        /// stops says so after two still readings at the fake's half-second
        /// clock, not after the six seconds it used to wait.
        #[test]
        fn stops_changing_waits_the_areas_own_calm() {
            let mut list = targets_for(&[Rect::new(100, 100, 600, 400)], Watch::Settles);
            list[0].tuning.settle_ms = 1_000;
            let mut fake = Fake::new(list);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert!(fake.notified.is_empty(), "nothing while it changes");
            run(&mut fake, &mut memory, 3);
            assert_eq!(fake.notified, vec![Event::Settled]);
        }

        /// Roadmap `1.61`: the host reads with the area's own tolerance. A
        /// 16 by 16 change on a 600 by 400 area (16 of its 15,000 4-pixel
        /// cells, about 0.1 % of it) is a change at *any change*, and none at
        /// one percent of the area.
        #[test]
        fn an_areas_tolerance_decides_how_much_change_counts() {
            let small_change = |share_permille: u16| {
                let mut list = targets(&[Rect::new(100, 100, 600, 400)]);
                list[0].tuning.share_permille = share_permille;
                let mut fake = Fake::new(list);
                let mut memory = Memory::default();
                run(&mut fake, &mut memory, 2);
                fake.patch = Some((Rect::new(300, 300, 16, 16), 20));
                run(&mut fake, &mut memory, 1);
                fake.notified
            };
            assert_eq!(small_change(0), vec![Event::Changed], "any change");
            assert!(small_change(10).is_empty(), "one percent of the area");
        }

        /// Round 10: an area hanging off the bottom of the desktop, with the
        /// overlay in captures, still sees a change.
        #[test]
        fn an_area_off_the_edge_still_notifies() {
            let mut fake = Fake::new(targets(&[Rect::new(100, 1040, 200, 100)]));
            fake.state = (OverlayState::Living, true);
            let mut memory = Memory::default();
            run(&mut fake, &mut memory, 2);
            fake.level = 20;
            run(&mut fake, &mut memory, 1);
            assert_eq!(fake.notified, vec![Event::Changed]);
        }
    }

    /// Nothing is left out while UP-TAKE is kept out of captures; with it in
    /// them, a small area keeps something to read: one whose inside the mark's
    /// corner would cover leaves the corner in.
    #[test]
    fn a_reading_always_keeps_something_to_compare() {
        let small = Rect::new(0, 0, 20, 16);
        assert!(
            left_out(small, small, false, &MONITOR, 1.0).is_empty(),
            "the default"
        );
        let parts = left_out(small, small, true, &MONITOR, 1.0);
        assert!(parts.len() >= 4, "the border, not the corner");
        let Some(mut bitmap) = uptake_core::bitmap::RgbaBitmap::from_pixels(
            uptake_core::geometry::Size::new(20, 16),
            [255_u8; 4].repeat(20 * 16),
        ) else {
            panic!("a 20 by 16 bitmap");
        };
        uptake_core::watch::leave_out(&mut bitmap, &parts);
        assert!(
            bitmap.pixels().chunks(4).any(|pixel| pixel[0] != 0),
            "something is left"
        );
        let large = Rect::new(0, 0, 600, 400);
        assert_eq!(
            left_out(large, large, true, &MONITOR, 1.0).len(),
            7,
            "and the close control and the grab bar"
        );
    }

    /// Round 10: an area hanging off the desktop is judged by the part that
    /// was captured, so it too keeps something to compare.
    #[test]
    fn an_area_off_the_edge_keeps_something_to_compare() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        for bounds in [
            Rect::new(100, 1040, 200, 100),
            Rect::new(-360, 100, 600, 10),
        ] {
            let Some(taken) = bounds.intersection(monitor) else {
                panic!("partly on screen");
            };
            let (width, height) = (taken.size.width, taken.size.height);
            let Some(mut bitmap) = uptake_core::bitmap::RgbaBitmap::from_pixels(
                uptake_core::geometry::Size::new(width, height),
                [255_u8; 4].repeat(usize::try_from(width * height).unwrap_or(0)),
            ) else {
                panic!("a bitmap");
            };
            uptake_core::watch::leave_out(
                &mut bitmap,
                &left_out(bounds, taken, true, &MONITOR, 1.0),
            );
            assert!(
                bitmap.pixels().chunks(4).any(|pixel| pixel[0] != 0),
                "{bounds:?} keeps something"
            );
        }
    }

    /// An area is read right before its capture only while the overlay state
    /// is the pass's, no move or resize is on it (at the start of the pass or
    /// now), it is still watching and its mark is on screen.
    #[test]
    fn each_capture_is_gated_on_every_condition() {
        let (a, b) = (1_u64, 2_u64);
        assert_eq!(gate(a, true, [None, None], true, true), Gate::Read);
        assert_eq!(gate(a, false, [None, None], true, true), Gate::Stop);
        assert_eq!(gate(a, true, [Some(a), None], true, true), Gate::Skip);
        // Round 6: another area was moving when the pass began, and this one
        // is pressed now.
        assert_eq!(gate(a, true, [Some(b), Some(a)], true, true), Gate::Skip);
        assert_eq!(gate(a, true, [Some(b), Some(b)], true, true), Gate::Read);
        assert_eq!(gate(a, true, [None, None], false, true), Gate::Skip);
        assert_eq!(gate(a, true, [None, None], true, false), Gate::Skip);
    }

    /// The mark is on screen only when its whole corner, the area's top left,
    /// is on one monitor: not past the desktop's right edge, not above its
    /// top, not across the gap where a shorter monitor ends.
    #[test]
    fn the_mark_must_be_wholly_on_one_monitor() {
        let left = Rect::new(0, 0, 1920, 1080);
        let right = Rect::new(1920, 0, 1280, 720);
        let monitors = [left, right];
        let inside = Rect::new(100, 100, 600, 400);
        assert_eq!(mark(inside), Rect::new(100, 100, MARK.0, MARK.1));
        // Rounds 15 and 16: small areas near a monitor's left edge, whose
        // mark (clipped to the area by the page) is on screen, do read.
        assert!(mark_on_screen(mark(Rect::new(0, 100, 40, 400)), &monitors));
        assert!(mark_on_screen(
            mark(Rect::new(20, 100, 200, 100)),
            &monitors
        ));
        assert!(mark_on_screen(
            mark(Rect::new(1930, 100, 200, 100)),
            &monitors
        ));
        assert!(mark_on_screen(mark(inside), &monitors));
        // Past the right edge of the rightmost monitor.
        assert!(!mark_on_screen(
            mark(Rect::new(3190, 100, 600, 400)),
            &monitors
        ));
        // Above the top of the desktop.
        assert!(!mark_on_screen(
            mark(Rect::new(100, -20, 600, 400)),
            &monitors
        ));
        // Below the shorter right monitor, beside the taller left one.
        assert!(!mark_on_screen(
            mark(Rect::new(2000, 900, 600, 100)),
            &monitors
        ));
        // Across the seam between two monitors: on neither wholly.
        assert!(!mark_on_screen(
            mark(Rect::new(1910, 100, 300, 300)),
            &monitors
        ));
        assert!(!mark_on_screen(mark(inside), &[]), "no monitors, no mark");
    }

    /// The thread sleeps without a timeout only while no watch area is
    /// switched on; a switched-on area it cannot read now is looked at again.
    #[test]
    fn it_sleeps_only_when_nothing_is_switched_on() {
        for readable in [false, true] {
            for showing in [false, true] {
                assert_eq!(next(false, readable, showing), Next::Sleep);
            }
        }
        assert_eq!(next(true, false, true), Next::Look, "a paused sticky area");
        assert_eq!(next(true, true, false), Next::Look, "the overlay hidden");
        assert_eq!(next(true, false, false), Next::Look);
        assert_eq!(next(true, true, true), Next::Read);
    }
    use uptake_core::geometry::Rect;

    /// The parts left out sit on the area's own edges and its top left
    /// corner, in the reading's pixels.
    #[test]
    fn own_drawing_is_the_border_and_the_marks_corner() {
        let bounds = Rect::new(100, 50, 600, 400);
        let parts = own_drawing(bounds, bounds);
        assert_eq!(parts[0], Rect::new(0, 0, 600, EDGE));
        assert_eq!(parts[1], Rect::new(0, 400 - 4, 600, EDGE));
        assert_eq!(parts[2], Rect::new(0, 0, EDGE, 400));
        assert_eq!(parts[3], Rect::new(600 - 4, 0, EDGE, 400));
        assert_eq!(parts[4], Rect::new(0, 0, MARK.0, MARK.1));
    }

    /// An area hanging off the desktop's left edge: the capture starts 30
    /// pixels into it, so every part moves left by 30.
    #[test]
    fn own_drawing_follows_a_clamped_capture() {
        let bounds = Rect::new(-30, 0, 300, 200);
        let taken = Rect::new(0, 0, 270, 200);
        let parts = own_drawing(bounds, taken);
        assert_eq!(parts[0], Rect::new(-30, 0, 300, EDGE));
        assert_eq!(parts[4], Rect::new(-30, 0, MARK.0, MARK.1));
    }

    /// An area smaller than the mark's corner leaves out what it has.
    #[test]
    fn a_small_area_leaves_out_no_more_than_itself() {
        let bounds = Rect::new(0, 0, 20, 16);
        assert_eq!(own_drawing(bounds, bounds)[4], Rect::new(0, 0, 20, 16));
    }
}

//! Watch areas: noticing that a region of the screen changed (roadmap `1.58`,
//! `ADR-0048`).
//!
//! A watch area reads its own region every few seconds and tells the user when
//! what it shows changes, when it stops changing, over a progress bar when
//! the bar is full, when a colour appears, or when it looks like a snapshot
//! it took again (roadmap `1.61`). This module is the part of that
//! which needs no screen: what the user asked the area to watch for
//! ([`Watch`]), a small summary of one reading ([`Fingerprint`]), and the rule
//! that turns a run of readings into the moments worth a notification
//! ([`Detector`], and its `Bar` for a progress bar). Taking the readings and
//! raising the notification are the host's (`src-tauri/src/watch.rs`).
//!
//! # `ADR-0048`'s four conditions
//!
//! An area may read its region repeatedly only if the user placed it, it is
//! visibly marked while it reads, reading is switched on per area, and what it
//! reads stays on the machine. Since `ADR-0053` making a watch area is what
//! switches it on, and pausing it (the area's `held` flag) stops it for a
//! while; this module only compares. Nothing here keeps a reading beyond the
//! comparison: a [`Fingerprint`] is the average brightness of each [`CELL`]
//! by [`CELL`] pixel square of the region, which is the region's greyscale
//! picture at a quarter of its size. That is a picture, not a summary, and
//! it is held in memory, compared and dropped like any other reading. **Only
//! an area set to [`Watch::Colour`] keeps each cell's average colour too**
//! (roadmap `1.61`): every other choice drops it as the reading is made
//! ([`Fingerprint::without_colour`]), so what they hold stays greyscale.
//! **An area set to [`Watch::Snapshot`] keeps more, and in colour**
//! (roadmap `1.61`; colour since the founder's choice of 2026-12-16, after
//! his rig pass, which replaces the greyscale of his decision of
//! 2026-12-01): its snapshot, the area's inside at full detail, or all of an
//! image file the user chose ([`Reference::from_picture`]), every
//! pixel's brightness and colour (roadmap `1.77`, the founder's decision of
//! 2026-12-17, which replaces the quarter-size picture of 2026-12-01), with
//! one brightness and one average colour for every [`CELL`] by [`CELL`]
//! square beside it, kept until a new one is taken; and, between two searches, the
//! last reading it searched with that reading's brightness and colour at
//! every pixel (`Pixels`), so an unchanged reading whose search finished is
//! not searched again, and a search that stopped at its cap goes on in the
//! reading it began with.
//! Both stay in memory only, and go with the area or its next snapshot.
//! (Until roadmap `1.61` it was at most 16 by 16 averages whatever the
//! region's size; [`CELL`] says why that changed.)
//!
//! # Why squares of averages
//!
//! Two readings of a still screen are not identical bytes: the compositor's
//! own rounding moves a few levels here and there. Comparing the average
//! brightness of small squares ignores that, and still sees an icon, a word,
//! a progress bar moving or a window appearing, each of which moves at least
//! one square by tens of levels. [`CELL_DELTA`] is the line between the two,
//! measured on a real screen. How MUCH of the region must change is the
//! area's own choice, its tolerance ([`Tuning::share_permille`]).

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bitmap::RgbaBitmap;

/// What a watch area tells the user about (roadmap `1.58`). Chosen per area
/// from its right-click menu.
///
/// Every area carries one, so a conversion to `Watch` has a field to set
/// rather than an optional to create; only a watch area's means anything, and
/// a conversion sets it back to the default whatever it was.
///
/// **There is no "off" here, since `ADR-0053`.** A watch area starts watching
/// the moment it is made, in [`Watch::Changes`], and the user stops it for a
/// while by pausing it, which is the area's `held` flag
/// (`crate::area::Area::held`) and keeps this choice for when it resumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    /// Notify when the region starts to change after being still: a new chat
    /// message, a window appearing, a queue moving. The default (`ADR-0053`
    /// decision 1, the founder's choice of 2026-11-03).
    #[default]
    Changes,
    /// Notify when the region stops changing after it had been changing: a
    /// download bar or a render reaching its end.
    Settles,
    /// Notify when a progress bar under the area is full (roadmap `1.61`,
    /// the maintainer's choice of 2026-11-10): the area is placed tightly
    /// over the bar, the first reading shows what its empty part looks like,
    /// and the area notifies once the fill reaches the far end, plus at each
    /// of the area's own percentages ([`Tuning::marks`]). Which end the bar
    /// fills from is [`Tuning::direction`]. See [`Bar`] for the rule.
    Fills,
    /// Notify when a colour appears in the region (roadmap `1.61`, the match
    /// rules of set-up pass 2, workspace `I-506`, approved 2026-12-01): the
    /// user picks a colour ([`Tuning::colour`]) and how close a cell's
    /// average must be to count ([`Tuning::closeness_permille`]), and the
    /// area notifies once when the share of matching cells reaches its
    /// tolerance ([`Tuning::share_permille`]). It re-arms only after a
    /// reading in which the colour is not there, so a colour that stays
    /// notifies once. See [`Detector`]'s colour rule.
    Colour,
    /// Notify when the snapshot appears anywhere inside the area (roadmap
    /// `1.61`, the founder's decisions of 2026-12-01 and 2026-12-02): the
    /// reference is the area's own reading inside a margin
    /// ([`snapshot_margin`]), at full detail since roadmap `1.77` (the
    /// founder's decision of 2026-12-17, which replaced the quarter-size
    /// picture and his *never a full screenshot* of 2026-12-01 for the
    /// snapshot's own region), taken from the first reading in
    /// which something stands out after the area
    /// is set to this choice or after the user asks for a new one
    /// ([`Tuning::snapshot`]), and it keeps its own size. Each reading is
    /// searched for the position where the reference fits best, at the same
    /// scale, so the area may be made larger after the snapshot and still
    /// only look for what it captured ([`Fingerprint::holds`]). The area
    /// notifies once when the share of cells within [`CELL_DELTA`] of the
    /// reference reaches [`Tuning::similarity_permille`] at some position,
    /// and again only after a reading where no position does. An area
    /// smaller than its reference cannot match; with *Ignore the background*
    /// ([`Tuning::ignore_background`]), one smaller than its mark. The reference is held in
    /// memory; keeping it in a saved layout is roadmap `1.37`'s.
    Snapshot,
}

impl Watch {
    /// How many still readings end a change for this choice: a short calm
    /// re-arms *changes*, a long one is needed to call something finished.
    #[must_use]
    pub const fn settle_readings(self) -> u32 {
        match self {
            Self::Changes | Self::Colour | Self::Snapshot => REARM_READINGS,
            Self::Settles | Self::Fills => SETTLE_READINGS,
        }
    }

    /// How long a calm ends a change for this choice before the area's own
    /// tuning is applied: [`REARM_TIME`] re-arms *changes*, and
    /// [`SETTLE_READINGS`] readings at [`READING_STEP`] (six seconds) call
    /// something finished. The host replaces the second with the area's
    /// [`Tuning::settle_ms`] before every reading ([`Detector::tune`]), so a
    /// running area waits as long as its panel says.
    #[must_use]
    pub fn settle_time(self) -> Duration {
        match self {
            Self::Changes | Self::Colour | Self::Snapshot => REARM_TIME,
            _ => READING_STEP * self.settle_readings(),
        }
    }

    /// Whether `event` is the one this choice asked to be told about.
    #[must_use]
    pub const fn notifies(self, event: Event) -> bool {
        matches!(
            (self, event),
            (Self::Changes, Event::Changed)
                | (Self::Settles, Event::Settled)
                | (Self::Fills, Event::Filled | Event::Reached(_))
                | (Self::Colour, Event::Appeared)
                | (Self::Snapshot, Event::Matched)
        )
    }
}

/// The time [`Detector::observe`] takes to pass between two readings, and so
/// the unit the settle counts are given in. The host reads when a frame
/// touches the area (the event-driven watch area, 2026-11-05), at no fixed
/// rate, and gives each reading its real time ([`Detector::observe_at`]), so
/// a calm is measured in time, whatever the rate.
pub const READING_STEP: Duration = Duration::from_millis(500);

mod detail;

use detail::{Progress, Search};

/// The side of one cell, in screen pixels: a reading is the average
/// brightness of each square this size (roadmap `1.61`, the maintainer's
/// choice of 2026-11-07, *fixed-size cells*). A larger region has more cells,
/// not larger ones, so a small change counts the same on any area.
///
/// **Why it changed.** Until `1.61` every region was a grid of at most 16 by
/// 16 cells. On a monitor-sized area that made each cell about 14,400
/// pixels, so one changed pixel moved its cell by about 0.02 levels, and at
/// the maintainer's rig (2026-11-07) a small change on a large area never
/// fired. At 4 pixels a cell is 16 pixels: an icon or a word moves at least
/// one cell by tens of levels on any area size.
///
/// **Why four, not eight** (review of `#168`, round 4). The tolerance slider
/// starts at *Any change*, his *"any pixel"*. At 8 pixels one pixel moved its
/// 64-pixel cell by at most 3 levels, under [`CELL_DELTA`], so no single
/// pixel ever counted. At 4 pixels one pixel moves its cell by its own change
/// divided by 16: **a single pixel counts when it changes by more than about
/// 100 levels of 255** (`CELL_DELTA * 16`), which a glyph, an icon edge or a
/// status light does. A fainter single pixel still does not, and that is the
/// floor *Any change* means. Four times as many cells as at 8 pixels: about
/// 130,000 for a 1080p area, compared on every reading.
///
/// A power of two, so the GPU's mip chain averages exactly one cell per
/// texel at level [`CELL_LEVEL`].
pub const CELL: u32 = 4;

/// The mip level whose texels are one [`CELL`] each: the level the GPU route
/// reads back.
pub const CELL_LEVEL: u32 = CELL.ilog2();

/// How far one cell's average brightness must move, in levels of 255, before
/// the region counts as changed.
///
/// **Six, measured on a real screen, 2026-11-03** (the maintainer's rig, a
/// 106 by 62 pixel watch area over two thin toolbar icons that appear and
/// disappear on a dark background). Showing or hiding the icons moved the
/// busiest cell by exactly 12 levels, and readings of the still screen
/// differed by 0. The first value, 12, was chosen on arithmetic and compared
/// with `>`, so that real change sat exactly on the line and was never
/// reported. Six is half of it.
///
/// ⚠️ **A blinking caret counts, on any area size, since `1.61`.** A cell is
/// 4 by 4 pixels, and a caret 2 by 16 pixels fills half of four cells,
/// moving each by tens of levels. Until then a caret was ignored on a large
/// area (its cell was about 60 by 40 pixels) and counted on a small one. The
/// answer is the area's tolerance ([`Tuning::share_permille`]): a share
/// larger than the caret's leaves it out.
pub const CELL_DELTA: u8 = 6;

/// How far a cell may move between two CONSECUTIVE readings and the region
/// still count as still, once it has started changing.
///
/// Much finer than [`CELL_DELTA`], and that difference is the point. A change
/// is found against the reading from before it started, so a slow one adds up
/// until it crosses [`CELL_DELTA`]; its end is found between neighbouring
/// readings, where a bar growing by a few pixels a reading moves a cell by a
/// few levels and must not read as stopped. Round 1 of the review of `#154`
/// measured the alternative: with one threshold for both, a bar growing 4 px a
/// reading was reported changed and finished sixteen times in one fill.
///
/// ⚠️ **A change slower than this reads as still.** A cell moving by two levels
/// or less per reading, which is under a pixel row of a dark bar on a 40-pixel
/// cell, settles while it moves. A known limit of this first value.
pub const STILL_DELTA: u8 = 2;

/// How many readings in a row must match before a region that was changing
/// counts as settled, for *Notify when it stops changing*, at
/// [`READING_STEP`]: six seconds of stillness ([`Watch::settle_time`]), long
/// enough that a progress bar pausing between chunks is not reported as
/// finished. The event-driven host measures it in time, at no fixed rate.
/// (Three readings at two seconds until 2026-11-03: the same six seconds.)
pub const SETTLE_READINGS: u32 = 12;

/// How many still readings re-arm *Notify when it changes* after a change, at
/// [`READING_STEP`] (one second): the count [`Detector::observe`] uses. The
/// event-driven host re-arms after [`REARM_TIME`] instead. Until 2026-11-03 this mode
/// waited the full [`SETTLE_READINGS`] too, so at the maintainer's rig a
/// second change within six seconds of the first was never reported. This
/// mode reports change, not completion, so a short calm is enough.
pub const REARM_READINGS: u32 = 2;

/// How long a calm re-arms *Notify when it changes* for the event-driven
/// host. The maintainer's rig, 2026-11-05: a region switched back and forth
/// faster than a second notified only once, and he asked for every change
/// (*"as responsive and realtime as possible"*). A sixth of a second is long
/// enough for a change's own redraw to finish, so one change is one
/// notification, and short enough for a hand toggling something to be seen
/// every time. The count above is the same rule at half-second readings.
pub const REARM_TIME: Duration = Duration::from_millis(150);

/// One reading: the average brightness of each [`CELL`]-pixel square of the
/// region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    columns: u32,
    rows: u32,
    cells: Vec<u8>,
    /// The average colour of each cell, red, green and blue, in the same
    /// order as `cells`: what [`Watch::Colour`] compares (roadmap `1.61`).
    /// Like `cells`, held in memory for the comparison and dropped with the
    /// reading.
    colours: Vec<[u8; 3]>,
    /// Cells that were under one of UP-TAKE's own windows when this was read
    /// (a notification card, the settings panel): what the screen shows there
    /// is unknown, so every comparison skips them (`I-480`, review of `#160`,
    /// round 1). Painting them out instead, as [`leave_out`] does for the
    /// area's own border, would itself read as a change when such a window
    /// comes or goes, since the black is not in every reading.
    hidden: Vec<bool>,
    /// How many of the region's pixels the last column and the last row of
    /// cells hold, across and down: [`CELL`] where the region's side is a
    /// multiple of it, less where it is not. A cell's weight in the
    /// tolerance is the pixels it holds (review of `#168`, round 2).
    edge: (u32, u32),
    /// Whether one of UP-TAKE's own windows (a notification card, the
    /// settings panel) lay over the region when this was read, as the host
    /// says ([`Self::under_own_window`]). The area's own border and mark are
    /// not windows. A bar is never learned from such a reading: it would keep
    /// the window's hole when the window goes (review of `#179`, round 6).
    windowed: bool,
    /// For [`Watch::Snapshot`] only: the reading's brightness at every pixel,
    /// so a snapshot is found at any pixel offset and not only where the
    /// cell grid lines up ([`Self::with_pixels`]). Held in memory for the
    /// search and dropped with the reading; never a picture that leaves the
    /// process.
    pixels: Option<std::sync::Arc<Pixels>>,
}

impl Fingerprint {
    /// This reading, marked as read with one of UP-TAKE's own windows over
    /// the region or not.
    #[must_use]
    pub const fn under_own_window(mut self, windowed: bool) -> Self {
        self.windowed = windowed;
        self
    }

    /// This reading with its pixels kept for [`Watch::Snapshot`]'s search,
    /// when `bitmap` is the region at full size (the GPU's averaged route
    /// has no pixels to keep, and the search then keeps to the cell grid).
    /// `hide` is in the bitmap's pixels, as for [`Self::of_region`].
    #[must_use]
    pub fn with_pixels(
        mut self,
        bitmap: &RgbaBitmap,
        region: crate::geometry::Size,
        hide: &[crate::geometry::Rect],
    ) -> Self {
        if bitmap.width() >= region.width && bitmap.height() >= region.height {
            self.pixels = Some(std::sync::Arc::new(Pixels::of(bitmap, hide)));
        }
        self
    }

    /// Summarises `bitmap`, a region read at full size. `None` for an empty
    /// bitmap, which has nothing to summarise.
    #[must_use]
    pub fn of(bitmap: &RgbaBitmap) -> Option<Self> {
        Self::of_hiding(bitmap, &[])
    }

    /// [`Self::of`], with every cell that any of `hide` touches marked
    /// unknown. `hide` is in the bitmap's own pixels, top left at `0, 0`;
    /// whatever falls outside the bitmap is ignored.
    #[must_use]
    pub fn of_hiding(bitmap: &RgbaBitmap, hide: &[crate::geometry::Rect]) -> Option<Self> {
        let region = crate::geometry::Size::new(bitmap.width(), bitmap.height());
        Self::of_region(bitmap, region, hide)
    }

    /// Summarises `bitmap`, a picture of a region `region` pixels in size,
    /// read at that size or smaller (the GPU route reads it averaged down to
    /// one texel per [`CELL`]). The cells are the region's: one per [`CELL`]
    /// pixels on each side, rounded up, and never more than the bitmap has
    /// pixels. `hide` is in the bitmap's own pixels, as for
    /// [`Self::of_hiding`].
    #[must_use]
    pub fn of_region(
        bitmap: &RgbaBitmap,
        region: crate::geometry::Size,
        hide: &[crate::geometry::Rect],
    ) -> Option<Self> {
        let mut fingerprint = Self::summarise(bitmap, region)?;
        let (width, height) = (bitmap.width(), bitmap.height());
        let whole = crate::geometry::Rect::new(0, 0, width, height);
        let (columns, rows) = (fingerprint.columns, fingerprint.rows);
        // The pixel-to-cell mapping in `summarise` ([`cell_on`]) is
        // monotonic, so a rectangle's cells are those of its first and last
        // pixel and all between.
        let column = |x: u32| cell_on(x, width, region.width, columns);
        let row = |y: u32| cell_on(y, height, region.height, rows);
        for part in hide {
            let Some(part) = part.intersection(whole) else {
                continue;
            };
            let (x0, y0) = (part.origin.x.max(0) as u32, part.origin.y.max(0) as u32);
            let (x1, y1) = (x0 + part.size.width - 1, y0 + part.size.height - 1);
            for r in row(y0)..=row(y1) {
                for c in column(x0)..=column(x1) {
                    if let Some(cell) = fingerprint.hidden.get_mut((r * columns + c) as usize) {
                        *cell = true;
                    }
                }
            }
        }
        Some(fingerprint)
    }

    /// Takes the value of every cell `self` did not know and `seen` shows,
    /// as if it had been read that way: what lay under a window that has gone
    /// is learned at its first sight, not reported as a change, and is watched
    /// from then on. Nothing for a grid of another size.
    fn learn(&mut self, seen: &Self) {
        if (self.columns, self.rows) != (seen.columns, seen.rows) {
            return;
        }
        for (at, ((hidden, cell), (&seen_hidden, &seen_cell))) in self
            .hidden
            .iter_mut()
            .zip(self.cells.iter_mut())
            .zip(seen.hidden.iter().zip(&seen.cells))
            .enumerate()
        {
            if *hidden && !seen_hidden {
                *hidden = false;
                *cell = seen_cell;
                if let (Some(colour), Some(&seen_colour)) =
                    (self.colours.get_mut(at), seen.colours.get(at))
                {
                    *colour = seen_colour;
                }
            }
        }
    }

    fn summarise(bitmap: &RgbaBitmap, region: crate::geometry::Size) -> Option<Self> {
        let (width, height) = (bitmap.width(), bitmap.height());
        if width == 0 || height == 0 {
            return None;
        }
        let columns = region.width.div_ceil(CELL).clamp(1, width);
        let rows = region.height.div_ceil(CELL).clamp(1, height);
        let mut sums = vec![0_u64; (columns * rows) as usize];
        let mut rgb = vec![[0_u64; 3]; (columns * rows) as usize];
        let mut counts = vec![0_u64; (columns * rows) as usize];
        let pixels = bitmap.pixels();
        for y in 0..height {
            let row = cell_on(y, height, region.height, rows);
            for x in 0..width {
                let column = cell_on(x, width, region.width, columns);
                let at = ((y * width + x) * 4) as usize;
                let Some(&[r, g, b, _]) = pixels.get(at..at + 4) else {
                    continue;
                };
                let cell = (row * columns + column) as usize;
                if let (Some(sum), Some(colour), Some(count)) =
                    (sums.get_mut(cell), rgb.get_mut(cell), counts.get_mut(cell))
                {
                    *sum += u64::from(luma(r, g, b));
                    colour[0] += u64::from(r);
                    colour[1] += u64::from(g);
                    colour[2] += u64::from(b);
                    *count += 1;
                }
            }
        }
        // The GPU route's last texel on a side needs no correction: its
        // padding repeats the region's own last column and row
        // (`average_box` in `uptake-capture`), so a one-pixel edge is the
        // whole texel, not a sixteenth of it. (Until round 10 of the review
        // of `#168` the padding was black and this scaled the texel back,
        // which cannot undo what the 8-bit texel already lost.)
        let cells = sums
            .iter()
            .zip(&counts)
            .map(|(&sum, &count)| u8::try_from(sum / count.max(1)).unwrap_or(u8::MAX))
            .collect();
        let colours = rgb
            .iter()
            .zip(&counts)
            .map(|(sum, &count)| {
                sum.map(|channel| u8::try_from(channel / count.max(1)).unwrap_or(u8::MAX))
            })
            .collect();
        let last = |region: u32, cells: u32| {
            region
                .saturating_sub((cells - 1).saturating_mul(CELL))
                .clamp(1, CELL)
        };
        Some(Self {
            columns,
            rows,
            cells,
            colours,
            hidden: vec![false; (columns * rows) as usize],
            edge: (last(region.width, columns), last(region.height, rows)),
            windowed: false,
            pixels: None,
        })
    }

    /// How far the cell that moved most between `self` and `other` moved, in
    /// levels of 255, among the cells both know. [`u8::MAX`] when the grids
    /// differ (the area was resized), which is as different as two readings
    /// get.
    #[must_use]
    pub fn moved(&self, other: &Self) -> u8 {
        if (self.columns, self.rows) != (other.columns, other.rows) {
            return u8::MAX;
        }
        self.cells
            .iter()
            .zip(&other.cells)
            .zip(self.hidden.iter().zip(&other.hidden))
            .filter(|(_, (a_hidden, b_hidden))| !**a_hidden && !**b_hidden)
            .map(|((&a, &b), _)| a.abs_diff(b))
            .max()
            .unwrap_or(0)
    }

    /// Whether `other` shows a different region: some cell moved by more than
    /// [`CELL_DELTA`], or the grid changed. The tolerance at its lowest,
    /// *any change*; [`Self::differs_by`] takes the area's own.
    #[must_use]
    pub fn differs(&self, other: &Self) -> bool {
        self.differs_by(other, CELL_DELTA, 0)
    }

    /// Whether enough of the region moved by more than `delta` levels
    /// between `self` and `other`: the cells that moved hold at least
    /// `share_permille` thousandths of the pixels in the cells both know,
    /// and at least one cell moved. Each cell weighs the pixels it holds, so
    /// a part-cell at the region's edge counts for its part (review of
    /// `#168`, round 2: counted as a whole cell, a 1 by 8 edge on a 9 by 8
    /// area passed *half the area*). A changed grid (the area was resized)
    /// always differs.
    #[must_use]
    pub fn differs_by(&self, other: &Self, delta: u8, share_permille: u16) -> bool {
        if (self.columns, self.rows, self.edge) != (other.columns, other.rows, other.edge) {
            return true;
        }
        let (mut known, mut moved) = (0_u64, 0_u64);
        for (at, ((&a, &b), (&a_hidden, &b_hidden))) in self
            .cells
            .iter()
            .zip(&other.cells)
            .zip(self.hidden.iter().zip(&other.hidden))
            .enumerate()
        {
            if a_hidden || b_hidden {
                continue;
            }
            let weight = self.weight(at);
            known += weight;
            if a.abs_diff(b) > delta {
                moved += weight;
            }
        }
        moved > 0 && moved * 1000 >= known * u64::from(share_permille.min(SHARE_PERMILLE_MAX))
    }

    /// How many of the region's pixels cell `at` holds.
    fn weight(&self, at: usize) -> u64 {
        let at = at as u32;
        let (column, row) = (at % self.columns, at / self.columns);
        let across = if column + 1 == self.columns {
            self.edge.0
        } else {
            CELL
        };
        let down = if row + 1 == self.rows {
            self.edge.1
        } else {
            CELL
        };
        u64::from(across) * u64::from(down)
    }

    /// This reading with its colour dropped, so only brightness is held: what
    /// every choice but [`Watch::Colour`] keeps (the module's privacy note).
    /// A reading without colour shows no colour ([`Self::shows_colour`]).
    #[must_use]
    pub fn without_colour(mut self) -> Self {
        self.colours = Vec::new();
        self
    }

    /// Whether `colour` is in this reading, for [`Watch::Colour`]: the cells
    /// whose average colour lies within `closeness_permille` thousandths of
    /// the largest possible distance from it (the straight-line distance in
    /// 8-bit red, green and blue, whose largest is black to white) hold at
    /// least `share_permille` thousandths of the pixels in the cells this
    /// reading knows, and at least one cell matches. Each cell weighs the
    /// pixels it holds, as in [`Self::differs_by`].
    #[must_use]
    pub fn shows_colour(
        &self,
        colour: [u8; 3],
        closeness_permille: u16,
        share_permille: u16,
    ) -> bool {
        // Squared, so no root: d² ≤ (c/1000)² × 3 × 255², times 1000².
        let closeness = u64::from(closeness_permille.min(CLOSENESS_PERMILLE.1));
        let limit = closeness * closeness * 3 * 255 * 255;
        let near = |cell: &[u8; 3]| {
            let distance: u64 = cell
                .iter()
                .zip(colour)
                .map(|(&a, b)| u64::from(a.abs_diff(b)).pow(2))
                .sum();
            distance * 1_000_000 <= limit
        };
        let share = u64::from(share_permille.min(SHARE_PERMILLE_MAX));
        let (mut known, mut matched) = (0_u64, 0_u64);
        for (at, (cell, &hidden)) in self.colours.iter().zip(&self.hidden).enumerate() {
            if hidden {
                continue;
            }
            let weight = self.weight(at);
            known += weight;
            if near(cell) {
                matched += weight;
            }
        }
        matched > 0 && matched * 1000 >= known * share
    }

    /// How much of the region looks as it did in `reference`, for
    /// [`Watch::Snapshot`]: the share, in thousandths of the pixels in the
    /// cells both know, of cells whose brightness is within [`CELL_DELTA`] of
    /// the reference's. `None` when the grids differ (the area was resized)
    /// or no cell is known to both.
    #[must_use]
    pub fn alike_permille(&self, reference: &Self) -> Option<u16> {
        if (self.columns, self.rows, self.edge)
            != (reference.columns, reference.rows, reference.edge)
        {
            return None;
        }
        let (mut known, mut alike) = (0_u64, 0_u64);
        for (at, ((&a, &b), (&a_hidden, &b_hidden))) in self
            .cells
            .iter()
            .zip(&reference.cells)
            .zip(self.hidden.iter().zip(&reference.hidden))
            .enumerate()
        {
            if a_hidden || b_hidden {
                continue;
            }
            let weight = self.weight(at);
            known += weight;
            if a.abs_diff(b) <= CELL_DELTA {
                alike += weight;
            }
        }
        (known > 0).then(|| u16::try_from(alike * 1000 / known).unwrap_or(1000))
    }

    /// Whether `other` shows the very same picture: the same grid, the same
    /// brightness in every cell and the same cells unknown.
    #[must_use]
    pub fn same_picture(&self, other: &Self) -> bool {
        (self.columns, self.rows, self.edge) == (other.columns, other.rows, other.edge)
            && self.cells == other.cells
            && self.hidden == other.hidden
    }

    /// [`Self::same_picture`], and the same pixels kept for
    /// [`Watch::Snapshot`]'s search: that search reads squares at every
    /// pixel offset, so two readings whose cells are alike can still differ
    /// in what it finds (review of `#211`, round 1).
    fn same_search(&self, other: &Self) -> bool {
        self.same_picture(other) && self.pixels == other.pixels
    }

    /// The cells of this reading as a reference to search for, most
    /// distinctive first (see [`Reference`]). A reading with every cell
    /// unknown gives a reference of nothing.
    #[must_use]
    pub fn as_reference(&self) -> Reference {
        if let Some(pixels) = &self.pixels {
            return pixels.reference();
        }
        let mut known: Vec<(u32, u32, u8, u64)> = Vec::new();
        for (at, (&level, &hidden)) in self.cells.iter().zip(&self.hidden).enumerate() {
            if hidden {
                continue;
            }
            let (column, row) = (at as u32 % self.columns, at as u32 / self.columns);
            known.push((column, row, level, self.weight(at)));
        }
        Reference::ordered(self.columns, self.rows, known)
    }

    /// Whether `reference` is somewhere in this reading (the founder,
    /// 2026-12-02: *"I want the area to notify once this reference/snapshot
    /// image appears anywhere inside the area"*), at the same scale, never
    /// resized. A reading smaller than the reference in either direction
    /// cannot hold it; with *Ignore the background* only the mark has to fit.
    ///
    /// A reading with its pixels and a reference taken from pixels are
    /// compared at full detail (roadmap `1.77`; `detail`'s module docs say
    /// how, and `snapshot_search_cost` what it costs: some 10 to 15 ms for
    /// a full-HD area, up to some 0.45 s on a page of look-alikes). Otherwise, as before `1.77`, cell by cell:
    /// the share of the reference's cells whose brightness is within
    /// [`CELL_DELTA`] of the reading's must reach `needed_permille`, cells
    /// unknown in the reading are left out of the share, as in
    /// [`Self::alike_permille`], and a position is given up the moment its
    /// misses are more than the share allows, the most distinctive cells
    /// tried first and the unmoved position before any other.
    #[must_use]
    pub fn holds(&self, reference: &Reference, needed_permille: u16) -> bool {
        self.search(reference, needed_permille, Progress::START) == Search::Found
    }

    /// [`Self::holds`], saying when a search at full detail stopped at its
    /// cap, and told how far an unfinished search of this same reading got
    /// (`from`; see `Detail::found_by_rule`).
    fn search(
        &self,
        reference: &Reference,
        needed_permille: u16,
        from: Progress,
    ) -> Search<Progress> {
        if let Some(pixels) = &self.pixels {
            return pixels.search(reference, needed_permille, from);
        }
        if self.holds_by_cells(reference, needed_permille) {
            Search::Found
        } else {
            Search::Absent
        }
    }

    /// [`Self::holds`] for a reading without its pixels, cell by cell.
    fn holds_by_cells(&self, reference: &Reference, needed_permille: u16) -> bool {
        if !reference.stands_out() || reference.columns > self.columns || reference.rows > self.rows
        {
            return false;
        }
        let needed = u64::from(needed_permille.min(1000));
        let allowed = reference.total * (1000 - needed);
        let (spare_columns, spare_rows) =
            (self.columns - reference.columns, self.rows - reference.rows);
        let try_at = |dx: u32, dy: u32| -> bool {
            let mut tally = Tally::default();
            for (at, &(column, row, level, weight)) in reference.cells.iter().enumerate() {
                let cell = ((row + dy) * self.columns + column + dx) as usize;
                if self.hidden[cell] {
                    continue;
                }
                let missed = self.cells[cell].abs_diff(level) > CELL_DELTA;
                if !tally.count(at < reference.marks, weight, missed, allowed) {
                    return false;
                }
            }
            tally.matches(needed)
        };
        if try_at(0, 0) {
            return true;
        }
        for dy in 0..=spare_rows {
            for dx in 0..=spare_columns {
                if (dx, dy) != (0, 0) && try_at(dx, dy) {
                    return true;
                }
            }
        }
        false
    }

    /// How many cells across and down.
    #[must_use]
    pub const fn grid(&self) -> (u32, u32) {
        (self.columns, self.rows)
    }
}

/// Where the square of the cell at `column, row` of a picture `width` by
/// `height` pixels starts: on the [`CELL`] grid, except that the last column
/// and row sit flush with the right and bottom edges.
fn square_start(column: u32, row: u32, (width, height): (u32, u32)) -> (u32, u32) {
    (
        (column * CELL).min(width.saturating_sub(CELL)),
        (row * CELL).min(height.saturating_sub(CELL)),
    )
}

/// One cell of a [`Reference`]: its column, row, brightness and weight.
type Cell = (u32, u32, u8, u64);

/// How far in from each edge of a reading its snapshot is taken, on a side
/// `side` pixels long: a sixth of the side, at least 2 and at most 12
/// pixels, and never so much that less than one [`CELL`] is left. An area
/// put back that far off in each direction still holds all of its snapshot
/// (the founder's choice of 2026-12-16, after his rig pass: an area the
/// size of its snapshot had to be put back to the pixel). What lies in the
/// margin is not compared.
fn snapshot_margin(side: u32) -> u32 {
    (side / 6).clamp(2, 12).min(side.saturating_sub(CELL) / 2)
}

/// How far one channel of a square's average colour, red, green or blue,
/// may move in a snapshot's comparison before the square counts as
/// different, in levels of 255. Four times [`CELL_DELTA`]: wide enough for
/// the colour noise of a screen, narrow enough that a green mark and a grey
/// one of the same brightness differ (the founder, 2026-12-16).
pub const COLOUR_DELTA: u8 = 4 * CELL_DELTA;

/// Whether two colours differ by more than [`COLOUR_DELTA`] in any channel.
fn colour_differs(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).any(|(&a, b)| a.abs_diff(b) > COLOUR_DELTA)
}

/// One position's comparison with a snapshot, cell by cell: the share that
/// looks as it did, over the whole snapshot and over the cells that stand
/// out on their own ([`Reference::marks`]). Both must reach the share asked
/// for, so a match is the mark found, not only the page around it.
#[derive(Debug, Default)]
struct Tally {
    known: u64,
    missed: u64,
    marked: u64,
    marks_missed: u64,
}

impl Tally {
    /// Counts one known cell; `false` once the misses are more than
    /// `allowed` (the whole snapshot's weight times the share that may miss,
    /// in thousandths), which no later cell can undo.
    fn count(&mut self, mark: bool, weight: u64, missed: bool, allowed: u64) -> bool {
        self.known += weight;
        if mark {
            self.marked += weight;
        }
        if missed {
            self.missed += weight;
            if mark {
                self.marks_missed += weight;
            }
        }
        self.missed * 1000 <= allowed
    }

    fn matches(&self, needed: u64) -> bool {
        self.marked > 0
            && (self.marked - self.marks_missed) * 1000 >= self.marked * needed
            && (self.known - self.missed) * 1000 >= self.known * needed
    }
}

/// A snapshot to search for ([`Fingerprint::holds`]): the quarter-size
/// picture a watch area already compares with, cell by cell, kept with its
/// own size, and for one taken from pixels each square's average colour
/// too (the founder, 2026-12-16), and the snapshot at full detail
/// ([`Self::detail`]), which is what is searched for since roadmap `1.77`
/// (the founder's decision of 2026-12-17, *"Every snapshot"*, which
/// replaced his *never a full screenshot* of 2026-12-01 for the snapshot's
/// own region). Its cells are in the order the search tries them, most
/// distinctive first, and carry their position, brightness and weight (the
/// pixels the cell holds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    columns: u32,
    rows: u32,
    cells: Vec<(u32, u32, u8, u64)>,
    total: u64,
    /// How many of `cells`, from the first, stand out from the picture's
    /// background ([`Reference::ordered_with`]): those must look as they did
    /// on their own, so a blank page is never taken for a mark on one (the
    /// founder's rig pass of 2026-12-16: a checkmark's snapshot matched an
    /// empty page). None standing out, and there is nothing to look for.
    marks: usize,
    /// Each cell's average colour, in the order of `cells`, for a reference
    /// taken from a reading's pixels: a green mark and a grey one of the same
    /// brightness are not alike (the founder, 2026-12-16). `None` for one
    /// taken from cells, which are greyscale.
    colours: Option<Vec<[u8; 3]>>,
    /// For a reference taken from a reading's pixels ([`Pixels::reference`]),
    /// its size in pixels: its last column and row of squares sit flush with
    /// its right and bottom edges, so no pixel of it is left out.
    pixels: Option<(u32, u32)>,
    /// Where it was taken in its reading, in pixels: the margin left around
    /// it ([`Pixels::reference`]), and the first place it is looked for.
    origin: (u32, u32),
    /// For a reference taken from a reading's pixels, the snapshot at full
    /// detail, which is what is searched for (roadmap `1.77`, the founder's
    /// decision of 2026-12-17: *"Every snapshot"*). The squares above stay
    /// for the rule that something must stand out ([`Self::stands_out`]) and
    /// for a reference taken from cells.
    detail: Option<std::sync::Arc<detail::Detail>>,
    /// *Ignore the background* ([`Tuning::ignore_background`]): only the
    /// mark is searched for and compared. Applies to a reference with
    /// [`Self::detail`]; one taken from cells is searched whole.
    only_mark: bool,
    /// *Allow small differences* ([`Tuning::small_differences`]): found also
    /// where its average is. Applies as [`Self::only_mark`] does.
    small_differences: bool,
}

impl Reference {
    /// A picture from a file as a snapshot (roadmap `1.77`), pixel for pixel
    /// (the founder's choice of 2026-12-17: one pixel of it is one pixel of
    /// the screen, never resized), all of it, no margin left out. With any
    /// pixel not wholly opaque, only the opaque ones are looked for, on any
    /// background ([`detail::Detail::cut_out`]). `None` when nothing in it
    /// stands out: it would be found on any blank page of its colour, as for
    /// a snapshot taken from the screen.
    #[must_use]
    pub fn from_picture(picture: &RgbaBitmap) -> Option<Self> {
        let size = (picture.width(), picture.height());
        let mut reference = Pixels::of(picture, &[]).reference_inside((0, 0), size);
        let alpha: Vec<u8> = picture
            .pixels()
            .iter()
            .skip(3)
            .step_by(4)
            .copied()
            .collect();
        if alpha.iter().any(|&alpha| alpha < u8::MAX) {
            let detail = std::sync::Arc::unwrap_or_clone(reference.detail.take()?);
            reference.detail = Some(std::sync::Arc::new(detail.cut_out(alpha)));
        }
        reference.stands_out().then_some(reference)
    }

    /// The snapshot as it is stored, for the panel to show (roadmap `1.77`,
    /// the founder's choice of 2026-12-17, *"Stored picture"*): every pixel's
    /// colour at full detail, a pixel one of UP-TAKE's windows hid when it
    /// was taken left transparent. `None` for a reference taken from cells
    /// alone, which holds no picture to show.
    #[must_use]
    pub fn picture(&self) -> Option<RgbaBitmap> {
        self.detail.as_ref().and_then(|detail| detail.picture())
    }

    /// Whether this snapshot would still count as there with the largest part
    /// of what stands out in it gone, by the area's own rule (`tuning`): the
    /// area is then too full for a small mark in it to be told by (the
    /// founder's hands-on pass of 2026-12-25, a small icon in a large area of
    /// text was found in none of five returns). `false` for a reference taken
    /// from cells, which has no pixels to ask.
    #[must_use]
    pub fn misses_its_largest_part(&self, tuning: Tuning) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            detail.holds_without_its_largest_part(
                tuning.similarity_permille,
                tuning.ignore_background,
                tuning.small_differences,
            )
        })
    }

    /// A reference of `known` cells (column, row, brightness, weight), put in
    /// the order the search tries them: the most distinctive first.
    fn ordered(columns: u32, rows: u32, known: Vec<(u32, u32, u8, u64)>) -> Self {
        Self::ordered_with(
            columns,
            rows,
            known.into_iter().map(|cell| (cell, None)).collect(),
        )
    }

    /// [`Self::ordered`], each cell with its average colour where the
    /// picture has one. The cells that stand out from the background come
    /// first, most distinctive first, and are counted in `marks`: a cell
    /// stands out when its brightness is more than [`CELL_DELTA`] from the
    /// level most of the picture has, or its colour more than
    /// [`COLOUR_DELTA`] from that level's average colour.
    fn ordered_with(columns: u32, rows: u32, mut known: Vec<(Cell, Option<[u8; 3]>)>) -> Self {
        // The level most of the picture has: a picture that is mostly one
        // flat colour is told from the rest by the cells that are not it.
        let mut levels = [0_u64; 256];
        for &((_, _, level, weight), _) in &known {
            levels[usize::from(level)] += weight;
        }
        let background = levels
            .iter()
            .enumerate()
            .max_by_key(|&(level, &weight)| (weight, std::cmp::Reverse(level)))
            .map_or(0, |(level, _)| level as u8);
        let (mut sum, mut count) = ([0_u64; 3], 0_u64);
        for &((_, _, level, _), colour) in &known {
            if let Some(colour) = colour.filter(|_| level == background) {
                for (total, channel) in sum.iter_mut().zip(colour) {
                    *total += u64::from(channel);
                }
                count += 1;
            }
        }
        let back = (count > 0).then(|| sum.map(|total| (total / count) as u8));
        let stands_out = |level: u8, colour: Option<[u8; 3]>| -> bool {
            level.abs_diff(background) > CELL_DELTA
                || matches!((colour, back), (Some(colour), Some(back)) if colour_differs(colour, back))
        };
        known.sort_by_key(|&((_, _, level, _), colour)| {
            (
                !stands_out(level, colour),
                std::cmp::Reverse(level.abs_diff(background)),
            )
        });
        let marks = known
            .iter()
            .take_while(|&&((_, _, level, _), colour)| stands_out(level, colour))
            .count();
        let total = known.iter().map(|&((_, _, _, weight), _)| weight).sum();
        let colours = known
            .first()
            .is_some_and(|&(_, colour)| colour.is_some())
            .then(|| {
                known
                    .iter()
                    .map(|&(_, colour)| colour.unwrap_or_default())
                    .collect()
            });
        Self {
            pixels: None,
            origin: (0, 0),
            detail: None,
            only_mark: false,
            small_differences: false,
            columns,
            rows,
            cells: known.into_iter().map(|(cell, _)| cell).collect(),
            total,
            marks,
            colours,
        }
    }

    /// Whether anything in it stands out from its background: a reference
    /// with nothing that does would be found on any blank page of its
    /// colour, so it is never kept as a snapshot.
    #[must_use]
    pub fn stands_out(&self) -> bool {
        // At full detail where the reference has it: a thin mark whose 4 by
        // 4 squares barely differ from the page still stands out pixel by
        // pixel (review of `#219`, finding 1).
        self.detail
            .as_ref()
            .map_or(self.marks > 0, |detail| detail.stands_out())
    }

    /// How many cells across and down the reference is.
    #[must_use]
    pub const fn grid(&self) -> (u32, u32) {
        (self.columns, self.rows)
    }

    /// Its size in pixels: what a reading must at least be to hold it.
    fn span(&self) -> (u32, u32) {
        self.pixels
            .unwrap_or((self.columns * CELL, self.rows * CELL))
    }

    /// Where the square of the cell at `column, row` starts, in pixels from
    /// the reference's top left: flush with the edge for the last column
    /// and row of a picture whose side is not a multiple of [`CELL`].
    fn square_at(&self, column: u32, row: u32) -> (u32, u32) {
        square_start(column, row, self.span())
    }
}

/// How many of a reference's cells the search compares at every position of
/// a row before it narrows the row to the positions still in the running
/// ([`Pixels::holds`]). At most 255: a block's counts are kept in bytes.
const NARROW_EVERY: usize = 32;
const _: () = assert!(NARROW_EVERY <= u8::MAX as usize);

/// A reading's brightness at every pixel, as two summed-area tables, so the
/// average of the [`CELL`]-pixel square at ANY pixel is four reads: a
/// snapshot is searched for at every pixel offset, not only at the cell
/// grid's (the founder's rig, 2026-12-02: a picture that came back moved by
/// a few pixels was never found). The sums wrap, which is exact for the
/// differences taken from them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pixels {
    width: u32,
    height: u32,
    /// `(width + 1) * (height + 1)` sums of brightness, row-major.
    bright: Vec<u32>,
    /// The same for pixels UP-TAKE's own windows lie over, when any do.
    hidden: Option<Vec<u32>>,
    /// Every pixel's colour, red, green and blue, row-major: what a square's
    /// colour is checked against once its brightness matches.
    colour: Vec<[u8; 3]>,
}

impl Pixels {
    fn of(bitmap: &RgbaBitmap, hide: &[crate::geometry::Rect]) -> Self {
        let (width, height) = (bitmap.width(), bitmap.height());
        let (w, h) = (width as usize, height as usize);
        let stride = w + 1;
        let mut bright = vec![0_u32; stride * (h + 1)];
        let mut colour = vec![[0_u8; 3]; w * h];
        let pixels = bitmap.pixels();
        for y in 0..h {
            let mut row = 0_u32;
            for x in 0..w {
                let at = (y * w + x) * 4;
                if let Some(&[r, g, b, _]) = pixels.get(at..at + 4) {
                    row = row.wrapping_add(u32::from(luma(r, g, b)));
                    colour[y * w + x] = [r, g, b];
                }
                bright[(y + 1) * stride + x + 1] = bright[y * stride + x + 1].wrapping_add(row);
            }
        }
        let whole = crate::geometry::Rect::new(0, 0, width, height);
        let parts: Vec<_> = hide
            .iter()
            .filter_map(|part| part.intersection(whole))
            .collect();
        let hidden = (!parts.is_empty()).then(|| {
            let mut mask = vec![false; w * h];
            for part in &parts {
                let (x0, y0) = (part.origin.x.max(0) as usize, part.origin.y.max(0) as usize);
                for y in y0..y0 + part.size.height as usize {
                    for x in x0..x0 + part.size.width as usize {
                        mask[y * w + x] = true;
                    }
                }
            }
            let mut sums = vec![0_u32; stride * (h + 1)];
            for y in 0..h {
                let mut row = 0_u32;
                for x in 0..w {
                    row = row.wrapping_add(u32::from(mask[y * w + x]));
                    sums[(y + 1) * stride + x + 1] = sums[y * stride + x + 1].wrapping_add(row);
                }
            }
            sums
        });
        Self {
            width,
            height,
            bright,
            hidden,
            colour,
        }
    }

    /// The average colour of the square at `x, y`.
    fn colour_at(&self, x: u32, y: u32) -> [u8; 3] {
        let w = self.width as usize;
        let mut sum = [0_u32; 3];
        for row in y as usize..(y + CELL) as usize {
            for pixel in &self.colour[row * w + x as usize..row * w + (x + CELL) as usize] {
                for (total, &channel) in sum.iter_mut().zip(pixel) {
                    *total += u32::from(channel);
                }
            }
        }
        sum.map(|total| (total / (CELL * CELL)) as u8)
    }

    /// Whether one of UP-TAKE's own windows lies over the pixel at `x, y`.
    fn hides_pixel(&self, x: u32, y: u32) -> bool {
        self.hidden.as_ref().is_some_and(|table| {
            let stride = self.width as usize + 1;
            let (x, y) = (x as usize, y as usize);
            table[(y + 1) * stride + x + 1]
                .wrapping_sub(table[y * stride + x + 1])
                .wrapping_sub(table[(y + 1) * stride + x])
                .wrapping_add(table[y * stride + x])
                != 0
        })
    }

    /// The sum over the [`CELL`] square whose top left is `x, y` in `table`.
    #[inline]
    fn square(&self, table: &[u32], x: u32, y: u32) -> u32 {
        let stride = self.width as usize + 1;
        let (x, y, c) = (x as usize, y as usize, CELL as usize);
        table[(y + c) * stride + x + c]
            .wrapping_sub(table[y * stride + x + c])
            .wrapping_sub(table[(y + c) * stride + x])
            .wrapping_add(table[y * stride + x])
    }

    /// The average brightness of the square at `x, y`.
    #[inline]
    fn level(&self, x: u32, y: u32) -> u8 {
        (self.square(&self.bright, x, y) / (CELL * CELL)) as u8
    }

    #[inline]
    fn is_hidden(&self, x: u32, y: u32) -> bool {
        self.hidden
            .as_ref()
            .is_some_and(|table| self.square(table, x, y) != 0)
    }

    /// This picture as a reference: [`CELL`] squares from the top left, the
    /// last column and row flush with the right and bottom edges where a side
    /// is not a multiple of [`CELL`] ([`square_start`]), so every pixel is in
    /// one; each weighs a whole square, and the squares under a window are
    /// left out.
    fn reference(&self) -> Reference {
        // Taken from inside the picture, [`snapshot_margin`] in from each
        // edge, so an area put back by hand a few pixels off still holds
        // all of it (the founder's rig pass of 2026-12-16: an area the size
        // of its snapshot had to be put back to the pixel).
        let (left, top) = (snapshot_margin(self.width), snapshot_margin(self.height));
        let size = (self.width - 2 * left, self.height - 2 * top);
        self.reference_inside((left, top), size)
    }

    /// The part of this picture `size` pixels large at `left, top` as a
    /// reference.
    fn reference_inside(&self, (left, top): (u32, u32), size: (u32, u32)) -> Reference {
        // Where a side is not a multiple of CELL, the last square sits flush
        // with the edge and shares a few pixels with the one before it, so
        // every pixel of the snapshot is compared (review of `#211`, round
        // 2: a 15 by 15 snapshot kept only its top-left 12 by 12 pixels).
        // Each square is a whole square of the picture, so each weighs the
        // same.
        let sides = |side: u32| if side < CELL { 0 } else { side.div_ceil(CELL) };
        let (columns, rows) = (sides(size.0), sides(size.1));
        let mut known = Vec::new();
        for row in 0..rows {
            for column in 0..columns {
                let (x, y) = square_start(column, row, size);
                let (x, y) = (left + x, top + y);
                if !self.is_hidden(x, y) {
                    known.push((
                        (column, row, self.level(x, y), u64::from(CELL * CELL)),
                        Some(self.colour_at(x, y)),
                    ));
                }
            }
        }
        let mut reference = Reference::ordered_with(columns, rows, known);
        reference.pixels = Some(size);
        reference.origin = (left, top);
        reference.detail = Some(std::sync::Arc::new(detail::Detail::of(
            self,
            (left, top),
            size,
        )));
        reference
    }

    /// [`Fingerprint::holds`] at every pixel offset. A square of `reference`
    /// at a pixel is compared with the reading's own square there, so a
    /// picture that came back shifted by any number of whole pixels reads
    /// exactly as it did.
    fn search(
        &self,
        reference: &Reference,
        needed_permille: u16,
        from: Progress,
    ) -> Search<Progress> {
        if !reference.stands_out() {
            return Search::Absent;
        }
        // A snapshot taken at full detail is searched for at full detail
        // (roadmap `1.77`), which checks for itself that it fits; the
        // squares below are the search for one taken from cells.
        if let Some(detail) = &reference.detail {
            return detail.search_with(
                self,
                reference.origin,
                needed_permille,
                (reference.only_mark, reference.small_differences),
                from,
            );
        }
        let (span_x, span_y) = reference.span();
        if span_x <= self.width
            && span_y <= self.height
            && self.holds_in_squares(reference, needed_permille)
        {
            Search::Found
        } else {
            Search::Absent
        }
    }

    /// [`Self::search`] for a reference taken from cells, square by square.
    fn holds_in_squares(&self, reference: &Reference, needed_permille: u16) -> bool {
        let (span_x, span_y) = reference.span();
        let needed = u64::from(needed_permille.min(1000));
        let allowed = reference.total * (1000 - needed);
        // The whole comparison at one position, colour included: a square
        // misses when its brightness is more than [`CELL_DELTA`] off, or
        // any of its colour's channels more than [`COLOUR_DELTA`].
        let try_at = |dx: u32, dy: u32| -> bool {
            let mut tally = Tally::default();
            for (at, &(column, row, level, weight)) in reference.cells.iter().enumerate() {
                let (x, y) = reference.square_at(column, row);
                let (x, y) = (dx + x, dy + y);
                if self.is_hidden(x, y) {
                    continue;
                }
                let missed = self.level(x, y).abs_diff(level) > CELL_DELTA
                    || reference
                        .colours
                        .as_ref()
                        .and_then(|colours| colours.get(at))
                        .is_some_and(|&colour| colour_differs(self.colour_at(x, y), colour));
                if !tally.count(at < reference.marks, weight, missed, allowed) {
                    return false;
                }
            }
            tally.matches(needed)
        };
        // Where it was taken first: an area that did not move finds it there
        // at once.
        let (ox, oy) = reference.origin;
        if ox + span_x <= self.width && oy + span_y <= self.height && try_at(ox, oy) {
            return true;
        }
        // Every pixel offset is some 500,000 positions in a 1080p area. Each
        // row of positions is compared together, one reference cell at a
        // time across the whole row, from a plane of every square's level
        // read once; and a position is given up only when its misses are
        // more than the share allows over the whole reference, so the search
        // never rejects a position the full comparison would accept (review
        // of `#211`, round 1: a sample of the cells, given up when the
        // sample alone missed too much, rejected a 99.5 % match at 95 %).
        // Every cell of a pixel reference weighs the same, a whole square, so
        // the share is counted in cells. A position with more misses than
        // `most` fails `try_at`'s comparison whatever its unknown cells,
        // since those only lower what may be missed.
        // The brightness alone narrows the positions, the cells that stand
        // out first and on their own; a position left is then compared
        // whole, colour included ([`Tally`], `try_at`).
        let cells = reference.cells.len() as u64;
        let most = cells * (1000 - needed) / 1000;
        let marks = reference.marks as u64;
        let most_marks = marks * (1000 - needed) / 1000;
        let (marked, rest) = reference.cells.split_at(reference.marks);
        let across = (self.width - CELL + 1) as usize;
        let down = (self.height - CELL + 1) as usize;
        let mut levels = vec![0_u8; across * down];
        for (at, level) in levels.iter_mut().enumerate() {
            *level = self.level((at % across) as u32, (at / across) as u32);
        }
        let hidden: Option<Vec<bool>> = self.hidden.is_some().then(|| {
            (0..across * down)
                .map(|at| self.is_hidden((at % across) as u32, (at / across) as u32))
                .collect()
        });
        let positions = (self.width - span_x + 1) as usize;
        let mut missed = vec![0_u32; positions];
        let mut unknown = vec![0_u32; positions];
        // A block's counts, at most [`NARROW_EVERY`] each, in bytes: sixteen
        // positions to an instruction where the totals' words take four.
        let mut block_missed = vec![0_u8; positions];
        let mut block_unknown = vec![0_u8; positions];
        let matches = |of: u64, missed: u32, unknown: u32| -> bool {
            let known = of - u64::from(unknown);
            known > 0 && (known - u64::from(missed)) * 1000 >= known * needed
        };
        // Each position's misses and unknowns among the marks alone, kept
        // when the rest begin.
        let mut marks_missed = vec![0_u32; positions];
        let mut marks_unknown = vec![0_u32; positions];
        for dy in 0..=(self.height - span_y) as usize {
            missed.fill(0);
            unknown.fill(0);
            // The positions of this row still in the running, `first..last`.
            let (mut first, mut last) = (0, positions);
            let mut kept = false;
            let blocks = marked
                .chunks(NARROW_EVERY)
                .map(|block| (true, block))
                .chain(rest.chunks(NARROW_EVERY).map(|block| (false, block)));
            for (of_marks, block) in blocks {
                if !of_marks && !kept {
                    marks_missed[first..last].copy_from_slice(&missed[first..last]);
                    marks_unknown[first..last].copy_from_slice(&unknown[first..last]);
                    kept = true;
                }
                let most = if of_marks { most_marks } else { most };
                let running = first..last;
                block_missed[running.clone()].fill(0);
                for &(column, row, level, _) in block {
                    let (x, y) = reference.square_at(column, row);
                    let start = (dy + y as usize) * across + x as usize;
                    let squares = &levels[start + first..start + last];
                    let counts = &mut block_missed[running.clone()];
                    if let Some(hidden) = &hidden {
                        let covered = &hidden[start + first..start + last];
                        for ((count, gone), (&square, &covered)) in counts
                            .iter_mut()
                            .zip(&mut block_unknown[running.clone()])
                            .zip(squares.iter().zip(covered))
                        {
                            *gone += u8::from(covered);
                            *count += u8::from(!covered && square.abs_diff(level) > CELL_DELTA);
                        }
                    } else {
                        for (count, &square) in counts.iter_mut().zip(squares) {
                            *count += u8::from(square.abs_diff(level) > CELL_DELTA);
                        }
                    }
                }
                for (total, &count) in missed[running.clone()]
                    .iter_mut()
                    .zip(&block_missed[running.clone()])
                {
                    *total += u32::from(count);
                }
                if hidden.is_some() {
                    for (total, count) in unknown[running.clone()]
                        .iter_mut()
                        .zip(&mut block_unknown[running])
                    {
                        *total += u32::from(std::mem::take(count));
                    }
                }
                while first < last && u64::from(missed[first]) > most {
                    first += 1;
                }
                while last > first && u64::from(missed[last - 1]) > most {
                    last -= 1;
                }
                if first == last {
                    break;
                }
            }
            if !kept {
                marks_missed[first..last].copy_from_slice(&missed[first..last]);
                marks_unknown[first..last].copy_from_slice(&unknown[first..last]);
            }
            if (first..last).any(|dx| {
                matches(marks, marks_missed[dx], marks_unknown[dx])
                    && matches(cells, missed[dx], unknown[dx])
                    && try_at(dx as u32, dy as u32)
            }) {
                return true;
            }
        }
        false
    }
}

impl detail::Picture for Pixels {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn luma_at(&self, x: u32, y: u32) -> u8 {
        detail::luma_of(self.colour[(y * self.width + x) as usize])
    }

    fn colour_of(&self, x: u32, y: u32) -> [u8; 3] {
        self.colour[(y * self.width + x) as usize]
    }

    fn hidden_at(&self, x: u32, y: u32) -> bool {
        self.hides_pixel(x, y)
    }

    fn colours(&self) -> &[[u8; 3]] {
        &self.colour
    }

    fn hides_any(&self) -> bool {
        self.hidden.is_some()
    }
}

/// Which cell along one side a bitmap pixel at `at` belongs to, for a
/// bitmap `side` pixels long of a region `region` pixels long with `cells`
/// cells. A full-size picture (`side >= region`) is cut into true [`CELL`]
/// pixel cells, so the last cell holds what is left (review of `#168`,
/// round 1: a proportional split made cells of uneven size); a picture
/// already one texel per cell (the GPU route) maps texel to cell.
fn cell_on(at: u32, side: u32, region: u32, cells: u32) -> u32 {
    let cell = if side >= region {
        at / CELL
    } else if side == cells {
        at
    } else {
        (u64::from(at) * u64::from(cells) / u64::from(side.max(1))) as u32
    };
    cell.min(cells.saturating_sub(1))
}

/// Paints `parts` of `bitmap` black, so they take no part in a comparison.
/// `parts` are in the bitmap's own pixels, top left at `0, 0`; whatever falls
/// outside the bitmap is ignored.
///
/// For UP-TAKE's own drawing inside a watch area. With *Show UP-TAKE in
/// screen recordings* on, the area's border and its *watching* mark are in
/// every reading, and hiding them while the reading is taken would make the
/// mark blink out exactly while the area reads, which `ADR-0048` names as the
/// case to revisit. So they are left in the picture and left out of the
/// comparison instead: the same black in every reading never differs.
pub fn leave_out(bitmap: &mut RgbaBitmap, parts: &[crate::geometry::Rect]) {
    let whole = crate::geometry::Rect::new(0, 0, bitmap.width(), bitmap.height());
    let width = bitmap.width();
    let pixels = bitmap.pixels_mut();
    for part in parts {
        let Some(part) = part.intersection(whole) else {
            continue;
        };
        let (x0, y0) = (part.origin.x.max(0) as u32, part.origin.y.max(0) as u32);
        for y in y0..y0 + part.size.height {
            let start = ((y * width + x0) * 4) as usize;
            let end = start + (part.size.width * 4) as usize;
            if let Some(row) = pixels.get_mut(start..end) {
                for pixel in row.chunks_exact_mut(4) {
                    pixel.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
}

/// Brightness of one pixel, Rec. 601 weights in integers.
const fn luma(r: u8, g: u8, b: u8) -> u8 {
    let weighted = 299 * r as u32 + 587 * g as u32 + 114 * b as u32;
    (weighted / 1000) as u8
}

/// Which of an area's events count for its notifications (roadmap `1.65`,
/// the maintainer's choice of 2026-11-07), *Event behaviour* in the panel.
/// Whether the area shows cards at all is [`Tuning::notifications`], so there
/// is no choice of none here (the founder, 2026-12-23, roadmap `1.81`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notify {
    /// One card per burst: the first event after [`Tuning::calm_ms`] without
    /// one.
    Once,
    /// A card, or a count on the card already shown, for every event.
    #[default]
    Each,
}

/// How a watch area reads and reports, set per area in its panel (roadmap
/// `1.65`, the maintainer's choices of 2026-11-07). Kept in milliseconds so
/// it crosses to the page as plain numbers; [`Self::clamped`] keeps each in
/// its range, whatever the page sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    /// Whether the area shows any notification card: the panel's
    /// *Notifications* switch. Off is none at all, *snapshot taken* included
    /// (the founder, 2026-12-23: *"None means absolutely none"*, roadmap
    /// `1.81`). The area still watches, and its events still count.
    pub notifications: bool,
    /// Which events become a card, while [`Self::notifications`] is on.
    pub notify: Notify,
    /// For [`Notify::Once`]: how long without an event ends a burst, so the
    /// next event notifies again. His wish: *"the option to set a custom
    /// calm (reset) duration"*.
    pub calm_ms: u32,
    /// The minimum gap after an event before the next may fire; `0` is no
    /// limit. An event inside the gap is dropped, not delayed.
    pub gap_ms: u32,
    /// The least time between two readings (the sampling rate); `0` is
    /// realtime, every frame that touches the area, up to about 30 a second.
    pub sample_ms: u32,
    /// The tolerance (roadmap `1.61`, the maintainer's choice of
    /// 2026-11-03): the share of the area, in thousandths, that must change
    /// before it counts. `0` is *any change* (one [`CELL`]), the default;
    /// [`SHARE_PERMILLE_MAX`] is the whole area. The same share decides when
    /// a change has ended: the region is still once fewer cells than that
    /// are still moving, so a caret blinking inside a larger tolerance
    /// neither starts a change nor keeps one from settling.
    pub share_permille: u16,
    /// For [`Watch::Settles`]: how long the region must hold still before it
    /// counts as stopped (the maintainer, 2026-11-10: *"it should behave
    /// based on the settings that are set"*). Until then a fixed six seconds
    /// nobody could see or change, and at his rig it never seemed to fire.
    pub settle_ms: u32,
    /// For [`Watch::Fills`]: which end the bar fills from.
    pub direction: Direction,
    /// For [`Watch::Fills`]: the percentages at which the area notifies on
    /// the way, besides the full bar (the maintainer, 2026-11-10: *"the user
    /// may also set percentages where he wants to get additional
    /// notifications, at 20% or 50% for example"*). `0` is an unused slot;
    /// each other value is 1 to 99. At most [`MARKS`].
    pub marks: [u8; MARKS],
    /// For [`Watch::Colour`]: the colour to look for, red, green and blue.
    pub colour: [u8; 3],
    /// For [`Watch::Colour`]: how close a cell's average colour must be to
    /// [`Self::colour`] to count, in thousandths of the largest possible
    /// distance (black to white), [`CLOSENESS_PERMILLE`]'s range.
    pub closeness_permille: u16,
    /// For [`Watch::Snapshot`]: how much of the snapshot must look as it did,
    /// in thousandths, [`SIMILARITY_PERMILLE`]'s range: of the snapshot's own
    /// pixels (with *Ignore the background* on, of the mark's), which is the
    /// area's inside as taken, though not the whole area once that has grown.
    pub similarity_permille: u16,
    /// For [`Watch::Snapshot`]: which snapshot this is. The page counts it up
    /// to ask for a new one, which is taken from the next reading; the
    /// number means nothing else.
    pub snapshot: u32,
    /// For [`Watch::Colour`]: whether [`Self::colour`] was taken with the
    /// panel's *Area's main colour* button (the founder, 2026-12-02: *"Notify
    /// at start too, unless the get closest (average) color below area mode
    /// is selected, with it enabled it only notifies after it appears
    /// again"*). Set by that button, cleared whenever the colour is set by
    /// the colour box or *Pick from screen*. It decides the start rule: see
    /// [`ColourWatch`]. Saved layouts from before it read as `false`.
    pub colour_from_area: bool,
    /// For [`Watch::Snapshot`]: *Ignore the background* (roadmap `1.77`, the
    /// founder's choice of 2026-12-17, a switch per area). On, only the
    /// snapshot's mark, the pixels that stand out from its background, must
    /// look as they did, so the mark is found on any background; off, the
    /// mark and the page around it must both match. Off by default, so a
    /// snapshot behaves as before; saved layouts from before it read as
    /// `false`.
    pub ignore_background: bool,
    /// For [`Watch::Snapshot`]: the snapshot is also there where the average
    /// of each pixel and its neighbours is as alike as
    /// [`Self::similarity_permille`] asks, which compression and noise hardly
    /// change (roadmap `1.77`, chosen 2026-12-25). `false` as made; the host
    /// sets it when a JPEG is chosen as the snapshot, and the user may turn it
    /// off again.
    pub small_differences: bool,
}

/// Which end a progress bar fills from, for [`Watch::Fills`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Found by itself (roadmap `1.74`, the founder's wish of 2026-11-20):
    /// the default. A wider area reads a bar that fills sideways, a taller
    /// one a bar that fills up or down, and a square one tries all four ends;
    /// of the ends tried, the one the fill grows from first is taken
    /// ([`Bar`]'s `rivals`).
    #[default]
    Auto,
    /// From the left edge to the right: most bars.
    LeftToRight,
    /// From the right edge to the left.
    RightToLeft,
    /// From the top edge down.
    TopToBottom,
    /// From the bottom edge up.
    BottomToTop,
}

/// How many percentages an area may notify at on the way to a full bar
/// ([`Tuning::marks`]). Four covers his examples (*"at 20% or 50%"*) with
/// room to spare, and keeps [`Tuning`] a plain value.
pub const MARKS: usize = 4;

/// The highest percentage a mark may name: 100 is the full bar itself, which
/// always notifies.
pub const MARK_MAX: u8 = 99;

impl Default for Tuning {
    fn default() -> Self {
        Self {
            notifications: true,
            notify: Notify::Each,
            calm_ms: 200,
            gap_ms: 0,
            sample_ms: 0,
            share_permille: 0,
            settle_ms: 1_000,
            direction: Direction::Auto,
            marks: [0; MARKS],
            colour: COLOUR_DEFAULT,
            closeness_permille: CLOSENESS_PERMILLE_DEFAULT,
            similarity_permille: SIMILARITY_PERMILLE_DEFAULT,
            snapshot: 0,
            colour_from_area: false,
            ignore_background: false,
            small_differences: false,
        }
    }
}

/// [`Tuning::similarity_permille`]'s range: 1 % to the whole area, by the
/// slider rule, as [`CLOSENESS_PERMILLE`].
pub const SIMILARITY_PERMILLE: (u16, u16) = (10, 1_000);

/// [`Tuning::similarity_permille`]'s first value: 95 % of the snapshot looks as
/// it did, so a caret or a clock in a corner does not keep it from matching.
pub const SIMILARITY_PERMILLE_DEFAULT: u16 = 950;

/// [`Tuning::colour`]'s first value: a plain green, the colour a finished
/// job most often shows. The user picks their own.
pub const COLOUR_DEFAULT: [u8; 3] = [0, 200, 0];

/// [`Tuning::closeness_permille`]'s range: 1 % to the whole distance, by the
/// slider rule (lowest practical to highest valid, 1 % a step). At 0 a cell
/// would have to match exactly, which an averaged, compressed screen never
/// does; at 1000 every colour matches.
pub const CLOSENESS_PERMILLE: (u16, u16) = (10, 1_000);

/// [`Tuning::closeness_permille`]'s first value: 10 % of the largest
/// distance, about 44 levels, close enough for one colour drawn by two
/// programs and far enough from its neighbours.
pub const CLOSENESS_PERMILLE_DEFAULT: u16 = 100;

/// [`Tuning::calm_ms`]'s range: 100 ms to ten seconds. Events arrive at most
/// once a captured frame (about 34 ms), so a calm shorter than that makes
/// *Once* do what *Every time* does (the maintainer, 2026-11-10: *"0ms is
/// NOT valid in this case"*), and the slider moves in 100 ms steps whose
/// lowest must be a whole step (*"the min must be either 0, 100ms or
/// multiple of 100ms"*).
pub const CALM_MS: (u32, u32) = (100, 10_000);
/// [`Tuning::gap_ms`]'s longest: a minute.
pub const GAP_MS_MAX: u32 = 60_000;
/// [`Tuning::sample_ms`]'s longest: one reading every five seconds.
pub const SAMPLE_MS_MAX: u32 = 5_000;
/// [`Tuning::share_permille`]'s largest: the whole area. Half the area until
/// 2026-11-10, his first word (*"from any pixel to half the area"*), until
/// his rig pass that day: *"A slider range must always provide as much
/// flexibility as possible, lowest valid value to highest valid value"*.
pub const SHARE_PERMILLE_MAX: u16 = 1_000;
/// [`Tuning::settle_ms`]'s range: 100 ms to half a minute. While a change
/// settles the host reads every 50 ms (`SETTLE_POLL`), so a shorter calm
/// waits the same, and the slider's lowest whole step is 100 ms.
pub const SETTLE_MS: (u32, u32) = (100, 30_000);

impl Tuning {
    /// `self` with every value in its range.
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            notifications: self.notifications,
            notify: self.notify,
            calm_ms: self.calm_ms.clamp(CALM_MS.0, CALM_MS.1),
            gap_ms: self.gap_ms.min(GAP_MS_MAX),
            sample_ms: self.sample_ms.min(SAMPLE_MS_MAX),
            share_permille: self.share_permille.min(SHARE_PERMILLE_MAX),
            settle_ms: self.settle_ms.clamp(SETTLE_MS.0, SETTLE_MS.1),
            direction: self.direction,
            marks: self.marks.map(|mark| mark.min(MARK_MAX)),
            colour: self.colour,
            closeness_permille: self
                .closeness_permille
                .clamp(CLOSENESS_PERMILLE.0, CLOSENESS_PERMILLE.1),
            similarity_permille: self
                .similarity_permille
                .clamp(SIMILARITY_PERMILLE.0, SIMILARITY_PERMILLE.1),
            snapshot: self.snapshot,
            colour_from_area: self.colour_from_area,
            ignore_background: self.ignore_background,
            small_differences: self.small_differences,
        }
    }

    /// How long after a reading at `last` the next may be taken, at `at`:
    /// `None` when it may be taken now.
    #[must_use]
    pub fn sample_wait(self, last: Option<Duration>, at: Duration) -> Option<Duration> {
        let step = Duration::from_millis(u64::from(self.sample_ms));
        let since = at.saturating_sub(last?);
        (since < step).then(|| step - since)
    }
}

/// What [`EventGate::admit`] made of one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admitted {
    /// The event fires: it was outside the minimum gap.
    pub fires: bool,
    /// It fires and becomes a card.
    pub notifies: bool,
}

/// Applies an area's [`Tuning`] to the events its [`Detector`] reports: the
/// minimum gap, then the notification choice. One per area.
#[derive(Debug, Clone, Copy, Default)]
pub struct EventGate {
    /// When the last event fired.
    fired: Option<Duration>,
    /// When the last event arrived, fired or not: a burst is measured on
    /// what the screen did, not on what the gap let through.
    arrived: Option<Duration>,
    /// Whether the current burst has had its card.
    noticed: bool,
}

impl EventGate {
    /// One event at `at` (a clock that only moves forward).
    pub fn admit(&mut self, tuning: Tuning, at: Duration) -> Admitted {
        let tuning = tuning.clamped();
        let calm = Duration::from_millis(u64::from(tuning.calm_ms));
        if self
            .arrived
            .is_none_or(|last| at.saturating_sub(last) >= calm)
        {
            self.noticed = false;
        }
        self.arrived = Some(at);
        let gap = Duration::from_millis(u64::from(tuning.gap_ms));
        if self.fired.is_some_and(|last| at.saturating_sub(last) < gap) {
            return Admitted {
                fires: false,
                notifies: false,
            };
        }
        self.fired = Some(at);
        // Off does not use up the burst's one card, so switching the
        // notifications back on inside a burst still shows it.
        let notifies = tuning.notifications
            && match tuning.notify {
                Notify::Each => true,
                Notify::Once => !std::mem::replace(&mut self.noticed, true),
            };
        Admitted {
            fires: true,
            notifies,
        }
    }

    /// Gives back the card the last [`EventGate::admit`] spent, for a card
    /// that was admitted and then not shown (the area's notifications went off
    /// in between): the burst's one card is still to come, if they come back
    /// on before it ends.
    pub const fn refund(&mut self) {
        self.noticed = false;
    }
}

/// One of the moments a watch area can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The region was still and now differs from its last reading.
    Changed,
    /// The region had been changing and has now held still for the
    /// detector's settle time ([`Watch::settle_time`]).
    Settled,
    /// For [`Watch::Fills`]: the bar is full.
    Filled,
    /// For [`Watch::Fills`]: the bar reached one of the area's percentages
    /// ([`Tuning::marks`]), the percentage it reached.
    Reached(u8),
    /// For [`Watch::Colour`]: the colour appeared in the region.
    Appeared,
    /// For [`Watch::Snapshot`]: the region looks like its snapshot again.
    Matched,
}

/// Whether a snapshot showed at a reading, and the rule that judged it: the
/// similarity and *Ignore the background* ([`Detector::snapshot_showing`]).
/// A judgement made by another rule says nothing about this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judgement {
    /// [`Tuning::similarity_permille`] when it was judged.
    pub similarity_permille: u16,
    /// [`Tuning::ignore_background`] when it was judged.
    pub ignore_background: bool,
    /// [`Tuning::small_differences`] when it was judged.
    pub small_differences: bool,
    /// Whether the snapshot showed.
    pub showing: bool,
}

/// Turns a run of readings into [`Event`]s, one area's worth.
///
/// Two comparisons, one for each moment. **A change starts** when a reading
/// differs by more than [`CELL_DELTA`] from the *baseline*, the reading the
/// region was last still at, so a slow change adds up until it counts. **A
/// change ends** when the region has held still for the settle time
/// ([`Watch::settle_time`]: [`REARM_TIME`] for *Notify when it changes*, and
/// for *Notify when it stops changing* the area's own [`Tuning::settle_ms`]
/// once [`Detector::tune`] has run, six seconds before), every reading in that time
/// within [`STILL_DELTA`] of the first reading of the still run; the last
/// becomes the new baseline, wherever the region stopped.
///
/// **A detector made for *Notify when it changes* ([`Self::for_watch`])
/// also reports every further step while a change is under way**: a reading
/// that differs by more than [`CELL_DELTA`] from the one the region last held
/// is another [`Event::Changed`] (the maintainer's choice of 2026-11-07, after
/// his rig pass: about ten changes a second notified once, since the
/// [`REARM_TIME`] calm never came). The host reads at most once a frame, so
/// that is at most one a frame, and a video under the area counts up its card
/// while it plays. A step smaller than [`CELL_DELTA`] (a fade, a slow bar)
/// adds nothing. Any other detector reports a change once and its end once.
#[derive(Debug, Clone)]
pub struct Detector {
    baseline: Option<Fingerprint>,
    /// The first reading of the current still run. Stillness is measured
    /// against it, not only against the reading before, so a change too slow
    /// to show between two readings still adds up and keeps the run from
    /// counting as still (which matters more the more often the host reads:
    /// up to every 50 ms while a change settles).
    still_from: Option<Fingerprint>,
    changing: bool,
    /// When `still_from` was read: the calm is measured from it.
    still_since: Duration,
    /// How long a calm ends a change.
    settle: Duration,
    /// Whether each further full step of a change under way is reported too
    /// ([`Self::for_watch`] with [`Watch::Changes`]).
    every_step: bool,
    /// The area's tolerance ([`Tuning::share_permille`]), set by the host
    /// before each reading ([`Self::set_share`]).
    share_permille: u16,
    /// The time [`Self::observe`] gives a reading: [`READING_STEP`] after
    /// the last one.
    clock: Duration,
    /// For [`Watch::Fills`]: the bar's state, in place of the comparisons
    /// above. `None` for every other choice.
    bar: Option<Bar>,
    /// For [`Watch::Colour`]: what it looks for, in place of the comparisons
    /// above. `None` for every other choice.
    colour: Option<ColourWatch>,
    /// For [`Watch::Snapshot`]: its reference, in place of the comparisons
    /// above. `None` for every other choice.
    snapshot: Option<SnapshotWatch>,
}

/// [`Watch::Snapshot`]'s state, under the same rule as [`ColourWatch`]: it
/// fires once when the snapshot appears anywhere inside the area, and
/// re-arms only after a reading in which it is nowhere. The reading the
/// reference is taken from only arms, since it holds itself.
///
/// The reference keeps its own size: the area may be made larger after the
/// snapshot, and the search then covers the new bounds (the founder,
/// 2026-12-02).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotWatch {
    /// The snapshot, at full detail, with its cells ([`Reference`]); `None`
    /// until taken.
    reference: Option<Reference>,
    similarity_permille: u16,
    /// Which snapshot the area asked for ([`Tuning::snapshot`]).
    taken: u32,
    showing: Option<bool>,
    /// The last reading whose search finished and whether it held the
    /// reference, so a picture that did not change is not searched again: a
    /// still screen then costs the search nothing. Dropped, with
    /// [`Self::unfinished`], when the reference, the similarity or *Ignore
    /// the background* changes.
    searched: Option<(Fingerprint, bool)>,
    /// A search that stopped at its cap, which goes on at every reading until
    /// it is finished, whatever the screen shows by then.
    unfinished: Option<Unfinished>,
    /// [`Tuning::ignore_background`], given to every reference taken.
    only_mark: bool,
    /// [`Tuning::small_differences`], likewise.
    small_differences: bool,
}

/// A search that stopped at its cap ([`SnapshotWatch::unfinished`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unfinished {
    /// The reading it searches.
    reading: Fingerprint,
    /// How many positions it has checked.
    checked: Progress,
    /// Whether the snapshot showed before that reading.
    was: Option<bool>,
    /// A later reading has already been judged, and did not hold it.
    overtaken: bool,
}

/// What one reading says about the snapshot by itself
/// ([`SnapshotWatch::look`]).
struct Look {
    /// Whether it holds the snapshot; `None` when its search is unfinished.
    now: Option<bool>,
    /// Where a search begun with this reading stopped at its cap.
    stopped: Option<Progress>,
}

impl SnapshotWatch {
    const fn new() -> Self {
        Self {
            reference: None,
            similarity_permille: SIMILARITY_PERMILLE_DEFAULT,
            taken: 0,
            showing: None,
            searched: None,
            unfinished: None,
            only_mark: false,
            small_differences: false,
        }
    }

    /// Whether the reference is in `reading`, from the last search when the
    /// picture is the same. `None` with no reference.
    fn look(&mut self, reading: &Fingerprint) -> Option<Look> {
        let reference = self.reference.as_ref()?;
        let known = self
            .searched
            .as_ref()
            .filter(|(last, _)| last.same_search(reading))
            .map(|&(_, found)| found);
        let under_way = |search: &Unfinished| search.reading.same_search(reading);
        let done = match known {
            Some(true) => Search::Found,
            Some(false) => Search::Absent,
            None if self.unfinished.as_ref().is_some_and(under_way) => {
                return Some(Look {
                    now: None,
                    stopped: None,
                });
            }
            None => reading.search(reference, self.similarity_permille, Progress::START),
        };
        if let Search::Unfinished(checked) = done {
            return Some(Look {
                now: None,
                stopped: Some(checked),
            });
        }
        let found = done == Search::Found;
        if known.is_none() {
            self.searched = Some((reading.clone(), found));
        }
        Some(Look {
            now: Some(found),
            stopped: None,
        })
    }

    /// Goes on with the unfinished search, one more cap's worth. When it
    /// finishes, says what its reading held, as if judged when it was read:
    /// the snapshot is reported if it was not showing before that reading,
    /// and it changes what shows only where no later reading has said
    /// otherwise. Where `reading`, the one read now, is that same picture
    /// again, it is judged by it too, as any reading just searched is (review
    /// of `#220`, round 15): back after a blank one, the snapshot is reported
    /// now, not at the next reading.
    fn go_on(&mut self, reading: &Fingerprint) -> Option<Event> {
        let reference = self.reference.as_ref()?;
        let mut search = self.unfinished.take()?;
        let done = search
            .reading
            .search(reference, self.similarity_permille, search.checked);
        if let Search::Unfinished(checked) = done {
            search.checked = checked;
            self.unfinished = Some(search);
            return None;
        }
        let found = done == Search::Found;
        let read_now = search.reading.same_search(reading);
        let came_back = read_now && self.showing == Some(false);
        let event = (found && (search.was == Some(false) || came_back)).then_some(Event::Matched);
        if read_now || !search.overtaken {
            self.showing = Some(found);
        }
        if read_now {
            self.searched = Some((search.reading, found));
        }
        event
    }

    /// Drops what the searches found, to search anew.
    fn forget_searches(&mut self) {
        self.searched = None;
        self.unfinished = None;
    }

    /// Takes the area's similarity and snapshot number: a new number drops
    /// the reference, to be taken again from the next reading, and a new
    /// similarity starts the rule again without a report.
    fn tune(&mut self, tuning: Tuning) {
        if self.taken != tuning.snapshot {
            self.taken = tuning.snapshot;
            self.reference = None;
            self.showing = None;
            self.forget_searches();
        }
        if self.similarity_permille != tuning.similarity_permille {
            self.similarity_permille = tuning.similarity_permille;
            self.showing = None;
            self.forget_searches();
        }
        // Like a new similarity: the rule starts again without a report.
        let switches = (tuning.ignore_background, tuning.small_differences);
        if (self.only_mark, self.small_differences) != switches {
            (self.only_mark, self.small_differences) = switches;
            if let Some(reference) = &mut self.reference {
                (reference.only_mark, reference.small_differences) = switches;
            }
            self.showing = None;
            self.forget_searches();
        }
    }

    fn observe(&mut self, reading: &Fingerprint) -> Option<Event> {
        // While one of UP-TAKE's own windows (a card, the panel) lies over
        // the area, a reading cannot tell: a snapshot not found may only be
        // covered. Such a reading leaves the judgement as it was, as the
        // colour's does; before, it re-armed the area, and the window going
        // away was reported as the snapshot coming back (review of `#211`,
        // round 1).
        if self.reference.is_some() && reading.windowed {
            return None;
        }
        let Some(look) = self.look(reading) else {
            // No reference yet: this reading is the snapshot. A reading with
            // one of UP-TAKE's own windows over the area is not taken, and
            // neither is one with no pixel left to compare: a tiny area whose
            // every square the border mask hides would keep a snapshot that
            // can never match, also after it is made larger (review of
            // `#211`, round 6), and neither is one where nothing stands out
            // from the background, which any blank page of its colour would
            // match (the founder's rig pass of 2026-12-16). The next reading
            // that shows something is taken instead.
            if !reading.windowed {
                let mut taken = reading.as_reference();
                taken.only_mark = self.only_mark;
                taken.small_differences = self.small_differences;
                if taken.stands_out() {
                    self.reference = Some(taken);
                    self.showing = Some(true);
                    self.forget_searches();
                }
            }
            return None;
        };
        // The snapshot is there now: an older search has nothing to add.
        // Otherwise the older one goes on whatever this reading held, so
        // neither a screen that keeps changing (review of `#220`, round 7,
        // finding 2) nor one that is blank in between (round 8, finding 1)
        // throws its progress away. One older search at a time: what shows
        // only on readings met while it is under way can be missed (`detail`
        // states this limit; round 9, finding 1).
        // That costs a second search a reading, while one is unfinished.
        let mut event = None;
        if look.now == Some(true) {
            self.unfinished = None;
        } else {
            event = self.go_on(reading);
        }
        if let Some(now) = look.now {
            if now && self.showing == Some(false) {
                event = Some(Event::Matched);
            }
            self.showing = Some(now);
            if let Some(search) = &mut self.unfinished {
                search.overtaken = true;
            }
        }
        // A search that could not finish tells nothing yet: the judgement
        // stays, and the search goes on once no older one is under way.
        if let Some(checked) = look.stopped
            && self.unfinished.is_none()
        {
            self.unfinished = Some(Unfinished {
                reading: reading.clone(),
                checked,
                was: self.showing,
                overtaken: false,
            });
        }
        event
    }
}

/// [`Watch::Colour`]'s state. **The rule** (roadmap `1.61`'s match rules):
/// the target fires once when its condition becomes true and re-arms only
/// after a reading where it is false. The first reading after the area is
/// made, or after the colour changed (not its closeness, and not the share
/// slider: those only change what a reading is measured against), **notifies
/// when the colour is already showing** (the founder, 2026-12-02: *"Notify at start
/// too"*), and then follows the rule above. **Except for a colour taken with
/// *Area's main colour*** ([`Tuning::colour_from_area`]): that colour is by
/// construction what the area shows right now, so notifying for it at the
/// start would fire on every use of the button. Its first reading only says
/// whether the colour is there, as the first reading of *Notify when it
/// changes* does, and it notifies only after it appears again.
/// What a [`Watch::Colour`] detector carries over to the next one
/// ([`Detector::colour_memory`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourMemory(ColourWatch);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColourWatch {
    colour: [u8; 3],
    closeness_permille: u16,
    /// [`Tuning::colour_from_area`]: the first reading is a baseline.
    from_area: bool,
    /// Whether the last reading showed the colour; `None` before the first.
    showing: Option<bool>,
    /// The share the last reading was measured against; `None` before the
    /// first.
    share_permille: Option<u16>,
    /// The closeness or the share changed since the last reading: the next
    /// reading only says whether the colour is there, and notifies nothing.
    quiet: bool,
}

impl ColourWatch {
    const fn new() -> Self {
        Self {
            colour: COLOUR_DEFAULT,
            closeness_permille: CLOSENESS_PERMILLE_DEFAULT,
            from_area: false,
            showing: None,
            share_permille: None,
            quiet: false,
        }
    }

    /// Takes the area's colour, closeness and where the colour came from. A
    /// change of the **colour itself** (the box, a pick, the area's main
    /// colour) starts the rule again from the next reading. A change of the
    /// **closeness** (or of the share, [`Self::observe`]) notifies nothing
    /// (the founder, 2026-12-02: *"A card appears after every
    /// step/adjustment, which shouldn't be the case"*, and again at his rig
    /// pass of 2026-12-10): the next reading only takes whether the colour
    /// is there under the new setting. Until then a step that made the colour
    /// stop matching re-armed the area, and the step back fired a card.
    fn tune(&mut self, tuning: Tuning) {
        if (self.colour, self.from_area) != (tuning.colour, tuning.colour_from_area) {
            self.colour = tuning.colour;
            self.from_area = tuning.colour_from_area;
            self.showing = None;
        }
        if self.closeness_permille != tuning.closeness_permille {
            self.quiet = true;
        }
        self.closeness_permille = tuning.closeness_permille;
    }

    fn observe(&mut self, reading: &Fingerprint, share_permille: u16) -> Option<Event> {
        let now = reading.shows_colour(self.colour, self.closeness_permille, share_permille);
        if self
            .share_permille
            .replace(share_permille)
            .is_some_and(|was| was != share_permille)
        {
            self.quiet = true;
        }
        // While one of UP-TAKE's own windows (a card, the panel) lies over
        // the area, a reading cannot tell: a colour not seen may only be
        // covered (review of `#194`, round 3), and covering the rest of the
        // area can lift the colour's share without anything changing (round
        // 5). Such a reading leaves the state as it was. A slider step waits
        // for a reading that is not covered (round 4), and so does the first
        // reading, after the area is made or its colour changed (round 6).
        if reading.windowed {
            return None;
        }
        if std::mem::take(&mut self.quiet) {
            // A setting moved: the colour's presence under it is taken as it
            // is, as at the start of a colour from the area.
            if self.showing.is_some() {
                self.showing = Some(now);
                return None;
            }
        }
        let was = self.showing.replace(now);
        let appeared = match was {
            Some(was) => !was && now,
            // The first reading: a colour already showing notifies, unless it
            // was taken from what the area shows.
            None => now && !self.from_area,
        };
        appeared.then_some(Event::Appeared)
    }
}

impl Default for Detector {
    fn default() -> Self {
        Self::with_settle(SETTLE_READINGS)
    }
}

impl Detector {
    /// A detector that has seen nothing yet. Its first reading only sets the
    /// baseline: there is nothing to compare it with, and the region the user
    /// just placed the area over has not *changed*.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A detector whose change ends after `settle` still readings (at least
    /// one) at [`READING_STEP`]: [`Watch::settle_readings`] for the area's
    /// choice.
    #[must_use]
    pub fn with_settle(settle: u32) -> Self {
        Self::with_settle_time(READING_STEP * settle.max(1))
    }

    /// A detector whose change ends after `settle` of calm:
    /// [`Watch::settle_time`] for the area's choice.
    #[must_use]
    pub fn with_settle_time(settle: Duration) -> Self {
        Self {
            baseline: None,
            still_from: None,
            changing: false,
            still_since: Duration::ZERO,
            settle,
            every_step: false,
            share_permille: 0,
            clock: Duration::ZERO,
            bar: None,
            colour: None,
            snapshot: None,
        }
    }

    /// The detector an area set to `watch` reads with: its settle time
    /// ([`Watch::settle_time`]), and for [`Watch::Changes`] every full step
    /// of a change reported, not only its start.
    #[must_use]
    pub fn for_watch(watch: Watch) -> Self {
        Self {
            every_step: watch == Watch::Changes,
            bar: (watch == Watch::Fills).then(Bar::default),
            colour: (watch == Watch::Colour).then(ColourWatch::new),
            snapshot: (watch == Watch::Snapshot).then(SnapshotWatch::new),
            ..Self::with_settle_time(watch.settle_time())
        }
    }

    /// Takes the area's tolerance ([`Tuning::share_permille`]) for the
    /// readings from now on. A change already under way keeps going, and
    /// ends by the new share.
    pub fn set_share(&mut self, share_permille: u16) {
        self.share_permille = share_permille.min(SHARE_PERMILLE_MAX);
    }

    /// Takes an area's [`Tuning`] for the readings from now on: its
    /// tolerance, and for [`Watch::Settles`] how long a calm ends a change
    /// ([`Tuning::settle_ms`]). *Notify when it changes* keeps its own short
    /// re-arm ([`REARM_TIME`]).
    pub fn tune(&mut self, watch: Watch, tuning: Tuning) {
        let tuning = tuning.clamped();
        self.set_share(tuning.share_permille);
        if watch == Watch::Settles {
            self.settle = Duration::from_millis(u64::from(tuning.settle_ms));
        }
        if let Some(bar) = &mut self.bar {
            bar.tune(tuning);
        }
        if let Some(colour) = &mut self.colour {
            colour.tune(tuning);
        }
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.tune(tuning);
        }
    }

    /// For [`Watch::Snapshot`]: the snapshot this detector holds and which
    /// one it is ([`Tuning::snapshot`]), for the host to keep: a detector is
    /// made again whenever the overlay state changes or the area is moved or
    /// resized, and the snapshot must outlive that (the founder's rig pass,
    /// 2026-12-02: *\"The snapshot feature doesn't seem to work at all\"*).
    #[must_use]
    pub fn snapshot(&self) -> Option<(u32, &Reference)> {
        let snapshot = self.snapshot.as_ref()?;
        Some((snapshot.taken, snapshot.reference.as_ref()?))
    }

    /// Whether this detector looks for a snapshot and has none yet.
    #[must_use]
    pub fn wants_snapshot(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.reference.is_none())
    }

    /// Whether the snapshot showed at the last reading, with the rule that
    /// judged it: the host keeps it beside the snapshot
    /// ([`Self::restore_snapshot`]). `None` before a reading has judged it,
    /// and for every other choice.
    #[must_use]
    pub fn snapshot_showing(&self) -> Option<Judgement> {
        let snapshot = self.snapshot.as_ref()?;
        Some(Judgement {
            similarity_permille: snapshot.similarity_permille,
            ignore_background: snapshot.only_mark,
            small_differences: snapshot.small_differences,
            showing: snapshot.showing?,
        })
    }

    /// Gives a detector that looks for a snapshot the one the host kept,
    /// number `taken`, and whether it showed when last read (`showing`,
    /// [`Self::snapshot_showing`]). Called after [`Self::tune`]: `showing`
    /// is taken up only when it was judged at the similarity now tuned, and
    /// with *Ignore the background* and *Allow small differences* as they
    /// are now, so a
    /// snapshot that was not showing and is there at the next reading is
    /// [`Event::Matched`], also across a restart of the watcher. Moving the
    /// area restarts it, and the founder moved the area off his picture and
    /// back and was told nothing (his rig pass, 2026-12-10, `I-511`): the
    /// restart made the reading back on the picture a first reading, which
    /// says nothing. Without a judgement kept, the first reading still says
    /// nothing.
    ///
    /// One of two places a snapshot is installed; the other is the first
    /// reading taken (`SnapshotWatch::observe`), which refuses a reading
    /// with nothing to compare (review of `#211`, round 6). The `reference`
    /// given here is only ever one [`Self::snapshot`] returned, so it was
    /// taken there and is not empty either (review of `#211`, round 7).
    pub fn restore_snapshot(
        &mut self,
        taken: u32,
        mut reference: Reference,
        showing: Option<Judgement>,
    ) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.taken = taken;
            // Searched by the switch as it is now, not as it was when the
            // snapshot was taken (review of `#220`, round 1, finding 1).
            reference.only_mark = snapshot.only_mark;
            reference.small_differences = snapshot.small_differences;
            snapshot.reference = Some(reference);
            snapshot.showing = showing
                .filter(|judged| {
                    judged.similarity_permille == snapshot.similarity_permille
                        && judged.ignore_background == snapshot.only_mark
                        && judged.small_differences == snapshot.small_differences
                })
                .map(|judged| judged.showing);
            snapshot.forget_searches();
        }
    }

    /// How long until a covered bar that has held still would be learned
    /// again ([`RELEARN_AFTER`], `I-493`), read at `at`: the host wakes then,
    /// since a still screen sends no frame and its idle wait is two seconds
    /// (review of `#179`, round 7: learned at about six seconds). `None` when
    /// no relearn is waiting.
    #[must_use]
    pub fn relearn_due_in(&self, at: Duration) -> Option<Duration> {
        let bar = self.bar.as_ref()?;
        let (since, _) = bar.still.as_ref()?;
        bar.covering
            .then(|| RELEARN_AFTER.saturating_sub(at.saturating_sub(*since)))
    }

    /// Whether a change is under way, so the host must keep reading while the
    /// screen is still, or the calm that ends it is never seen. A bar that has
    /// reached one of its percentages and has not yet held it for
    /// [`MARK_CALM`] is under way in the same sense.
    #[must_use]
    pub fn is_settling(&self) -> bool {
        self.changing || self.bar.as_ref().is_some_and(Bar::is_waiting)
    }

    /// The host now reads this region by another route, whose pictures cannot
    /// be compared with the last ones (another size, so every cell differs):
    /// `reading`, made at `at`, becomes both the baseline and the start of the
    /// calm, and nothing is reported. A change under way stays under way, so
    /// it still ends with [`Event::Settled`] once the region holds still
    /// (review of `up-take` #162, rounds 5 and 6). A change made in the very
    /// reading that switched cannot be told from the switch, and is not
    /// reported.
    pub fn rebase_at(&mut self, reading: Fingerprint, at: Duration) {
        self.clock = at;
        if let Some(colour) = &mut self.colour {
            // Read as the first reading: whether the colour is there, and
            // nothing reported.
            colour.showing = Some(reading.shows_colour(
                colour.colour,
                colour.closeness_permille,
                self.share_permille,
            ));
            return;
        }
        if let Some(snapshot) = &mut self.snapshot {
            // The reference is kept: the route reads the same cells. Whether
            // the region looks like it is read as at a first reading, unless
            // one of UP-TAKE's own windows lies over it ([`SnapshotWatch::observe`]).
            // An older search was of the other route's pictures, whatever
            // this reading shows (review of `#220`, round 14).
            snapshot.unfinished = None;
            if !reading.windowed
                && let Some(look) = snapshot.look(&reading)
            {
                // One of
                // this reading that stopped at its cap goes on. Until it, or
                // a later reading that is answered sooner, says whether the
                // snapshot is there, that is not known by this route, and the
                // first answer is no report (review of `#220`, rounds 11 and
                // 12).
                snapshot.unfinished = look.stopped.map(|checked| Unfinished {
                    reading,
                    checked,
                    was: None,
                    overtaken: false,
                });
                snapshot.showing = look.now;
            }
            return;
        }
        if let Some(bar) = &mut self.bar {
            if reading.windowed {
                // Learned from the next reading with no window over it, and
                // an undecided Auto tries its ends again then.
                bar.empty = None;
                bar.rivals.clear();
            } else {
                for rival in &mut bar.rivals {
                    rival.learn(reading.clone());
                }
                bar.learn(reading);
            }
            return;
        }
        self.baseline = Some(reading.clone());
        self.still_from = Some(reading);
        self.still_since = at;
    }

    /// The host could not read the region for a while, for a reason that
    /// says nothing about what is under it (the page has not confirmed the
    /// area's mark, as when another program's window lies over the overlay):
    /// for the bar mode, what the bar was learned to be is kept, and the next
    /// readings wait, as after a cover, until the page around the bar looks as
    /// it did at the last clear reading ([`Bar::page_back`]), or until the
    /// area has held wholly still for [`RELEARN_AFTER`] and the bar is learned
    /// again from it (`I-493`). Learning the
    /// bar again from the first reading after the wait learned Win+Shift+S's
    /// darkened screen as the empty bar, and a selection dragged over it then
    /// read as a full bar (the maintainer's rig trace of `#178`, 2026-11-20).
    /// Nothing for the other choices, which the host starts again instead.
    pub fn hold(&mut self) {
        if let Some(bar) = &mut self.bar
            && bar.empty.is_some()
        {
            bar.covering = true;
            bar.held = [None; MARKS];
            bar.attached = None;
            // Nothing was seen during the wait: a relearn's stillness starts
            // again from the next reading (review of `#179`, round 8).
            bar.still = None;
            bar.moving = None;
            for rival in &mut bar.rivals {
                rival.covering = true;
                rival.held = [None; MARKS];
                rival.attached = None;
                rival.still = None;
                rival.moving = None;
                rival.drop_pending();
            }
            bar.drop_pending();
            bar.leading = (None, 0, 0, Duration::ZERO);
        }
    }

    /// What a colour watch knows that a new detector would not: whether the
    /// colour was showing, under which colour and settings. The host keeps it
    /// when it lets a detector go for a reason that is not the screen (the
    /// overlay state, the page's word on its mark missing), and gives it to
    /// the next one ([`Self::resume_colour`]), so the colour still showing is
    /// not reported as appearing again (review of `#194`, round 7). `None`
    /// for every other choice.
    #[must_use]
    pub fn colour_memory(&self) -> Option<ColourMemory> {
        self.colour.map(ColourMemory)
    }

    /// Takes up what an earlier colour detector knew
    /// ([`Self::colour_memory`]). Nothing for another choice. The next
    /// [`Self::tune`] then treats a different closeness, and the next reading
    /// a different share, as a slider step.
    pub fn resume_colour(&mut self, memory: ColourMemory) {
        if let Some(colour) = &mut self.colour {
            *colour = memory.0;
        }
    }

    /// Whether this detector keeps what it learned over a wait the host could
    /// not read through ([`Self::hold`]): the bar mode's, once it has learned
    /// the bar, and only with page at one of the bar's ends to tell the
    /// wait's end by ([`Bar::page_back`] passes over the page beside a line
    /// that changed, and a darkened screen changes every line). An area drawn
    /// tightly over its bar, or with page only beside it, starts again as
    /// before, with the documented limit that a darkened screen reads as a
    /// full bar there (reviews of `#178`, rounds 16 and 17).
    #[must_use]
    pub fn holds(&self) -> bool {
        self.bar
            .as_ref()
            .is_some_and(|bar| bar.empty.is_some() && bar.has_end_page())
    }

    /// Takes one reading [`READING_STEP`] after the last one and says whether
    /// it is a moment worth reporting.
    pub fn observe(&mut self, reading: Fingerprint) -> Option<Event> {
        let at = self.clock + READING_STEP;
        self.observe_at(reading, at)
    }

    /// Takes one reading made at `at` (any clock that only moves forward,
    /// the same for every reading) and says whether it is a moment worth
    /// reporting. A change ends once the region has held still for the
    /// settle time, so the host reads again while a change is settling,
    /// frames or not.
    pub fn observe_at(&mut self, reading: Fingerprint, at: Duration) -> Option<Event> {
        self.clock = at;
        if let Some(bar) = &mut self.bar {
            return bar.observe(reading, at);
        }
        if let Some(colour) = &mut self.colour {
            return colour.observe(&reading, self.share_permille);
        }
        if let Some(snapshot) = &mut self.snapshot {
            return snapshot.observe(&reading);
        }
        for known in [&mut self.baseline, &mut self.still_from]
            .into_iter()
            .flatten()
        {
            known.learn(&reading);
        }
        let Some(baseline) = &self.baseline else {
            self.baseline = Some(reading.clone());
            self.still_from = Some(reading);
            return None;
        };
        let share = self.share_permille;
        if !self.changing {
            if !baseline.differs_by(&reading, CELL_DELTA, share) {
                return None;
            }
            self.changing = true;
            self.still_from = Some(reading);
            self.still_since = at;
            return Some(Event::Changed);
        }
        let (moving, stepped) = self.still_from.as_ref().map_or((true, true), |from| {
            (
                from.differs_by(&reading, STILL_DELTA, share),
                from.differs_by(&reading, CELL_DELTA, share),
            )
        });
        if moving {
            self.still_from = Some(reading);
            self.still_since = at;
            // A full step from what the region last held: another change,
            // for an area that asked to hear of every one.
            return (self.every_step && stepped).then_some(Event::Changed);
        }
        if at.saturating_sub(self.still_since) < self.settle {
            return None;
        }
        self.changing = false;
        // A cell the settling reading could not see keeps the old baseline's
        // value: what was under a card when the region settled is the last
        // thing known there, so a change made under the card shows once the
        // card goes. Left unknown, the card's going would teach the baseline
        // that change as if it had always been (review of `#160`, round 3).
        let mut settled = reading;
        if let Some(previous) = &self.baseline {
            settled.learn(previous);
        }
        self.baseline = Some(settled);
        Some(Event::Settled)
    }
}

/// A progress bar's state, for [`Watch::Fills`] (roadmap `1.61`, the
/// maintainer's design of 2026-11-10, corrected after his rig passes of
/// 2026-11-11 and 2026-11-19).
///
/// # The rule
///
/// The area is cut into *lines* across the way the bar fills: columns of
/// cells for a bar that fills sideways, rows for one that fills up or down
/// ([`Direction`]). The first reading is the bar as the user placed the area
/// over it, and four things are learned from it:
///
/// - **where the bar is**: an area is rarely drawn exactly on a bar, so the
///   lines at either end that look like that end's outermost line (the page
///   around the bar) are *margin*, and the cells of the remaining lines that
///   differ from the page in their own row are the bar's *track*. Only the
///   track is read, so the page above and below a bar and the corners of a
///   round end take no part. Rows that hold almost no track (a one-pixel
///   shadow) are left out, and of the stretches of lines that hold track,
///   separated by more than [`GAP_LINES`] lines of page, only the one with
///   the most track is the bar: a label beside the bar, or a second bar, is
///   not part of it. A gap of up to [`GAP_LINES`] lines inside it (the break
///   between the blocks of a segmented bar) is part of the bar and is passed
///   over. An area drawn tightly over the bar, or over a bar whose track
///   looks like the page, has no margin, and every cell is read;
/// - **what each line looks like empty**: the line as that reading shows it;
/// - **which end lines are not the bar's**: a border or a round end cap
///   looks unlike the lines inside it, whether or not it ever fills. Such an
///   *end line* (at most [`CAP_LINES`] at each end) that has not changed is
///   passed over, and one that has changed counts as filled;
/// - **how far the bar was already filled**: the lines from the start end
///   that do not look like the bar's far end, which a bar that is not yet
///   full still shows empty. End lines do not decide it.
///
/// From then on a line counts as filled when it no longer looks like its
/// empty self (more than half of its track in cells that moved by more than
/// [`CELL_DELTA`]), or, for a line already filled at the first reading, when
/// it still looks as it did then. The bar's progress is the run of filled
/// lines from the bar's start end, as a share of the bar's length, so a
/// percentage label inside the bar that changes ahead of the fill does not
/// count until the fill reaches it, and a bar whose start is not filled has
/// no progress, whatever else moves in it. The bar is **full** when every
/// line that can fill has filled: nothing is asked of what the far end looks
/// like, since a gradient, stripes or a shimmer make it unlike the start
/// (the maintainer's rig pass of 2026-11-19).
///
/// **A reading in which the page around the bar changed is not read at all.**
/// A fill never changes the page; anything drawn over the whole area does.
/// Observed once, on the maintainer's rig on 2026-11-11 and not probed
/// since: with Win+Shift+S open, an area without this rule reported his
/// percentages and the full bar at once. **And once covered, the bar stays
/// unread until the page looks again as it did before**
/// ([`Bar::page_back`]): on 2026-11-20 a snipping selection dragged over part
/// of the area brought most of the page back bright and left the rest of the
/// bar dark, which read as a fill. **Or until the area has held wholly still
/// for [`RELEARN_AFTER`]** (five seconds), when the bar is learned again from
/// it: a page changed for good (a theme switch) otherwise left the area deaf
/// (`I-493`). Never from Win+Shift+S's frozen, darkened picture, however long
/// it stays open: learned from it, the area never read again (the founder's
/// rig pass of `#186`, 2026-11-30).
///
/// # What notifies, once per fill
///
/// [`Event::Filled`] when the bar is full, and [`Event::Reached`] the first
/// time the progress reaches one of the area's percentages
/// ([`Tuning::marks`]); several reached in one reading report only the
/// highest. A percentage is never reported early, and is reported once the
/// bar has held it for [`MARK_CALM`] (half a second), so that the block of an
/// indeterminate bar, which grows into the track from the start end as a fill
/// does and then leaves it, reports nothing; or at once, when every reading
/// for [`STEADY_FILL`] (three seconds) has shown the bar filled from its start
/// end, which the block never stays. The host keeps reading while one
/// waits ([`Detector::is_settling`]). The full bar is not held. Nothing at or
/// below the first reading's progress
/// notifies: an area placed over a bar at 60% does not report 20% and 50%. A
/// fill ends when the progress falls below half of the highest it reported
/// (a bar that empties for the next file), and the next fill notifies again.
///
/// ⚠️ **Known limits.** With no margin (an area drawn tightly over the bar,
/// or with page above and below it and none before and after, so that no
/// page lies beyond the bar's ends: reviews of `#178`, rounds 16 and 17),
/// a window moved over the bar or a darkened screen changes every line,
/// which reads as a full bar. **An area needs at least 4 pixels (one cell)
/// of page round the bar to tell a cover from a fill** (`I-497`): with less,
/// no cell of page is learned, so a page changed in one reading (a theme
/// switch) is told from a fill only by [`Bar::joins_the_fill`], and only
/// once some of the bar is filled. Measured on the real renders of
/// `tests/bar_fixtures.rs` (switch at 30 %, margins 0 and 3 pixels): of 246
/// runs that read the switch as a full bar, 210 now report the full bar once,
/// at its end, without the percentages; 36, segmented bars and a shimmering
/// one with no margin, still read it as a full bar. The other side of that
/// rule, the trade the founder accepted: on such an area, a light bar with
/// text inside that jumps from 60 % to its end in one reading is refused,
/// and its full bar is lost (`a_fill_that_jumps_to_the_end_on_a_tight_area_is_full`);
/// and with *Show UP-TAKE in screen recordings*
/// on, the area's own border covers the bar's last 4 pixels, so the bar is
/// full once the last line UP-TAKE can see is filled (review of `#170`,
/// round 3). A label beside the bar is left out only when at least
/// [`GAP_LINES`] + 1 lines of page (a dozen pixels) lie between them. A fill
/// within [`CELL_DELTA`] of the empty colour is never seen. A bar that is
/// already full at the first reading reads as empty, and so does one filled
/// past the [`FAR_LINES`] lines before its far cap (the last two dozen
/// pixels or so, about 94% of a 200-pixel bar): with every line it reads
/// the empty level from already filled, one picture cannot tell that bar
/// from an empty one in another colour, and it does not report that fill's
/// end (review of `#178`, round 6). Its next fill, after it empties, is
/// reported. An indeterminate bar reports a percentage below its block's
/// length on every sweep when the block, its front past that percentage,
/// stays joined to the start end for longer than [`MARK_CALM`]: a fill and
/// that block look alike until the block leaves the start end (reviews of
/// `#178`, rounds 11 and 12). On the test page, a block a third of the bar
/// long and a 20% mark, that is a sweep slower than about six and a half
/// seconds; its 1.5, 3 and 6 second sweeps report nothing
/// (`tests/bar_fixtures.rs`). Placed anywhere short of that, it is read correctly; and a bar that shows a
/// block of one colour at its far end then (the sweep of an indeterminate
/// bar, caught at the wrong moment) reads as filled up to it: both are the
/// same picture as a half-filled bar.
#[derive(Debug, Clone, Default)]
struct Bar {
    /// The first reading: what each line looks like empty, and, before
    /// [`Self::start`], filled.
    empty: Option<Fingerprint>,
    /// The bar's first and last line, in fill order; the lines outside them
    /// are not the bar.
    ends: (u32, u32),
    /// Per cell, whether it is on the bar's track. Empty when the area has
    /// no margin: every cell is.
    track: Vec<bool>,
    /// Per cell, whether it is page the bar never covers: known, off the
    /// track, and looking like the page at the first reading. A darkened
    /// screen changes it; a fill does not. Empty when the area has no margin.
    page: Vec<bool>,
    /// Per line, whether it holds any track: the others are gaps. Empty when
    /// the area has no margin: every line does.
    live: Vec<bool>,
    /// Per line, whether it is a line at the start end ([`CAP_LINES`]) that
    /// looks unlike the lines inside it. Empty when there is none.
    odd: Vec<bool>,
    /// The last lines of the bar that are not round caps or borders, in fill
    /// order: the full bar's last line is one of them, and must be filled to
    /// its edge ([`Self::reaches_the_end`]).
    finish: Vec<u32>,
    /// What the empty track looks like: the level of the lines before the
    /// bar's far end.
    empty_level: i32,
    /// The line the first reading showed the fill reaching, from the start
    /// end: the bar's lines before it were already filled, and count as filled
    /// while they look unlike the empty track.
    start: u32,
    /// The highest percentage reported in this fill, or the first reading's
    /// progress: nothing at or below it notifies.
    reported: u8,
    /// The progress the last reading showed.
    seen: u8,
    /// The line the fill's run reached at the last reading that was read and
    /// not full: the old front a jump to a full bar is judged from
    /// ([`Self::joins_the_fill`], `I-497`). `None` before the first such
    /// reading, or when nothing was filled.
    front_line: Option<u32>,
    /// Which end the bar fills from.
    direction: Direction,
    /// The area's percentages ([`Tuning::marks`]).
    marks: [u8; MARKS],
    /// For each, since when the progress has been at it without a break; `None`
    /// while it is below it. A percentage is reported once it has been held
    /// for [`MARK_CALM`].
    held: [Option<Duration>; MARKS],
    /// The last reading whose page was not covered: while [`Self::covering`],
    /// the page must look like it again before the bar is read.
    clear: Option<Fingerprint>,
    /// Whether the page around the bar was covered at a reading and has not
    /// yet come back ([`Self::page_back`]).
    covering: bool,
    /// While [`Self::covering`]: the reading the area has held still since,
    /// and when. An area whose page stays changed, and that holds wholly still
    /// for [`RELEARN_AFTER`], shows a new page, and the bar is learned again
    /// from it.
    still: Option<(Duration, Fingerprint)>,
    /// While [`Self::covering`]: a page changed for good while the bar
    /// fills (`I-496`). The page has held still in its new look since the
    /// wait began, and the bar has only grown from where it was then; held
    /// for [`RELEARN_AFTER`], the bar is learned again mid-fill.
    moving: Option<Moving>,
    /// While [`Self::covering`]: the first reading of the cover, against
    /// which Win+Shift+S is told from a new page ([`Self::darkened`]): what
    /// the bar filled under the cover has changed since, and drops out.
    cover_from: Option<Fingerprint>,
    /// How many times the bar was learned again mid-fill (`I-496`): the
    /// tests tell a relearn that reported nothing false from none at all.
    #[cfg(test)]
    relearned_mid_fill: u32,
    /// A fill that finished under a cover and was reported full there
    /// ([`Self::finished_under_cover`]): the picture of that full bar on the
    /// page as it is now. Nothing is read from it; the bar is learned again
    /// from the first reading whose finish no longer looks like it, which is
    /// the bar emptied for its next fill (`I-500`: learned from the full bar
    /// itself, the area read every later fill as nothing, and before that it
    /// was never learned again at all and stayed covered).
    full: Option<Fingerprint>,
    /// How many times this end was learned again from what a cover left or
    /// from [`Self::full`]: an undecided [`Direction::Auto`] learns every end
    /// again from the same reading when one of them does (`I-501`).
    relearned: u32,
    /// Whether the area's direction is [`Direction::Auto`]: [`Self::direction`]
    /// is then the end taken, or the first of those tried while undecided.
    auto: bool,
    /// While [`Self::auto`] is undecided: the same bar read from the other
    /// ends tried (the other end of the axis, or the three others of a
    /// square area). The first end whose fill grows past what it showed at
    /// its first reading, while no other's does, is taken.
    rivals: Vec<Bar>,
    /// The progress the first reading showed, against which growth is told.
    first: u8,
    /// Which end alone has grown (0 this one, then the rivals), how many
    /// times its progress has risen since ([`AUTO_RISES`] decide), the
    /// progress it last showed, and since when it has led without falling
    /// back ([`AUTO_LEAD`] decides too).
    leading: (Option<usize>, u8, u8, Duration),
    /// While [`Self::auto`] is undecided: the moment this end would have
    /// reported, kept for the moment it is taken.
    pending: Option<Event>,
    /// What this end had reported before [`Self::pending`]: restored when a
    /// pending moment is dropped, so it is reported again once seen again.
    pending_from: u8,
    /// Since when every reading has shown the bar filled from its start end,
    /// with nothing over it: a fill that has done so for [`STEADY_FILL`] is
    /// not an indeterminate bar's sweep, and its percentages need no calm.
    attached: Option<Duration>,
}

/// How long the bar must stay at a percentage before the area reports it:
/// half a second. The sweep of an indeterminate bar (a block that runs along the
/// track) grows from the start end like a fill for as long as it takes to
/// come in, and then leaves it again; a fill that reaches a percentage keeps
/// it. A block of a third of the track crosses 20% within a few tenths of a
/// second. The full bar is not held: nothing short of a bar filled to the end
/// reads as full.
pub const MARK_CALM: Duration = Duration::from_millis(500);

/// How long a fill must have grown from the bar's start end, seen at every
/// reading, before a percentage it reaches is reported at once, without
/// [`MARK_CALM`]: three seconds. The sweep of an indeterminate bar stays
/// joined to the start end for well under a second (the test page's, about
/// half a second), and then leaves it; a fill never does. The calm made every
/// percentage half a second late, and at a 20-second fill 2.5% late (the
/// founder's rig pass of `#178`, 2026-11-20: a 50% mark came at about 54%).
pub const STEADY_FILL: Duration = Duration::from_secs(3);

/// A wait for a bar to be learned again while it fills ([`Bar::moving`],
/// `I-496`).
#[derive(Debug, Clone)]
struct Moving {
    /// When the wait began.
    since: Duration,
    /// The reading it began at: the page must hold still against it, and
    /// only the bar's lines from where it then stood may change.
    from: Fingerprint,
    /// The furthest line, in fill order, that has changed since `from`: a
    /// fill never goes back.
    front: Option<u32>,
}

/// How long the page around a bar must stay changed and still before the bar
/// is learned again from it: five seconds, the founder's choice of
/// 2026-11-20 (UP-TAKE backlog `I-493`). A theme switch, a scrolled page or
/// another tab under the area changed the page for good, and the area never
/// read again. Never Win+Shift+S's darkened picture, held still however long
/// (the founder's rig pass of `#186`, 2026-11-30); a selection dragged in it,
/// which shows what it covers as it was, is judged the same way
/// ([`Bar::darkened_judged`]), and one too small to judge by is still learned.
pub const RELEARN_AFTER: Duration = Duration::from_secs(5);

/// How far, in percent, one end's fill must grow past what it showed at the
/// first reading before [`Direction::Auto`] takes that end: enough that a
/// striped or shimmering bar's movement read from the wrong end is not taken
/// for growth.
const AUTO_GROWTH: u8 = 3;

/// How many times one end's progress must rise, while it alone has grown,
/// before [`Direction::Auto`] takes it: three. Not readings in a row: read
/// from the wrong end, a striped bar placed part full looked filled to 97%
/// for two frames, read many times each, and fell back; a fill keeps rising.
const AUTO_RISES: u8 = 3;

/// How long one end may lead without falling back, while the other end has
/// not moved at all, before [`Direction::Auto`] takes it, however few times it
/// rose: a second. A bar that jumps once and then holds (one updated in large
/// steps, or read seldom) rises once.
const AUTO_LEAD: Duration = Duration::from_secs(1);

/// How many lines of page may lie between two stretches of a bar and still
/// leave them one bar: the break between the blocks of a segmented bar (4
/// pixels, one line or two by where the cells fall). A label beside a bar is
/// further off than that.
const GAP_LINES: u32 = 2;

/// How many lines at each end of a bar may be a border or a round cap, which
/// look unlike the lines inside it: a round end of a 34-pixel bar is nine
/// pixels deep, at a scale of 1.5 thirteen, three lines of four.
const CAP_LINES: usize = 3;

/// How many lines before the far end's cap the empty track's level is read
/// from, at the first reading: enough that a segmented bar's half-gap line is
/// outvoted, few enough that a bar placed nearly full still shows them empty.
const FAR_LINES: usize = 3;

/// How far, as a share of its neighbours' movement, the last line of a bar
/// must have moved for the fill to have reached the end. A bar that ends in
/// a border the same colour as its track (a dark theme's) cannot be told from
/// one a few pixels short, and a border is a quarter of a four-pixel cell at
/// a scale of 1, half of it at 2, and more where the area's edge cuts the
/// bar (measured on the rig's renders at 1.25: a last line 38% covered), and
/// a round tip has a narrow last line that is covered late (a vertical bar at
/// 97% had one 29% covered, and must not be full): a line that moved by less
/// than 35% of its neighbours' share is short, and one that moved by that
/// much is full.
const REACHES_THE_END_PERCENT: u64 = 35;

/// How far a cell must be from the page, in levels, to be the bar's track:
/// twice [`CELL_DELTA`], so that the one-pixel border of a bar and the
/// anti-aliased edge of a round end, which are a quarter of a cell, are not.
const TRACK_DELTA: u8 = 2 * CELL_DELTA;

/// How far, in levels, a line may be from the empty track and still look like
/// it: a line of a segmented bar that is half block and half gap is half the
/// track's difference from the page off it, and a fill is further than that
/// from the track (the maintainer's two themes: 89 and 114).
const EMPTY_DELTA: u32 = 3 * CELL_DELTA as u32;

/// How many whole lines on each side of a fill's old front
/// [`Bar::joins_the_fill`] compares (`I-497`): four, enough that the break
/// between a segmented bar's blocks (one line or two) is outvoted, few
/// enough that a gradient changes little across them.
const JOIN_LINES: usize = 4;

/// How far from the middle cell of a line, in levels, a cell may be for it to
/// count as the same flat colour, as a border's are.
const BORDER_SPREAD: u8 = CELL_DELTA / 2;

/// How far a cell may be from the page, in levels, and still be page the
/// bar's fill never reaches. A cell with a pixel of the bar's edge in it moves
/// when the fill comes, by about four times what it was off the page (a fill
/// differs from the track about as much as the track from the page, or more),
/// so it must be within a level or two to stay under [`CELL_DELTA`].
const PAGE_DELTA: u8 = 1;

/// How far apart, in hundredths of a level, a line at the bar's far end may
/// be from the lines inside it before it counts as a border or a round cap
/// that does not fill to the edge: 1.5 levels. A flat bar's lines are the
/// same to the level; a one-pixel border in a four-pixel cell is two.
const CAP_APART: u64 = 150;

impl Bar {
    /// Takes the area's direction and percentages. A new direction starts
    /// again from the next reading, since every line changes meaning. New
    /// percentages count from where the bar already is: one the bar has
    /// passed is not reported late (review of `#170`, round 4).
    fn tune(&mut self, tuning: Tuning) {
        let tuning = tuning.clamped();
        if tuning.direction == Direction::Auto {
            if !self.auto {
                // Found again from the next reading.
                self.auto = true;
                self.rivals.clear();
                self.empty = None;
            }
        } else if self.auto || tuning.direction != self.direction {
            self.auto = false;
            self.rivals.clear();
            self.direction = tuning.direction;
            self.empty = None;
        }
        self.set_marks(tuning.marks);
        // Both ends of an undecided Auto keep the same percentages, or the
        // end taken later would bring back old ones (review of `#180`,
        // round 1).
        for rival in &mut self.rivals {
            rival.set_marks(tuning.marks);
        }
    }

    /// Takes the area's percentages. New ones count from where the bar
    /// already is: one the bar has passed is not reported late (review of
    /// `#170`, round 4).
    fn set_marks(&mut self, marks: [u8; MARKS]) {
        if marks != self.marks {
            // What waited for Auto to take an end was measured against the
            // old percentages (review of `#180`, round 6: a percentage removed
            // while Auto decided was still reported).
            self.drop_pending();
            self.reported = self.reported.max(self.seen);
            self.held = [None; MARKS];
        }
        self.marks = marks;
    }

    /// Whether a percentage has been reached and is waiting out its calm.
    fn is_waiting(&self) -> bool {
        // An undecided [`Direction::Auto`] with one end leading waits out
        // [`AUTO_LEAD`] too, and a still screen sends no frame to end it.
        self.held.iter().any(Option::is_some)
            || (!self.rivals.is_empty() && self.leading.0.is_some())
    }

    /// Whether cell `at` is on the bar's track.
    fn on_track(&self, at: usize) -> bool {
        self.track.get(at).copied().unwrap_or(true)
    }

    /// Whether line `line` holds any track.
    fn is_live(&self, line: u32) -> bool {
        self.live.get(line as usize).copied().unwrap_or(true)
    }

    /// Whether line `line` is an end line that looks unlike its neighbours.
    fn is_odd(&self, line: u32) -> bool {
        self.odd.get(line as usize).copied().unwrap_or(false)
    }

    /// Whether the track of line `line` of `reading` looks different from
    /// that of `empty`: more than half of it, by pixels, in cells that moved
    /// by more than [`CELL_DELTA`]. `None` when no cell of it is known in
    /// both.
    fn changed(&self, empty: &Fingerprint, line: u32, reading: &Fingerprint) -> Option<bool> {
        empty
            .line_share(line, reading, line, self.direction, |x, y| {
                self.on_track(x) && self.on_track(y)
            })
            .map(|(moved, known)| moved * 2 > known)
    }

    /// How far, in hundredths of a level, the track of line `line` of
    /// `reading` is from that of line `other`, on average over the cells both
    /// know: 0 for two lines of a flat bar, more for one with a border or a
    /// round end at it.
    fn apart(&self, reading: &Fingerprint, line: u32, other: u32) -> u64 {
        reading
            .line_share_by(line, reading, other, self.direction, |x, y| {
                self.on_track(x) && self.on_track(y)
            })
            .map_or(0, |(sum, weight)| sum * 100 / weight)
    }

    /// Whether most of the track of line `line` of `reading` is one flat
    /// colour: at least two thirds of its cells within [`BORDER_SPREAD`]
    /// levels of the middle one. A border is, with the corners of a rounded
    /// one left over; a round cap, whose cells run from track to page, is not.
    fn is_flat(&self, reading: &Fingerprint, line: u32) -> bool {
        let direction = self.direction;
        let mut cells = Vec::new();
        for k in 0..reading.across(direction) {
            let (column, row) = reading.line_cell(line, k, direction);
            let at = (row * reading.columns + column) as usize;
            if let Some(&cell) = reading.cells.get(at)
                && !reading.hidden.get(at).copied().unwrap_or(true)
                && self.on_track(at)
            {
                cells.push(cell);
            }
        }
        cells.sort_unstable();
        let Some(&middle) = cells.get(cells.len() / 2) else {
            return false;
        };
        let near = cells
            .iter()
            .filter(|&&cell| cell.abs_diff(middle) <= BORDER_SPREAD)
            .count();
        near * 3 >= cells.len() * 2
    }

    /// The average level of the track of line `line` of `reading`, over the
    /// cells it knows; `None` when it knows none.
    fn level(&self, reading: &Fingerprint, line: u32) -> Option<i32> {
        let direction = self.direction;
        let (mut sum, mut weight) = (0_u64, 0_u64);
        for k in 0..reading.across(direction) {
            let (column, row) = reading.line_cell(line, k, direction);
            let at = (row * reading.columns + column) as usize;
            if let Some(&cell) = reading.cells.get(at)
                && !reading.hidden.get(at).copied().unwrap_or(true)
                && self.on_track(at)
            {
                let w = reading.weight(at);
                sum += w * u64::from(cell);
                weight += w;
            }
        }
        (weight > 0).then(|| i32::try_from(sum / weight).unwrap_or(0))
    }

    /// Learns the bar from `reading`, as if it were the first: the area was
    /// just made, turned, or is read by another route.
    fn learn(&mut self, reading: Fingerprint) {
        // The reading the bar is learned from is its first clear one.
        self.clear = Some(reading.clone());
        self.covering = false;
        self.attached = None;
        // Learned again (a route switch, a resize, a page changed for good):
        // what waited to be reported is gone with what it was measured
        // against (review of `#180`, round 4).
        self.pending = None;
        self.leading = (None, 0, 0, Duration::ZERO);
        self.still = None;
        self.moving = None;
        self.cover_from = None;
        self.full = None;
        let direction = self.direction;
        let lines = reading.lines(direction);
        let across = reading.across(direction);
        let index = |line: u32, k: u32| {
            let (column, row) = reading.line_cell(line, k, direction);
            (row * reading.columns + column) as usize
        };
        let is_known = |at: usize| !reading.hidden.get(at).copied().unwrap_or(true);
        let known = |line: u32| (0..across).any(|k| is_known(index(line, k)));
        // Margin: a line that looks like its end's outermost known line, to
        // within one part in sixty-four of its pixels: a bar a cell thick in
        // an area many cells deep is a line's one part in ten.
        let page = |line: u32, edge: u32| {
            reading
                .line_share(line, &reading, edge, direction, |_, _| true)
                .is_none_or(|(moved, known)| moved * 64 <= known)
        };
        self.ends = (0, lines.saturating_sub(1));
        self.track = Vec::new();
        self.page = Vec::new();
        self.live = Vec::new();
        self.odd = Vec::new();
        self.finish = Vec::new();
        let first = (0..lines).find(|&line| known(line));
        let last = (0..lines).rev().find(|&line| known(line));
        if let (Some(first), Some(last)) = (first, last) {
            // With no margin the bar is every known line: the lines under
            // the area's own border, with UP-TAKE in captures, are not its
            // ends, and nothing can be compared with them.
            self.ends = (first, last);
            let low = (first..=last).find(|&line| !page(line, first));
            let high = (first..=last).rev().find(|&line| !page(line, last));
            // A bar is most of its area. Margins that meet, or that leave
            // less than half of it, are not margins: a tight area over a bar
            // whose fill and track are each one flat colour looks like that.
            if let (Some(low), Some(high)) = (low, high)
                && low <= high
                && (low > first || high < last)
                && (high - low + 1) * 2 >= lines
            {
                let edge = if low > first { first } else { last };
                // The page is one flat colour where the bar has not started:
                // an edge line with a cell of the bar's end in it (an area
                // drawn closer than a cell to the bar) is not page.
                let (mut least, mut most) = (u8::MAX, u8::MIN);
                for k in 0..across {
                    let at = index(edge, k);
                    if let (true, Some(&cell)) = (is_known(at), reading.cells.get(at)) {
                        least = least.min(cell);
                        most = most.max(cell);
                    }
                }
                if most.saturating_sub(least) <= CELL_DELTA {
                    self.find_track(&reading, (low, high), edge);
                }
            }
        }
        let (low, high) = self.ends;
        // The end lines, and how far the bar was already filled, from the
        // lines that hold track.
        let live: Vec<u32> = (low..=high)
            .filter(|&line| self.is_live(line) && self.level(&reading, line).is_some())
            .collect();
        let mut odd = vec![false; lines as usize];
        let mut finish = Vec::new();
        let mut empty_level = 0;
        let mut start = low;
        if let Some(&last_live) = live.last() {
            let level = |line: u32| self.level(&reading, line).unwrap_or(0);
            let like = |a: i32, b: i32| a.abs_diff(b) <= u32::from(CELL_DELTA);
            // Looks like the empty track: a line of half track and half gap
            // is that much off it.
            let empty_like = |a: i32, b: i32| a.abs_diff(b) <= EMPTY_DELTA;
            let deep = live.len() >= 2 * CAP_LINES + 2;
            // What the empty track looks like, read from the last FAR_LINES
            // lines before the far end's cap. When they look alike, their
            // middle level (one line would do for a flat bar, but a segmented
            // one has lines that are half gap). When they do not, the fill's
            // front is among them, the bar is nearly full, and the far-most of
            // them is the empty track. (Review of `#178`, rounds 5 and 6: the
            // far third, then a plain median of these lines, read a bar placed
            // past about 80%, then past about 90%, as empty, and it never read
            // full.)
            let far = if deep {
                let end = live.len() - CAP_LINES;
                let window = &live[end.saturating_sub(FAR_LINES).max(CAP_LINES)..end];
                let mut levels: Vec<i32> = window.iter().map(|&line| level(line)).collect();
                levels.sort_unstable();
                match (levels.first(), levels.last(), window.last()) {
                    (Some(&low), Some(&high), Some(&far_most)) if !empty_like(low, high) => {
                        level(far_most)
                    }
                    _ => levels
                        .get(levels.len() / 2)
                        .copied()
                        .unwrap_or_else(|| level(last_live)),
                }
            } else {
                level(last_live)
            };
            empty_level = far;
            let mut cap = vec![false; lines as usize];
            if deep {
                // By the finer measure of the lines themselves, cell by cell:
                // a round end or a one-pixel border is a level or two off in
                // the lines it touches, which the average level does not show.
                let near = live[CAP_LINES];
                for &line in &live[..CAP_LINES] {
                    odd[line as usize] = self.apart(&reading, line, near) > CAP_APART;
                }
                let inner = live[live.len() - 1 - CAP_LINES];
                for &line in &live[live.len() - CAP_LINES..] {
                    cap[line as usize] = self.apart(&reading, line, inner) > CAP_APART;
                    // One that looks unlike the track by a whole step, in one
                    // flat colour across the bar, is a border, not a cap
                    // (whose cells run from track to page): it does not fill,
                    // and is passed over when it has not changed.
                    odd[line as usize] = !like(level(line), far) && self.is_flat(&reading, line);
                }
            }
            finish = live
                .iter()
                .rev()
                .copied()
                .filter(|&line| !cap[line as usize])
                .take(4)
                .collect();
            finish.reverse();
            // The first line that is not an end line and starts a stretch of
            // lines that look like the far end is where the fill stops; the
            // lines of the bar's body before it were filled. A stretch is
            // longer than a gap, so a break between blocks does not stop it.
            let body: Vec<u32> = live
                .iter()
                .copied()
                .filter(|&line| !odd[line as usize])
                .collect();
            let stretch = GAP_LINES as usize + 1;
            let stops_at = (0..body.len()).find(|&at| {
                body[at..]
                    .iter()
                    .take(stretch)
                    .all(|&line| empty_like(level(line), far))
            });
            if let Some(at) = stops_at {
                if at > 0 {
                    start = body[at];
                }
            } else if let Some(&line) = body.last() {
                start = line;
            }
        }
        if odd.iter().any(|&odd| odd) {
            self.odd = odd;
        }
        self.finish = finish;
        self.empty_level = empty_level;
        self.start = start;
        let (percent, _, front_line) = self
            .progress(&reading, &reading)
            .unwrap_or((0, false, None));
        self.front_line = front_line;
        self.reported = percent;
        self.first = percent;
        self.seen = percent;
        self.held = [None; MARKS];
        self.empty = Some(reading);
    }

    /// Finds the track of an area with margin: the cells between `ends` that
    /// differ from the page row they sit in, taken from line `edge`. Sets
    /// the track, the page, the live lines and the bar's own ends, and leaves
    /// all four alone when no stretch of lines is most of the area.
    fn find_track(&mut self, reading: &Fingerprint, (low, high): (u32, u32), edge: u32) {
        let direction = self.direction;
        let lines = reading.lines(direction);
        let across = reading.across(direction);
        let index = |line: u32, k: u32| {
            let (column, row) = reading.line_cell(line, k, direction);
            (row * reading.columns + column) as usize
        };
        let is_known = |at: usize| !reading.hidden.get(at).copied().unwrap_or(true);
        // The page in each row: its first known cell from the edge inwards.
        let inwards: i64 = if edge < low { 1 } else { -1 };
        let rows: Vec<Option<u8>> = (0..across)
            .map(|k| {
                (0..=CAP_LINES as i64)
                    .filter_map(|step| u32::try_from(i64::from(edge) + inwards * step).ok())
                    .filter(|&line| line < lines)
                    .map(|line| index(line, k))
                    .find(|&at| is_known(at))
                    .and_then(|at| reading.cells.get(at).copied())
            })
            .collect();
        let unlike = |at: usize, k: u32| {
            rows.get(k as usize).copied().flatten().is_some_and(|page| {
                reading
                    .cells
                    .get(at)
                    .is_some_and(|&cell| cell.abs_diff(page) > TRACK_DELTA)
            })
        };
        // Which rows hold the bar: those with at least a third of the most
        // track any row holds.
        let mut per_row = vec![0_u64; across as usize];
        for line in low..=high {
            for k in 0..across {
                let at = index(line, k);
                if is_known(at) && unlike(at, k) {
                    per_row[k as usize] += 1;
                }
            }
        }
        let most = per_row.iter().copied().max().unwrap_or(0);
        let in_bar = |k: u32| most > 0 && per_row[k as usize] * 3 >= most;
        let mut track = vec![false; reading.cells.len()];
        let mut weight = vec![0_u64; lines as usize];
        for line in low..=high {
            for k in 0..across {
                let at = index(line, k);
                if is_known(at) && in_bar(k) && unlike(at, k) {
                    track[at] = true;
                    weight[line as usize] += 1;
                }
            }
        }
        // The stretch of lines with the most track is the bar; stretches
        // further apart than a gap are something else (a label).
        let mut best: Option<(u64, u32, u32)> = None;
        let mut current: Option<(u64, u32, u32, u32)> = None;
        for line in low..=high {
            let w = weight[line as usize];
            if w > 0 {
                current = Some(match current {
                    Some((sum, from, _, _)) => (sum + w, from, line, 0),
                    None => (w, line, line, 0),
                });
            } else if let Some((sum, from, to, dead)) = current {
                if dead + 1 > GAP_LINES {
                    if best.is_none_or(|(most, _, _)| sum > most) {
                        best = Some((sum, from, to));
                    }
                    current = None;
                } else {
                    current = Some((sum, from, to, dead + 1));
                }
            }
        }
        if let Some((sum, from, to, _)) = current
            && best.is_none_or(|(most, _, _)| sum > most)
        {
            best = Some((sum, from, to));
        }
        let Some((_, from, to)) = best else {
            return;
        };
        if (to - from + 1) * 2 < lines {
            return;
        }
        self.ends = (from, to);
        let mut live = vec![false; lines as usize];
        for line in 0..lines {
            if line < from || line > to {
                for k in 0..across {
                    track[index(line, k)] = false;
                }
            } else {
                live[line as usize] = weight[line as usize] > 0;
            }
        }
        // The page the bar never covers: off the track, the page's own level
        // (the most common one off the track) to a level or two, and not next
        // to the bar, whose own edge, and the anti-aliased pixels of its round
        // ends, a fill moves. An area drawn closer than a cell to the bar has
        // no such page, and a darkened screen is not seen there.
        let mut counts = [0_u64; 256];
        for (at, &cell) in reading.cells.iter().enumerate() {
            if is_known(at) && !track[at] {
                counts[usize::from(cell)] += reading.weight(at);
            }
        }
        let page_level = (0..256_usize)
            .max_by_key(|&level| counts[level])
            .unwrap_or(0);
        // The page is not what it looks like when it is the track's own level
        // (most of what is off the track is the bar's edge rows), or a blend
        // of the two: it is taken only well away from the track.
        let (mut sum, mut weight_sum) = (0_u64, 0_u64);
        for (at, &cell) in reading.cells.iter().enumerate() {
            if track[at] {
                sum += reading.weight(at) * u64::from(cell);
                weight_sum += reading.weight(at);
            }
        }
        let track_level = usize::try_from(sum / weight_sum.max(1)).unwrap_or(0);
        let page_known = page_level.abs_diff(track_level) > 2 * usize::from(CELL_DELTA);
        let is_page = |at: usize| {
            page_known
                && reading.cells.get(at).is_some_and(|&cell| {
                    usize::from(cell).abs_diff(page_level) <= usize::from(PAGE_DELTA)
                })
        };
        let in_rows: Vec<u32> = (0..across).filter(|&k| in_bar(k)).collect();
        let near = |k: u32| {
            in_rows
                .first()
                .zip(in_rows.last())
                .is_some_and(|(&a, &b)| k + 1 >= a && k <= b + 1)
        };
        let mut page = vec![false; track.len()];
        for line in 0..lines {
            for k in 0..across {
                let at = index(line, k);
                page[at] = is_known(at)
                    && !track[at]
                    && is_page(at)
                    && (line + 1 < from || line > to + 1 || !near(k));
            }
        }
        self.track = track;
        self.page = page;
        self.live = live;
    }

    /// How far the track of line `line` moved between `empty` and `reading`,
    /// in hundredths of a level, on average over the cells known in both that
    /// looked like the empty track at the first reading (a cell of a round
    /// cap or a border is part page or part line, and moves by less when it
    /// fills); `None` when there is none.
    fn drift(&self, empty: &Fingerprint, reading: &Fingerprint, line: u32) -> Option<u64> {
        let direction = self.direction;
        let (mut sum, mut weight) = (0_u64, 0_u64);
        for k in 0..empty.across(direction) {
            let (column, row) = empty.line_cell(line, k, direction);
            let at = (row * empty.columns + column) as usize;
            if let (Some(&a), Some(&b)) = (empty.cells.get(at), reading.cells.get(at))
                && !empty.hidden.get(at).copied().unwrap_or(true)
                && !reading.hidden.get(at).copied().unwrap_or(true)
                && self.on_track(at)
                && i32::from(a).abs_diff(self.empty_level) <= u32::from(CELL_DELTA)
            {
                let w = empty.weight(at);
                sum += w * u64::from(a.abs_diff(b));
                weight += w;
            }
        }
        (weight > 0).then(|| sum * 100 / weight)
    }

    /// Whether the fill has reached the bar's very end: the last line that is
    /// not a round cap or a border has moved nearly as far as the lines
    /// before it. A last line only partly filled has moved by its covered
    /// share, a pixel short of four being three quarters of the way, and a
    /// bar is not full until its fill reaches the end (his words: *"fill
    /// reaches the end"*). Whatever colour the fill is, and however it
    /// changes along the bar, a line that is covered moves about as far as
    /// its neighbours do.
    fn reaches_the_end(&self, empty: &Fingerprint, reading: &Fingerprint) -> bool {
        let mut drifts = [0_u64; 4];
        let mut count = 0;
        for &line in &self.finish {
            // Lines the fill had already filled at the first reading have
            // not moved, and say nothing of how far this one did.
            if line < self.start {
                return true;
            }
            let Some(drift) = self.drift(empty, reading, line) else {
                continue;
            };
            if let Some(slot) = drifts.get_mut(count) {
                *slot = drift;
                count += 1;
            }
        }
        let Some((&last, before)) = drifts[..count].split_last() else {
            return true;
        };
        if before.len() < 2 {
            return true;
        }
        let mut before = before.to_vec();
        before.sort_unstable();
        let middle = before.get(before.len() / 2).copied().unwrap_or(0);
        last * 100 >= middle * REACHES_THE_END_PERCENT
    }

    /// Whether the page around the bar of `reading` changed against `empty`:
    /// more than half of it, by pixels, in cells that moved by more than
    /// [`CELL_DELTA`]. A fill never changes it.
    fn covered(&self, empty: &Fingerprint, reading: &Fingerprint) -> bool {
        let (mut moved, mut known) = (0_u64, 0_u64);
        for (at, _) in self.page.iter().enumerate().filter(|(_, page)| **page) {
            if let (Some(&a), Some(&b)) = (empty.cells.get(at), reading.cells.get(at))
                && !empty.hidden.get(at).copied().unwrap_or(true)
                && !reading.hidden.get(at).copied().unwrap_or(true)
            {
                let weight = empty.weight(at);
                known += weight;
                if a.abs_diff(b) > CELL_DELTA {
                    moved += weight;
                }
            }
        }
        known > 0 && moved * 2 > known
    }

    /// Whether the page around the bar of `reading` looks again as it did in
    /// the last reading before it was covered ([`Self::clear`]): all but a
    /// sixteenth of it, by pixels, within [`CELL_DELTA`]. A cover that goes
    /// in parts is not gone until it is gone: Win+Shift+S darkens the whole
    /// screen and then shows a selection dragged over it bright, and with
    /// most of the page around the bar inside the selection, the darkened
    /// rest of the bar read as a fill (the founder's rig pass of `#178`,
    /// 2026-11-20). The page beside a line of the bar whose track changed
    /// since is passed over, since the fill may have moved on under the cover
    /// and an area drawn with less than a cell of page beside the bar has
    /// page cells that hold the bar's edge; the page at the bar's ends, and
    /// beside the lines that did not change, must be back.
    fn page_back(&self, reading: &Fingerprint) -> bool {
        let Some(clear) = &self.clear else {
            return true;
        };
        let direction = self.direction;
        let (low, high) = self.ends;
        let (mut moved, mut known) = (0_u64, 0_u64);
        for line in 0..clear.lines(direction) {
            if (low..=high).contains(&line) && self.changed(clear, line, reading) == Some(true) {
                continue;
            }
            for k in 0..clear.across(direction) {
                let (column, row) = clear.line_cell(line, k, direction);
                let at = (row * clear.columns + column) as usize;
                if !self.page.get(at).copied().unwrap_or(false) {
                    continue;
                }
                if let (Some(&a), Some(&b)) = (clear.cells.get(at), reading.cells.get(at))
                    && !clear.hidden.get(at).copied().unwrap_or(true)
                    && !reading.hidden.get(at).copied().unwrap_or(true)
                {
                    let weight = clear.weight(at);
                    known += weight;
                    if a.abs_diff(b) > CELL_DELTA {
                        moved += weight;
                    }
                }
            }
        }
        // Nothing to compare is not the page come back (review of `#178`,
        // round 17: page only beside a bar whose every line darkened).
        known > 0 && moved * 16 <= known
    }

    /// Whether a covered bar is due to be learned again while it fills
    /// (`I-496`), and the wait for it kept up: the page around the bar has
    /// held still in its new look for [`RELEARN_AFTER`], in that time the
    /// bar changed with a front that never went back, and the new look is not the old one under
    /// Win+Shift+S ([`Self::darkened`]). A theme switched in the middle of a
    /// fill does all three.
    fn moving_relearn(&mut self, reading: &Fingerprint, at: Duration) -> bool {
        let Some(moving) = self.moving.take() else {
            self.moving = Some(Moving {
                since: at,
                from: reading.clone(),
                front: None,
            });
            return false;
        };
        let restart = || Moving {
            since: at,
            from: reading.clone(),
            front: None,
        };
        // The page holds still in its new look: all but a sixteenth of it,
        // by pixels, within [`CELL_DELTA`] of the wait's first reading. A
        // selection dragged over the page around the bar changes it.
        if !self.page_still(&moving.from, reading) {
            self.moving = Some(restart());
            return false;
        }
        let Some(clear) = self.clear.clone() else {
            self.moving = Some(restart());
            return false;
        };
        let (low, high) = self.ends;
        // The furthest of the bar's lines (in fill order) that changed since
        // the wait began: a fill's front never goes back, and an
        // indeterminate bar's block returns to the start end at every sweep.
        let last = (low..=high)
            .rev()
            .find(|&line| self.changed(&moving.from, line, reading) == Some(true));
        if last.is_some_and(|line| moving.front.is_some_and(|front| line < front)) {
            self.moving = Some(restart());
            return false;
        }
        let front = last.or(moving.front);
        let due = front.is_some()
            && at.saturating_sub(moving.since) >= RELEARN_AFTER
            // Win+Shift+S darkens everything by one factor (the rig trace of
            // 2026-11-20: page, track, fill and border all to about 0.4); a
            // theme turns the track another colour. Under the overlay, a bar
            // filling on would be learned dark, and a selection dragged over
            // it afterwards read as a fill.
            && !self.darkened(&clear, reading);
        self.moving = Some(Moving { front, ..moving });
        due
    }

    /// Whether `reading` is `clear` under Win+Shift+S rather than a new page,
    /// judged on the cells that held still since the cover began
    /// ([`Self::cover_from`]): what the bar filled under the cover has
    /// changed since, and drops out. The page around the bar is darkened by
    /// one factor below nine tenths (its median, by pixels, over the cells
    /// bright enough to tell one), each of its cells either so darkened
    /// (within [`CELL_DELTA`] and a twentieth) or
    /// shown as it was (inside a selection), all but a sixteenth of it; and
    /// the bar's track is darkened by that same factor more than it is
    /// turned any other colour. The rig trace of 2026-11-20 darkened page,
    /// track, fill and border alike to about 0.4. A theme turns the track
    /// another colour, and leaves the fill as it was or turns it another
    /// colour too; a selection shows what it covers as it was, which counts
    /// for neither. A page that got brighter is never darkened. With less
    /// than an eighth of the bar's track to judge by, or no first reading of
    /// the cover, it is taken as darkened: unknown is not a new page.
    fn darkened(&self, clear: &Fingerprint, reading: &Fingerprint) -> bool {
        self.darkened_judged(clear, reading, false).unwrap_or(true)
    }

    /// [`Self::darkened`] with its unknown kept apart: `None` where it takes
    /// too little to judge by as darkened. With `track_factor`, a page too
    /// dark to give the factor takes it from the bar's track and fill (the
    /// still relearn only: [`Self::moving_relearn`] keeps the page's factor,
    /// whose unknown it already takes as darkened). A wholly still area is learned
    /// again only when it is judged NOT darkened or cannot be judged
    /// (`I-493`'s wait); Win+Shift+S's frozen picture is judged darkened.
    fn darkened_judged(
        &self,
        clear: &Fingerprint,
        reading: &Fingerprint,
        track_factor: bool,
    ) -> Option<bool> {
        let from = self.cover_from.as_ref()?;
        let delta = u64::from(CELL_DELTA);
        let still = |at: usize| {
            let known = |print: &Fingerprint| !print.hidden.get(at).copied().unwrap_or(true);
            match (
                clear.cells.get(at),
                from.cells.get(at),
                reading.cells.get(at),
            ) {
                (Some(&c), Some(&f), Some(&r))
                    if known(clear)
                        && known(from)
                        && known(reading)
                        && f.abs_diff(r) <= CELL_DELTA =>
                {
                    Some((u64::from(c), u64::from(r), reading.weight(at)))
                }
                _ => None,
            }
        };
        let page: Vec<(u64, u64, u64)> = (0..reading.cells.len())
            .filter(|&at| self.page.get(at).copied().unwrap_or(false))
            .filter_map(still)
            .collect();
        // An overlay only darkens: a page that is brighter now is a new one
        // (a dark page switched to light, whose page is too dark below to
        // tell a factor by).
        let (mut was, mut now, mut weight) = (0_u64, 0_u64, 0_u64);
        for &(c, r, w) in &page {
            was += w * c;
            now += w * r;
            weight += w;
        }
        if weight > 0 && now > was + weight * delta {
            return Some(false);
        }
        let mut ratios: Vec<(u64, u64)> = page
            .iter()
            .filter(|&&(c, _, _)| c >= 32)
            .map(|&(c, r, w)| (r * 1000 / c, w))
            .collect();
        // A page too dark to tell a factor by (a dark theme's page sits near
        // level 23): the bar's track and fill, where they held still and
        // changed, give it instead (review of `#186`, round 4: a frozen overlay on a dark page
        // was otherwise unknown, and learned).
        // With no page to see at all (an area drawn tight over the bar), a
        // theme whose fill turns darker by one factor (dark to light) looks
        // like the overlay on the track alone, once the fill has moved on
        // over the rest. Win+Shift+S's picture is frozen: nothing in it has
        // changed since the cover began. Only that is judged on the track
        // alone; a tight area whose reading moved since is unknown (the
        // `I-497` tight-area switch, and review of `#189` round 5).
        if track_factor && page.is_empty() && from.differs_by(reading, CELL_DELTA, 0) {
            return None;
        }
        if track_factor && ratios.is_empty() {
            ratios = (0..reading.cells.len())
                .filter(|&at| self.on_track(at) && !self.page.get(at).copied().unwrap_or(false))
                .filter_map(still)
                // Shown as it was (inside a selection) tells no factor.
                .filter(|&(c, r, _)| c >= 32 && c.abs_diff(r) > delta)
                .map(|(c, r, w)| (r * 1000 / c, w))
                .collect();
        }
        ratios.sort_unstable();
        let half = ratios.iter().map(|&(_, w)| w).sum::<u64>() / 2;
        let mut seen = 0;
        let factor = ratios.iter().find_map(|&(ratio, w)| {
            seen += w;
            (seen > half).then_some(ratio)
        })?;
        if factor >= 900 {
            return Some(false);
        }
        // Within [`CELL_DELTA`] and a twentieth of the darkened level: a
        // cell that mixes two colours darkens a few levels off one factor.
        let dim = |c: u64, r: u64| {
            let darkened = c * factor / 1000;
            darkened.abs_diff(r) <= delta + darkened / 20
        };
        let (mut off, mut known) = (0_u64, 0_u64);
        for &(c, r, w) in &page {
            known += w;
            if !dim(c, r) && c.abs_diff(r) > delta {
                off += w;
            }
        }
        if off * 16 > known {
            return Some(false);
        }
        // The evidence: the bar's track where it held still since the cover
        // began (the old fill and the track the fill has not reached), bright
        // enough that darkening shows. Darkened by the page's factor counts
        // for the overlay; any other colour, for a new page; as it was, for
        // neither (a selection shows it so, and a theme may keep its fill's
        // colour).
        let (low, high) = self.ends;
        let direction = self.direction;
        let (mut darker, mut other, mut track) = (0_u64, 0_u64, 0_u64);
        for line in low..=high {
            for k in 0..reading.across(direction) {
                let (column, row) = reading.line_cell(line, k, direction);
                let at = (row * reading.columns + column) as usize;
                if self.on_track(at)
                    && !self.page.get(at).copied().unwrap_or(false)
                    && !reading.hidden.get(at).copied().unwrap_or(true)
                {
                    track += reading.weight(at);
                }
            }
            for k in 0..reading.across(direction) {
                let (column, row) = reading.line_cell(line, k, direction);
                let at = (row * reading.columns + column) as usize;
                if !self.on_track(at) || self.page.get(at).copied().unwrap_or(false) {
                    continue;
                }
                if let Some((c, r, w)) = still(at)
                    && c >= 32
                    && c.abs_diff(r) > delta
                {
                    if dim(c, r) {
                        darker += w;
                    } else {
                        other += w;
                    }
                }
            }
        }
        // Too little to judge by (a bar nearly full, its old fill and the
        // track beyond both a sliver): unknown, so not a new page.
        if (darker + other) * 8 < track {
            return None;
        }
        Some(darker > other)
    }

    /// Whether the fill reached the bar's end under the cover (review of
    /// `#186`, rounds 1 and 2): its last line that is not a cap or a border
    /// has changed since the cover began ([`Self::cover_from`]) and looks
    /// unlike it did before the cover ([`Self::clear`]), when it was still
    /// empty track. A Win+Shift+S selection held over the bar's end shows it
    /// as it was before the cover, so it is not finished; a fill that reached
    /// the end, in a new theme or under the overlay, is, and either way the
    /// bar is full. Such a bar is not learned again, by either wait: learned
    /// full, it reads as empty and its end never comes (the founder's checks
    /// of 2026-11-25, a bar left full after a theme switch). It is learned
    /// once it empties again and holds still.
    fn finished_under_cover(&self, reading: &Fingerprint) -> bool {
        self.finish.last().is_some_and(|&line| {
            let since = |print: &Option<Fingerprint>| {
                print
                    .as_ref()
                    .is_some_and(|print| self.changed(print, line, reading) == Some(true))
            };
            since(&self.cover_from) && since(&self.clear)
        })
    }

    /// Whether `reading`, which reads as a full bar, shows the fill going on
    /// from where it stood at the last reading (`I-497`, the founder's option
    /// (c) of 2026-11-26): the first line past the old front
    /// ([`Self::front_line`]) look like the fill behind it: at least a quarter
    /// of up to [`JOIN_LINES`] whole lines past the front are within
    /// [`EMPTY_DELTA`] by level of the median of as many lines behind it,
    /// and more than [`GAP_LINES`] lines past it are there to judge by, so
    /// that the break between a segmented bar's blocks does not count. A real fill, gradients included, is
    /// continuous there; a theme switch shows the new empty track past the
    /// old front, unlike the new fill behind it. A line's level is its
    /// average over the track, so a striped fill's stripes do not count.
    /// True whenever it cannot be judged: no old front (a bar placed empty),
    /// the old front at the bar's finish already, or a line with nothing
    /// known. Known limit, the trade the founder accepted with option (a):
    /// a fill whose text changes at the old front in the same reading can be
    /// refused and is then read as a cover; measured, a light bar with text
    /// inside jumping from 60 % to its end in one reading on a tight area,
    /// whose full bar is then lost, since the picture it settles on cannot be
    /// told from a theme switch on a paused bar.
    fn joins_the_fill(&self, reading: &Fingerprint) -> bool {
        let Some(old) = self.front_line else {
            return true;
        };
        let (low, high) = self.ends;
        // Past the old front only up to the bar's finish: its last lines may
        // be caps or a border, unlike the lines inside.
        let end = self
            .finish
            .first()
            .map_or(high, |&first| first.saturating_sub(1));
        let whole = |line: &u32| self.is_live(*line) && !self.is_odd(*line);
        let levels = |lines: Vec<u32>| -> Vec<i32> {
            lines
                .into_iter()
                .filter_map(|line| self.level(reading, line))
                .collect()
        };
        let mut behind = levels((low..old).rev().filter(whole).take(JOIN_LINES).collect());
        let ahead = levels((old + 1..=end).filter(whole).take(JOIN_LINES).collect());
        behind.sort_unstable();
        let Some(&fill) = behind.get(behind.len() / 2) else {
            return true;
        };
        // No more lines past the front than a segmented bar's break between
        // blocks: they may all be that break, which says nothing.
        if ahead.len() <= GAP_LINES as usize {
            return true;
        }
        // Refused only when under a quarter of them look like the fill: a
        // theme switch shows the new empty track on every one, a segmented
        // bar's break is at most two of four.
        let like = ahead
            .iter()
            .filter(|&&level| level.abs_diff(fill) <= EMPTY_DELTA)
            .count();
        like * 4 >= ahead.len()
    }

    /// The full bar of [`Self::finished_under_cover`]: reported once, when
    /// this fill has not reported it yet.
    fn report_full(&mut self) -> Option<Event> {
        self.held = [None; MARKS];
        if self.reported < 100 {
            self.reported = 100;
            return Some(Event::Filled);
        }
        None
    }

    /// The full bar of a fill that finished under a cover, reported, and
    /// the bar known to be full in `reading` from now on ([`Self::full`]).
    fn full_under_cover(&mut self, reading: Fingerprint) -> Option<Event> {
        let event = self.report_full();
        self.enter_full(reading);
        self.relearned = self.relearned.wrapping_add(1);
        event
    }

    /// Known to be full in `reading` ([`Self::full`]): no cover, no wait,
    /// nothing waiting to be reported, and the full bar counted as reported.
    fn enter_full(&mut self, reading: Fingerprint) {
        self.held = [None; MARKS];
        self.reported = 100;
        self.seen = 100;
        self.covering = false;
        self.cover_from = None;
        self.still = None;
        self.moving = None;
        self.attached = None;
        self.pending = None;
        self.front_line = None;
        self.clear = Some(reading.clone());
        self.full = Some(reading);
    }

    /// Whether the page around the bar of `reading` looks as it did in
    /// `from`: all but a sixteenth of it, by pixels, within [`CELL_DELTA`].
    fn page_still(&self, from: &Fingerprint, reading: &Fingerprint) -> bool {
        let (mut moved, mut known) = (0_u64, 0_u64);
        for (at, _) in self.page.iter().enumerate().filter(|(_, page)| **page) {
            if let (Some(&a), Some(&b)) = (from.cells.get(at), reading.cells.get(at))
                && !from.hidden.get(at).copied().unwrap_or(true)
                && !reading.hidden.get(at).copied().unwrap_or(true)
            {
                let weight = from.weight(at);
                known += weight;
                if a.abs_diff(b) > CELL_DELTA {
                    moved += weight;
                }
            }
        }
        known > 0 && moved * 16 <= known
    }

    /// Whether any page lies on a line beyond the bar's ends, which
    /// [`Self::page_back`] always compares.
    fn has_end_page(&self) -> bool {
        let Some(empty) = &self.empty else {
            return false;
        };
        let direction = self.direction;
        let (low, high) = self.ends;
        (0..empty.lines(direction))
            .filter(|line| !(low..=high).contains(line))
            .any(|line| {
                (0..empty.across(direction)).any(|k| {
                    let (column, row) = empty.line_cell(line, k, direction);
                    self.page
                        .get((row * empty.columns + column) as usize)
                        .copied()
                        .unwrap_or(false)
                })
            })
    }

    /// How far `reading` shows the bar filled against `empty`, in percent of
    /// its length, and whether it is full; `None` when the page around it
    /// changed ([`Self::covered`]). A line with nothing known in it (under
    /// the area's own border or mark, with *Show UP-TAKE in screen
    /// recordings* on, or under one of UP-TAKE's windows) is passed over: it
    /// neither stops the run nor counts in the length.
    fn progress(
        &self,
        empty: &Fingerprint,
        reading: &Fingerprint,
    ) -> Option<(u8, bool, Option<u32>)> {
        if self.covered(empty, reading) {
            return None;
        }
        let (low, high) = self.ends;
        let direction = self.direction;
        let (mut run, mut total, mut gap) = (0_u64, 0_u64, 0_u64);
        // The last line the run took: the fill's front, which a cell counts
        // as filled once part of it moved.
        let mut front = 0_u64;
        // The line the run last took: the fill's front line (`I-497`).
        let mut front_line = None;
        // How many lines in a row since the last filled one have not moved:
        // a few are a gap in the bar the first reading could not show (the
        // break between blocks, when there was no margin to tell it from),
        // more are the unfilled rest of it.
        let mut unfilled = 0_u32;
        let mut stopped = false;
        let mut any = false;
        // The front line's drift as a share of the line before it, in
        // percent, and the last filled line's drift.
        let (mut front_share, mut behind) = (None::<u64>, None::<u64>);
        // The last line of the bar the first reading knew, and the last the
        // reading knows (review of `#170`, round 6: a card over the far end
        // must not let the bar read full early).
        let (mut last_empty, mut last_now) = (None, None);
        for line in low..=high {
            let length = empty.length(line, direction);
            if !self.is_live(line) {
                // A gap in the bar: it counts in the length, and in the run
                // when a filled line follows.
                total += length;
                gap += length;
                continue;
            }
            if empty
                .line_share(line, empty, line, direction, |_, _| true)
                .is_some()
            {
                last_empty = Some(line);
            }
            let Some(changed) = self.changed(empty, line, reading) else {
                continue;
            };
            last_now = Some(line);
            total += length;
            // A line filled at the first reading while it still looks unlike
            // the empty track (a gradient or a stripe moves under a growing
            // fill, so it need not look as it did); any other when it no
            // longer looks like its empty self.
            let filled = if line < self.start {
                self.level(reading, line)
                    .is_none_or(|level| level.abs_diff(self.empty_level) > EMPTY_DELTA)
            } else {
                changed
            };
            if filled {
                if !stopped {
                    run += gap + length;
                    front = length;
                    front_line = Some(line);
                    // How far the front line moved against the line before
                    // it: the share of it the fill covers.
                    let drift = self.drift(empty, reading, line);
                    front_share = match (drift, behind) {
                        (Some(now), Some(before)) if before > 0 => {
                            Some((now * 100 / before).min(100))
                        }
                        _ => None,
                    };
                    behind = drift;
                    any = true;
                }
                gap = 0;
                unfilled = 0;
            } else if self.is_odd(line) {
                // A border or a cap that has not changed is not the bar's
                // fill: passed over, as a gap is.
                gap += length;
            } else {
                unfilled += 1;
                gap += length;
                if unfilled > GAP_LINES {
                    stopped = true;
                }
            }
        }
        // A percentage is never reported early: the front line may be only
        // partly filled (review of `#170`, round 5: at 97 of 200 pixels the
        // front cell made 50%), so it counts by the share of it the fill
        // covers, rounded down to whole pixels and less one, and not at all
        // when that share cannot be told. At most a pixel or two late on a
        // flat fill, a cell on any other (the founder's rig pass of `#178`,
        // 2026-11-20: a 50% mark came at about 54%).
        let front_part = front_share.map_or(0, |share| (front * share / 100).saturating_sub(1));
        let counted = run.saturating_sub(front) + front_part;
        let full = !stopped
            && unfilled == 0
            && any
            && last_empty == last_now
            && self.reaches_the_end(empty, reading);
        let percent = u8::try_from((counted * 100 / total.max(1)).min(100)).unwrap_or(100);
        Some((if full { 100 } else { percent.min(99) }, full, front_line))
    }

    /// Takes one reading, made at `at`, and says whether it is a moment worth
    /// reporting.
    fn observe(&mut self, reading: Fingerprint, at: Duration) -> Option<Event> {
        if !self.auto {
            return self.observe_one(reading, at);
        }
        let resized = self.empty.as_ref().is_some_and(|empty| {
            (empty.columns, empty.rows, empty.edge) != (reading.columns, reading.rows, reading.edge)
        });
        if self.empty.is_none() || resized {
            // Never learned under one of UP-TAKE's own windows (review of
            // `#179`, round 6): the ends are tried from the next clear reading.
            if reading.windowed {
                self.rivals.clear();
                return None;
            }
            // The axis from the area's shape, and its ends learned: a square
            // area tries all four (review of `#180`, round 4).
            let ends: &[Direction] = if reading.columns > reading.rows {
                &[Direction::LeftToRight, Direction::RightToLeft]
            } else if reading.rows > reading.columns {
                &[Direction::TopToBottom, Direction::BottomToTop]
            } else {
                &[
                    Direction::LeftToRight,
                    Direction::RightToLeft,
                    Direction::TopToBottom,
                    Direction::BottomToTop,
                ]
            };
            self.direction = ends[0];
            self.rivals = ends[1..]
                .iter()
                .map(|&direction| {
                    let mut rival = Self {
                        direction,
                        marks: self.marks,
                        ..Self::default()
                    };
                    rival.learn(reading.clone());
                    rival
                })
                .collect();
            self.learn(reading);
            self.leading = (None, 0, 0, at);
            return None;
        }
        if self.rivals.is_empty() {
            return self.observe_one(reading, at);
        }
        let mut rivals = std::mem::take(&mut self.rivals);
        let before: Vec<u8> = std::iter::once(self.reported)
            .chain(rivals.iter().map(|rival| rival.reported))
            .collect();
        let relearned: Vec<u32> = std::iter::once(self.relearned)
            .chain(rivals.iter().map(|rival| rival.relearned))
            .collect();
        let mut events = vec![self.observe_one(reading.clone(), at)];
        for rival in &mut rivals {
            events.push(rival.observe_one(reading.clone(), at));
        }
        let count = events.len();
        // One cover for every end while undecided (`I-501`): an end that
        // learns the bar again from what a cover left, or finds the fill
        // finished under it, decides for all, from this same reading. Read
        // alone, the end with no front took a theme switch for a full bar and
        // held the others' cover open, and the full bar that ended it was
        // dropped with everything else read under it.
        if let Some(end) =
            (0..count).find(|&end| Self::end(self, &mut rivals, end).relearned != relearned[end])
        {
            let full = Self::end(self, &mut rivals, end).full.clone();
            for other in (0..count).filter(|&other| other != end) {
                let bar = Self::end(self, &mut rivals, other);
                match &full {
                    Some(picture) => bar.enter_full(picture.clone()),
                    None => bar.learn(reading.clone()),
                }
            }
            for end in 0..count {
                Self::end(self, &mut rivals, end).pending = None;
            }
            self.leading = (None, 0, 0, at);
            self.rivals = rivals;
            return events[end];
        }
        // Nothing is taken from a covered reading, the choice of end
        // included: the lead and what any end waits to report start again
        // (review of `#180`, round 3: a lead run out under Win+Shift+S
        // released a waiting percentage).
        if (0..count).any(|end| Self::end(self, &mut rivals, end).covering) {
            self.leading = (None, 0, 0, at);
            for end in 0..count {
                Self::end(self, &mut rivals, end).drop_pending();
            }
            self.rivals = rivals;
            return None;
        }
        // A moment an end reports while undecided waits for it to be taken.
        for (end, (event, from)) in events.into_iter().zip(before).enumerate() {
            let bar = Self::end(self, &mut rivals, end);
            if event.is_some() {
                if bar.pending.is_none() {
                    bar.pending_from = from;
                }
                bar.pending = event;
            }
        }
        // A bar every end reads as full is full, from whichever end it
        // filled: one that jumps from empty to full in a reading leaves the
        // ends tied for good (review of `#180`, round 1). Reported, and no
        // end taken: the next fill decides (round 2, which found the first
        // end tried kept for good).
        if (0..count).all(|end| Self::end(self, &mut rivals, end).pending == Some(Event::Filled)) {
            self.leading = (None, 0, 0, at);
            for rival in &mut rivals {
                rival.pending = None;
            }
            self.rivals = rivals;
            return self.pending.take();
        }
        let grown: Vec<bool> = (0..count)
            .map(|end| {
                let bar = Self::end(self, &mut rivals, end);
                bar.seen >= bar.first.saturating_add(AUTO_GROWTH)
            })
            .collect();
        let lead = match grown.iter().filter(|grew| **grew).count() {
            1 => grown.iter().position(|grew| *grew),
            _ => None,
        };
        self.leading = match (lead, self.leading) {
            (Some(now), (Some(was), rises, last, since)) if now == was => {
                let seen = Self::end(self, &mut rivals, now).seen;
                if seen > last {
                    (lead, rises.saturating_add(1), seen, since)
                } else if seen < last {
                    // A fill does not fall back: start counting again.
                    (lead, 0, seen, at)
                } else {
                    (lead, rises, last, since)
                }
            }
            (Some(now), _) => (lead, 0, Self::end(self, &mut rivals, now).seen, at),
            (None, _) => (None, 0, 0, at),
        };
        // Every other end exactly where it began: a lead held that long is a
        // fill. Not when another end moved at all: read from the wrong end, a
        // striped or shimmering bar placed part full holds a steady false lead
        // while the right end creeps up (`tests/bar_fixtures.rs` with
        // `BAR_DIRECTION=auto` fails on those styles' `again` runs without
        // this condition).
        let taken = match self.leading {
            (Some(leader), rises, _, since) => {
                let others_still = (0..count).filter(|end| *end != leader).all(|end| {
                    let bar = Self::end(self, &mut rivals, end);
                    bar.seen == bar.first
                });
                (rises >= AUTO_RISES || (at.saturating_sub(since) >= AUTO_LEAD && others_still))
                    .then_some(leader)
            }
            _ => None,
        };
        match taken {
            Some(0) => {
                // This end: taken, and what it reports from now on counts.
                self.leading = (None, 0, 0, at);
                self.pending.take()
            }
            Some(end) => {
                // Another end takes over.
                let mut winner = rivals.swap_remove(end - 1);
                winner.auto = true;
                winner.leading = (None, 0, 0, at);
                let pending = winner.pending.take();
                *self = winner;
                pending
            }
            None => {
                self.rivals = rivals;
                None
            }
        }
    }

    /// End `end` of an undecided [`Direction::Auto`]: 0 is this one, the
    /// rest its rivals, taken out of it while it reads.
    fn end<'a>(me: &'a mut Self, rivals: &'a mut [Self], end: usize) -> &'a mut Self {
        match end.checked_sub(1).and_then(|at| rivals.get_mut(at)) {
            Some(rival) => rival,
            None => me,
        }
    }

    /// Drops the moment this end waits to report while [`Direction::Auto`]
    /// decides, and what it had reported goes back to before it.
    fn drop_pending(&mut self) {
        if self.pending.take().is_some() {
            self.reported = self.pending_from;
        }
    }

    /// [`Self::observe`] for one end.
    fn observe_one(&mut self, reading: Fingerprint, at: Duration) -> Option<Event> {
        let Some(mut empty) = self.empty.take() else {
            // Learned from a reading with none of UP-TAKE's own windows over
            // the area; until then, nothing (review of `#179`, round 6).
            if !reading.windowed {
                self.learn(reading);
            }
            return None;
        };
        if (empty.columns, empty.rows, empty.edge) != (reading.columns, reading.rows, reading.edge)
        {
            // Resized: another bar, as far as the lines go.
            if !reading.windowed {
                self.learn(reading);
            }
            return None;
        }
        // A fill that finished under a cover is full: nothing is read until
        // the bar empties, and it is learned again from that reading (`I-500`).
        if let Some(full) = self.full.clone() {
            self.empty = Some(empty);
            if reading.windowed {
                return None;
            }
            let emptied = self
                .finish
                .iter()
                .any(|&line| self.changed(&full, line, &reading) == Some(true));
            if !emptied {
                self.cover_from = None;
                return None;
            }
            // Win+Shift+S darkens the full bar by one factor, and so does a
            // dark bar that empties: told apart by time, since the overlay's
            // picture is frozen and the next fill moves. A picture that is
            // judged not darkened is learned at once.
            let first = self
                .cover_from
                .get_or_insert_with(|| reading.clone())
                .clone();
            let darkened = self.darkened_judged(&full, &reading, true) != Some(false);
            if darkened && !first.differs_by(&reading, CELL_DELTA, 0) {
                return None;
            }
            self.learn(reading);
            self.relearned = self.relearned.wrapping_add(1);
            return None;
        }
        // What lay under one of UP-TAKE's own windows at the first reading is
        // learned at its first sight, as the other choices do.
        empty.learn(&reading);
        let mut covered = if self.covering {
            !self.page_back(&reading)
        } else {
            self.covered(&empty, &reading)
        };
        let mut progress = if covered {
            None
        } else {
            self.progress(&empty, &reading)
        };
        // A jump to a full bar whose new lines do not look like the fill
        // behind the old front is something over the bar, not a fill
        // (`I-497`): with less than a cell of page round the bar,
        // [`Self::covered`] has nothing to compare, and a theme switch, which
        // changes every line in one reading, read as the fill reaching the
        // end. It is taken as a cover, so the waits for a new page apply.
        // Only where no page was learned: with page round the bar,
        // [`Self::covered`] already tells a page that changed from a fill,
        // and the rule's accepted trade must not reach such an area (review
        // of `#189`, round 3).
        if matches!(progress, Some((_, true, _)))
            && self.reported < 100
            && !self.page.iter().any(|&page| page)
            && !self.joins_the_fill(&reading)
        {
            covered = true;
            progress = None;
        }
        if covered {
            if !self.covering || self.cover_from.is_none() {
                self.cover_from = Some(reading.clone());
            }
        } else {
            self.cover_from = None;
        }
        self.covering = covered;
        self.empty = Some(empty);
        if covered {
            // A page that stays changed and still is a new page (`I-493`).
            // Never from a reading with one of UP-TAKE's own windows over the
            // area: the bar would keep that hole when it goes. Such a reading
            // neither starts nor keeps the wait, which is timed from the first
            // reading after it, so what the window hid is seen still too
            // (reviews of `#179`, rounds 2 to 6; round 6 moved the rule from
            // comparing hidden cells to the host's word on its windows).
            let whole = !reading.windowed;
            let since = match &self.still {
                _ if !whole => {
                    self.still = None;
                    at
                }
                // The whole area, the bar too: a snipping selection dragged
                // slowly along the bar leaves the page around it as it was,
                // and was learned as the bar (a fill and that drag look
                // alike). A theme switched in the middle of a fill is learned
                // once the bar stops.
                Some((since, from)) if !from.differs_by(&reading, CELL_DELTA, 0) => *since,
                _ => {
                    self.still = Some((at, reading.clone()));
                    at
                }
            };
            // Win+Shift+S's frozen picture is wholly still too, and is not a
            // new page however long it stays open (the founder's rig pass of
            // `#186`, 2026-11-30: learned from it, the area never read again).
            let darkened = self
                .clear
                .clone()
                .is_some_and(|clear| self.darkened_judged(&clear, &reading, true) == Some(true));
            if whole && darkened {
                // Under the overlay the wait starts again, so the host wakes
                // after another RELEARN_AFTER rather than every 50 ms while
                // the overlay stays open (review of `#186`, round 4).
                self.still = Some((at, reading.clone()));
            }
            if whole && !darkened && at.saturating_sub(since) >= RELEARN_AFTER {
                if self.finished_under_cover(&reading) {
                    return self.full_under_cover(reading);
                }
                self.learn(reading);
                self.held = [None; MARKS];
                self.relearned = self.relearned.wrapping_add(1);
                return None;
            }
            // The same page, changed for good while the bar fills (`I-496`):
            // the bar is never still, so the wait above never ends.
            if whole && self.moving_relearn(&reading, at) {
                if self.finished_under_cover(&reading) {
                    return self.full_under_cover(reading);
                }
                let reported = self.reported;
                self.learn(reading);
                self.relearned = self.relearned.wrapping_add(1);
                // What the fill reported before the page changed stays
                // reported, and a percentage it passed during the wait is
                // reported now, a little late, rather than lost.
                self.reported = self.reported.min(reported);
                #[cfg(test)]
                {
                    self.relearned_mid_fill += 1;
                }
                return None;
            }
            if !whole {
                self.moving = None;
            }
        } else {
            self.still = None;
            self.moving = None;
            self.clear = Some(reading);
        }
        // Something over the area, not a fill: nothing is taken from it, and
        // a percentage waiting out its calm starts it again, since the bar was
        // not seen holding it (review of `#178`, finding 2).
        let Some((percent, full, front_line)) = progress else {
            self.held = [None; MARKS];
            self.attached = None;
            return None;
        };
        self.seen = percent;
        self.front_line = if full { None } else { front_line };
        if percent == 0 {
            self.attached = None;
        } else if self.attached.is_none() {
            self.attached = Some(at);
        }
        let steady = self
            .attached
            .is_some_and(|since| at.saturating_sub(since) >= STEADY_FILL);
        if u16::from(percent) * 2 < u16::from(self.reported) {
            // The bar emptied: a new fill.
            self.reported = percent;
        }
        if full {
            self.held = [None; MARKS];
            if self.reported < 100 {
                self.reported = 100;
                return Some(Event::Filled);
            }
            return None;
        }
        // Each percentage not yet reported that the bar is at: since when it
        // has been, and whether that is long enough.
        let reported = self.reported;
        let mut reach = None;
        for (mark, held) in self.marks.iter().copied().zip(self.held.iter_mut()) {
            if mark <= reported || mark > percent {
                *held = None;
            } else {
                let since = *held.get_or_insert(at);
                if (steady || at.saturating_sub(since) >= MARK_CALM)
                    && reach.is_none_or(|best| mark > best)
                {
                    reach = Some(mark);
                }
            }
        }
        let mark = reach?;
        self.reported = mark;
        // Only the percentages at or below the one reported are done: a higher
        // one already waiting keeps its own calm (review of `#178`, round 8).
        for (other, held) in self.marks.iter().copied().zip(self.held.iter_mut()) {
            if other <= mark {
                *held = None;
            }
        }
        Some(Event::Reached(mark))
    }
}

impl Fingerprint {
    /// How many lines a bar filling in `direction` has: columns of cells for
    /// one that fills sideways, rows for one that fills up or down.
    const fn lines(&self, direction: Direction) -> u32 {
        match direction {
            Direction::Auto | Direction::LeftToRight | Direction::RightToLeft => self.columns,
            Direction::TopToBottom | Direction::BottomToTop => self.rows,
        }
    }

    /// How many cells across one line.
    const fn across(&self, direction: Direction) -> u32 {
        match direction {
            Direction::Auto | Direction::LeftToRight | Direction::RightToLeft => self.rows,
            Direction::TopToBottom | Direction::BottomToTop => self.columns,
        }
    }

    /// The column and row of the `k`th cell across line `line`, lines
    /// counted from the end the bar fills from.
    const fn line_cell(&self, line: u32, k: u32, direction: Direction) -> (u32, u32) {
        match direction {
            Direction::Auto | Direction::LeftToRight => (line, k),
            Direction::RightToLeft => (self.columns - 1 - line, k),
            Direction::TopToBottom => (k, line),
            Direction::BottomToTop => (k, self.rows - 1 - line),
        }
    }

    /// How many pixels long line `line` is along the bar: [`CELL`], less for
    /// the region's edge line.
    fn length(&self, line: u32, direction: Direction) -> u64 {
        let (column, row) = self.line_cell(line, 0, direction);
        let length = match direction {
            Direction::Auto | Direction::LeftToRight | Direction::RightToLeft
                if column + 1 == self.columns =>
            {
                self.edge.0
            }
            Direction::TopToBottom | Direction::BottomToTop if row + 1 == self.rows => self.edge.1,
            _ => CELL,
        };
        u64::from(length)
    }

    /// The pixels-weighted sum of how far the cells of line `line` of `self`
    /// are from those of line `theirs` of `other`, and the pixels compared:
    /// the cells known in both that `include` takes. `None` when none was.
    fn line_share_by(
        &self,
        line: u32,
        other: &Self,
        theirs: u32,
        direction: Direction,
        include: impl Fn(usize, usize) -> bool,
    ) -> Option<(u64, u64)> {
        let (mut known, mut sum) = (0_u64, 0_u64);
        for k in 0..self.across(direction) {
            let index =
                |(column, row): (u32, u32), grid: &Self| (row * grid.columns + column) as usize;
            let (a, b) = (
                index(self.line_cell(line, k, direction), self),
                index(other.line_cell(theirs, k, direction), other),
            );
            let (Some(&a_cell), Some(&b_cell)) = (self.cells.get(a), other.cells.get(b)) else {
                continue;
            };
            if self.hidden.get(a).copied().unwrap_or(true)
                || other.hidden.get(b).copied().unwrap_or(true)
                || !include(a, b)
            {
                continue;
            }
            let weight = self.weight(a);
            known += weight;
            sum += weight * u64::from(a_cell.abs_diff(b_cell));
        }
        (known > 0).then_some((sum, known))
    }

    /// How many pixels of line `line` of `self` sit in cells that moved by
    /// more than [`CELL_DELTA`] against line `theirs` of `other`, and how
    /// many were compared: the cells known in both that `include` takes,
    /// given each side's cell index. `None` when none was compared.
    fn line_share(
        &self,
        line: u32,
        other: &Self,
        theirs: u32,
        direction: Direction,
        include: impl Fn(usize, usize) -> bool,
    ) -> Option<(u64, u64)> {
        let (mut known, mut moved) = (0_u64, 0_u64);
        for k in 0..self.across(direction) {
            let index =
                |(column, row): (u32, u32), grid: &Self| (row * grid.columns + column) as usize;
            let (a, b) = (
                index(self.line_cell(line, k, direction), self),
                index(other.line_cell(theirs, k, direction), other),
            );
            let (Some(&a_cell), Some(&b_cell)) = (self.cells.get(a), other.cells.get(b)) else {
                continue;
            };
            if self.hidden.get(a).copied().unwrap_or(true)
                || other.hidden.get(b).copied().unwrap_or(true)
                || !include(a, b)
            {
                continue;
            }
            let weight = self.weight(a);
            known += weight;
            if a_cell.abs_diff(b_cell) > CELL_DELTA {
                moved += weight;
            }
        }
        (known > 0).then_some((moved, known))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CELL, CELL_DELTA, Detector, Event, Fingerprint, SETTLE_READINGS, Watch, leave_out,
    };
    use crate::bitmap::RgbaBitmap;
    use crate::geometry::Rect;
    use crate::geometry::Size;

    /// A `width` by `height` bitmap of one grey level.
    fn grey(width: u32, height: u32, level: u8) -> RgbaBitmap {
        let pixels = [level, level, level, 255].repeat((width * height) as usize);
        RgbaBitmap::from_pixels(Size::new(width, height), pixels).unwrap_or_else(|| {
            RgbaBitmap::transparent(Size::new(1, 1)).unwrap_or_else(|| unreachable!())
        })
    }

    /// `base` with the rectangle `x, y, w, h` painted `level`.
    fn with_patch(
        mut base: RgbaBitmap,
        (x, y, w, h): (u32, u32, u32, u32),
        level: u8,
    ) -> RgbaBitmap {
        let width = base.width();
        let pixels = base.pixels_mut();
        for row in y..y + h {
            for column in x..x + w {
                let at = ((row * width + column) * 4) as usize;
                pixels[at..at + 3].copy_from_slice(&[level, level, level]);
            }
        }
        base
    }

    fn print(bitmap: &RgbaBitmap) -> Fingerprint {
        Fingerprint::of(bitmap).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    /// `ADR-0053` decision 1: a watch area starts in "notify when it changes".
    #[test]
    fn changes_is_the_default() {
        assert_eq!(Watch::default(), Watch::Changes);
    }

    #[test]
    fn each_choice_is_told_about_its_own_moment_only() {
        assert!(Watch::Changes.notifies(Event::Changed));
        assert!(!Watch::Changes.notifies(Event::Settled));
        assert!(Watch::Settles.notifies(Event::Settled));
        assert!(!Watch::Settles.notifies(Event::Changed));
        assert!(!Watch::Settles.notifies(Event::Filled));
        assert!(Watch::Fills.notifies(Event::Filled));
        assert!(Watch::Fills.notifies(Event::Reached(20)));
        assert!(!Watch::Fills.notifies(Event::Changed));
        assert!(!Watch::Fills.notifies(Event::Settled));
        assert!(!Watch::Changes.notifies(Event::Reached(20)));
    }

    #[test]
    fn an_empty_bitmap_has_no_fingerprint() {
        let empty = RgbaBitmap::from_pixels(Size::new(0, 0), Vec::new());
        assert!(empty.is_none_or(|bitmap| Fingerprint::of(&bitmap).is_none()));
    }

    #[test]
    fn the_same_picture_does_not_differ() {
        let picture = with_patch(grey(320, 200, 240), (10, 10, 100, 20), 20);
        assert!(!print(&picture).differs(&print(&picture.clone())));
    }

    /// A caret: 2 by 16 pixels turning black on white, in a 960 by 640
    /// region. Since `1.61` it counts at the lowest tolerance, on any area
    /// size: it fills half of four 4-pixel cells. A tolerance of a
    /// thousandth (ten of this region's 9,600 cells) leaves it out.
    #[test]
    fn a_blinking_caret_counts_unless_the_tolerance_leaves_it_out() {
        let before = grey(960, 640, 250);
        let after = with_patch(before.clone(), (300, 200, 2, 16), 0);
        assert!(print(&before).differs(&print(&after)));
        assert!(!print(&before).differs_by(&print(&after), CELL_DELTA, 1));
    }

    /// His rig pass of 2026-11-07: on an area the size of a monitor a small
    /// change did not fire, because each of the 16 by 16 cells was about
    /// 14,400 pixels. A 6 by 6 icon at a contrast of 100 levels on a 1080p
    /// area must count at the lowest tolerance.
    #[test]
    fn a_small_change_on_a_monitor_sized_area_counts() {
        let before = grey(1920, 1080, 30);
        let after = with_patch(before.clone(), (1000, 500, 6, 6), 130);
        assert!(print(&before).differs(&print(&after)));
    }

    /// Review of `#168`, round 4: *Any change* must see one pixel. A single
    /// pixel changing by more than about 100 levels counts on any area, and
    /// one changing by less does not (the floor [`CELL`] documents).
    #[test]
    fn any_change_sees_a_single_pixel() {
        let before = grey(1920, 1080, 30);
        let bright = with_patch(before.clone(), (1001, 503, 1, 1), 255);
        assert!(print(&before).differs(&print(&bright)));
        let faint = with_patch(before.clone(), (1001, 503, 1, 1), 30 + 90);
        assert!(!print(&before).differs(&print(&faint)));
    }

    /// Fixed-size cells: a larger region has more cells, not larger ones,
    /// rounded up so the region's edge is a cell too.
    #[test]
    fn a_cell_is_four_pixels_on_any_region() {
        assert_eq!(CELL, 4);
        assert_eq!(print(&grey(1920, 1080, 0)).grid(), (480, 270));
        assert_eq!(print(&grey(106, 62, 0)).grid(), (27, 16));
        assert_eq!(print(&grey(5, 3, 0)).grid(), (2, 1));
        assert_eq!(print(&grey(3, 3, 0)).grid(), (1, 1));
    }

    /// The GPU route reads the region averaged down to one texel per cell
    /// (`uptake-capture`'s `watch_capture_small`); a picture read that way
    /// has the same grid, and the same values, as the full picture.
    #[test]
    fn a_picture_averaged_down_to_cells_reads_as_the_full_one() {
        let full = with_patch(grey(64, 48, 40), (8, 16, 16, 8), 200);
        let mut small = grey(16, 12, 40);
        small = with_patch(small, (2, 4, 4, 2), 200);
        let region = Size::new(64, 48);
        let read = Fingerprint::of_region(&small, region, &[])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert_eq!(read, print(&full));
    }

    /// True 4-pixel cells on a full-size picture whose sides are not a
    /// multiple of four (review of `#168`, round 1): a 106-pixel side is
    /// twenty-six cells of 4 and one of 2, so pixel column 7 is in cell 1,
    /// column 8 in cell 2, and the last two columns in cell 26 alone.
    #[test]
    fn a_full_picture_is_cut_into_true_four_pixel_cells() {
        let base = grey(106, 62, 100);
        let changed_cells = |x: u32| {
            let after = with_patch(base.clone(), (x, 0, 1, 62), 255);
            let (a, b) = (print(&base), print(&after));
            let mut columns: Vec<u32> = a
                .cells
                .iter()
                .zip(&b.cells)
                .enumerate()
                .filter(|(_, (x, y))| x != y)
                .map(|(at, _)| at as u32 % a.columns)
                .collect();
            columns.dedup();
            columns.sort_unstable();
            columns.dedup();
            columns
        };
        assert_eq!(changed_cells(7), vec![1]);
        assert_eq!(changed_cells(8), vec![2]);
        assert_eq!(changed_cells(104), vec![26]);
        assert_eq!(changed_cells(103), vec![25]);
    }

    /// Both routes read a region whose sides are not a multiple of four the
    /// same way: the GPU's padding repeats the region's last column and row,
    /// so its last texels are the edge's own pixels, and the grid and the
    /// values are the full picture's. (The GPU itself is tested in
    /// `uptake-capture`'s `a_one_pixel_edge_reaches_the_gpu_average`.) 106
    /// by 62 is 26 cells and 2 pixels across, 15 cells and 2 pixels down.
    #[test]
    fn both_routes_agree_on_a_region_not_a_multiple_of_four() {
        let full = with_patch(grey(106, 62, 192), (8, 8, 16, 8), 0);
        let mut small = grey(27, 16, 192);
        small = with_patch(small, (2, 2, 4, 2), 0);
        let read = Fingerprint::of_region(&small, Size::new(106, 62), &[])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert_eq!(read, print(&full));
    }

    /// The tolerance counts cells: at half the area, a change to under half
    /// the cells is not a change and one to half of them is; at the whole
    /// area only a change to all of it counts.
    #[test]
    fn the_tolerance_is_a_share_of_the_cells() {
        // 64 by 64: 16 by 16 cells; half the area is the top 32 pixel rows.
        let before = grey(64, 64, 100);
        let three_rows = with_patch(before.clone(), (0, 0, 64, 24), 200);
        let four_rows = with_patch(before.clone(), (0, 0, 64, 32), 200);
        let half = 500;
        assert!(!print(&before).differs_by(&print(&three_rows), CELL_DELTA, half));
        assert!(print(&before).differs_by(&print(&four_rows), CELL_DELTA, half));
        // At the whole area, half is not enough and all of it is; above the
        // whole area is held at the whole area.
        let all = super::SHARE_PERMILLE_MAX;
        assert!(!print(&before).differs_by(&print(&four_rows), CELL_DELTA, all));
        let everything = with_patch(before.clone(), (0, 0, 64, 64), 200);
        assert!(print(&before).differs_by(&print(&everything), CELL_DELTA, all));
        assert!(print(&before).differs_by(&print(&everything), CELL_DELTA, u16::MAX));
    }

    /// Review of `#168`, round 2: a part-cell counts for the pixels it
    /// holds. On a 9 by 8 area (two columns of 4 by 4 cells and one of 1 by
    /// 4), changing the 1 by 8 edge is 8 of 72 pixels: a change at *any change*, not at
    /// half the area, nor at a tenth.
    #[test]
    fn a_part_cell_weighs_what_it_holds() {
        let before = grey(9, 8, 100);
        let edge = with_patch(before.clone(), (8, 0, 1, 8), 200);
        assert!(print(&before).differs(&print(&edge)));
        assert!(!print(&before).differs_by(&print(&edge), CELL_DELTA, 500));
        assert!(!print(&before).differs_by(&print(&edge), CELL_DELTA, 112));
        assert!(print(&before).differs_by(&print(&edge), CELL_DELTA, 111));
        // The first 8 columns are 64 of 72: past half.
        let body = with_patch(before.clone(), (0, 0, 8, 8), 200);
        assert!(print(&before).differs_by(&print(&body), CELL_DELTA, 500));
    }

    /// Cells under a window of UP-TAKE's own count toward neither side of
    /// the share: half of what is known, not half of the region.
    #[test]
    fn the_tolerance_counts_only_known_cells() {
        let before = grey(64, 64, 100);
        let after = with_patch(before.clone(), (0, 0, 64, 16), 200);
        // Hide the bottom half: 32 known cells, 16 of them changed.
        let hide = [Rect::new(0, 32, 64, 32)];
        let (a, b) = (hiding(&before, &hide), hiding(&after, &hide));
        assert!(a.differs_by(&b, CELL_DELTA, 500));
    }

    /// A new line of text: a dark band across most of the region's width.
    #[test]
    fn a_new_line_of_text_is_a_change() {
        let before = grey(320, 200, 250);
        let after = with_patch(before.clone(), (10, 150, 300, 8), 0);
        assert!(print(&before).differs(&print(&after)));
    }

    /// The real screen it was tuned on (2026-11-03): two toolbar icons
    /// appearing moved the busiest cell by exactly 12 levels, which the first
    /// threshold did not report. That change must count.
    #[test]
    fn the_measured_icons_are_a_change() {
        let before = grey(16, 16, 100);
        let after = grey(16, 16, 112);
        assert_eq!(print(&before).moved(&print(&after)), 12);
        assert!(print(&before).differs(&print(&after)));
    }

    /// Exactly the line: a whole cell moving by `CELL_DELTA` is not a change,
    /// and one level more is.
    #[test]
    fn the_line_is_cell_delta_exclusive() {
        let base = grey(16, 16, 100);
        assert!(!print(&base).differs(&print(&grey(16, 16, 100 + CELL_DELTA))));
        assert!(print(&base).differs(&print(&grey(16, 16, 101 + CELL_DELTA))));
    }

    #[test]
    fn a_resized_region_differs() {
        assert!(print(&grey(320, 200, 100)).differs(&print(&grey(8, 8, 100))));
    }

    /// A region smaller than one cell is one cell, and a pixel at full
    /// contrast in it still counts.
    #[test]
    fn a_tiny_region_is_one_cell() {
        let before = grey(3, 2, 0);
        let after = with_patch(before.clone(), (2, 1, 1, 1), 255);
        assert!(print(&before).differs(&print(&after)));
    }

    #[test]
    fn the_first_reading_is_a_baseline_not_a_change() {
        let mut detector = Detector::new();
        assert_eq!(detector.observe(print(&grey(64, 64, 10))), None);
    }

    /// The whole story of a download bar: still, then moving for several
    /// readings, then still for good. One `Changed` at the start, one
    /// `Settled` after `SETTLE_READINGS` still readings, nothing in between.
    #[test]
    fn a_change_is_reported_once_and_its_end_once() {
        let mut detector = Detector::new();
        let mut events = Vec::new();
        let mut level = 10_u8;
        events.push(detector.observe(print(&grey(64, 64, level))));
        events.push(detector.observe(print(&grey(64, 64, level))));
        for _ in 0..4 {
            level += 40;
            events.push(detector.observe(print(&grey(64, 64, level))));
        }
        for _ in 0..SETTLE_READINGS + 2 {
            events.push(detector.observe(print(&grey(64, 64, level))));
        }
        let reported: Vec<_> = events.into_iter().flatten().collect();
        assert_eq!(reported, vec![Event::Changed, Event::Settled]);
    }

    /// A pause shorter than `SETTLE_READINGS` is not the end.
    #[test]
    fn a_short_pause_is_not_settling() {
        let mut detector = Detector::new();
        detector.observe(print(&grey(64, 64, 10)));
        assert_eq!(
            detector.observe(print(&grey(64, 64, 60))),
            Some(Event::Changed)
        );
        for _ in 1..SETTLE_READINGS {
            assert_eq!(detector.observe(print(&grey(64, 64, 60))), None);
        }
        assert_eq!(
            detector.observe(print(&grey(64, 64, 110))),
            None,
            "moving again"
        );
        for _ in 1..SETTLE_READINGS {
            assert_eq!(detector.observe(print(&grey(64, 64, 110))), None);
        }
        assert_eq!(
            detector.observe(print(&grey(64, 64, 110))),
            Some(Event::Settled)
        );
    }

    /// A bar growing slowly across a 960 by 640 region, stopping at reading 80:
    /// one `Changed` near the start and one `Settled` after it stops, at every
    /// rate from 4 to 20 pixels a reading. Round 1 of the review of `#154`
    /// found 16 of each at 4 px with one threshold for both moments.
    #[test]
    fn a_slow_bar_is_one_change_and_one_end() {
        for step in [4_u32, 10, 20] {
            let mut detector = Detector::new();
            let mut reported = Vec::new();
            for reading in 0..80 + SETTLE_READINGS + 5 {
                let filled = (reading.min(80) * step).min(940);
                let picture = with_patch(grey(960, 640, 240), (10, 300, filled.max(1), 8), 20);
                if let Some(event) = detector.observe(print(&picture)) {
                    reported.push(event);
                }
            }
            assert_eq!(
                reported,
                vec![Event::Changed, Event::Settled],
                "{step} px a reading"
            );
        }
    }

    /// What is left out never differs, whatever was drawn there.
    #[test]
    fn what_is_left_out_takes_no_part() {
        let mut before = grey(320, 200, 250);
        let mut after = with_patch(before.clone(), (0, 0, 100, 20), 0);
        let mark = [Rect::new(0, 0, 100, 20), Rect::new(300, 190, 50, 50)];
        leave_out(&mut before, &mark);
        leave_out(&mut after, &mark);
        assert!(!print(&before).differs(&print(&after)));
        let mut elsewhere = with_patch(grey(320, 200, 250), (100, 100, 200, 60), 0);
        leave_out(&mut elsewhere, &mark);
        assert!(
            print(&before).differs(&print(&elsewhere)),
            "the rest still counts"
        );
    }

    /// The maintainer's rig, 2026-11-03: icons switched every few seconds. In
    /// *changes* mode each switch is reported once the region has been calm
    /// for [`REARM_READINGS`], not only the first in every six seconds.
    #[test]
    fn changes_mode_reports_each_change_after_a_short_calm() {
        let mut detector = Detector::with_settle(Watch::Changes.settle_readings());
        let (a, b) = (print(&grey(64, 64, 10)), print(&grey(64, 64, 60)));
        let mut reported = Vec::new();
        detector.observe(a.clone());
        // Switch every three readings: one changed reading, then a calm of
        // two, which re-arms.
        for round in 0..6 {
            let next = if round % 2 == 0 { &b } else { &a };
            for _ in 0..3 {
                reported.extend(detector.observe(next.clone()));
            }
        }
        let changes = reported
            .iter()
            .filter(|event| **event == Event::Changed)
            .count();
        assert_eq!(changes, 6, "{reported:?}");
        assert_eq!(Watch::Settles.settle_readings(), SETTLE_READINGS);
    }

    /// Slower than [`STILL_DELTA`] between two readings, which a half-second
    /// reading makes common: measured from the start of the still run, the
    /// drift adds up and a moving bar does not settle until it stops.
    #[test]
    fn a_bar_slower_than_the_still_delta_does_not_settle_while_it_moves() {
        for step in [1_u32, 2] {
            let mut detector = Detector::new();
            let mut reported = Vec::new();
            for reading in 0..120_u32 {
                let filled = (reading.min(90) * step).min(940);
                let picture = with_patch(grey(960, 640, 240), (10, 300, filled.max(1), 8), 20);
                if let Some(event) = detector.observe(print(&picture)) {
                    reported.push((reading, event));
                }
            }
            let settled: Vec<_> = reported
                .iter()
                .filter(|(_, event)| *event == Event::Settled)
                .collect();
            assert_eq!(settled.len(), 1, "{step} px a reading: {reported:?}");
            assert!(settled[0].0 >= 90, "{step} px: settled at {}", settled[0].0);
        }
    }

    /// After settling, the next change is reported again.
    #[test]
    fn a_settled_region_reports_its_next_change() {
        let mut detector = Detector::new();
        detector.observe(print(&grey(64, 64, 10)));
        detector.observe(print(&grey(64, 64, 60)));
        for _ in 0..SETTLE_READINGS {
            detector.observe(print(&grey(64, 64, 60)));
        }
        assert_eq!(
            detector.observe(print(&grey(64, 64, 200))),
            Some(Event::Changed)
        );
    }

    /// A reading of `bitmap` with `hide` under one of UP-TAKE's windows.
    fn hiding(bitmap: &RgbaBitmap, hide: &[Rect]) -> Fingerprint {
        Fingerprint::of_hiding(bitmap, hide).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    /// Review of `#160`, round 1 (`I-480`): with *Show UP-TAKE in screen
    /// recordings* on, a notification card over a watch area was read as a
    /// change, and could raise the next card. Its cells are unknown while it
    /// is there, so neither its coming, its animation nor its going is a
    /// change, in either mode.
    #[test]
    fn a_window_of_up_takes_own_coming_and_going_is_no_change() {
        let card = Rect::new(16, 0, 32, 12);
        for watch in [Watch::Changes, Watch::Settles] {
            let mut detector = Detector::with_settle(watch.settle_readings());
            let screen = grey(64, 64, 40);
            assert_eq!(detector.observe(print(&screen)), None, "the baseline");
            for level in [250, 200, 120, 30] {
                let drawn = with_patch(screen.clone(), (16, 0, 32, 12), level);
                assert_eq!(detector.observe(hiding(&drawn, &[card])), None, "{watch:?}");
            }
            for _ in 0..SETTLE_READINGS + 1 {
                assert_eq!(detector.observe(print(&screen)), None, "{watch:?}: gone");
            }
        }
    }

    /// While a card is up, the rest of the area is still watched.
    #[test]
    fn a_change_beside_a_window_of_up_takes_own_is_still_a_change() {
        let mut detector = Detector::new();
        let screen = grey(64, 64, 40);
        detector.observe(print(&screen));
        let changed = with_patch(screen, (0, 40, 64, 24), 200);
        assert_eq!(
            detector.observe(hiding(&changed, &[Rect::new(16, 0, 32, 12)])),
            Some(Event::Changed)
        );
    }

    /// What lay under a card when the baseline was taken is learned at its
    /// first sight, not reported, and watched from then on: a change there
    /// after the card has gone is a change.
    #[test]
    fn what_a_window_hid_is_learned_then_watched() {
        let card = Rect::new(0, 0, 64, 16);
        let mut detector = Detector::new();
        let under = with_patch(grey(64, 64, 40), (0, 0, 64, 16), 90);
        let covered = with_patch(under.clone(), (0, 0, 64, 16), 250);
        assert_eq!(
            detector.observe(hiding(&covered, &[card])),
            None,
            "baseline"
        );
        assert_eq!(detector.observe(print(&under)), None, "first sight");
        assert_eq!(detector.observe(print(&under)), None, "learned");
        let changed = with_patch(under, (0, 0, 64, 16), 220);
        assert_eq!(detector.observe(print(&changed)), Some(Event::Changed));
    }

    /// Review of `#160`, round 3: a region that settles while a card covers
    /// part of it, then changes under the card, reports that change once the
    /// card has gone, instead of learning it as the baseline.
    #[test]
    fn a_change_made_under_a_card_shows_when_the_card_goes() {
        let card = Rect::new(0, 0, 64, 16);
        let mut detector = Detector::with_settle(Watch::Changes.settle_readings());
        let screen = grey(64, 64, 40);
        assert_eq!(detector.observe(print(&screen)), None, "baseline");
        let moved = with_patch(screen.clone(), (0, 40, 64, 24), 200);
        assert_eq!(
            detector.observe(hiding(&moved, &[card])),
            Some(Event::Changed)
        );
        let mut events = Vec::new();
        for _ in 0..Watch::Changes.settle_readings() {
            events.extend(detector.observe(hiding(&moved, &[card])));
        }
        assert_eq!(events, vec![Event::Settled], "settled with the card up");
        // Under the card, the screen changes; then the card goes.
        let under = with_patch(moved, (0, 0, 64, 16), 220);
        assert_eq!(detector.observe(hiding(&under, &[card])), None);
        assert_eq!(detector.observe(print(&under)), Some(Event::Changed));
    }

    /// The event-driven watcher reads at no fixed rate: a calm is measured in
    /// time. Readings every 50 ms re-arm *changes* after [`REARM_TIME`] of
    /// calm, not after two readings, and one reading long after the last
    /// still ends a *stops changing* by itself.
    #[test]
    fn a_calm_is_measured_in_time_whatever_the_rate() {
        use super::REARM_TIME;
        use std::time::Duration;
        let ms = Duration::from_millis;
        let mut detector = Detector::with_settle_time(Watch::Changes.settle_time());
        let still = grey(64, 64, 40);
        let moved = grey(64, 64, 200);
        assert_eq!(detector.observe_at(print(&still), ms(0)), None);
        assert_eq!(
            detector.observe_at(print(&moved), ms(50)),
            Some(Event::Changed)
        );
        assert!(detector.is_settling());
        assert_eq!(detector.observe_at(print(&moved), ms(100)), None);
        assert_eq!(
            detector.observe_at(print(&moved), ms(150)),
            None,
            "100 ms calm"
        );
        assert_eq!(
            detector.observe_at(print(&moved), ms(50) + REARM_TIME),
            Some(Event::Settled)
        );
        assert!(!detector.is_settling());

        let mut detector = Detector::with_settle_time(Watch::Settles.settle_time());
        detector.observe_at(print(&still), ms(0));
        detector.observe_at(print(&moved), ms(10));
        assert_eq!(detector.observe_at(print(&moved), ms(20)), None);
        assert_eq!(
            detector.observe_at(print(&moved), ms(10) + Watch::Settles.settle_time()),
            Some(Event::Settled)
        );
    }

    /// The maintainer's rig, 2026-11-05: icons switched on and off by hand,
    /// faster than once a second, notified only the first time. Read the way
    /// the event-driven host reads (on each change, then every 50 ms while it
    /// settles), every switch is a change.
    #[test]
    fn a_region_switched_back_and_forth_reports_every_switch() {
        use std::time::Duration;
        let shown = with_patch(grey(64, 64, 30), (8, 24, 48, 16), 220);
        let empty = grey(64, 64, 30);
        let mut detector = Detector::with_settle_time(Watch::Changes.settle_time());
        let mut changes = 0;
        let mut at = 0_u64;
        detector.observe_at(print(&empty), Duration::from_millis(at));
        for switch in 0..10 {
            let picture = if switch % 2 == 0 { &shown } else { &empty };
            // A switch every 300 ms: the read on the frame, then the polls.
            for _ in 0..6 {
                at += 50;
                if detector.observe_at(print(picture), Duration::from_millis(at))
                    == Some(Event::Changed)
                {
                    changes += 1;
                }
            }
        }
        assert_eq!(changes, 10);
    }

    /// The maintainer's rig pass of 2026-11-07: about ten changes a second
    /// notified once, since the region never held still for [`REARM_TIME`].
    /// Read once a frame (33 ms), as the host does while frames arrive, an
    /// area set to *Notify when it changes* reports every switch; the old
    /// rule, still what a plain detector does, reports the first only.
    #[test]
    fn ten_switches_a_second_are_ten_changes_a_second() {
        use super::REARM_TIME;
        use std::time::Duration;
        let shown = with_patch(grey(64, 64, 30), (8, 24, 48, 16), 220);
        let empty = grey(64, 64, 30);
        let count = |mut detector: Detector| {
            let mut changes = 0;
            detector.observe_at(print(&empty), Duration::ZERO);
            for frame in 1..=99_u64 {
                let at = frame * 33;
                // Switched every 100 ms for 3.3 s: 32 switches, ten a second.
                let picture = if (at / 100) % 2 == 0 { &empty } else { &shown };
                if detector.observe_at(print(picture), Duration::from_millis(at))
                    == Some(Event::Changed)
                {
                    changes += 1;
                }
            }
            changes
        };
        assert!(
            REARM_TIME > Duration::from_millis(100),
            "the old calm never comes"
        );
        assert_eq!(count(Detector::for_watch(Watch::Changes)), 32);
        assert_eq!(
            count(Detector::with_settle_time(Watch::Changes.settle_time())),
            1
        );
    }

    /// A fade under an area set to *Notify when it changes*, a few levels a
    /// frame, is one change, not one a frame: only a full step counts again.
    #[test]
    fn a_fade_is_one_change() {
        use std::time::Duration;
        let mut detector = Detector::for_watch(Watch::Changes);
        let mut changes = 0;
        for frame in 0..=40_u8 {
            let picture = grey(64, 64, 20 + frame * 5);
            if detector.observe_at(
                print(&picture),
                Duration::from_millis(u64::from(frame) * 33),
            ) == Some(Event::Changed)
            {
                changes += 1;
            }
        }
        assert_eq!(changes, 1);
    }

    /// *Notify when it stops changing* is not told of every step: its
    /// detector reports one start and one end, as before.
    #[test]
    fn stops_changing_is_not_told_of_every_step() {
        use std::time::Duration;
        let (a, b) = (print(&grey(64, 64, 10)), print(&grey(64, 64, 200)));
        let mut detector = Detector::for_watch(Watch::Settles);
        let mut reported = Vec::new();
        detector.observe_at(a.clone(), Duration::ZERO);
        for frame in 1..=30_u64 {
            let picture = if frame % 2 == 0 { &a } else { &b };
            reported
                .extend(detector.observe_at(picture.clone(), Duration::from_millis(frame * 33)));
        }
        assert_eq!(reported, vec![Event::Changed]);
    }

    /// *Stops changing* keeps its six seconds; *changes* re-arms after a
    /// sixth of a second (the maintainer's rig, 2026-11-05).
    #[test]
    fn the_settle_times_are_the_counts_at_half_a_second() {
        use std::time::Duration;
        assert_eq!(Watch::Changes.settle_time(), Duration::from_millis(150));
        assert_eq!(Watch::Settles.settle_time(), Duration::from_secs(6));
    }

    /// A rebase keeps a change under way: it still ends with `Settled` after
    /// the calm, measured from the rebase; with nothing under way it reports
    /// nothing, and a later change is a change.
    #[test]
    fn a_rebase_keeps_a_change_under_way() {
        use std::time::Duration;
        let ms = Duration::from_millis;
        let mut detector = Detector::with_settle_time(Watch::Settles.settle_time());
        detector.observe_at(print(&grey(64, 64, 40)), ms(0));
        assert_eq!(
            detector.observe_at(print(&grey(64, 64, 200)), ms(500)),
            Some(Event::Changed)
        );
        let other = print(&grey(32, 20, 90));
        detector.rebase_at(other.clone(), ms(1_000));
        assert!(detector.is_settling(), "still under way");
        assert_eq!(
            detector.observe_at(other.clone(), ms(6_500)),
            None,
            "5.5 s calm"
        );
        assert_eq!(
            detector.observe_at(other.clone(), ms(7_000)),
            Some(Event::Settled),
            "6 s after the rebase"
        );
        let mut calm = Detector::with_settle_time(Watch::Changes.settle_time());
        calm.observe_at(print(&grey(64, 64, 40)), ms(0));
        calm.rebase_at(other.clone(), ms(100));
        assert!(!calm.is_settling());
        assert_eq!(calm.observe_at(other, ms(200)), None);
        assert_eq!(
            calm.observe_at(print(&grey(32, 20, 220)), ms(300)),
            Some(Event::Changed)
        );
    }

    /// Hiding marks every cell the rectangle touches and no other.
    #[test]
    fn hiding_marks_the_cells_a_rectangle_touches() {
        let bitmap = grey(64, 64, 40);
        let hidden = hiding(
            &bitmap,
            &[Rect::new(5, 5, 10, 2), Rect::new(100, 100, 5, 5)],
        );
        // 64 px over 16 cells: 4 px a cell, so x 5..=14 is cells 1..=3, y
        // 5..=6 is row 1.
        let marked: Vec<usize> = hidden
            .hidden
            .iter()
            .enumerate()
            .filter_map(|(at, &is)| is.then_some(at))
            .collect();
        assert_eq!(marked, vec![17, 18, 19]);
    }

    /// The tolerance ends a change too: a caret blinking inside a larger
    /// share neither starts a change nor keeps a finished one from settling
    /// (*Notify when it stops changing* over a render with a text field).
    #[test]
    fn a_caret_inside_the_tolerance_does_not_keep_a_change_going() {
        let blank = grey(960, 640, 250);
        let caret = |on: bool| {
            if on {
                with_patch(blank.clone(), (300, 200, 2, 16), 0)
            } else {
                blank.clone()
            }
        };
        let done = with_patch(blank.clone(), (0, 400, 960, 40), 0);
        let done_caret = with_patch(done.clone(), (300, 200, 2, 16), 0);
        let mut detector = Detector::for_watch(Watch::Settles);
        detector.set_share(1);
        let mut at = 0;
        let mut step = |reading: &RgbaBitmap| {
            at += 100;
            detector.observe_at(print(reading), std::time::Duration::from_millis(at))
        };
        assert_eq!(step(&caret(false)), None);
        assert_eq!(step(&caret(true)), None, "the caret alone is no change");
        assert_eq!(step(&done), Some(Event::Changed), "a bar of 960 by 40 is");
        let mut events = Vec::new();
        for n in 0..80 {
            events.push(step(if n % 2 == 0 { &done_caret } else { &done }));
        }
        assert_eq!(
            events.iter().flatten().collect::<Vec<_>>(),
            vec![&Event::Settled],
            "the caret blinks on, and the change still ends once"
        );
    }
}

#[cfg(test)]
mod tuning_tests {
    use super::{Admitted, EventGate, Notify, Tuning};
    use std::time::Duration;

    const fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Feeds events at `times` (ms) and returns which fired and which
    /// notified.
    fn run(tuning: Tuning, times: &[u64]) -> (Vec<u64>, Vec<u64>) {
        let mut gate = EventGate::default();
        let (mut fired, mut noticed) = (Vec::new(), Vec::new());
        for &at in times {
            let Admitted { fires, notifies } = gate.admit(tuning, ms(at));
            if fires {
                fired.push(at);
            }
            if notifies {
                noticed.push(at);
            }
        }
        (fired, noticed)
    }

    /// Every change at ten a second.
    const BURST: [u64; 6] = [0, 100, 200, 300, 400, 500];

    #[test]
    fn the_default_fires_and_notifies_every_event() {
        assert_eq!(Tuning::default().notify, Notify::Each);
        let (fired, noticed) = run(Tuning::default(), &BURST);
        assert_eq!(fired, BURST);
        assert_eq!(noticed, BURST);
    }

    /// Roadmap `1.81`: with the notifications off the events still fire and
    /// none becomes a card, whichever event behaviour is chosen.
    #[test]
    fn notifications_off_fires_and_shows_no_card() {
        for notify in [Notify::Once, Notify::Each] {
            let tuning = Tuning {
                notifications: false,
                notify,
                ..Tuning::default()
            };
            let (fired, noticed) = run(tuning, &BURST);
            assert_eq!(fired, BURST);
            assert!(noticed.is_empty(), "{notify:?}");
        }
    }

    /// A card that was admitted and then not shown (review of `#224`, round
    /// 12) does not use up the burst's one card either.
    #[test]
    fn a_card_admitted_and_not_shown_is_given_back() {
        let once = Tuning {
            notify: Notify::Once,
            calm_ms: 150,
            ..Tuning::default()
        };
        let mut gate = EventGate::default();
        assert!(gate.admit(once, Duration::ZERO).notifies);
        gate.refund();
        assert!(gate.admit(once, Duration::from_millis(100)).notifies);
        assert!(!gate.admit(once, Duration::from_millis(200)).notifies);
    }

    /// Roadmap `1.81`: events while the notifications are off do not use up
    /// the one card of a burst.
    #[test]
    fn switched_back_on_inside_a_burst_once_still_shows_its_card() {
        let on = Tuning {
            notify: Notify::Once,
            calm_ms: 150,
            ..Tuning::default()
        };
        let off = Tuning {
            notifications: false,
            ..on
        };
        let mut gate = EventGate::default();
        assert!(!gate.admit(off, Duration::ZERO).notifies);
        assert!(gate.admit(on, Duration::from_millis(100)).notifies);
        assert!(!gate.admit(on, Duration::from_millis(200)).notifies);
    }

    /// Once: one card per burst, a burst ending after the chosen calm.
    #[test]
    fn once_is_one_card_per_burst_with_his_calm() {
        let tuning = Tuning {
            notify: Notify::Once,
            calm_ms: 150,
            ..Tuning::default()
        };
        // A burst at ten a second, a calm of 400 ms, a second burst.
        let times = [0, 100, 200, 600, 700];
        assert_eq!(run(tuning, &times).1, vec![0, 600]);
        // With a calm of a second, the 400 ms pause does not end the burst.
        let long = Tuning {
            calm_ms: 1_000,
            ..tuning
        };
        assert_eq!(run(long, &times).1, vec![0]);
    }

    /// The minimum gap drops what arrives inside it, and a steady stream
    /// fires once per gap.
    #[test]
    fn the_gap_drops_events_inside_it() {
        let tuning = Tuning {
            gap_ms: 1_000,
            ..Tuning::default()
        };
        let times: Vec<u64> = (0..=25).map(|n| n * 100).collect();
        let (fired, noticed) = run(tuning, &times);
        assert_eq!(fired, vec![0, 1_000, 2_000]);
        assert_eq!(noticed, fired);
    }

    /// A burst is what the screen did: events the gap dropped still keep a
    /// burst going, so Once does not notify again just because the gap let
    /// one through.
    #[test]
    fn once_counts_the_burst_from_every_event_not_only_fired_ones() {
        let tuning = Tuning {
            notify: Notify::Once,
            calm_ms: 150,
            gap_ms: 1_000,
            ..Tuning::default()
        };
        let times: Vec<u64> = (0..=25).map(|n| n * 100).collect();
        let (fired, noticed) = run(tuning, &times);
        assert_eq!(fired, vec![0, 1_000, 2_000]);
        assert_eq!(noticed, vec![0]);
    }

    #[test]
    fn values_from_the_page_are_kept_in_range() {
        let wild = Tuning {
            notifications: false,
            notify: Notify::Each,
            calm_ms: u32::MAX,
            gap_ms: u32::MAX,
            sample_ms: u32::MAX,
            share_permille: u16::MAX,
            settle_ms: u32::MAX,
            direction: super::Direction::BottomToTop,
            marks: [0, 1, 99, u8::MAX],
            colour: [1, 2, 3],
            closeness_permille: u16::MAX,
            similarity_permille: u16::MAX,
            snapshot: 7,
            colour_from_area: true,
            ignore_background: true,
            small_differences: true,
        }
        .clamped();
        assert!(wild.ignore_background, "a switch passes through as set");
        assert!(!wild.notifications);
        assert!(wild.small_differences, "and so does the other");
        assert_eq!(wild.colour, [1, 2, 3]);
        assert_eq!(wild.closeness_permille, super::CLOSENESS_PERMILLE.1);
        assert_eq!(wild.similarity_permille, super::SIMILARITY_PERMILLE.1);
        assert_eq!(wild.snapshot, 7);
        assert_eq!(wild.calm_ms, super::CALM_MS.1);
        assert_eq!(wild.gap_ms, super::GAP_MS_MAX);
        assert_eq!(wild.sample_ms, super::SAMPLE_MS_MAX);
        assert_eq!(wild.share_permille, super::SHARE_PERMILLE_MAX);
        assert_eq!(wild.settle_ms, super::SETTLE_MS.1);
        assert_eq!(wild.direction, super::Direction::BottomToTop);
        assert_eq!(wild.marks, [0, 1, 99, super::MARK_MAX]);
    }

    /// The sampling rate: realtime never waits; a slower rate waits out
    /// what is left of its step.
    #[test]
    fn the_sampling_rate_spaces_readings() {
        let realtime = Tuning::default();
        assert_eq!(realtime.sample_wait(Some(ms(1_000)), ms(1_001)), None);
        let slow = Tuning {
            sample_ms: 500,
            ..Tuning::default()
        };
        assert_eq!(slow.sample_wait(None, ms(0)), None);
        assert_eq!(slow.sample_wait(Some(ms(1_000)), ms(1_200)), Some(ms(300)));
        assert_eq!(slow.sample_wait(Some(ms(1_000)), ms(1_500)), None);
    }
}

/// [`Watch::Fills`], the bar mode (roadmap `1.61`, the maintainer's design of
/// 2026-11-10).
#[cfg(test)]
mod bar_tests {
    use super::{Detector, Direction, Event, Fingerprint, MARKS, Tuning, Watch};
    use crate::bitmap::RgbaBitmap;
    use crate::geometry::Size;

    /// The empty part of a bar, and its fill.
    const EMPTY: u8 = 40;
    const FULL: u8 = 200;

    /// A `width` by `height` bar, `filled` pixels of it filled from the end
    /// `direction` names.
    fn bar(width: u32, height: u32, filled: u32, direction: Direction) -> Fingerprint {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let inside = match direction {
                    Direction::Auto | Direction::LeftToRight => x < filled,
                    Direction::RightToLeft => x >= width.saturating_sub(filled),
                    Direction::TopToBottom => y < filled,
                    Direction::BottomToTop => y >= height.saturating_sub(filled),
                };
                let level = if inside { FULL } else { EMPTY };
                pixels.extend_from_slice(&[level, level, level, 255]);
            }
        }
        let bitmap = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    /// A bar detector with `marks` and `direction`.
    fn detector(marks: [u8; MARKS], direction: Direction) -> Detector {
        let mut detector = Detector::for_watch(Watch::Fills);
        detector.tune(
            Watch::Fills,
            Tuning {
                marks,
                direction,
                ..Tuning::default()
            },
        );
        detector
    }

    /// The events a 200 by 20 bar filling left to right reports, two
    /// readings per entry of `fills` (pixels filled), half a second apart: a
    /// percentage is reported once the bar has held it for
    /// [`super::MARK_CALM`], which the second reading shows.
    fn run(marks: [u8; MARKS], fills: &[u32]) -> Vec<Event> {
        let mut detector = detector(marks, Direction::LeftToRight);
        fills
            .iter()
            .flat_map(|&filled| {
                [
                    detector.observe(bar(200, 20, filled, Direction::LeftToRight)),
                    detector.observe(bar(200, 20, filled, Direction::LeftToRight)),
                ]
            })
            .flatten()
            .collect()
    }

    /// His words: *"the area notifies only once the bar is filled to
    /// 100%"*. A bar filling step by step says nothing on the way and one
    /// thing when it is full, and stays quiet while it stays full.
    #[test]
    fn a_bar_notifies_once_when_it_is_full() {
        let fills: Vec<u32> = (0..=20).map(|step| step * 10).chain([200, 200]).collect();
        assert_eq!(run([0; MARKS], &fills), vec![Event::Filled]);
    }

    /// Review of `#170`, round 4: a percentage added in the panel after the
    /// bar has passed it is not reported late; one still ahead is.
    #[test]
    fn a_percentage_added_after_the_bar_passed_it_is_not_reported() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(
            detector.observe(bar(200, 20, 0, Direction::LeftToRight)),
            None
        );
        assert_eq!(
            detector.observe(bar(200, 20, 140, Direction::LeftToRight)),
            None
        );
        detector.tune(
            Watch::Fills,
            Tuning {
                marks: [50, 90, 0, 0],
                direction: Direction::LeftToRight,
                ..Tuning::default()
            },
        );
        assert_eq!(
            detector.observe(bar(200, 20, 140, Direction::LeftToRight)),
            None,
            "50% was passed before it was set"
        );
        assert_eq!(
            detector.observe(bar(200, 20, 188, Direction::LeftToRight)),
            None,
            "held for half a second first"
        );
        assert_eq!(
            detector.observe(bar(200, 20, 188, Direction::LeftToRight)),
            Some(Event::Reached(90))
        );
        assert_eq!(
            detector.observe(bar(200, 20, 200, Direction::LeftToRight)),
            Some(Event::Filled)
        );
    }

    /// Review of `#170`, round 5: a cell at the fill's front counts as filled
    /// once part of it moved, so 97 of 200 pixels read as 50%. A percentage
    /// is never reported before the bar reaches it.
    #[test]
    fn a_percentage_is_not_reported_before_the_bar_reaches_it() {
        assert_eq!(run([50, 0, 0, 0], &[0, 97, 99]), vec![]);
        assert_eq!(run([50, 0, 0, 0], &[0, 97, 104]), vec![Event::Reached(50)]);
    }

    /// A percentage is reported once the bar has held it for half a second
    /// ([`super::MARK_CALM`]), and until then the host must keep reading, since
    /// a still screen sends no frames to read the second half-second on.
    #[test]
    fn a_percentage_waits_out_its_calm_and_keeps_the_host_reading() {
        let mut detector = detector([50, 0, 0, 0], Direction::LeftToRight);
        let at = std::time::Duration::from_millis;
        assert_eq!(
            detector.observe_at(bar(200, 20, 0, Direction::LeftToRight), at(0)),
            None
        );
        assert!(!detector.is_settling());
        let half = bar(200, 20, 110, Direction::LeftToRight);
        assert_eq!(detector.observe_at(half.clone(), at(1_000)), None);
        assert!(detector.is_settling(), "it reached 50% and is waiting");
        assert_eq!(detector.observe_at(half.clone(), at(1_300)), None);
        assert_eq!(
            detector.observe_at(half, at(1_500)),
            Some(Event::Reached(50))
        );
        assert!(!detector.is_settling());
    }

    /// Two percentages reached a little apart, their calms overlapping: the
    /// higher one keeps its own calm when the lower is reported, and the host
    /// keeps reading for it (review of `#178`, round 8).
    #[test]
    fn a_later_percentage_keeps_its_calm_when_an_earlier_one_reports() {
        let mut detector = detector([20, 50, 0, 0], Direction::LeftToRight);
        let at = std::time::Duration::from_millis;
        assert_eq!(
            detector.observe_at(bar(200, 20, 0, Direction::LeftToRight), at(0)),
            None
        );
        let past_20 = bar(200, 20, 60, Direction::LeftToRight);
        let past_50 = bar(200, 20, 110, Direction::LeftToRight);
        assert_eq!(detector.observe_at(past_20, at(100)), None);
        assert_eq!(detector.observe_at(past_50.clone(), at(400)), None);
        assert_eq!(
            detector.observe_at(past_50.clone(), at(600)),
            Some(Event::Reached(20))
        );
        assert!(detector.is_settling(), "50% is still waiting out its calm");
        assert_eq!(
            detector.observe_at(past_50, at(900)),
            Some(Event::Reached(50))
        );
    }

    /// A block that comes in from the start end and leaves again (an
    /// indeterminate bar) reaches a percentage and does not hold it.
    #[test]
    fn a_percentage_a_block_passes_through_is_not_reported() {
        let at = std::time::Duration::from_millis;
        let mut detector = detector([20, 0, 0, 0], Direction::LeftToRight);
        assert_eq!(
            detector.observe_at(bar(200, 20, 0, Direction::LeftToRight), at(0)),
            None
        );
        // 24% for a third of a second, then gone.
        let block = bar(200, 20, 48, Direction::LeftToRight);
        assert_eq!(detector.observe_at(block.clone(), at(100)), None);
        assert_eq!(detector.observe_at(block, at(400)), None);
        assert_eq!(
            detector.observe_at(bar(200, 20, 0, Direction::LeftToRight), at(500)),
            None
        );
        assert!(!detector.is_settling());
        assert_eq!(
            detector.observe_at(bar(200, 20, 48, Direction::LeftToRight), at(900)),
            None,
            "its calm starts again"
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(48))]

        /// Whatever pictures it is given (any size, any levels, any area
        /// hidden, any direction), the bar mode reads them without a panic,
        /// and says no more than one moment per reading.
        #[test]
        fn any_pictures_read_without_a_panic(
            width in 1_u32..70,
            height in 1_u32..70,
            seeds in proptest::collection::vec(proptest::num::u64::ANY, 1..5),
            direction in 0_u8..4,
        ) {
            let direction = [
                Direction::LeftToRight,
                Direction::RightToLeft,
                Direction::TopToBottom,
                Direction::BottomToTop,
            ][usize::from(direction)];
            let mut detector = detector([20, 50, 80, 0], direction);
            for (n, seed) in seeds.iter().enumerate() {
                // A picture of bands, from the seed: flat stretches and edges.
                let mut state = *seed | 1;
                let mut next = move || {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state
                };
                let mut pixels = Vec::new();
                let mut level = 128_u8;
                for _ in 0..height {
                    for _ in 0..width {
                        if next() % 9 == 0 {
                            level = u8::try_from(next() % 256).unwrap_or(0);
                        }
                        pixels.extend_from_slice(&[level, level, level, 255]);
                    }
                }
                if let Some(bitmap) = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
                    && let Some(mut print) = Fingerprint::of(&bitmap)
                {
                    for (at, hidden) in print.hidden.iter_mut().enumerate() {
                        *hidden = at % 11 == 3 && n % 2 == 1;
                    }
                    let _ = detector
                        .observe_at(print, std::time::Duration::from_millis(300 * n as u64));
                }
            }
        }
    }

    /// A bar short of its last cell is not full. Not one pixel short, as
    /// this said until 2026-11-19: a bar that ends in a border of its own
    /// track's colour (a dark theme's) is up to a cell of border short of
    /// full when it is full, and a last line with two pixels of fill in it is
    /// as full as one can tell.
    #[test]
    fn a_bar_a_cell_short_is_not_full() {
        assert_eq!(run([0; MARKS], &[0, 100, 197]), vec![]);
        assert_eq!(run([0; MARKS], &[0, 100, 195]), vec![]);
        assert_eq!(run([0; MARKS], &[0, 197, 200]), vec![Event::Filled]);
    }

    /// Review of `#170`, round 6: one of UP-TAKE's own windows (a card) over
    /// the bar's far end hides lines the area has already read. The bar is
    /// not full until that end is seen again.
    #[test]
    fn a_far_end_hidden_by_a_card_is_not_full_until_seen() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(
            detector.observe(bar(200, 20, 0, Direction::LeftToRight)),
            None
        );
        let mut covered = bar(200, 20, 200, Direction::LeftToRight);
        for (at, hidden) in covered.hidden.iter_mut().enumerate() {
            if at as u32 % covered.columns >= covered.columns - 2 {
                *hidden = true;
            }
        }
        assert_eq!(detector.observe(covered), None, "its far end is hidden");
        assert_eq!(
            detector.observe(bar(200, 20, 200, Direction::LeftToRight)),
            Some(Event::Filled)
        );
    }

    /// His addition: *"the user may also set percentages where he wants to
    /// get additional notifications, at 20% or 50% for example"*. Each is
    /// reported once, on the way up, and the full bar after them.
    #[test]
    fn each_percentage_notifies_once_on_the_way() {
        let fills = [0, 20, 40, 44, 60, 100, 120, 160, 200];
        assert_eq!(
            run([20, 50, 0, 0], &fills),
            vec![Event::Reached(20), Event::Reached(50), Event::Filled]
        );
    }

    /// A bar that jumps past two percentages in one reading reports the
    /// higher one only: one card, not two at once.
    #[test]
    fn a_jump_past_two_percentages_reports_the_higher() {
        assert_eq!(
            run([20, 50, 0, 0], &[0, 120, 200]),
            vec![Event::Reached(50), Event::Filled]
        );
    }

    /// An area placed over a bar already at 60% does not report the
    /// percentages it was placed past, and does report the full bar.
    #[test]
    fn a_bar_placed_part_full_skips_what_it_already_passed() {
        assert_eq!(
            run([20, 50, 70, 0], &[120, 120, 150, 200]),
            vec![Event::Reached(70), Event::Filled]
        );
    }

    /// An area placed over a bar already 80% to 93% full, the front on a
    /// cell's edge or inside one, still reports the full bar (review of
    /// `#178`, rounds 5 and 6: the empty level came from lines a bar that far
    /// along shows filled, and the bar then never read full).
    #[test]
    fn a_bar_placed_far_along_still_reports_full() {
        for placed in [160, 170, 180, 181, 182, 183, 184, 185, 186, 187] {
            assert_eq!(
                run([0, 0, 0, 0], &[placed, placed, 190, 200]),
                vec![Event::Filled],
                "placed at {placed} of 200"
            );
        }
    }

    /// A bar placed part full whose fill then goes back to empty and fills
    /// again: the lines that were filled at the first reading count as
    /// filled only while they look as they did then.
    #[test]
    fn a_bar_placed_part_full_sees_it_empty_and_fill_again() {
        assert_eq!(
            run([20, 0, 0, 0], &[120, 0, 50, 200]),
            vec![Event::Reached(20), Event::Filled]
        );
    }

    /// A bar that empties for the next file is a new fill, and notifies
    /// again.
    #[test]
    fn a_bar_that_empties_and_fills_again_notifies_again() {
        assert_eq!(
            run([50, 0, 0, 0], &[0, 200, 0, 120, 200]),
            vec![Event::Filled, Event::Reached(50), Event::Filled]
        );
    }

    /// A percentage label in the middle of the bar that changes ahead of
    /// the fill does not count as fill: progress is the run of filled lines
    /// from the start end.
    #[test]
    fn a_label_ahead_of_the_fill_does_not_count() {
        let mut detector = detector([20, 50, 0, 0], Direction::LeftToRight);
        let empty = bar(200, 20, 0, Direction::LeftToRight);
        assert_eq!(detector.observe(empty.clone()), None);
        // The label: every cell of the middle 40 pixels changed.
        let mut labelled = empty;
        for (at, cell) in labelled.cells.iter_mut().enumerate() {
            let column = at as u32 % labelled.columns;
            if (20..30).contains(&column) {
                *cell = FULL;
            }
        }
        assert_eq!(detector.observe(labelled), None);
    }

    /// Each direction fills from its own end, and a fill from the other end
    /// is not progress.
    #[test]
    fn each_direction_fills_from_its_own_end() {
        for direction in [
            Direction::LeftToRight,
            Direction::RightToLeft,
            Direction::TopToBottom,
            Direction::BottomToTop,
        ] {
            let opposite = match direction {
                Direction::Auto | Direction::LeftToRight => Direction::RightToLeft,
                Direction::RightToLeft => Direction::LeftToRight,
                Direction::TopToBottom => Direction::BottomToTop,
                Direction::BottomToTop => Direction::TopToBottom,
            };
            let mut detector = detector([50, 0, 0, 0], direction);
            assert_eq!(detector.observe(bar(80, 80, 0, direction)), None);
            assert_eq!(
                detector.observe(bar(80, 80, 60, opposite)),
                None,
                "{direction:?}: a fill from the far end"
            );
            assert_eq!(detector.observe(bar(80, 80, 0, direction)), None);
            assert_eq!(detector.observe(bar(80, 80, 44, direction)), None);
            assert_eq!(
                detector.observe(bar(80, 80, 44, direction)),
                Some(Event::Reached(50)),
                "{direction:?}"
            );
            assert_eq!(
                detector.observe(bar(80, 80, 80, direction)),
                Some(Event::Filled),
                "{direction:?}"
            );
        }
    }

    /// A bar whose length is not a whole number of cells: the last, partial
    /// line counts for the pixels it holds, and the bar is full only once it
    /// is filled too.
    #[test]
    fn a_bar_of_uneven_length_counts_its_edge_line() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(
            detector.observe(bar(201, 20, 0, Direction::LeftToRight)),
            None
        );
        assert_eq!(
            detector.observe(bar(201, 20, 200, Direction::LeftToRight)),
            None
        );
        assert_eq!(
            detector.observe(bar(201, 20, 201, Direction::LeftToRight)),
            Some(Event::Filled)
        );
    }

    /// Turning the direction in the panel starts again from the next
    /// reading: what was learned for one direction means nothing for the
    /// other, and is not reported as a fill.
    #[test]
    fn a_new_direction_learns_the_bar_again() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(
            detector.observe(bar(200, 20, 0, Direction::LeftToRight)),
            None
        );
        assert_eq!(
            detector.observe(bar(200, 20, 100, Direction::LeftToRight)),
            None
        );
        detector.tune(
            Watch::Fills,
            Tuning {
                direction: Direction::RightToLeft,
                ..Tuning::default()
            },
        );
        // The first reading after the turn is learned, not compared.
        assert_eq!(
            detector.observe(bar(200, 20, 0, Direction::RightToLeft)),
            None
        );
        assert_eq!(
            detector.observe(bar(200, 20, 200, Direction::RightToLeft)),
            Some(Event::Filled)
        );
    }

    /// A resized area, or a reading by another route, is another bar as far
    /// as its lines go: learned, not reported.
    #[test]
    fn a_resized_or_rebased_bar_is_learned_not_reported() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(
            detector.observe(bar(200, 20, 0, Direction::LeftToRight)),
            None
        );
        assert_eq!(
            detector.observe(bar(100, 20, 100, Direction::LeftToRight)),
            None
        );
        detector.rebase_at(
            bar(200, 20, 0, Direction::LeftToRight),
            std::time::Duration::ZERO,
        );
        assert_eq!(
            detector.observe(bar(200, 20, 200, Direction::LeftToRight)),
            Some(Event::Filled)
        );
    }

    /// A bar as a real screen shows it, from the maintainer's rig pass of
    /// 2026-11-11: a 240 by 40 area with an 8 pixel margin of page around
    /// the bar, the bar a pill with round ends (radius 12), a light track,
    /// a darker fill, and a white `45%` label fixed near its far end.
    /// `filled` is pixels of the track's 224 filled; `dim` is the darkened
    /// screen Windows' snipping overlay (Win+Shift+S) draws over everything.
    fn pill(filled: u32, dim: bool) -> Fingerprint {
        const PAGE: u8 = 250;
        const TRACK: u8 = 225;
        const FILL: u8 = 100;
        const TEXT: u8 = 250;
        let (width, height, margin) = (240_u32, 40_u32, 8_u32);
        let radius = f64::from(height - 2 * margin) / 2.0;
        let middle = f64::from(height) / 2.0;
        let (left, right) = (
            f64::from(margin) + radius,
            f64::from(width - margin) - radius,
        );
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let dx = px - px.clamp(left, right);
                let on_track = dx * dx + (py - middle) * (py - middle) <= radius * radius;
                let label = (width - margin - 50..width - margin - 30).contains(&x)
                    && (15..25).contains(&y);
                let mut level = if !on_track {
                    PAGE
                } else if label {
                    TEXT
                } else if x < margin + filled {
                    FILL
                } else {
                    TRACK
                };
                if dim {
                    level = level / 10 * 6;
                }
                pixels.extend_from_slice(&[level, level, level, 255]);
            }
        }
        let bitmap = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    /// The maintainer's rig pass, 2026-11-11: an area with page around a
    /// round-ended bar never reported its percentages or the full bar. The
    /// margin never changes, so a run counted from the area's own edge
    /// never started, and a round end never had half its line filled.
    #[test]
    fn a_bar_with_page_around_it_and_round_ends_notifies() {
        let mut detector = detector([20, 50, 0, 0], Direction::LeftToRight);
        let events: Vec<Event> = (0..=28)
            .map(|step| step * 8)
            .chain([224, 224])
            .filter_map(|filled| detector.observe(pill(filled, false)))
            .collect();
        assert_eq!(
            events,
            vec![Event::Reached(20), Event::Reached(50), Event::Filled]
        );
    }

    /// The same rig pass: Win+Shift+S darkened the screen, every line of the
    /// area changed, and the area reported its percentages and the full bar
    /// at once. The page around the bar changed too, which a fill never does,
    /// so such a reading is not a fill; the fill after it still reads.
    #[test]
    fn a_darkened_screen_over_a_bar_is_not_a_fill() {
        let mut detector = detector([20, 50, 0, 0], Direction::LeftToRight);
        assert_eq!(detector.observe(pill(0, false)), None);
        assert_eq!(detector.observe(pill(0, true)), None);
        assert_eq!(detector.observe(pill(30, true)), None);
        assert_eq!(detector.observe(pill(0, false)), None);
        assert_eq!(detector.observe(pill(120, false)), None);
        assert_eq!(detector.observe(pill(120, false)), Some(Event::Reached(50)));
        assert_eq!(detector.observe(pill(150, true)), None);
        assert_eq!(detector.observe(pill(224, false)), Some(Event::Filled));
    }

    /// A round-ended bar a few pixels short of full is not full.
    #[test]
    fn a_round_ended_bar_short_of_its_end_is_not_full() {
        let mut detector = detector([0; MARKS], Direction::LeftToRight);
        assert_eq!(detector.observe(pill(0, false)), None);
        assert_eq!(detector.observe(pill(214, false)), None);
        assert_eq!(detector.observe(pill(224, false)), Some(Event::Filled));
    }

    /// Only the bar mode reads as a bar: the same readings in *Notify when
    /// it changes* report a change and never a full bar.
    #[test]
    fn only_the_bar_mode_reports_a_full_bar() {
        let mut detector = Detector::for_watch(Watch::Changes);
        let events: Vec<Event> = [0, 200]
            .iter()
            .filter_map(|&filled| detector.observe(bar(200, 20, filled, Direction::LeftToRight)))
            .collect();
        assert_eq!(events, vec![Event::Changed]);
        assert!(!Detector::for_watch(Watch::Fills).is_settling());
    }
}

/// The bar mode against bars drawn as real pages draw them, for the failures
/// of the maintainer's rig pass of 2026-11-19 (roadmap `1.61`; the same bars
/// as real renders are `tools/bar-harness`). Each test names one: a style, a
/// theme, a direction, a place in the area, or text near the bar. Nothing
/// here is a picture on disk: the bars are drawn pixel by pixel, which keeps
/// these tests running on every build.
#[cfg(test)]
mod real_bars {
    use super::{Detector, Direction, Event, Fingerprint, MARKS, Tuning, Watch};
    use crate::bitmap::RgbaBitmap;
    use crate::geometry::Size;
    use std::time::Duration;

    #[derive(Clone, Copy)]
    struct Theme {
        page: u8,
        track: u8,
        fill: u8,
        line: u8,
    }

    /// Luma of the test page's light and dark themes.
    const LIGHT: Theme = Theme {
        page: 255,
        track: 227,
        fill: 113,
        line: 218,
    };
    const DARK: Theme = Theme {
        page: 23,
        track: 54,
        fill: 143,
        line: 53,
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Fill {
        Flat,
        Gradient,
        Stripes,
        Segments,
    }

    #[derive(Clone, Copy)]
    struct Look {
        /// The bar's length and thickness, pixels.
        length: u32,
        thickness: u32,
        /// Page between the area's edge and the bar, along the bar and across.
        margin: (u32, u32),
        theme: Theme,
        round: bool,
        /// A border round the track, pixels.
        border: u32,
        fill: Fill,
        /// Text drawn in the middle of the bar that changes with the fill.
        text_inside: bool,
        /// A percentage beside the bar that changes with the fill.
        label_beside: bool,
        direction: Direction,
    }

    const ROUND: Look = Look {
        length: 240,
        thickness: 18,
        margin: (11, 7),
        theme: LIGHT,
        round: true,
        border: 0,
        fill: Fill::Flat,
        text_inside: false,
        label_beside: false,
        direction: Direction::LeftToRight,
    };

    /// One frame of `look`, `filled` pixels along: `block` is the left edge of
    /// an indeterminate bar's moving block (a third of the length wide)
    /// instead of a fill; `phase` moves the stripes; `dim` is the screen
    /// Windows' snipping overlay darkens.
    fn render(look: &Look, filled: u32, block: Option<i32>, phase: u32, dim: bool) -> Fingerprint {
        render_dimmed(look, filled, block, phase, &|_, _| dim)
    }

    /// [`render`], with the snipping overlay's darkening on the pixels `dim`
    /// takes (area pixels, before the bar is turned for its direction): a
    /// selection dragged over part of the area shows that part bright.
    fn render_dimmed(
        look: &Look,
        filled: u32,
        block: Option<i32>,
        phase: u32,
        dim: &dyn Fn(u32, u32) -> bool,
    ) -> Fingerprint {
        render_painted(look, filled, block, phase, &|x, y, level| {
            if dim(x, y) { level / 10 * 6 } else { level }
        })
    }

    /// [`render`], each pixel's level then passed through `paint` (area
    /// pixels, before the bar is turned for its direction): a page that
    /// changes around the bar.
    fn render_painted(
        look: &Look,
        filled: u32,
        block: Option<i32>,
        phase: u32,
        paint: &dyn Fn(u32, u32, u8) -> u8,
    ) -> Fingerprint {
        let label = if look.label_beside { 14 + 28 + 30 } else { 0 };
        let (w, h) = (
            look.margin.0 * 2 + look.length + label,
            look.margin.1 * 2 + look.thickness,
        );
        let theme = look.theme;
        let radius = f64::from(look.thickness) / 2.0;
        let length = f64::from(look.length);
        let segments = 20_u32;
        let gap = 4_u32;
        let block_width = i32::try_from(look.length / 3).unwrap_or(0);
        let lighter: i32 = if theme.track > theme.fill { 1 } else { -1 };
        let mut grey = vec![theme.page; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let (bx, by) = (
                    i64::from(x) - i64::from(look.margin.0),
                    i64::from(y) - i64::from(look.margin.1),
                );
                let in_rect = (0..i64::from(look.length)).contains(&bx)
                    && (0..i64::from(look.thickness)).contains(&by);
                let (cx, cy) = (bx as f64 + 0.5, by as f64 + 0.5);
                let in_shape = in_rect
                    && (!look.round || {
                        let dx = if cx < radius {
                            radius - cx
                        } else if cx > length - radius {
                            cx - (length - radius)
                        } else {
                            0.0
                        };
                        dx * dx + (cy - radius) * (cy - radius) <= radius * radius
                    });
                let mut level = theme.page;
                if in_shape {
                    let (bar, across) = (bx as u32, by as u32);
                    let b = i64::from(look.border);
                    let on_border = look.border > 0
                        && (bx < b
                            || bx >= i64::from(look.length) - b
                            || by < b
                            || by >= i64::from(look.thickness) - b);
                    let width = (look.length - (segments - 1) * gap) / segments;
                    let in_gap = look.fill == Fill::Segments && bar % (width + gap) >= width;
                    level = if in_gap {
                        theme.page
                    } else if on_border {
                        theme.line
                    } else {
                        theme.track
                    };
                    let is_filled = match (look.fill, block) {
                        (_, Some(left)) => (left..left + block_width).contains(&(bar as i32)),
                        (Fill::Segments, None) => {
                            bar / (width + gap) < filled * segments / look.length
                        }
                        (_, None) => bar < filled,
                    };
                    if is_filled && !on_border && !in_gap {
                        level = match look.fill {
                            Fill::Gradient if block.is_none() => {
                                let t = f64::from(bar) / f64::from(filled.max(1));
                                (f64::from(theme.fill) + f64::from(lighter) * 40.0 * (1.0 - t))
                                    as u8
                            }
                            Fill::Stripes if ((bar + across + phase * 3) / 6) % 2 == 1 => {
                                (i32::from(theme.fill) + lighter * 30) as u8
                            }
                            _ => theme.fill,
                        };
                    }
                    // Text in the middle, changing with every step.
                    let (mid, around) = (look.length / 2, look.thickness / 2);
                    if look.text_inside
                        && (mid - 12..mid + 12).contains(&bar)
                        && across + 5 >= around
                        && across <= around + 5
                        && (bar + across + filled / 2).is_multiple_of(3)
                    {
                        level = theme.page;
                    }
                }
                // A percentage beside the bar.
                let beside = i64::from(look.length) + 14;
                if look.label_beside
                    && (beside..beside + 28).contains(&bx)
                    && (i64::from(look.thickness) / 2 - 5..=i64::from(look.thickness) / 2 + 5)
                        .contains(&by)
                    && (bx + by + i64::from(filled / 2)) % 3 == 0
                {
                    level = theme.track;
                }
                grey[(y * w + x) as usize] = paint(x, y, level);
            }
        }
        // The bar was drawn left to right; turned for the others.
        let (cols, rows) = match look.direction {
            Direction::Auto | Direction::LeftToRight | Direction::RightToLeft => (w, h),
            Direction::TopToBottom | Direction::BottomToTop => (h, w),
        };
        let at = |x: u32, y: u32| match look.direction {
            Direction::Auto | Direction::LeftToRight => (y * w + x) as usize,
            Direction::RightToLeft => (y * w + (w - 1 - x)) as usize,
            Direction::TopToBottom => (x * w + y) as usize,
            Direction::BottomToTop => (x * w + (w - 1 - y)) as usize,
        };
        let mut pixels = Vec::with_capacity((cols * rows * 4) as usize);
        for y in 0..rows {
            for x in 0..cols {
                let level = grey[at(x, y)];
                pixels.extend_from_slice(&[level, level, level, 255]);
            }
        }
        let bitmap = RgbaBitmap::from_pixels(Size::new(cols, rows), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    fn detector(direction: Direction, marks: [u8; MARKS]) -> Detector {
        let mut detector = Detector::for_watch(Watch::Fills);
        detector.tune(
            Watch::Fills,
            Tuning {
                marks,
                direction,
                ..Tuning::default()
            },
        );
        detector
    }

    /// How many times `detector`'s bar was learned again mid-fill (`I-496`).
    fn relearned_mid_fill(detector: &Detector) -> u32 {
        detector
            .bar
            .as_ref()
            .map_or(0, |bar| bar.relearned_mid_fill)
    }

    /// The events of a fill, one pixel a frame, `repeat` readings of each
    /// frame 33 ms apart (about 30 a second), with the pixels filled when each
    /// came. The area is placed over the empty bar.
    fn fill(look: &Look, marks: [u8; MARKS], repeat: u32) -> Vec<(Event, u32)> {
        let mut detector = detector(look.direction, marks);
        let mut at = Duration::ZERO;
        detector.observe_at(render(look, 0, None, 0, false), at);
        let mut seen = Vec::new();
        for filled in 1..=look.length {
            let print = render(look, filled, None, filled, false);
            for _ in 0..repeat {
                at += Duration::from_millis(33);
                if let Some(event) = detector.observe_at(print.clone(), at) {
                    seen.push((event, filled));
                }
            }
        }
        // And holds there, as a finished bar does.
        let print = render(look, look.length, None, 0, false);
        for _ in 0..40 {
            at += Duration::from_millis(33);
            if let Some(event) = detector.observe_at(print.clone(), at) {
                seen.push((event, look.length));
            }
        }
        seen
    }

    /// A fill reports 50% once, not before the bar is half full and soon
    /// after, and then the full bar once, when it is.
    #[track_caller]
    fn notifies(look: &Look) {
        for repeat in [1, 12] {
            let seen = fill(look, [50, 0, 0, 0], repeat);
            let [(Event::Reached(50), half), (Event::Filled, full)] = seen[..] else {
                panic!("expected a half and a full bar, saw {seen:?} (repeat {repeat})");
            };
            let length = look.length;
            // Not early, and late by the half second a percentage is held
            // (a pixel a reading at 30 readings a second is 15 pixels; at
            // twelve readings a pixel, one or two) and by a segment's width.
            let late = if repeat == 1 { 56 } else { 28 };
            assert!(
                half * 2 >= length,
                "50% reported early, at {half} of {length}"
            );
            assert!(
                half * 2 <= length + late,
                "50% reported late, at {half} of {length}"
            );
            // The last pixels of a round tip are narrower than a cell, and a
            // bar is full when the last line that holds track is.
            assert!(
                full + 6 >= length,
                "full reported early, at {full} of {length}"
            );
        }
    }

    /// The failure that began it, in his words: *"round ends: everything
    /// correct at 20 s; at 60 s nothing notified"*. Nothing the reading sees
    /// depends on how fast the bar grows, but on where the area's cells fall
    /// on it, and a round bar's first line, a cap, looked unlike the rest of
    /// the empty bar: it was taken for already filled, and a filled line that
    /// then changed stopped the run for good. Every alignment of the bar in
    /// its cells, both speeds.
    #[test]
    fn a_round_bar_notifies_wherever_it_falls_in_the_area() {
        for along in 5..=12 {
            for across in 5..=9 {
                notifies(&Look {
                    margin: (along, across),
                    ..ROUND
                });
            }
        }
    }

    /// His 60 s run, as readings: a bar that grows by a few hundredths of a
    /// pixel between readings reads as the bar that grows by a pixel, with
    /// every picture repeated forty times.
    #[test]
    fn a_slow_fill_reads_like_a_fast_one() {
        let fast = fill(&ROUND, [50, 0, 0, 0], 1);
        let slow = fill(&ROUND, [50, 0, 0, 0], 40);
        assert_eq!(
            fast.iter().map(|(event, _)| *event).collect::<Vec<_>>(),
            slow.iter().map(|(event, _)| *event).collect::<Vec<_>>()
        );
    }

    /// *"Square with 1px border: 50% notified, full never."* A border is
    /// where the fill does not go, and a bar that ends in one is full when its
    /// last cell is part border: in a dark theme the border is the track's own
    /// colour, and cannot be told from a pixel the fill missed.
    #[test]
    fn a_square_bar_with_a_border_is_full() {
        for theme in [LIGHT, DARK] {
            for along in [8, 9, 10, 11] {
                notifies(&Look {
                    round: false,
                    border: 1,
                    theme,
                    margin: (along, 8),
                    ..ROUND
                });
            }
        }
    }

    /// *"Thin, 4 px: nothing."* A bar one cell thick in an area ten cells
    /// deep is a line's tenth, which the margin test of an eighth took for
    /// page.
    #[test]
    fn a_thin_bar_in_a_tall_area_notifies() {
        for across in [8, 12, 24] {
            for theme in [LIGHT, DARK] {
                notifies(&Look {
                    thickness: 4,
                    margin: (11, across),
                    theme,
                    ..ROUND
                });
            }
        }
    }

    /// *"Thick, with the percentage inside: nothing."* The text changes in
    /// the middle of the bar with every step and is not the fill.
    #[test]
    fn a_thick_bar_with_text_inside_notifies() {
        for theme in [LIGHT, DARK] {
            notifies(&Look {
                thickness: 34,
                text_inside: true,
                theme,
                ..ROUND
            });
        }
    }

    /// *"Gradient fill: nothing."* The fill's start and end differ in colour,
    /// and the gradient stretches as the fill grows.
    #[test]
    fn a_gradient_fill_notifies() {
        for theme in [LIGHT, DARK] {
            notifies(&Look {
                fill: Fill::Gradient,
                theme,
                ..ROUND
            });
        }
    }

    /// *"Striped and animated: worked fully."* It still must: the stripes
    /// move on every frame and the far end is not the start's colour.
    #[test]
    fn a_striped_fill_notifies() {
        for theme in [LIGHT, DARK] {
            notifies(&Look {
                fill: Fill::Stripes,
                theme,
                ..ROUND
            });
        }
    }

    /// *"Segmented 20 blocks with 4 px gaps: nothing."* A line in a gap has
    /// no track and never changes; it is part of the bar and is passed over.
    #[test]
    fn a_segmented_bar_notifies() {
        for theme in [LIGHT, DARK] {
            for along in [8, 9, 10, 11] {
                notifies(&Look {
                    fill: Fill::Segments,
                    round: false,
                    thickness: 20,
                    margin: (along, 8),
                    theme,
                    ..ROUND
                });
            }
        }
    }

    /// *"Fills from the right, and vertical from the bottom: nothing."*
    #[test]
    fn a_bar_filling_from_the_right_or_the_bottom_notifies() {
        for direction in [
            Direction::RightToLeft,
            Direction::TopToBottom,
            Direction::BottomToTop,
        ] {
            for theme in [LIGHT, DARK] {
                notifies(&Look {
                    direction,
                    theme,
                    ..ROUND
                });
            }
        }
    }

    /// *"Dark mode doesn't seem to work."* A dark page and a track a little
    /// lighter than it; every style above runs in both themes too, and here
    /// the round ends and the thin bar in particular, whose edge cells are the
    /// least different from the page.
    #[test]
    fn a_bar_on_a_dark_page_notifies() {
        notifies(&Look {
            theme: DARK,
            ..ROUND
        });
        notifies(&Look {
            theme: DARK,
            thickness: 4,
            ..ROUND
        });
    }

    /// A percentage beside the bar that changes with every step is not part of
    /// it: 50% is the bar's own half, and the bar is full at its own end.
    #[test]
    fn a_percentage_beside_the_bar_is_not_the_bar() {
        for theme in [LIGHT, DARK] {
            for margin in [(11, 7), (13, 9)] {
                notifies(&Look {
                    label_beside: true,
                    theme,
                    margin,
                    ..ROUND
                });
            }
        }
    }

    /// An area drawn tight over the bar, with no page round it.
    #[test]
    fn a_tight_area_over_the_bar_notifies() {
        for round in [false, true] {
            notifies(&Look {
                round,
                margin: (0, 0),
                ..ROUND
            });
        }
    }

    /// `I-497`: on an area with less than a cell of page round the bar
    /// (none, or 3 pixels), a theme switched in the middle of a fill changes
    /// every line in one reading, and read as the fill reaching the end. The
    /// line past the old front looks like the new empty track, not like the
    /// fill behind it, so it is not a full bar; the one full bar comes when
    /// the fill really ends.
    #[test]
    fn a_theme_switch_on_a_tight_area_is_not_a_full_bar() {
        for margin in [(0, 0), (3, 3)] {
            for (from, to) in [(LIGHT, DARK), (DARK, LIGHT)] {
                let look = Look {
                    margin,
                    theme: from,
                    ..ROUND
                };
                let mut detector = detector(look.direction, [50, 0, 0, 0]);
                let mut at = Duration::ZERO;
                let mut events = Vec::new();
                for filled in (0..=72).step_by(4) {
                    at += Duration::from_millis(100);
                    events.extend(detector.observe_at(render(&look, filled, None, 0, false), at));
                }
                let switched = Look { theme: to, ..look };
                for _ in 0..10 {
                    at += Duration::from_millis(100);
                    events.extend(detector.observe_at(render(&switched, 72, None, 0, false), at));
                }
                assert_eq!(events, vec![], "margin {margin:?}");
                // The fill goes on in the new theme: no full bar before its
                // end, and one once it ends and the page holds still, read as
                // a fill finished under a cover (the waits of `I-493`).
                for filled in (76..switched.length).step_by(4) {
                    at += Duration::from_millis(100);
                    let event = detector.observe_at(render(&switched, filled, None, 0, false), at);
                    assert_ne!(event, Some(Event::Filled), "margin {margin:?}, at {filled}");
                }
                for _ in 0..70 {
                    at += Duration::from_millis(100);
                    events.extend(
                        detector.observe_at(render(&switched, switched.length, None, 0, false), at),
                    );
                }
                assert_eq!(
                    events.iter().filter(|&&e| e == Event::Filled).count(),
                    1,
                    "margin {margin:?}: {events:?}"
                );
            }
        }
    }

    /// `I-501` (review of `#189`, round 6, and the founder's rig pass of
    /// `#189`, 2026-11-30): with the direction on Auto (the default), a tight
    /// area whose theme is switched early in a fill, before Auto has taken an
    /// end, gave no full bar at all. The end with no front read the switch as
    /// a full bar and stayed an undecided rival, and while any end covered,
    /// Auto dropped every event. Undecided, one cover holds for every end.
    #[test]
    fn an_early_theme_switch_on_auto_still_gives_the_full_bar() {
        for margin in [(0, 0), (3, 3)] {
            for (from, to) in [(LIGHT, DARK), (DARK, LIGHT)] {
                // Placed part full, then switched after one rise or two: Auto
                // takes an end only after `AUTO_RISES`, or a lead of
                // `AUTO_LEAD`.
                for (placed, rises) in [(72_u32, 1_u32), (72, 2), (120, 1), (24, 1)] {
                    for direction in [Direction::Auto, Direction::LeftToRight] {
                        let look = Look {
                            margin,
                            theme: from,
                            direction,
                            ..ROUND
                        };
                        let case = format!(
                            "{direction:?}, margin {margin:?}, page {}, placed at {placed}, {rises} rise(s)",
                            from.page
                        );
                        let mut detector = detector(direction, [50, 0, 0, 0]);
                        let mut at = Duration::ZERO;
                        let mut events = Vec::new();
                        let switch_at = placed + 4 * rises;
                        for filled in (placed..=switch_at).step_by(4) {
                            at += Duration::from_millis(100);
                            events.extend(
                                detector.observe_at(render(&look, filled, None, 0, false), at),
                            );
                        }
                        let switched = Look { theme: to, ..look };
                        for _ in 0..10 {
                            at += Duration::from_millis(100);
                            let event = detector
                                .observe_at(render(&switched, switch_at, None, 0, false), at);
                            assert_ne!(event, Some(Event::Filled), "{case}: at the switch");
                            events.extend(event);
                        }
                        for filled in (switch_at + 4..switched.length).step_by(4) {
                            at += Duration::from_millis(100);
                            let event =
                                detector.observe_at(render(&switched, filled, None, 0, false), at);
                            assert_ne!(event, Some(Event::Filled), "{case}: at {filled}");
                            events.extend(event);
                        }
                        for _ in 0..70 {
                            at += Duration::from_millis(100);
                            events.extend(detector.observe_at(
                                render(&switched, switched.length, None, 0, false),
                                at,
                            ));
                        }
                        assert_eq!(
                            events.iter().filter(|&&e| e == Event::Filled).count(),
                            1,
                            "{case}: {events:?}"
                        );
                    }
                }
            }
        }
    }

    /// `I-500`: a tight area whose fill ended inside the relearn wait gave
    /// its one late full bar and then reported nothing for every later fill,
    /// since the bar was learned again from that full bar. A bar reported
    /// full under a cover is known to be full, and is learned again once it
    /// empties.
    #[test]
    fn a_tight_area_reads_the_fills_after_a_fill_ended_under_a_cover() {
        for direction in [Direction::LeftToRight, Direction::Auto] {
            for (from, to) in [(LIGHT, DARK), (DARK, LIGHT)] {
                let look = Look {
                    margin: (0, 0),
                    theme: from,
                    direction,
                    ..ROUND
                };
                let case = format!("{direction:?}");
                let mut detector = detector(direction, [50, 0, 0, 0]);
                let mut at = Duration::ZERO;
                let mut events = Vec::new();
                for filled in (0..=96).step_by(4) {
                    at += Duration::from_millis(100);
                    events.extend(detector.observe_at(render(&look, filled, None, 0, false), at));
                }
                let switched = Look { theme: to, ..look };
                // The fill ends inside the relearn wait.
                for filled in (96..=switched.length).step_by(24).chain([switched.length]) {
                    events.extend(feed(&mut detector, &switched, filled, false, 99, &mut at));
                }
                events.extend(feed(
                    &mut detector,
                    &switched,
                    switched.length,
                    false,
                    7_000,
                    &mut at,
                ));
                assert_eq!(
                    events.iter().filter(|&&e| e == Event::Filled).count(),
                    1,
                    "{case}: the fill that ended under the wait: {events:?}"
                );
                for round in 0..3 {
                    let mut fill = feed(&mut detector, &switched, 0, false, 660, &mut at);
                    for filled in (0..=switched.length).step_by(4).chain([switched.length]) {
                        fill.extend(feed(&mut detector, &switched, filled, false, 66, &mut at));
                    }
                    assert_eq!(
                        fill,
                        vec![Event::Reached(50), Event::Filled],
                        "{case}: fill {round} after it"
                    );
                }
            }
        }
    }

    /// The other side of `I-497`'s rule, guarding it against refusing real
    /// fills (so it fails when the rule refuses too much, not when the rule
    /// is removed): on the same tight areas, a fill that jumps from 30% to
    /// the end between two readings (a bar read seldom, or a job that
    /// finished at once) is still a full bar, since the lines past the old
    /// front look like the fill behind it; with text inside the bar or a
    /// percentage beside it that changes with the fill too (review of `#189`,
    /// round 1).
    #[test]
    fn a_fill_that_jumps_to_the_end_on_a_tight_area_is_full() {
        let labels = [(false, false), (true, false), (false, true)];
        for margin in [(0, 0), (3, 3), (8, 8)] {
            for ((theme, light), (text_inside, label_beside)) in [(LIGHT, true), (DARK, false)]
                .into_iter()
                .flat_map(|theme| labels.map(|label| (theme, label)))
            {
                // A percentage beside a bar with no page between them is the
                // documented limit of the bar mode (a label is left out only
                // past `GAP_LINES` + 1 lines of page): the jump is not a full
                // bar there with or without this rule.
                if label_beside && margin == (0, 0) {
                    continue;
                }
                let look = Look {
                    margin,
                    theme,
                    text_inside,
                    label_beside,
                    ..ROUND
                };
                // From 30 % to 60 %: at 40 % to 60 % the old front lies in
                // the text drawn in the middle of the bar (review of `#189`,
                // round 2).
                for from in [72_u32, 96, 120, 144] {
                    let mut detector = detector(look.direction, [0; MARKS]);
                    let mut at = Duration::ZERO;
                    let mut events = Vec::new();
                    for filled in (0..=from).step_by(4) {
                        at += Duration::from_millis(100);
                        events
                            .extend(detector.observe_at(render(&look, filled, None, 0, false), at));
                    }
                    at += Duration::from_millis(100);
                    events.extend(
                        detector.observe_at(render(&look, look.length, None, 0, false), at),
                    );
                    let at_once = events.clone();
                    // The full bar held, as a finished job's bar stays.
                    for _ in 0..70 {
                        at += Duration::from_millis(100);
                        events.extend(
                            detector.observe_at(render(&look, look.length, None, 0, false), at),
                        );
                    }
                    let case = format!(
                        "margin {margin:?}, text inside {text_inside}, label beside {label_beside}, from {from}"
                    );
                    // The accepted trade of the founder's option (a): text
                    // that changes at the old front can make a jump look
                    // unlike the fill. Measured: on a light bar with text
                    // inside, a jump from 60 % to the end in one reading is
                    // refused, and since the picture it settles on cannot be
                    // told from a theme switch on a paused bar, its full bar
                    // is lost (pinned here, so that a fix or a worsening
                    // shows). Every other case is a full bar at once.
                    // Only on a tight area: with page round the bar the rule
                    // does not apply (review of `#189`, round 3).
                    let lost = text_inside && light && from == 144 && margin != (8, 8);
                    let expected = if lost { vec![] } else { vec![Event::Filled] };
                    assert_eq!(at_once, expected, "{case}");
                    assert_eq!(events, expected, "{case}");
                }
            }
        }
    }

    /// *"Marquee: notified 50% repeatedly; it must notify nothing."* An
    /// indeterminate bar's block grows into the track from the start end as a
    /// fill does, and leaves it again. At any speed from a sweep of three
    /// seconds, whatever the percentages: a fill keeps what it reached, a block
    /// does not (a percentage is reported once held for half a second).
    #[test]
    fn a_marquee_notifies_nothing() {
        for pace in [3_i32, 6, 12] {
            let look = ROUND;
            let mut detector = detector(look.direction, [20, 50, 80, 0]);
            let mut at = Duration::ZERO;
            detector.observe_at(render(&look, 0, None, 0, false), at);
            let third = i32::try_from(look.length / 3).unwrap_or(0);
            let mut events = Vec::new();
            for _ in 0..3 {
                let mut left = -third;
                while left < i32::try_from(look.length).unwrap_or(0) {
                    at += Duration::from_millis(33);
                    let print = render(&look, 0, Some(left), 0, false);
                    events.extend(detector.observe_at(print, at));
                    left += pace;
                }
            }
            assert_eq!(events, vec![], "a block moving {pace} pixels a reading");
        }
    }

    /// The limit of [`Bar`]'s calm, pinned (reviews of `#178`, rounds 11 and
    /// 12): a block a third of the bar long moving a pixel a reading, a sweep
    /// of about ten seconds, stays joined to the start end with its front past
    /// 20% for over a second, longer than [`MARK_CALM`], and 20% is reported
    /// on each sweep. Nothing above the block's length is, and never the full
    /// bar.
    #[test]
    fn a_marquee_slower_than_the_calm_reports_only_below_its_block() {
        let look = ROUND;
        let mut detector = detector(look.direction, [20, 50, 80, 0]);
        let mut at = Duration::ZERO;
        detector.observe_at(render(&look, 0, None, 0, false), at);
        let third = i32::try_from(look.length / 3).unwrap_or(0);
        let mut events = Vec::new();
        for _ in 0..3 {
            let mut left = -third;
            while left < i32::try_from(look.length).unwrap_or(0) {
                at += Duration::from_millis(33);
                let print = render(&look, 0, Some(left), 0, false);
                events.extend(detector.observe_at(print, at));
                left += 1;
            }
        }
        assert_eq!(events, vec![Event::Reached(20); 3]);
    }

    /// Win+Shift+S darkens everything, the page round the bar too; a fill
    /// never changes that. The reading is not a fill, whatever the bar does
    /// under it.
    #[test]
    fn a_darkened_screen_is_not_a_fill_for_any_style() {
        for (which, look) in [
            ROUND,
            Look {
                thickness: 4,
                ..ROUND
            },
            Look {
                theme: DARK,
                ..ROUND
            },
        ]
        .into_iter()
        .enumerate()
        {
            let mut detector = detector(look.direction, [50, 0, 0, 0]);
            let mut at = Duration::ZERO;
            detector.observe_at(render(&look, 0, None, 0, false), at);
            let mut events = Vec::new();
            for filled in [0, 60, 120, 240] {
                for _ in 0..3 {
                    at += Duration::from_millis(333);
                    events.extend(detector.observe_at(render(&look, filled, None, 0, true), at));
                }
            }
            assert_eq!(events, vec![], "the screen is dim, look {which}");
        }
    }

    /// The maintainer's rig trace of `#178`, 2026-11-20, replayed: during
    /// Win+Shift+S the host lost the page's word on the area's mark, skipped
    /// a reading, and learned the bar again from the next one, which was the
    /// darkened screen; a selection dragged over it then read as a full bar,
    /// ten times in a minute. The synthetic darkening of the tests above does
    /// not reproduce it, so these are the rig's own readings
    /// (`tests/fixtures/snip-skip-2026-11-20.txt`). Held over the skip
    /// ([`Detector::hold`]), the bar keeps what it learned and reports
    /// nothing; learned again, as the host did, the same readings report a
    /// full bar.
    #[test]
    fn a_bar_held_over_a_skip_does_not_learn_the_darkened_screen() {
        let readings: Vec<(Duration, Fingerprint)> =
            include_str!("../tests/fixtures/snip-skip-2026-11-20.txt")
                .lines()
                .filter(|line| !line.starts_with('#'))
                .map(|line| {
                    let parts: Vec<&str> = line.split(' ').collect();
                    let number = |at: usize| parts[at].parse::<u32>().unwrap_or(0);
                    let cells = (0..parts[5].len() / 2)
                        .map(|at| {
                            u8::from_str_radix(&parts[5][at * 2..at * 2 + 2], 16).unwrap_or(0)
                        })
                        .collect();
                    let hidden = parts[6].chars().map(|digit| digit == '1').collect();
                    (
                        Duration::from_millis(u64::from(number(0))),
                        Fingerprint {
                            columns: number(1),
                            rows: number(2),
                            cells,
                            // The trace recorded brightness only: no colour.
                            colours: Vec::new(),
                            hidden,
                            edge: (number(3), number(4)),
                            // The trace did not record the host's word on
                            // its windows: read as none, its hidden cells kept.
                            windowed: false,
                            pixels: None,
                        },
                    )
                })
                .collect();
        assert_eq!(readings.len(), 39, "the fixture");
        let marks = [25, 50, 75, 0];
        // Held: learned from the empty bar, read up to the skip, held.
        let mut held = detector(Direction::LeftToRight, marks);
        let mut events = Vec::new();
        for (at, print) in &readings[..2] {
            events.extend(held.observe_at(print.clone(), *at));
        }
        held.hold();
        for (at, print) in &readings[2..] {
            events.extend(held.observe_at(print.clone(), *at));
        }
        assert_eq!(events, vec![], "held over the skip");
        // Learned again from the first reading after the skip.
        let mut again = detector(Direction::LeftToRight, marks);
        let events: Vec<Event> = readings[2..]
            .iter()
            .filter_map(|(at, print)| again.observe_at(print.clone(), *at))
            .collect();
        assert_eq!(
            events,
            vec![Event::Filled],
            "learned again, as the host did"
        );
    }

    /// Feeds `look` at `filled` for `ms` milliseconds, a reading every 33.
    fn feed(
        detector: &mut Detector,
        look: &Look,
        filled: u32,
        dim: bool,
        ms: u64,
        at: &mut Duration,
    ) -> Vec<Event> {
        let print = render(look, filled, None, 0, dim);
        let mut events = Vec::new();
        for _ in 0..ms / 33 {
            *at += Duration::from_millis(33);
            events.extend(detector.observe_at(print.clone(), *at));
        }
        events
    }

    /// `I-493`, found by the founder on 2026-11-20: an area placed in a light
    /// page that was then switched to dark never read again, since every
    /// reading looked covered. A page that stays changed and still for
    /// [`RELEARN_AFTER`] is a new page: the bar is learned again from it and
    /// read, an idle bar and one switched in the middle of its fill alike.
    /// Switched mid-fill, it was lost until `I-496` (the founder's rig pass
    /// of `main`, 2026-11-25): *"if the bar is already filling the relearn
    /// doesn't work"*.
    #[test]
    fn a_bar_reads_again_after_its_page_changes_for_good() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        // Switched while idle, then filled.
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&ROUND, 0, None, 0, false), at);
        let mut events = feed(&mut area, &dark, 0, false, 5_400, &mut at);
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(
            events,
            vec![Event::Reached(50), Event::Filled],
            "switched while idle"
        );
        // Switched at 10% while it fills (`I-496`): the page holds still in
        // its new look and the bar only grows, so after five seconds the bar
        // is learned again mid-fill. The two percentages it passed during
        // the wait come late, the highest only, as any reading that passes
        // two does; the full bar comes on time. The bar empties for the next
        // file and that fill is read whole. (A full bar held still that long
        // is learned full: a bar already full at the first reading, a limit
        // of [`Bar`].)
        let mut area = detector(ROUND.direction, [25, 50, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&ROUND, 0, None, 0, false), at);
        let mut events = feed(&mut area, &ROUND, 24, false, 330, &mut at);
        for filled in (24..=ROUND.length).step_by(2) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        events.extend(feed(&mut area, &dark, ROUND.length, false, 1_000, &mut at));
        events.extend(feed(&mut area, &dark, 0, false, 5_400, &mut at));
        assert_eq!(
            events,
            vec![Event::Reached(50), Event::Filled],
            "the fill switched under it is read"
        );
        assert_eq!(relearned_mid_fill(&area), 1, "learned again once, mid-fill");
        // And from dark to light: a page that got brighter is never the
        // snipping overlay, whose page is too dark to take a factor from.
        let mut back = detector(ROUND.direction, [25, 50, 0, 0]);
        let mut at_back = Duration::ZERO;
        back.observe_at(render(&dark, 0, None, 0, false), at_back);
        let mut switched = feed(&mut back, &dark, 24, false, 330, &mut at_back);
        for filled in (24..=ROUND.length).step_by(2) {
            switched.extend(feed(&mut back, &ROUND, filled, false, 66, &mut at_back));
        }
        assert_eq!(
            switched,
            vec![Event::Reached(50), Event::Filled],
            "switched from dark to light"
        );
        assert_eq!(
            relearned_mid_fill(&back),
            1,
            "dark to light, learned again once"
        );
        // Switched at 70 %, the fill done 2.4 seconds later, inside the wait
        // (review of `#186`, round 1): the full bar is reported, not learned
        // as the new empty one; once it empties and holds still it is
        // learned, and the next fill is read whole.
        let mut late = detector(ROUND.direction, [25, 50, 0, 0]);
        let mut at_late = Duration::ZERO;
        late.observe_at(render(&ROUND, 0, None, 0, false), at_late);
        let mut finished = Vec::new();
        for filled in (0..=168).step_by(4) {
            finished.extend(feed(&mut late, &ROUND, filled, false, 66, &mut at_late));
        }
        for filled in (168..=ROUND.length).step_by(2) {
            finished.extend(feed(&mut late, &dark, filled, false, 66, &mut at_late));
        }
        finished.extend(feed(
            &mut late,
            &dark,
            ROUND.length,
            false,
            6_000,
            &mut at_late,
        ));
        assert_eq!(
            finished,
            vec![Event::Reached(25), Event::Reached(50), Event::Filled],
            "a fill done inside the wait"
        );
        finished.clear();
        finished.extend(feed(&mut late, &dark, 0, false, 5_400, &mut at_late));
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            finished.extend(feed(&mut late, &dark, filled, false, 66, &mut at_late));
        }
        assert_eq!(
            finished,
            vec![Event::Reached(25), Event::Reached(50), Event::Filled],
            "the fill after it"
        );
        // Switched at 10 %, the fill done 3.6 seconds later (review of
        // `#186`, round 2): too little of the bar held still to tell the
        // overlay from a theme, and the full bar must still come, either way
        // round. The percentages it passed inside the wait are below the
        // full bar, the highest moment, so only that is reported.
        for (before, after) in [(&ROUND, &dark), (&dark, &ROUND)] {
            let mut early = detector(ROUND.direction, [25, 50, 0, 0]);
            let mut at_early = Duration::ZERO;
            early.observe_at(render(before, 0, None, 0, false), at_early);
            let mut fast = Vec::new();
            for filled in (0..=24).step_by(4) {
                fast.extend(feed(&mut early, before, filled, false, 66, &mut at_early));
            }
            for filled in (24..=ROUND.length).step_by(4) {
                fast.extend(feed(&mut early, after, filled, false, 66, &mut at_early));
            }
            fast.extend(feed(
                &mut early,
                after,
                ROUND.length,
                false,
                6_000,
                &mut at_early,
            ));
            assert_eq!(
                fast,
                vec![Event::Filled],
                "switched at 10 % from page {}",
                before.theme.page
            );
        }
        events.clear();
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(
            events,
            vec![Event::Reached(25), Event::Reached(50), Event::Filled],
            "the next fill"
        );
    }

    /// Review of `#179`, round 2: the page changed for good while one of
    /// UP-TAKE's own windows lies over part of the area. The bar is not
    /// learned again until the window has gone, or it would keep the hole;
    /// then it is, and read whole.
    #[test]
    fn a_bar_is_not_learned_again_under_a_card() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&ROUND, 0, None, 0, false), at);
        // A card over the right half for eight seconds, the page switched.
        let mut carded = render(&dark, 0, None, 0, false);
        for row in 0..carded.rows {
            for column in carded.columns / 2..carded.columns {
                if let Some(cell) = carded
                    .hidden
                    .get_mut((row * carded.columns + column) as usize)
                {
                    *cell = true;
                }
            }
        }
        carded.windowed = true;
        for _ in 0..240 {
            at += Duration::from_millis(33);
            assert_eq!(area.observe_at(carded.clone(), at), None);
        }
        let Some(bar) = area.bar.as_ref() else {
            panic!("a bar detector");
        };
        assert!(bar.covering, "not learned again under the card");
        // The card gone: not learned at once (what it hid has not been seen
        // still, review of `#179`, round 4), then after five seconds whole.
        let mut events = feed(&mut area, &dark, 0, false, 4_900, &mut at);
        let Some(bar) = area.bar.as_ref() else {
            panic!("a bar detector");
        };
        assert!(bar.covering, "not learned again before five seconds");
        events.extend(feed(&mut area, &dark, 0, false, 500, &mut at));
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Review of `#179`, round 6: a card already over the area when the bar
    /// is first learned. The bar is not learned under it, nor learned again
    /// under it after the page changes; it is learned once the card has gone,
    /// and read whole.
    #[test]
    fn a_bar_is_never_learned_under_one_of_up_takes_windows() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let card = |look: &Look| {
            let mut print = render(look, 0, None, 0, false);
            for row in 0..print.rows {
                for column in print.columns / 2..print.columns {
                    if let Some(cell) = print
                        .hidden
                        .get_mut((row * print.columns + column) as usize)
                    {
                        *cell = true;
                    }
                }
            }
            print.windowed = true;
            print
        };
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        // Placed with a card over it, the page then switched under the card.
        for print in [card(&ROUND), card(&dark)] {
            for _ in 0..240 {
                at += Duration::from_millis(33);
                assert_eq!(area.observe_at(print.clone(), at), None);
            }
        }
        assert!(
            area.bar.as_ref().is_some_and(|bar| bar.empty.is_none()),
            "not learned under the card"
        );
        // The card gone: learned at once from the first reading without it.
        let mut events = feed(&mut area, &dark, 0, false, 330, &mut at);
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Review of `#179`, round 8: a skipped reading in the middle of the
    /// relearn wait ([`Detector::hold`]) starts the wait again, since nothing
    /// was seen still in the gap.
    #[test]
    fn a_skip_starts_the_relearn_wait_again() {
        let dark = render(
            &Look {
                theme: DARK,
                ..ROUND
            },
            0,
            None,
            0,
            false,
        );
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let ms = Duration::from_millis;
        let covering = |area: &Detector| area.bar.as_ref().is_some_and(|bar| bar.covering);
        area.observe_at(render(&ROUND, 0, None, 0, false), ms(0));
        area.observe_at(dark.clone(), ms(1_000));
        area.hold();
        area.observe_at(dark.clone(), ms(6_500));
        assert!(covering(&area), "the gap is not stillness");
        area.observe_at(dark.clone(), ms(11_000));
        assert!(covering(&area), "4.5 s after the gap: still waiting");
        area.observe_at(dark, ms(11_600));
        assert!(
            !covering(&area),
            "five seconds after the gap: learned again"
        );
    }

    /// Review of `#179`, round 5: a card's readings do not start the wait
    /// either. Read seldom (the host's two-second idle), a carded reading
    /// two seconds before the card goes is not the wait's start: five
    /// seconds after the card went, not five after that reading.
    #[test]
    fn the_relearn_wait_starts_after_the_card() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let mut carded = render(&dark, 0, None, 0, false);
        for row in 0..carded.rows {
            for column in carded.columns / 2..carded.columns {
                if let Some(cell) = carded
                    .hidden
                    .get_mut((row * carded.columns + column) as usize)
                {
                    *cell = true;
                }
            }
        }
        carded.windowed = true;
        let clear = render(&dark, 0, None, 0, false);
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let ms = Duration::from_millis;
        area.observe_at(render(&ROUND, 0, None, 0, false), ms(0));
        area.observe_at(carded, ms(2_000));
        area.observe_at(clear.clone(), ms(4_000));
        area.observe_at(clear.clone(), ms(8_500));
        let covering = |area: &Detector| area.bar.as_ref().is_some_and(|bar| bar.covering);
        assert!(covering(&area), "4.5 s after the card went: still waiting");
        area.observe_at(clear, ms(9_100));
        assert!(!covering(&area), "five seconds after: learned again");
    }

    /// Review of `#179`, round 3: a card already over part of the area in the
    /// last clear reading, and still there when the page changes for good:
    /// the bar is not learned again with that hole either.
    #[test]
    fn a_card_from_before_the_page_changed_also_waits() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let card = |look: &Look| {
            let mut print = render(look, 0, None, 0, false);
            for row in 0..print.rows {
                for column in print.columns / 2..print.columns {
                    if let Some(cell) = print
                        .hidden
                        .get_mut((row * print.columns + column) as usize)
                    {
                        *cell = true;
                    }
                }
            }
            print.windowed = true;
            print
        };
        let mut area = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&ROUND, 0, None, 0, false), at);
        // The card comes on the old page, then the page switches under it.
        for print in [card(&ROUND), card(&dark)] {
            for _ in 0..240 {
                at += Duration::from_millis(33);
                assert_eq!(area.observe_at(print.clone(), at), None);
            }
        }
        let Some(bar) = area.bar.as_ref() else {
            panic!("a bar detector");
        };
        assert!(bar.covering, "not learned again under the card");
        let mut events = feed(&mut area, &dark, 0, false, 5_400, &mut at);
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut area, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// The other side of [`RELEARN_AFTER`]: a darkened screen (Win+Shift+S)
    /// held a little short of it, then gone, is a cover and nothing more. The
    /// bar is not learned from it and nothing is reported.
    #[test]
    fn a_cover_held_short_of_the_relearn_wait_is_only_a_cover() {
        let mut detector = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        detector.observe_at(render(&ROUND, 0, None, 0, false), at);
        let mut events = feed(&mut detector, &ROUND, 60, false, 330, &mut at);
        events.extend(feed(&mut detector, &ROUND, 60, true, 4_900, &mut at));
        events.extend(feed(&mut detector, &ROUND, 60, false, 330, &mut at));
        for filled in (60..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut detector, &ROUND, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// The founder's rig pass of `#186`, 2026-11-30: a fill to the end, the
    /// bar reset and filled again, Win+Shift+S held open (its frozen, darkened
    /// picture is wholly still) for longer than [`RELEARN_AFTER`], then
    /// closed: the area never reported again. The darkened screen is not a
    /// new page, held still or not.
    #[test]
    fn a_snip_held_open_past_the_relearn_wait_is_only_a_cover() {
        // A light page, and a dark one too dark to tell a factor by (review
        // of `#186`, round 4).
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        // And both drawn tight over the bar, with no page at all (review of
        // `#189`, round 5).
        let tight = Look {
            margin: (0, 0),
            ..ROUND
        };
        let tight_dark = Look {
            margin: (0, 0),
            ..dark
        };
        for look in [&ROUND, &dark, &tight, &tight_dark] {
            let page = format!("{} margin {:?}", look.theme.page, look.margin);
            let fill = |detector: &mut Detector, from: u32, at: &mut Duration| {
                let mut events = Vec::new();
                for filled in (from..=look.length).step_by(4).chain([look.length]) {
                    events.extend(feed(detector, look, filled, false, 66, at));
                }
                events
            };
            let mut detector = detector(look.direction, [50, 0, 0, 0]);
            let mut at = Duration::ZERO;
            detector.observe_at(render(look, 0, None, 0, false), at);
            assert_eq!(
                fill(&mut detector, 0, &mut at),
                vec![Event::Reached(50), Event::Filled],
                "first fill, page {page}"
            );
            let mut events = feed(&mut detector, look, 0, false, 660, &mut at);
            let third = look.length / 3;
            for filled in (0..=third).step_by(4) {
                events.extend(feed(&mut detector, look, filled, false, 66, &mut at));
            }
            assert_eq!(
                events,
                vec![],
                "the reset and the refill's start, page {page}"
            );
            // The snipping overlay: one frozen, darkened picture, ten seconds.
            assert_eq!(
                feed(&mut detector, look, third, true, 10_000, &mut at),
                vec![],
                "nothing under the overlay, page {page}"
            );
            // Not learned from the overlay: still waiting for the page (on a
            // tight area the outcome after it is the same either way, so only
            // this tells the rule is kept there).
            assert!(
                detector.bar.as_ref().is_some_and(|bar| bar.covering),
                "learned the overlay, page {page}"
            );
            // The host is not asked to wake at once and again while the
            // overlay stays open (review of `#186`, round 4).
            assert!(
                detector
                    .relearn_due_in(at)
                    .is_none_or(|due| due >= Duration::from_secs(4)),
                "no overdue relearn under the overlay, page {page}"
            );
            if look.margin == (0, 0) {
                // No page to see the overlay go: a tight area reads again once
                // the bar holds still, and the fill that ended under the wait
                // gives its full bar then, late (the Known limits, `I-497`).
                let mut refill = fill(&mut detector, third, &mut at);
                refill.extend(feed(
                    &mut detector,
                    look,
                    look.length,
                    false,
                    6_000,
                    &mut at,
                ));
                assert_eq!(
                    refill.iter().filter(|&&e| e == Event::Filled).count(),
                    1,
                    "the refill's full bar, late, page {page}: {refill:?}"
                );
            } else {
                assert_eq!(
                    fill(&mut detector, third, &mut at),
                    vec![Event::Reached(50), Event::Filled],
                    "the refill, once the overlay is closed, page {page}"
                );
            }
            // A tight area that ended a fill under the wait reads the fills
            // after it too: until `I-500` it stayed deaf to them, overlay or
            // not.
            for round in 0..2 {
                assert_eq!(
                    feed(&mut detector, look, 0, false, 660, &mut at),
                    vec![],
                    "reset {round}, page {page}"
                );
                assert_eq!(
                    fill(&mut detector, 0, &mut at),
                    vec![Event::Reached(50), Event::Filled],
                    "fill {round} after the overlay, page {page}"
                );
            }
        }
    }

    /// A page that changed while the host could not read ([`Detector::hold`])
    /// is a new page too, once it has stayed so for [`RELEARN_AFTER`].
    #[test]
    fn a_page_changed_over_a_skip_is_read_again() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let mut detector = detector(ROUND.direction, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        detector.observe_at(render(&ROUND, 0, None, 0, false), at);
        detector.hold();
        let mut events = feed(&mut detector, &dark, 0, false, 5_400, &mut at);
        for filled in (0..=ROUND.length).step_by(4).chain([ROUND.length]) {
            events.extend(feed(&mut detector, &dark, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Roadmap `1.74`, the founder's wish of 2026-11-20 (*"have the area work
    /// automatically with every fill direction"*): with [`Direction::Auto`],
    /// a bar filling from any of its four ends, in any style, is read as it
    /// is with its own direction set by hand, and so is one placed part full.
    #[test]
    fn auto_finds_every_direction() {
        for direction in [
            Direction::LeftToRight,
            Direction::RightToLeft,
            Direction::TopToBottom,
            Direction::BottomToTop,
        ] {
            for fill in [Fill::Flat, Fill::Gradient, Fill::Stripes, Fill::Segments] {
                for placed in [0, 72] {
                    let look = Look {
                        direction,
                        fill,
                        round: false,
                        ..ROUND
                    };
                    let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
                    let mut at = Duration::ZERO;
                    area.observe_at(render(&look, placed, None, 0, false), at);
                    let mut events = Vec::new();
                    for (frame, filled) in (placed..=look.length)
                        .step_by(2)
                        .chain([look.length])
                        .enumerate()
                    {
                        for _ in 0..4 {
                            at += Duration::from_millis(33);
                            let print = render(&look, filled, None, frame as u32, false);
                            events.extend(area.observe_at(print, at));
                        }
                    }
                    for _ in 0..20 {
                        at += Duration::from_millis(33);
                        let print = render(&look, look.length, None, 0, false);
                        events.extend(area.observe_at(print, at));
                    }
                    assert_eq!(
                        events,
                        vec![Event::Reached(50), Event::Filled],
                        "{direction:?}, fill {}, placed at {placed}",
                        fill as u8
                    );
                }
            }
        }
    }

    /// Review of `#180`, round 1: with [`Direction::Auto`], a bar that jumps
    /// from empty to full in one reading is full, whichever end it filled
    /// from; and percentages changed while Auto decides hold for the end it
    /// takes.
    #[test]
    fn auto_reports_a_jump_to_full_and_keeps_new_marks() {
        for direction in [Direction::LeftToRight, Direction::RightToLeft] {
            let look = Look { direction, ..ROUND };
            let mut area = detector(Direction::Auto, [0; MARKS]);
            let mut at = Duration::ZERO;
            area.observe_at(render(&look, 0, None, 0, false), at);
            let mut events = Vec::new();
            for _ in 0..40 {
                at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, look.length, None, 0, false), at));
            }
            assert_eq!(events, vec![Event::Filled], "{direction:?}, a jump to full");
            // Emptied, then filled the ordinary way: the end is found then
            // (review of `#180`, round 2: the first end tried was kept).
            area.tune(
                Watch::Fills,
                Tuning {
                    marks: [50, 0, 0, 0],
                    direction: Direction::Auto,
                    ..Tuning::default()
                },
            );
            let mut events = Vec::new();
            for filled in [0; 20]
                .into_iter()
                .chain((0..=look.length).step_by(2))
                .chain([look.length; 20])
            {
                for _ in 0..2 {
                    at += Duration::from_millis(33);
                    events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
                }
            }
            assert_eq!(
                events,
                vec![Event::Reached(50), Event::Filled],
                "{direction:?}, the fill after the jump"
            );
            // Marks set while undecided, then a fill from the right.
            let mut area = detector(Direction::Auto, [0; MARKS]);
            let mut at = Duration::ZERO;
            area.observe_at(render(&look, 0, None, 0, false), at);
            area.tune(
                Watch::Fills,
                Tuning {
                    marks: [50, 0, 0, 0],
                    direction: Direction::Auto,
                    ..Tuning::default()
                },
            );
            let mut events = Vec::new();
            for filled in (0..=look.length).step_by(2).chain([look.length; 20]) {
                for _ in 0..2 {
                    at += Duration::from_millis(33);
                    events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
                }
            }
            assert_eq!(
                events,
                vec![Event::Reached(50), Event::Filled],
                "{direction:?}, marks set while undecided"
            );
        }
    }

    /// Review of `#180`, round 3: while [`Direction::Auto`] decides, a
    /// covered reading takes nothing, a waiting percentage included, however
    /// long the lead ran. A bar that jumped past 50% and was then darkened
    /// (Win+Shift+S) reports nothing under the cover; once the cover goes, it
    /// is read again and reported.
    #[test]
    fn auto_takes_nothing_from_a_covered_reading() {
        let look = Look {
            direction: Direction::RightToLeft,
            ..ROUND
        };
        let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&look, 0, None, 0, false), at);
        let read = |area: &mut Detector, filled: u32, dim: bool, ms: u64, at: &mut Duration| {
            let mut events = Vec::new();
            for _ in 0..ms / 33 {
                *at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, filled, None, 0, dim), *at));
            }
            events
        };
        // A jump to 60%, held 600 ms: 50% waits for an end to be taken.
        let mut events = read(&mut area, 144, false, 600, &mut at);
        // Darkened past the second's lead.
        events.extend(read(&mut area, 144, true, 1_500, &mut at));
        assert_eq!(events, vec![], "nothing under the cover");
        events.extend(read(&mut area, 144, false, 2_000, &mut at));
        for filled in (144..=look.length).step_by(4).chain([look.length; 10]) {
            events.extend(read(&mut area, filled, false, 66, &mut at));
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Review of `#180`, round 4: a square area tries all four ends, so a
    /// bar filling up or down in one is found, as is one filling sideways.
    #[test]
    fn auto_in_a_square_area_finds_every_direction() {
        for direction in [
            Direction::LeftToRight,
            Direction::RightToLeft,
            Direction::TopToBottom,
            Direction::BottomToTop,
        ] {
            // A short, thick bar with page around it: an area as tall as it
            // is wide, either way round.
            let look = Look {
                direction,
                length: 120,
                thickness: 96,
                margin: (12, 24),
                round: false,
                ..ROUND
            };
            let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
            let mut at = Duration::ZERO;
            let first = render(&look, 0, None, 0, false);
            assert_eq!(first.columns, first.rows, "a square area");
            area.observe_at(first, at);
            let mut events = Vec::new();
            for filled in (0..=look.length).step_by(2).chain([look.length; 20]) {
                for _ in 0..2 {
                    at += Duration::from_millis(33);
                    events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
                }
            }
            assert_eq!(
                events,
                vec![Event::Reached(50), Event::Filled],
                "{direction:?}"
            );
        }
    }

    /// Review of `#180`, round 4: a capture route switch learns the bar again
    /// ([`Detector::rebase_at`]); a percentage that waited for Auto to take an
    /// end before it is not reported after it.
    #[test]
    fn auto_drops_what_waited_across_a_rebase() {
        let look = Look {
            direction: Direction::RightToLeft,
            ..ROUND
        };
        let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&look, 0, None, 0, false), at);
        let mut events = Vec::new();
        // A jump to 60%, held 600 ms: 50% waits.
        for _ in 0..18 {
            at += Duration::from_millis(33);
            events.extend(area.observe_at(render(&look, 144, None, 0, false), at));
        }
        at += Duration::from_millis(33);
        area.rebase_at(render(&look, 160, None, 0, false), at);
        for filled in (160..=look.length).step_by(2).chain([look.length; 20]) {
            for _ in 0..2 {
                at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
            }
        }
        assert_eq!(
            events,
            vec![Event::Filled],
            "50% was passed before the rebase"
        );
    }

    /// [`Direction::Auto`] under one of UP-TAKE's own windows (review of
    /// `#179`, round 6): no end is tried, and none learned, until the window
    /// has gone; then the fill is found and read.
    #[test]
    fn auto_is_not_learned_under_one_of_up_takes_windows() {
        let look = Look {
            direction: Direction::RightToLeft,
            ..ROUND
        };
        let mut carded = render(&look, 0, None, 0, false);
        carded.windowed = true;
        let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        for _ in 0..60 {
            at += Duration::from_millis(33);
            assert_eq!(area.observe_at(carded.clone(), at), None);
        }
        assert!(
            area.bar
                .as_ref()
                .is_some_and(|bar| bar.empty.is_none() && bar.rivals.is_empty()),
            "nothing learned under the window"
        );
        let mut events = Vec::new();
        for filled in [0; 10]
            .into_iter()
            .chain((0..=look.length).step_by(2))
            .chain([look.length; 20])
        {
            for _ in 0..2 {
                at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
            }
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Review of `#180`, round 6: a percentage removed while
    /// [`Direction::Auto`] decides, after the bar reached it, is not
    /// reported when an end is taken.
    #[test]
    fn auto_does_not_report_a_percentage_removed_while_it_decides() {
        let look = Look {
            direction: Direction::RightToLeft,
            ..ROUND
        };
        let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        area.observe_at(render(&look, 0, None, 0, false), at);
        let mut events = Vec::new();
        // A jump to 60%, held 600 ms: 50% waits for an end.
        for _ in 0..18 {
            at += Duration::from_millis(33);
            events.extend(area.observe_at(render(&look, 144, None, 0, false), at));
        }
        area.tune(
            Watch::Fills,
            Tuning {
                marks: [0; MARKS],
                direction: Direction::Auto,
                ..Tuning::default()
            },
        );
        for filled in (144..=look.length).step_by(2).chain([look.length; 20]) {
            for _ in 0..2 {
                at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, filled, None, 0, false), at));
            }
        }
        assert_eq!(events, vec![Event::Filled]);
    }

    /// [`Direction::Auto`] on an indeterminate bar: the sweep reports nothing,
    /// as with the direction set by hand.
    #[test]
    fn auto_on_a_marquee_notifies_nothing() {
        for pace in [3_i32, 6, 12] {
            let look = ROUND;
            let mut area = detector(Direction::Auto, [20, 50, 80, 0]);
            let mut at = Duration::ZERO;
            area.observe_at(render(&look, 0, None, 0, false), at);
            let third = i32::try_from(look.length / 3).unwrap_or(0);
            let mut events = Vec::new();
            for _ in 0..3 {
                let mut left = -third;
                while left < i32::try_from(look.length).unwrap_or(0) {
                    at += Duration::from_millis(33);
                    events.extend(area.observe_at(render(&look, 0, Some(left), 0, false), at));
                    left += pace;
                }
            }
            assert_eq!(events, vec![], "a block moving {pace} pixels a reading");
        }
    }

    /// Choosing a direction by hand after [`Direction::Auto`], and Auto again,
    /// each learns the bar again from the next reading.
    #[test]
    fn auto_and_a_hand_set_direction_switch_cleanly() {
        let look = Look {
            direction: Direction::RightToLeft,
            ..ROUND
        };
        let mut area = detector(Direction::Auto, [50, 0, 0, 0]);
        let mut at = Duration::ZERO;
        let mut events = Vec::new();
        let mut read = |area: &mut Detector, filled: u32, at: &mut Duration| {
            for _ in 0..4 {
                *at += Duration::from_millis(33);
                events.extend(area.observe_at(render(&look, filled, None, 0, false), *at));
            }
        };
        read(&mut area, 0, &mut at);
        area.tune(
            Watch::Fills,
            Tuning {
                marks: [50, 0, 0, 0],
                direction: Direction::RightToLeft,
                ..Tuning::default()
            },
        );
        read(&mut area, 0, &mut at);
        area.tune(
            Watch::Fills,
            Tuning {
                marks: [50, 0, 0, 0],
                direction: Direction::Auto,
                ..Tuning::default()
            },
        );
        for filled in (0..=look.length).step_by(4).chain([look.length; 5]) {
            read(&mut area, filled, &mut at);
        }
        assert_eq!(events, vec![Event::Reached(50), Event::Filled]);
    }

    /// Review of `#178`, round 17: a cover is not gone when there is nothing
    /// to tell it by. The renderer cannot draw page only beside a bar (an end
    /// margin thin enough has none at all, a wider one has page in its
    /// corners beyond the bar's ends), so the mask is made so here: the page
    /// beyond the ends removed. Every line darkened, [`Bar::page_back`]
    /// passes over all the page: not back, and such a bar does not hold.
    #[test]
    fn page_only_beside_the_bar_neither_holds_nor_comes_back_from_nothing() {
        let look = Look {
            margin: (5, 12),
            ..ROUND
        };
        let mut area = detector(look.direction, [50, 0, 0, 0]);
        area.observe_at(render(&look, 0, None, 0, false), Duration::ZERO);
        assert!(
            area.holds(),
            "with its corners, it has page beyond its ends"
        );
        let Some(bar) = area.bar.as_mut() else {
            panic!("a bar detector");
        };
        let Some(empty) = bar.empty.clone() else {
            panic!("a learned bar");
        };
        let (low, high) = bar.ends;
        for line in (0..empty.lines(bar.direction)).filter(|line| !(low..=high).contains(line)) {
            for k in 0..empty.across(bar.direction) {
                let (column, row) = empty.line_cell(line, k, bar.direction);
                if let Some(page) = bar.page.get_mut((row * empty.columns + column) as usize) {
                    *page = false;
                }
            }
        }
        assert!(
            bar.page.iter().any(|page| *page),
            "page beside the bar is left"
        );
        assert!(!bar.page_back(&render(&look, 0, None, 0, true)));
        assert!(bar.page_back(&render(&look, 0, None, 0, false)));
        assert!(!area.holds());
    }

    /// Review of `#178`, round 16: a bar with no page around it (an area
    /// drawn tightly over it) is not held, since nothing could tell that a
    /// cover had gone; one with page around it is. Page only beside it:
    /// [`page_only_beside_the_bar_neither_holds_nor_comes_back_from_nothing`].
    #[test]
    fn only_a_bar_with_page_around_it_holds() {
        let tight = Look {
            margin: (0, 0),
            ..ROUND
        };
        for (look, holds) in [(tight, false), (ROUND, true)] {
            let mut area = detector(look.direction, [50, 0, 0, 0]);
            assert!(!area.holds(), "nothing learned yet");
            area.observe_at(render(&look, 0, None, 0, false), Duration::ZERO);
            assert_eq!(area.holds(), holds, "margin {:?}", look.margin);
        }
    }

    /// The founder's rig pass of `#178`, 2026-11-20: Win+Shift+S darkens the
    /// screen, and a selection dragged over the bar shows the part inside it
    /// bright again. With most of the page around the bar inside the
    /// selection, the darkened rest of the bar looked like a fill from its
    /// start end, and both the 50% mark and the full bar notified. No
    /// selection, from either side, at any size, over a bar in either theme
    /// and at any place in its fill, is a fill.
    #[test]
    fn a_snipping_selection_over_the_bar_is_not_a_fill() {
        for look in [
            ROUND,
            Look {
                theme: DARK,
                ..ROUND
            },
            Look {
                round: false,
                border: 1,
                ..ROUND
            },
        ] {
            let (w, h) = (
                look.margin.0 * 2 + look.length,
                look.margin.1 * 2 + look.thickness,
            );
            for filled in [0, 60, 130] {
                // Selections: from the left edge, from the right edge, and a
                // band across the middle, each as tall as the area or only
                // the bar and a little page.
                for (rows, from_left) in [
                    ((0, h), true),
                    ((0, h), false),
                    ((4, h - 4), true),
                    ((4, h - 4), false),
                ] {
                    let mut detector = detector(look.direction, [50, 0, 0, 0]);
                    let mut at = Duration::ZERO;
                    detector.observe_at(render(&look, filled, None, 0, false), at);
                    let mut events = Vec::new();
                    for step in 0..=w / 4 {
                        let edge = step * 4;
                        let bright = move |x: u32, y: u32| {
                            let across = (rows.0..rows.1).contains(&y);
                            let along = if from_left { x < edge } else { x >= w - edge };
                            across && along
                        };
                        let print = render_dimmed(&look, filled, None, 0, &|x, y| !bright(x, y));
                        for _ in 0..20 {
                            at += Duration::from_millis(33);
                            events.extend(detector.observe_at(print.clone(), at));
                        }
                    }
                    assert_eq!(
                        events,
                        vec![],
                        "theme page {}, filled {filled}, rows {rows:?}, from the left {from_left}",
                        look.theme.page
                    );
                }
            }
        }
    }

    /// `I-496`: Win+Shift+S open while the bar fills, its selection held
    /// over just the part the bar had filled before the screen darkened, for
    /// longer than [`RELEARN_AFTER`], then dragged on along the bar. What it
    /// shows of the old fill is as it was, which a theme with a fill of the
    /// same colour shows too; the track beyond the fill is darkened by the
    /// page's factor, which no theme does. Nothing is reported that the bar
    /// does not show.
    #[test]
    fn a_selection_held_over_the_old_fill_is_not_learned() {
        for look in [
            ROUND,
            Look {
                theme: DARK,
                ..ROUND
            },
        ] {
            let h = look.margin.1 * 2 + look.thickness;
            let (top, bottom) = (look.margin.1, look.margin.1 + look.thickness);
            for rows in [(0, h), (top - 1, bottom + 1)] {
                let mut detector = detector(look.direction, [25, 50, 75, 0]);
                let mut at = Duration::ZERO;
                let mut filled = 40;
                detector.observe_at(render(&look, filled, None, 0, false), at);
                let mut events = Vec::new();
                for reading in 0..400_u32 {
                    // Held for eight seconds over the old fill, then dragged.
                    let edge = look.margin.0 + 40 + reading.saturating_sub(240) * 2;
                    filled = (filled + 1).min(look.length);
                    let bright = move |x: u32, y: u32| (rows.0..rows.1).contains(&y) && x < edge;
                    let print = render_dimmed(&look, filled, None, 0, &|x, y| !bright(x, y));
                    at += Duration::from_millis(33);
                    if let Some(event) = detector.observe_at(print, at) {
                        events.push((event, filled * 100 / look.length));
                    }
                }
                let false_events: Vec<_> = events
                    .iter()
                    .filter(|(event, percent)| match event {
                        Event::Filled => *percent < 100,
                        Event::Reached(mark) => u32::from(*mark) > *percent,
                        _ => true,
                    })
                    .collect();
                assert_eq!(
                    false_events,
                    Vec::<&(Event, u32)>::new(),
                    "theme page {}, rows {rows:?}",
                    look.theme.page
                );
                assert_eq!(
                    relearned_mid_fill(&detector),
                    0,
                    "learned the overlay, theme page {}, rows {rows:?}",
                    look.theme.page
                );
            }
        }
    }

    /// Review of `#186`, round 1: a full bar is reported when the fill
    /// reached the bar's end under the cover. A Win+Shift+S selection held
    /// still over the far end of an idle bar shows that end bright again,
    /// which is not a fill: nothing is reported, from either end.
    #[test]
    fn a_selection_held_over_the_bar_end_is_not_a_full_bar() {
        for look in [
            ROUND,
            Look {
                theme: DARK,
                ..ROUND
            },
        ] {
            let w = look.margin.0 * 2 + look.length;
            let h = look.margin.1 * 2 + look.thickness;
            for (from_left, tall) in [(false, true), (false, false), (true, true)] {
                let mut detector = detector(look.direction, [25, 50, 75, 0]);
                let mut at = Duration::ZERO;
                detector.observe_at(render(&look, 60, None, 0, false), at);
                let rows = if tall {
                    (0, h)
                } else {
                    (look.margin.1 - 1, h - look.margin.1 + 1)
                };
                let mut events = Vec::new();
                // Dark a second, then a selection a fifth of the area wide at
                // one end, held still for twelve seconds.
                for reading in 0..400_u32 {
                    let shown = reading >= 30;
                    let bright = move |x: u32, y: u32| {
                        let along = if from_left { x < w / 5 } else { x >= w - w / 5 };
                        shown && along && (rows.0..rows.1).contains(&y)
                    };
                    let print = render_dimmed(&look, 60, None, 0, &|x, y| !bright(x, y));
                    at += Duration::from_millis(33);
                    events.extend(detector.observe_at(print, at));
                }
                assert_eq!(
                    events,
                    vec![],
                    "theme page {}, from the left {from_left}, tall {tall}",
                    look.theme.page
                );
            }
        }
    }

    /// `I-496`: the page switched to dark, and the page around the bar then
    /// keeps changing (a banner blinking beside it) while the bar fills. The
    /// page never holds still in its new look, so the bar is not learned
    /// from it mid-fill, and nothing is reported.
    #[test]
    fn a_page_that_keeps_changing_is_not_learned_mid_fill() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        let mut detector = detector(ROUND.direction, [25, 50, 75, 0]);
        let mut at = Duration::ZERO;
        detector.observe_at(render(&ROUND, 20, None, 0, false), at);
        let mut events = Vec::new();
        for reading in 0..300_u32 {
            let filled = (20 + reading / 2).min(ROUND.length);
            // The page's left half alternates between two greys every
            // reading; the bar and the rest of the page are the dark theme.
            let blink = if reading % 2 == 0 { 60 } else { 90 };
            let margin = dark.margin;
            let print = render_painted(&dark, filled, None, 0, &|x, y, level| {
                let on_bar = y >= margin.1 && y < margin.1 + dark.thickness;
                if !on_bar && x < margin.0 + dark.length / 2 {
                    blink
                } else {
                    level
                }
            });
            at += Duration::from_millis(33);
            events.extend(detector.observe_at(print, at));
        }
        assert_eq!(events, vec![]);
        assert_eq!(
            relearned_mid_fill(&detector),
            0,
            "learned a page that never held still"
        );
    }

    /// `I-496`: the page switched to dark while an indeterminate bar sweeps.
    /// Its block goes back to the start end at every sweep, which a fill never
    /// does, so it is not learned again as one, and nothing is reported.
    #[test]
    fn a_marquee_under_a_switched_page_notifies_nothing() {
        let dark = Look {
            theme: DARK,
            ..ROUND
        };
        for pace in [3_i32, 6, 12] {
            let mut detector = detector(ROUND.direction, [20, 50, 80, 0]);
            let mut at = Duration::ZERO;
            detector.observe_at(render(&ROUND, 0, None, 0, false), at);
            let third = i32::try_from(ROUND.length / 3).unwrap_or(0);
            let mut events = Vec::new();
            for sweep in 0..12 {
                let look = if sweep == 0 { ROUND } else { dark };
                let mut left = -third;
                while left < i32::try_from(ROUND.length).unwrap_or(0) {
                    at += Duration::from_millis(33);
                    events.extend(detector.observe_at(render(&look, 0, Some(left), 0, false), at));
                    left += pace;
                }
            }
            assert_eq!(events, vec![], "a block moving {pace} pixels a reading");
            assert_eq!(
                relearned_mid_fill(&detector),
                0,
                "a block moving {pace} pixels a reading"
            );
        }
    }

    /// `I-496`: a bar learned again while it fills must not learn Win+Shift+S.
    /// The screen darkens while the bar fills on under it, and a selection is
    /// dragged slowly along the bar from either end, as tall as the area,
    /// only the bar and a pixel of page, or inside the bar, at several paces
    /// against the fill, after the screen has been dark a second or, the bar
    /// filling on under it, longer than [`RELEARN_AFTER`]. Nothing is reported
    /// that the bar does not show: a
    /// selection that has passed over the whole area shows the real screen,
    /// and the bar under it may truly have filled meanwhile.
    #[test]
    fn a_selection_dragged_over_a_filling_bar_is_not_learned() {
        for look in [
            ROUND,
            Look {
                theme: DARK,
                ..ROUND
            },
            Look {
                round: false,
                border: 1,
                ..ROUND
            },
            Look {
                fill: Fill::Stripes,
                ..ROUND
            },
        ] {
            let (w, h) = (
                look.margin.0 * 2 + look.length,
                look.margin.1 * 2 + look.thickness,
            );
            let (top, bottom) = (look.margin.1, look.margin.1 + look.thickness);
            for rows in [(0, h), (top - 1, bottom + 1), (top + 2, bottom - 2)] {
                for from_left in [true, false] {
                    // Pixels the selection moves per reading, and per reading
                    // of the bar's fill: slower than the fill, as fast, faster.
                    // Not the dark screen held wholly still that long: since
                    // the founder's rig pass of `#186` (2026-11-30) that is
                    // judged darkened and never learned (the test
                    // `a_snip_held_open_past_the_relearn_wait_is_only_a_cover`).
                    for (drag, fill, dark) in [(1, 2, 30), (2, 2, 30), (4, 1, 30), (2, 1, 200)] {
                        let mut detector = detector(look.direction, [25, 50, 75, 0]);
                        let mut at = Duration::ZERO;
                        detector.observe_at(render(&look, 20, None, 0, false), at);
                        let mut events = Vec::new();
                        let mut filled = 20;
                        let mut edge = 0;
                        // The screen dark for a while first (a second, or
                        // longer than RELEARN_AFTER while the bar fills on).
                        for reading in 0..(dark + w / drag) {
                            if reading >= dark {
                                edge += drag;
                            }
                            filled = (filled + fill).min(look.length);
                            let bright = move |x: u32, y: u32| {
                                let across = (rows.0..rows.1).contains(&y);
                                let along = if from_left { x < edge } else { x >= w - edge };
                                across && along
                            };
                            let print =
                                render_dimmed(&look, filled, None, 0, &|x, y| !bright(x, y));
                            at += Duration::from_millis(33);
                            if let Some(event) = detector.observe_at(print, at) {
                                events.push((event, filled * 100 / look.length));
                            }
                        }
                        let false_events: Vec<_> = events
                            .iter()
                            .filter(|(event, percent)| match event {
                                Event::Filled => *percent < 100,
                                Event::Reached(mark) => u32::from(*mark) > *percent,
                                _ => true,
                            })
                            .collect();
                        let case = format!(
                            "theme page {}, rows {rows:?}, from the left {from_left}, drag {drag}, fill {fill}, dark {dark}",
                            look.theme.page
                        );
                        assert_eq!(false_events, Vec::<&(Event, u32)>::new(), "{case}");
                        assert_eq!(
                            relearned_mid_fill(&detector),
                            0,
                            "learned the overlay, {case}"
                        );
                    }
                }
            }
        }
    }

    /// A bar that fills on while the screen is dark reads again once the
    /// cover goes: the page must look as it did before the cover, and a fill
    /// that moved on under it must not leave the area waiting for good. (An
    /// area drawn tighter than a cell around the bar has no page here, and a
    /// darkened screen is its known limit, [`Bar`]; the real renders at a
    /// 3-pixel margin, whose page cells hold the bar's edge, are run by
    /// `tests/bar_fixtures.rs`.)
    #[test]
    fn a_bar_that_filled_on_under_a_cover_reads_again_after_it() {
        for margin in [(11, 7), (16, 9), (24, 12)] {
            for theme in [LIGHT, DARK] {
                let look = Look {
                    margin,
                    theme,
                    ..ROUND
                };
                let mut detector = detector(look.direction, [50, 0, 0, 0]);
                let mut at = Duration::ZERO;
                let mut events = Vec::new();
                let mut read =
                    |detector: &mut Detector, filled: u32, dim: bool, at: &mut Duration| {
                        for _ in 0..20 {
                            *at += Duration::from_millis(33);
                            events.extend(
                                detector.observe_at(render(&look, filled, None, 0, dim), *at),
                            );
                        }
                    };
                detector.observe_at(render(&look, 0, None, 0, false), at);
                read(&mut detector, 60, false, &mut at);
                // Covered from 25% to 75%, past the 50% mark, for about four
                // seconds: shorter than RELEARN_AFTER.
                for filled in (60..=180).step_by(24) {
                    read(&mut detector, filled, true, &mut at);
                }
                for filled in (180..=look.length).step_by(4).chain([look.length]) {
                    read(&mut detector, filled, false, &mut at);
                }
                assert_eq!(
                    events,
                    vec![Event::Reached(50), Event::Filled],
                    "margin {margin:?}, page {}",
                    theme.page
                );
            }
        }
    }

    /// The founder's rig pass of `#178`, 2026-11-20: a 50% mark on a 60-second
    /// fill came at about 54%. Measured here before the fix, on the test
    /// page's 440-pixel bar read 30 times a second: 25% at 26.8%, 50% at
    /// 51.3%, 75% at 76.8%, and at a 20-second fill up to 3.6% late (the
    /// half-second calm, and the front line not counted). A steady fill's
    /// percentages are now reported within a percent, never early, at any
    /// speed and at a reading every half second.
    #[test]
    fn a_steady_fills_percentages_come_within_a_percent() {
        for (secs, step_ms) in [(20_u64, 33_u64), (60, 33), (120, 33), (60, 500)] {
            for style in [
                ROUND,
                Look {
                    round: false,
                    ..ROUND
                },
            ] {
                let look = Look {
                    length: 440,
                    ..style
                };
                let mut detector = detector(look.direction, [25, 50, 75, 0]);
                detector.observe_at(render(&look, 0, None, 0, false), Duration::ZERO);
                let mut t = 0_u64;
                let mut seen = Vec::new();
                while t < secs * 1000 + 2000 {
                    t += step_ms;
                    let filled = u32::try_from((440 * t) / (secs * 1000))
                        .unwrap_or(440)
                        .min(440);
                    let print = render(&look, filled, None, 0, false);
                    if let Some(Event::Reached(mark)) =
                        detector.observe_at(print, Duration::from_millis(t))
                    {
                        seen.push(mark);
                        // In tenths of a percent.
                        let at = filled * 1000 / 440;
                        let mark = u32::from(mark) * 10;
                        assert!(
                            at >= mark && at <= mark + 10,
                            "{secs} s, a reading every {step_ms} ms, round {}: {} at {at}",
                            look.round,
                            mark / 10
                        );
                    }
                }
                assert_eq!(seen, vec![25, 50, 75], "{secs} s, round {}", look.round);
            }
        }
    }

    /// A reading with the page covered (Win+Shift+S) breaks a percentage's
    /// calm: the first reading after it is not reported at once on the strength
    /// of the time before the cover (review of `#178`, finding 2).
    #[test]
    fn a_covered_reading_starts_a_percentage_calm_again() {
        let mut detector = detector(ROUND.direction, [20, 0, 0, 0]);
        let ms = Duration::from_millis;
        assert_eq!(
            detector.observe_at(render(&ROUND, 0, None, 0, false), ms(0)),
            None
        );
        assert_eq!(
            detector.observe_at(render(&ROUND, 72, None, 0, false), ms(100)),
            None
        );
        assert!(detector.is_settling(), "30% reached, waiting out the calm");
        assert_eq!(
            detector.observe_at(render(&ROUND, 72, None, 0, true), ms(300)),
            None
        );
        assert_eq!(
            detector.observe_at(render(&ROUND, 72, None, 0, false), ms(700)),
            None,
            "the calm starts again after the cover"
        );
        assert_eq!(
            detector.observe_at(render(&ROUND, 72, None, 0, false), ms(1_200)),
            Some(Event::Reached(20))
        );
    }

    /// A bar placed over when it is already part full, in each style: the
    /// 20% it passed is not reported, the rest is.
    #[test]
    fn a_bar_placed_part_full_reports_the_rest_in_any_style() {
        for (which, fill) in [Fill::Flat, Fill::Gradient, Fill::Stripes, Fill::Segments]
            .into_iter()
            .enumerate()
        {
            let look = Look {
                fill,
                round: false,
                ..ROUND
            };
            let mut detector = detector(look.direction, [20, 50, 0, 0]);
            let mut at = Duration::ZERO;
            detector.observe_at(render(&look, 72, None, 0, false), at);
            let mut events = Vec::new();
            for (frame, filled) in (73..=look.length)
                .step_by(3)
                .chain([look.length])
                .enumerate()
            {
                for _ in 0..20 {
                    at += Duration::from_millis(33);
                    let print = render(&look, filled, None, frame as u32, false);
                    events.extend(detector.observe_at(print, at));
                }
            }
            assert_eq!(
                events,
                vec![Event::Reached(50), Event::Filled],
                "style {which}"
            );
        }
    }
}

/// The colour target (roadmap `1.61`, the match rules of set-up pass 2):
/// a colour appearing fires once, and fires again only after a reading
/// without it.
#[cfg(test)]
mod colour_target {
    use super::{CLOSENESS_PERMILLE, Detector, Event, Fingerprint, Tuning, Watch, leave_out};
    use crate::bitmap::RgbaBitmap;
    use crate::geometry::{Rect, Size};

    const GREEN: [u8; 3] = [0, 200, 0];
    const PAGE: [u8; 3] = [240, 240, 240];

    /// A patch: the rectangle `x, y, w, h` and its colour.
    type Patch = ((u32, u32, u32, u32), [u8; 3]);

    /// A `width` by `height` bitmap of `page`, with `patch` painted on it.
    fn bitmap((width, height): (u32, u32), page: [u8; 3], patch: Option<Patch>) -> RgbaBitmap {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let colour = match patch {
                    Some(((px, py, pw, ph), colour))
                        if (px..px + pw).contains(&x) && (py..py + ph).contains(&y) =>
                    {
                        colour
                    }
                    _ => page,
                };
                pixels.extend_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
        RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
    }

    fn picture(size: (u32, u32), page: [u8; 3], patch: Option<Patch>) -> Fingerprint {
        Fingerprint::of(&bitmap(size, page, patch))
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    fn colour_detector(tuning: Tuning) -> Detector {
        let mut detector = Detector::for_watch(Watch::Colour);
        detector.tune(Watch::Colour, tuning);
        detector
    }

    fn green() -> Tuning {
        Tuning {
            colour: GREEN,
            ..Tuning::default()
        }
    }

    fn page() -> Fingerprint {
        picture((64, 32), PAGE, None)
    }

    fn lit(colour: [u8; 3]) -> Fingerprint {
        picture((64, 32), PAGE, Some(((8, 8, 8, 8), colour)))
    }

    /// A green patch appearing fires once; while it stays, nothing more; once
    /// it is gone and back, once again.
    #[test]
    fn a_colour_appearing_fires_once_and_again_only_after_it_was_gone() {
        let mut detector = colour_detector(green());
        assert_eq!(
            detector.observe(page()),
            None,
            "the first reading only arms"
        );
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        assert_eq!(
            detector.observe(lit(GREEN)),
            None,
            "a colour that stays notifies once"
        );
        assert_eq!(detector.observe(lit(GREEN)), None);
        assert_eq!(detector.observe(page()), None, "going is not reported");
        assert_eq!(
            detector.observe(lit(GREEN)),
            Some(Event::Appeared),
            "re-armed by its absence"
        );
    }

    /// A colour already there when the area was placed notifies once at the
    /// first reading (the founder, 2026-12-02: *"Notify at start too"*), and
    /// then follows the re-arm rule.
    #[test]
    fn a_colour_showing_at_the_first_reading_is_reported_once() {
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        assert_eq!(detector.observe(lit(GREEN)), None);
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
    }

    /// A colour taken with *Area's main colour* is what the area shows, so
    /// its first reading is a baseline and it notifies only after it
    /// appears again.
    #[test]
    fn a_colour_from_the_area_is_not_reported_at_the_first_reading() {
        let mut detector = colour_detector(Tuning {
            colour_from_area: true,
            ..green()
        });
        assert_eq!(detector.observe(lit(GREEN)), None);
        assert_eq!(detector.observe(lit(GREEN)), None);
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
    }

    /// Setting the flag starts the rule again, as a new colour does.
    #[test]
    fn a_change_of_where_the_colour_came_from_starts_again() {
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        detector.tune(
            Watch::Colour,
            Tuning {
                colour_from_area: true,
                ..green()
            },
        );
        assert_eq!(detector.observe(lit(GREEN)), None, "now a baseline");
    }

    /// Closeness: a near green counts at the default 10 %, a far one does not;
    /// at the narrowest closeness only a nearly exact colour counts, and at
    /// the widest every colour does.
    #[test]
    fn closeness_decides_how_near_a_colour_must_be() {
        let near = picture((32, 32), PAGE, Some(((0, 0, 8, 8), [20, 190, 15])));
        let far = picture((32, 32), PAGE, Some(((0, 0, 8, 8), [200, 40, 40])));
        let default = Tuning::default().closeness_permille;
        assert!(near.shows_colour(GREEN, default, 0));
        assert!(!far.shows_colour(GREEN, default, 0));
        assert!(
            !near.shows_colour(GREEN, CLOSENESS_PERMILLE.0, 0),
            "1 % is about 4 levels"
        );
        assert!(
            far.shows_colour(GREEN, CLOSENESS_PERMILLE.1, 0),
            "the whole distance matches all"
        );
    }

    /// The tolerance is the share of the area that must show the colour.
    #[test]
    fn the_tolerance_is_the_share_that_must_show_the_colour() {
        // 16 by 16 px of a 64 by 32 area: an eighth, 125 thousandths.
        let eighth = picture((64, 32), PAGE, Some(((0, 0, 16, 16), GREEN)));
        let closeness = Tuning::default().closeness_permille;
        assert!(eighth.shows_colour(GREEN, closeness, 0));
        assert!(eighth.shows_colour(GREEN, closeness, 125));
        assert!(!eighth.shows_colour(GREEN, closeness, 126));
        let mut detector = colour_detector(Tuning {
            share_permille: 500,
            ..green()
        });
        assert_eq!(detector.observe(page()), None);
        assert_eq!(
            detector.observe(eighth),
            None,
            "an eighth is under half the area"
        );
        let half = picture((64, 32), PAGE, Some(((0, 0, 32, 32), GREEN)));
        assert_eq!(detector.observe(half), Some(Event::Appeared));
    }

    /// A new colour starts the rule again: a colour already showing when the
    /// user picks it notifies once, as at the start.
    #[test]
    fn a_new_colour_starts_again() {
        let red = [220, 30, 30];
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(lit(red)), None);
        assert_eq!(detector.observe(lit(red)), None);
        detector.tune(
            Watch::Colour,
            Tuning {
                colour: red,
                ..Tuning::default()
            },
        );
        assert_eq!(
            detector.observe(lit(red)),
            Some(Event::Appeared),
            "already there when picked"
        );
        assert_eq!(detector.observe(lit(red)), None);
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(red)), Some(Event::Appeared));
    }

    /// Moving the closeness slider sends no card (the founder's rig passes,
    /// 2026-12-02 and 2026-12-10): every step used to send a card for a
    /// colour already showing, and then a step back after a step that made
    /// the colour stop counting did. A step only re-takes whether the colour
    /// is there; a card needs the colour itself to appear.
    #[test]
    fn a_closeness_step_is_not_a_new_start() {
        let near = [GREEN[0].saturating_add(20), GREEN[1], GREEN[2]];
        let mut detector = colour_detector(green());
        assert_eq!(
            detector.observe(lit(GREEN)),
            Some(Event::Appeared),
            "at start"
        );
        let steps = [100, 90, 80, 70, 60, 120, 150];
        for permille in steps {
            detector.tune(
                Watch::Colour,
                Tuning {
                    closeness_permille: permille,
                    ..green()
                },
            );
            assert_eq!(
                detector.observe(lit(GREEN)),
                None,
                "closeness {permille} sends no card for what is already showing"
            );
        }
        // Narrowed until a slightly different colour no longer counts, then
        // widened again: no card either way (his rig pass of 2026-12-10).
        detector.tune(
            Watch::Colour,
            Tuning {
                closeness_permille: 10,
                ..green()
            },
        );
        assert_eq!(detector.observe(lit(near)), None, "narrowed");
        detector.tune(Watch::Colour, green());
        assert_eq!(detector.observe(lit(near)), None, "widened back");
        // The colour itself going and coming still notifies.
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(near)), Some(Event::Appeared));
    }

    /// A colour covered by one of UP-TAKE's own windows has not gone: when
    /// the window goes and the colour is still there, no second card. A
    /// colour that really goes and comes back still notifies.
    #[test]
    fn a_colour_covered_by_an_own_window_has_not_gone() {
        let covered = || {
            let shot = bitmap((64, 32), PAGE, Some(((8, 8, 8, 8), GREEN)));
            Fingerprint::of_hiding(&shot, &[Rect::new(4, 4, 16, 16)])
                .unwrap_or_else(|| unreachable!("a bitmap"))
                .under_own_window(true)
        };
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        assert!(!covered().shows_colour(GREEN, Tuning::default().closeness_permille, 0));
        assert_eq!(detector.observe(covered()), None, "covered");
        assert_eq!(detector.observe(lit(GREEN)), None, "uncovered, still there");
        // Control: a real absence re-arms.
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        // A slider step while covered, then uncovered with the colour still
        // there: no card (round 4, finding 1).
        assert_eq!(detector.observe(covered()), None);
        detector.tune(
            Watch::Colour,
            Tuning {
                closeness_permille: 60,
                ..green()
            },
        );
        assert_eq!(detector.observe(covered()), None, "stepped while covered");
        assert_eq!(detector.observe(lit(GREEN)), None, "uncovered after a step");
        detector.tune(Watch::Colour, green());
        assert_eq!(detector.observe(lit(GREEN)), None, "stepped back");
        // A window over the area while the colour is not there changes
        // nothing either.
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(covered()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
    }

    /// Covering only the rest of the area lifts the colour's share of what is
    /// seen, and is not the colour appearing (review of `#194`, round 5).
    #[test]
    fn covering_the_rest_of_the_area_is_not_the_colour_appearing() {
        // Green over the left quarter of 64 by 32: 25 %, under a 50 % share.
        let shot = || bitmap((64, 32), PAGE, Some(((0, 0, 16, 32), GREEN)));
        let half = Tuning {
            share_permille: 500,
            ..green()
        };
        let mut detector = colour_detector(half);
        let open = Fingerprint::of(&shot()).unwrap_or_else(|| unreachable!("a bitmap"));
        assert_eq!(detector.observe(open.clone()), None, "25 % is not 50 %");
        // A panel over the right 40 columns: green is 16 of 24 seen, 67 %.
        let covered = Fingerprint::of_hiding(&shot(), &[Rect::new(24, 0, 40, 32)])
            .unwrap_or_else(|| unreachable!("a bitmap"))
            .under_own_window(true);
        assert!(covered.shows_colour(GREEN, Tuning::default().closeness_permille, 500));
        assert_eq!(detector.observe(covered.clone()), None, "covered");
        assert_eq!(detector.observe(open.clone()), None, "uncovered");
        // Covered from the very first reading (round 6): nothing until a
        // reading that is not covered, and that one is not the colour.
        let mut detector = colour_detector(half);
        assert_eq!(detector.observe(covered.clone()), None, "first, covered");
        assert_eq!(detector.observe(open.clone()), None, "first uncovered");
        // A new colour while covered starts again the same way.
        detector.tune(
            Watch::Colour,
            Tuning {
                colour: [1, 2, 3],
                ..half
            },
        );
        detector.tune(Watch::Colour, half);
        assert_eq!(detector.observe(covered), None, "new colour, covered");
        assert_eq!(detector.observe(open), None);
    }

    /// Moving the share slider sends no card either: a step that makes a
    /// showing colour count again re-takes it silently.
    #[test]
    fn a_share_step_sends_no_card() {
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
        // The patch is 64 of 2,048 pixels, about 3 %: 50 % no longer counts.
        detector.tune(
            Watch::Colour,
            Tuning {
                share_permille: 500,
                ..green()
            },
        );
        assert_eq!(detector.observe(lit(GREEN)), None, "raised");
        detector.tune(Watch::Colour, green());
        assert_eq!(detector.observe(lit(GREEN)), None, "lowered back");
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
    }

    /// A route switch re-anchors without a report: the colour already showing
    /// then has not appeared.
    #[test]
    fn a_rebase_reads_as_a_first_reading() {
        let mut detector = colour_detector(green());
        assert_eq!(detector.observe(page()), None);
        detector.rebase_at(lit(GREEN), std::time::Duration::from_secs(5));
        assert_eq!(detector.observe(lit(GREEN)), None);
        assert_eq!(detector.observe(page()), None);
        assert_eq!(detector.observe(lit(GREEN)), Some(Event::Appeared));
    }

    /// Cells under one of UP-TAKE's own windows take no part: a card the
    /// colour of the target over the area is not the colour appearing.
    #[test]
    fn hidden_cells_take_no_part() {
        let painted = bitmap((64, 32), PAGE, Some(((0, 0, 16, 16), GREEN)));
        let closeness = Tuning::default().closeness_permille;
        let hidden = Fingerprint::of_hiding(&painted, &[Rect::new(0, 0, 16, 16)])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert!(!hidden.shows_colour(GREEN, closeness, 0));
        let seen = Fingerprint::of(&painted).unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert!(seen.shows_colour(GREEN, closeness, 0));
    }

    /// A reading without colour, as every other choice keeps, shows none.
    #[test]
    fn a_reading_without_colour_shows_none() {
        let lit = lit(GREEN);
        assert!(lit.shows_colour(GREEN, Tuning::default().closeness_permille, 0));
        assert!(!lit.without_colour().shows_colour(GREEN, 1_000, 0));
    }

    /// Why the host hides the area's own drawing in this mode rather than
    /// painting it black: painted black, the border matches black.
    #[test]
    fn a_border_painted_black_would_match_black() {
        let mut painted = bitmap((64, 32), PAGE, None);
        leave_out(&mut painted, &[Rect::new(0, 0, 64, 4)]);
        let print = Fingerprint::of(&painted).unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert!(print.shows_colour([0, 0, 0], Tuning::default().closeness_permille, 0));
    }

    /// The closeness is kept in its range, and only this mode notifies of a
    /// colour appearing. (That an old saved tuning reads with this mode's
    /// defaults is the host's test, which has `serde_json`.)
    #[test]
    fn tuning_clamps_closeness_and_only_this_mode_notifies_of_a_colour() {
        let wide = Tuning {
            closeness_permille: 5_000,
            ..Tuning::default()
        }
        .clamped();
        assert_eq!(wide.closeness_permille, CLOSENESS_PERMILLE.1);
        let zero = Tuning {
            closeness_permille: 0,
            ..Tuning::default()
        }
        .clamped();
        assert_eq!(zero.closeness_permille, CLOSENESS_PERMILLE.0);
        assert!(Watch::Colour.notifies(Event::Appeared));
        assert!(!Watch::Changes.notifies(Event::Appeared));
        assert!(!Watch::Colour.notifies(Event::Changed));
    }
}

/// The snapshot target (roadmap `1.61`, the founder's decision of
/// 2026-12-01): the first reading is the reference, and the area notifies
/// once when the region comes to look like it again.
#[cfg(test)]
mod snapshot_target {
    use super::{
        CELL, CELL_DELTA, Detector, Event, Fingerprint, SIMILARITY_PERMILLE,
        SIMILARITY_PERMILLE_DEFAULT, Tuning, Watch,
    };
    use crate::bitmap::RgbaBitmap;
    use crate::geometry::{Rect, Size};

    /// A 64 by 32 grey picture of `level` with a small mark on it, an 8 by 8
    /// square at 40, 12 of the opposite brightness, and the left `covered`
    /// columns painted `patch` over both. A page with nothing on it is never
    /// a snapshot ([`super::Reference::stands_out`]), so every picture here
    /// carries the mark.
    fn picture(level: u8, covered: u32, patch: u8) -> Fingerprint {
        Fingerprint::of(&bitmap(level, covered, patch))
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    fn bitmap(level: u8, covered: u32, patch: u8) -> RgbaBitmap {
        let mut pixels = Vec::with_capacity(64 * 32 * 4);
        for y in 0..32_u32 {
            for x in 0..64_u32 {
                let mark = (40..48).contains(&x) && (12..20).contains(&y);
                let value = if x < covered {
                    patch
                } else if mark {
                    level ^ 0x80
                } else {
                    level
                };
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        RgbaBitmap::from_pixels(Size::new(64, 32), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
    }

    fn snapshot_detector(tuning: Tuning) -> Detector {
        let mut detector = Detector::for_watch(Watch::Snapshot);
        detector.tune(Watch::Snapshot, tuning);
        detector
    }

    /// The reference is taken from the first reading, which only arms; the
    /// region changing away is not reported, and its coming back is, once.
    #[test]
    fn looking_like_the_snapshot_again_fires_once() {
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "the snapshot is taken"
        );
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "it looks like itself"
        );
        assert_eq!(
            detector.observe(picture(200, 64, 40)),
            None,
            "going away is not reported"
        );
        assert_eq!(detector.observe(picture(200, 0, 0)), Some(Event::Matched));
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "staying notifies once"
        );
        assert_eq!(detector.observe(picture(200, 32, 40)), None);
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            Some(Event::Matched),
            "re-armed"
        );
    }

    /// The similarity is the share that must look as it did: a region with a
    /// sixteenth changed is 93.75 % alike, so it still matches at 90 %, and
    /// one with half changed does not.
    #[test]
    fn the_similarity_is_the_share_that_must_look_as_it_did() {
        let reference = picture(200, 0, 0);
        assert_eq!(picture(200, 4, 40).alike_permille(&reference), Some(937));
        assert_eq!(picture(200, 32, 40).alike_permille(&reference), Some(500));
        assert_eq!(
            picture(200 + CELL_DELTA, 0, 0).alike_permille(&reference),
            Some(1000),
            "within the change step counts as alike"
        );
        let mut detector = snapshot_detector(Tuning {
            similarity_permille: 900,
            ..Tuning::default()
        });
        assert_eq!(detector.observe(picture(200, 0, 0)), None);
        assert_eq!(detector.observe(picture(200, 32, 40)), None);
        assert_eq!(
            detector.observe(picture(200, 4, 40)),
            Some(Event::Matched),
            "a sixteenth changed is still 90 % alike"
        );
    }

    /// Asking for a new snapshot takes it from the next reading, without a
    /// report; the old reference no longer counts.
    #[test]
    fn a_new_snapshot_is_taken_from_the_next_reading() {
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(detector.observe(picture(200, 0, 0)), None);
        detector.tune(
            Watch::Snapshot,
            Tuning {
                snapshot: 1,
                ..Tuning::default()
            },
        );
        assert_eq!(
            detector.observe(picture(60, 0, 0)),
            None,
            "the new snapshot"
        );
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "the old one no longer counts"
        );
        assert_eq!(detector.observe(picture(60, 0, 0)), Some(Event::Matched));
    }

    /// A flat `width` by `height` scene of `level`, with `sprite` (a picture
    /// of its own, in the same kind of pixels) laid at (`x`, `y`) when given.
    fn scene(
        (width, height): (u32, u32),
        level: u8,
        sprite: Option<(&RgbaBitmap, u32, u32)>,
    ) -> Fingerprint {
        let mut pixels = [level, level, level, 255].repeat((width * height) as usize);
        if let Some((sprite, left, top)) = sprite {
            for row in 0..sprite.height() {
                for column in 0..sprite.width() {
                    let from = ((row * sprite.width() + column) * 4) as usize;
                    let to = (((top + row) * width + left + column) * 4) as usize;
                    pixels[to..to + 4].copy_from_slice(&sprite.pixels()[from..from + 4]);
                }
            }
        }
        let bitmap = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap).unwrap_or_else(|| unreachable!("a non-empty bitmap"))
    }

    /// A 32 by 16 picture whose eight by four cells are each their own grey.
    fn sprite() -> RgbaBitmap {
        let mut pixels = Vec::new();
        for y in 0..16_u32 {
            for x in 0..32_u32 {
                let cell = (y / 4) * 8 + x / 4;
                let value = 20 + u8::try_from(cell * 7).unwrap_or(0);
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        RgbaBitmap::from_pixels(Size::new(32, 16), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
    }

    /// His decision, 2026-12-02: the snapshot is looked for anywhere inside
    /// the area, and the area may be made larger after it is taken. It keeps
    /// its own size, so the search covers the new bounds and nothing else.
    #[test]
    fn the_snapshot_is_found_anywhere_in_a_larger_area() {
        let sprite = sprite();
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(scene((32, 16), 0, Some((&sprite, 0, 0)))),
            None,
            "the snapshot is the sprite as it is taken"
        );
        // The area is made larger: the sprite is no longer in it.
        assert_eq!(detector.observe(scene((128, 64), 200, None)), None);
        assert_eq!(
            detector.observe(scene((128, 64), 200, Some((&sprite, 40, 20)))),
            Some(Event::Matched),
            "it appears at another place of the larger area"
        );
        assert_eq!(
            detector.observe(scene((128, 64), 200, Some((&sprite, 92, 48)))),
            None,
            "staying in view notifies once, even moving"
        );
        assert_eq!(detector.observe(scene((128, 64), 200, None)), None);
        assert_eq!(
            detector.observe(scene((128, 64), 90, Some((&sprite, 0, 0)))),
            Some(Event::Matched),
            "re-armed by a reading without it; the background does not matter"
        );
    }

    /// A reading as the host takes it for a snapshot area: the cells and the
    /// pixels. `variant` picks one of two pictures with the same outline.
    fn pixel_reading((width, height): (u32, u32), at: Option<(u32, u32, bool)>) -> Fingerprint {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let mut value = 255_u8;
                if let Some((left, top, variant)) = at
                    && (left..left + 40).contains(&x)
                    && (top..top + 32).contains(&y)
                {
                    let (px, py) = (x - left, y - top);
                    value = if px < 14 {
                        10
                    } else if py < 10 {
                        230
                    } else if (px as i32 - 28).pow(2) + (py as i32 - 20).pow(2) < 36 {
                        90
                    } else {
                        160
                    };
                    if variant {
                        value = 255 - value;
                    }
                }
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
        }
        let bitmap = RgbaBitmap::from_pixels(Size::new(width, height), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap)
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
            .with_pixels(&bitmap, Size::new(width, height), &[])
    }

    /// The founder's live check, 2026-12-02: a picture that came back moved
    /// by (+10, +340) pixels was never found, and one moved by a multiple of
    /// the cell size was. The search covers every pixel offset.
    /// A reading `width` by `height` of a flat `page`, with `paint` laid on it.
    fn painted(
        (width, height): (u32, u32),
        page: [u8; 3],
        paint: &[(u32, u32, [u8; 3])],
    ) -> Fingerprint {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            pixels.extend_from_slice(&[page[0], page[1], page[2], 255]);
        }
        for &(x, y, [r, g, b]) in paint {
            let at = ((y * width + x) * 4) as usize;
            pixels[at..at + 4].copy_from_slice(&[r, g, b, 255]);
        }
        let size = Size::new(width, height);
        let bitmap = RgbaBitmap::from_pixels(size, pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap)
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
            .with_pixels(&bitmap, size, &[])
    }

    /// Review of `#219`, finding 1: a mark too faint and thin for any 4 by 4
    /// square to stand out (one grey pixel moves its square's average by
    /// 5 levels, under `CELL_DELTA`) is still taken as the snapshot, since
    /// it stands out pixel by pixel, and found where it moved.
    #[test]
    fn a_faint_thin_mark_is_taken_and_found() {
        let page = [240, 240, 240];
        let grey = [160, 160, 160];
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(painted((24, 24), page, &[(12, 12, grey)])),
            None
        );
        assert!(!detector.wants_snapshot(), "the faint mark was taken");
        assert_eq!(detector.observe(painted((120, 90), page, &[])), None);
        assert_eq!(
            detector.observe(painted((120, 90), page, &[(77, 41, grey)])),
            Some(Event::Matched)
        );
    }

    /// Review of `#219`, finding 2: a red mark on a green page of the same
    /// brightness has no brightness to be ranked by; the colour correlation
    /// still finds it where it moved.
    #[test]
    fn a_mark_told_only_by_its_colour_is_found_where_it_moved() {
        let (red, green) = ([255, 0, 0], [0, 130, 0]);
        assert_eq!(
            crate::watch::luma(255, 0, 0),
            crate::watch::luma(0, 130, 0),
            "the case needs equal brightness"
        );
        let bar = |left: u32, top: u32| -> Vec<(u32, u32, [u8; 3])> {
            (0..8)
                .flat_map(|x| (0..3).map(move |y| (left + x, top + y, red)))
                .collect()
        };
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(painted((30, 30), green, &bar(11, 13))),
            None
        );
        assert_eq!(detector.observe(painted((300, 200), green, &[])), None);
        assert_eq!(
            detector.observe(painted((300, 200), green, &bar(201, 133))),
            Some(Event::Matched)
        );
    }

    /// Roadmap `1.77`: a picture from a file is looked for whole, no margin
    /// left out, and shown as it is; one with nothing to be told by is not
    /// taken.
    #[test]
    fn a_picture_from_a_file_is_a_snapshot() {
        let (light, red) = ([235, 235, 235], [220, 30, 30]);
        let picture = |opaque: bool| {
            let mut pixels = Vec::new();
            for y in 0..8 {
                for x in 0..12 {
                    let on_bar = (1..11).contains(&x) && (2..6).contains(&y);
                    let [r, g, b] = if on_bar { red } else { light };
                    let alpha = if on_bar || opaque { 255 } else { 0 };
                    pixels.extend_from_slice(&[r, g, b, alpha]);
                }
            }
            RgbaBitmap::from_pixels(Size::new(12, 8), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
        };
        let screen = |page: [u8; 3]| {
            let bar: Vec<_> = (0..10)
                .flat_map(|x| (0..4).map(move |y| (50 + x, 33 + y, red)))
                .collect();
            painted((100, 80), page, &bar)
        };
        let reference = |opaque| {
            super::Reference::from_picture(&picture(opaque))
                .unwrap_or_else(|| unreachable!("the bar stands out"))
        };
        let whole = reference(true);
        assert_eq!(whole.picture().as_ref(), Some(&picture(true)));
        assert!(screen(light).holds(&whole, 950));
        assert!(!screen([30, 40, 70]).holds(&whole, 950), "not its page");
        let cut_out = reference(false);
        assert!(screen(light).holds(&cut_out, 950));
        assert!(screen([30, 40, 70]).holds(&cut_out, 950), "on any page");
        assert!(!painted((100, 80), light, &[]).holds(&cut_out, 950));
        for alpha in [0, 255] {
            let blank = [200, 200, 200, alpha].repeat(12 * 8);
            let blank = RgbaBitmap::from_pixels(Size::new(12, 8), blank)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            assert!(super::Reference::from_picture(&blank).is_none());
        }
    }

    /// Review of `#225`, round 2, finding 2: icons are drawn with smooth
    /// edges, part mark and part page. A disc and a checkmark drawn so, as a
    /// program saves them and as a screen shows them, are found at the
    /// default similarity on every page they stand out from, and not on the
    /// page alone or one of their own colour.
    #[test]
    fn a_smooth_icon_from_a_file_is_found() {
        const SIDE: u32 = 32;
        let near = |(x, y): (f64, f64), (ax, ay): (f64, f64), (bx, by): (f64, f64)| {
            let (dx, dy) = (bx - ax, by - ay);
            let along = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
            let along = along.clamp(0.0, 1.0);
            (x - ax - along * dx).hypot(y - ay - along * dy) < 2.6
        };
        let disc = |x: f64, y: f64| (x - 16.0).hypot(y - 16.0) < 12.0;
        let check = |x: f64, y: f64| {
            near((x, y), (6.0, 17.0), (13.0, 24.0)) || near((x, y), (13.0, 24.0), (26.0, 8.0))
        };
        let shapes: [&dyn Fn(f64, f64) -> bool; 2] = [&disc, &check];
        for shape in shapes {
            // How much of each pixel the shape covers, by 8 by 8 samples.
            let cover: Vec<f64> = (0..SIDE * SIDE)
                .map(|at| {
                    let inside = (0..64).filter(|sample| {
                        let (i, j) = (f64::from(sample % 8), f64::from(sample / 8));
                        shape(
                            f64::from(at % SIDE) + (i + 0.5) / 8.0,
                            f64::from(at / SIDE) + (j + 0.5) / 8.0,
                        )
                    });
                    f64::from(u32::try_from(inside.count()).unwrap_or(0)) / 64.0
                })
                .collect();
            for mark in [[30_u8, 160, 60], [230, 230, 230], [120, 120, 120]] {
                let pixels = cover
                    .iter()
                    .flat_map(|part| [mark[0], mark[1], mark[2], (part * 255.0).round() as u8])
                    .collect();
                let picture = RgbaBitmap::from_pixels(Size::new(SIDE, SIDE), pixels)
                    .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
                let reference = super::Reference::from_picture(&picture)
                    .unwrap_or_else(|| unreachable!("it stands out"));
                for page in [
                    [255_u8, 255, 255],
                    [30, 30, 30],
                    [200, 210, 220],
                    [90, 90, 160],
                ] {
                    let blend = |part: f64| {
                        [0, 1, 2].map(|i| {
                            let mixed =
                                f64::from(mark[i]) * part + f64::from(page[i]) * (1.0 - part);
                            mixed.round() as u8
                        })
                    };
                    let paint: Vec<_> = (0..SIDE * SIDE)
                        .zip(&cover)
                        .map(|(at, &part)| (60 + at % SIDE, 40 + at / SIDE, blend(part)))
                        .collect();
                    let shown = painted((160, 120), page, &paint);
                    let needed = SIMILARITY_PERMILLE_DEFAULT;
                    assert!(shown.holds(&reference, needed), "{mark:?} on {page:?}");
                    let page_alone = painted((160, 120), page, &[]);
                    assert!(!page_alone.holds(&reference, needed));
                }
                let own = painted((160, 120), mark, &[]);
                assert!(!own.holds(&reference, SIMILARITY_PERMILLE_DEFAULT));
            }
        }
    }

    /// Review of `#225`, round 3, finding 3: an edge that fades so slowly
    /// that no two neighbours differ is still an edge three pixels out, also
    /// where the picture is not at its own place.
    #[test]
    fn a_slowly_fading_edge_is_found_anywhere() {
        // A block of 16 by 12 of grey 120, six pixels of fading round it.
        let faded = |x: u32, y: u32| {
            let out =
                |at: u32, size: u32| (6_u32.saturating_sub(at)).max(at.saturating_sub(5 + size));
            out(x, 16).max(out(y, 12)).min(6)
        };
        let alpha = [255_u8, 212, 170, 128, 85, 42, 0];
        let grey = [120_u8, 115, 110, 105, 100, 95, 90];
        let places = || (0..24_u32).flat_map(|y| (0..28_u32).map(move |x| (x, y)));
        let pixels = places()
            .flat_map(|(x, y)| [120, 120, 120, alpha[faded(x, y) as usize]])
            .collect();
        let picture = RgbaBitmap::from_pixels(Size::new(28, 24), pixels)
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        let reference = super::Reference::from_picture(&picture)
            .unwrap_or_else(|| unreachable!("it stands out"));
        let paint: Vec<_> = places()
            .map(|(x, y)| (60 + x, 40 + y, [grey[faded(x, y) as usize]; 3]))
            .collect();
        let shown = painted((160, 120), [90; 3], &paint);
        assert!(shown.holds(&reference, SIMILARITY_PERMILLE_DEFAULT));
        let page = painted((160, 120), [90; 3], &[]);
        assert!(!page.holds(&reference, SIMILARITY_PERMILLE_DEFAULT));
    }

    #[test]
    fn the_stored_snapshot_is_its_picture_at_full_detail() {
        // Roadmap 1.77, *Stored picture*: what the panel shows is the
        // snapshot as it is kept, pixel for pixel, the bar and nothing else.
        let (light, red) = ([235, 235, 235], [220, 30, 30]);
        let bar: Vec<_> = (0..10)
            .flat_map(|x| (0..4).map(move |y| (10 + x, 13 + y, red)))
            .collect();
        let mut detector = snapshot_detector(Tuning::default());
        assert!(detector.snapshot().is_none());
        assert_eq!(detector.observe(painted((30, 30), light, &bar)), None);
        let (_, reference) = detector.snapshot().unwrap_or_else(|| unreachable!("taken"));
        let picture = reference
            .picture()
            .unwrap_or_else(|| unreachable!("pixels kept"));
        // Every pixel where it was, the margin round the picture left out.
        let margin = super::snapshot_margin(30);
        let side = 30 - 2 * margin;
        assert_eq!((picture.width(), picture.height()), (side, side));
        let expected: Vec<u8> = (margin..margin + side)
            .flat_map(|y| (margin..margin + side).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let on_bar = (10..20).contains(&x) && (13..17).contains(&y);
                let [r, g, b] = if on_bar { red } else { light };
                [r, g, b, 255]
            })
            .collect();
        assert!(picture.pixels() == expected, "not the picture taken");
    }

    /// Roadmap `1.77`, *Ignore the background*, through the detector: a red
    /// bar taken on a light page is found on a dark one with the switch on,
    /// and not with it off; and the switch changed after the snapshot was
    /// taken applies to it.
    #[test]
    fn ignoring_the_background_finds_the_mark_on_another_page() {
        let (light, dark, red) = ([235, 235, 235], [30, 40, 70], [220, 30, 30]);
        let bar = |left: u32, top: u32| -> Vec<(u32, u32, [u8; 3])> {
            (0..10)
                .flat_map(|x| (0..4).map(move |y| (left + x, top + y, red)))
                .collect()
        };
        for on in [true, false] {
            let mut detector = snapshot_detector(Tuning::default());
            assert_eq!(
                detector.observe(painted((30, 30), light, &bar(10, 13))),
                None
            );
            detector.tune(
                Watch::Snapshot,
                Tuning {
                    ignore_background: on,
                    ..Tuning::default()
                },
            );
            assert_eq!(detector.observe(painted((200, 150), dark, &[])), None);
            let found = detector.observe(painted((200, 150), dark, &bar(121, 67)));
            assert_eq!(found == Some(Event::Matched), on, "switch {on}");
        }
    }

    /// Review of `#220`, round 6, finding 1: a search stopped at its cap
    /// leaves the judgement as it was, and the same picture read again is
    /// searched on from where it stopped, so the mark is found on a screen
    /// that does not change. Before, the stop was kept as *not found* and
    /// the same picture never searched again.
    #[test]
    fn a_search_stopped_at_its_cap_goes_on_at_the_next_reading() {
        let mut detector = detector_of_the_bar();
        let page = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(page), None);
        let screen = slow_page_with_the_mark(0);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        let mut readings = 1;
        while detector.observe(screen.clone()).is_none() {
            readings += 1;
            assert!(readings < 500, "found on the still screen in the end");
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert!(readings > 1, "the cap stopped the first search");
    }

    /// Review of `#220`, round 7, finding 2: something blinking elsewhere in
    /// the area makes every reading another picture. The stopped search goes
    /// on in the reading it began with, so the mark that stays is found;
    /// begun again at every blink, it never was.
    #[test]
    fn a_stopped_search_finishes_while_the_screen_changes() {
        let mut detector = detector_of_the_bar();
        let page = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(page), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        let mut readings = 1_u32;
        while detector
            .observe(slow_page_with_the_mark((readings % 200) as u8))
            .is_none()
        {
            readings += 1;
            assert!(readings < 500, "found on the changing screen in the end");
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert!(readings > 1, "the cap stopped the first search");
    }

    /// A fine pattern nearer the mark's colour than the mark beside it, which
    /// is a shade off: every place in it has edges enough to be checked, so
    /// with a small cap the search stops many times before the mark.
    /// `blink` is the grey of one pixel far from both.
    fn slow_page_with_the_mark(blink: u8) -> Fingerprint {
        let mut marks: Vec<(u32, u32, [u8; 3])> = (10..50)
            .flat_map(|x| (10..30).map(move |y| (x, y, [220, 30 + 15 * ((x + y) % 2) as u8, 30])))
            .collect();
        marks.extend((121..131).flat_map(|x| (87..91).map(move |y| (x, y, [220, 30, 50]))));
        marks.push((199, 149, [blink; 3]));
        painted((200, 150), [30, 40, 70], &marks)
    }

    /// A detector ignoring the background, its snapshot the red bar of
    /// [`slow_page_with_the_mark`] on a light page.
    fn detector_of_the_bar() -> Detector {
        let bar: Vec<_> = (10..20)
            .flat_map(|x| (13..17).map(move |y| (x, y, [220, 30, 30])))
            .collect();
        let mut detector = snapshot_detector(Tuning {
            ignore_background: true,
            ..Tuning::default()
        });
        let taken = painted((30, 30), [235, 235, 235], &bar);
        assert_eq!(detector.observe(taken), None);
        detector
    }

    /// Review of `#220`, round 8, finding 1: a blank screen between two that
    /// show the mark finishes its own search at once, and must not throw the
    /// unfinished one away.
    #[test]
    fn a_stopped_search_finishes_while_a_blank_screen_comes_between() {
        let mut detector = detector_of_the_bar();
        let blank = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(blank.clone()), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        let mut readings = 1;
        loop {
            let screen = if readings % 2 == 1 {
                slow_page_with_the_mark(0)
            } else {
                blank.clone()
            };
            if detector.observe(screen).is_some() {
                break;
            }
            readings += 1;
            assert!(readings < 500, "found in the end");
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert!(readings > 2, "the cap stopped the first search");
    }

    /// And what an unfinished search finds late is judged as of its own
    /// reading: a mark that was showing before it is not reported again, and
    /// the blank screen read since still says it is gone.
    #[test]
    fn a_stopped_search_reports_no_mark_that_was_already_showing() {
        let mut detector = detector_of_the_bar();
        let blank = painted((200, 150), [30, 40, 70], &[]);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
        for _ in 0..200 {
            assert_eq!(detector.observe(blank.clone()), None);
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            Some(false)
        );
        assert_eq!(
            detector.observe(slow_page_with_the_mark(0)),
            Some(Event::Matched),
            "it came back"
        );
    }

    /// A blank screen in between says the mark went, and the older search,
    /// finishing after it, does not take that back: the mark on the screens
    /// after the blank one is reported as come back.
    #[test]
    fn a_stopped_search_does_not_undo_what_a_later_screen_said() {
        let mut detector = detector_of_the_bar();
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
        let blank = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(blank), None);
        let mut readings = 1_u32;
        while detector
            .observe(slow_page_with_the_mark((readings % 200) as u8))
            .is_none()
        {
            readings += 1;
            assert!(readings < 500, "reported in the end");
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
    }

    /// Review of `#220`, round 11, finding 3: the first reading by another
    /// route says nothing, also when its search stops at the cap and the same
    /// picture is searched on after it.
    #[test]
    fn a_stopped_search_of_another_routes_first_reading_reports_nothing() {
        let mut detector = detector_of_the_bar();
        let blank = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(blank.clone()), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        detector.rebase_at(slow_page_with_the_mark(0), std::time::Duration::ZERO);
        for _ in 0..200 {
            assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
        }
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            Some(true)
        );
        // Gone and back is told as ever.
        assert_eq!(detector.observe(blank), None);
        assert_eq!(
            detector.observe(slow_page_with_the_mark(0)),
            Some(Event::Matched)
        );
    }

    /// Round 12, finding 1: nor when a later reading of the new route is
    /// answered before that search is, whatever the last route showed.
    #[test]
    fn a_reading_that_overtakes_another_routes_first_one_reports_nothing() {
        let mut detector = detector_of_the_bar();
        let dark = [30, 40, 70];
        let bar: Vec<_> = (0..10)
            .flat_map(|x| (0..4).map(move |y| (100 + x, 80 + y, [220, 30, 30])))
            .collect();
        let blank = painted((200, 150), dark, &[]);
        assert_eq!(detector.observe(blank.clone()), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        detector.rebase_at(slow_page_with_the_mark(0), std::time::Duration::ZERO);
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            None
        );
        let alone = painted((200, 150), dark, &bar);
        assert_eq!(detector.observe(alone.clone()), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            Some(true)
        );
        assert_eq!(detector.observe(blank), None);
        assert_eq!(detector.observe(alone), Some(Event::Matched));
    }

    /// Round 15, finding 2: the snapshot shows, a slow page with it on is
    /// searched in goes, a blank reading in between says it is gone, and the
    /// slow page comes back: the go that finishes on it reports the return at
    /// once and only once.
    #[test]
    fn a_search_that_finishes_on_the_picture_read_now_reports_its_return() {
        let mut detector = detector_of_the_bar();
        let blank = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            Some(true)
        );
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
        assert_eq!(detector.observe(blank), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        assert_eq!(
            detector.observe(slow_page_with_the_mark(0)),
            Some(Event::Matched)
        );
        assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
    }

    /// Round 14, finding 1: nor does a search of the last route's picture go
    /// on once the route changed, also when the new route's first reading is
    /// covered by one of UP-TAKE's own windows.
    #[test]
    fn a_search_of_the_last_route_ends_with_it() {
        let mut detector = detector_of_the_bar();
        let blank = painted((200, 150), [30, 40, 70], &[]);
        assert_eq!(detector.observe(blank.clone()), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(Some(2_000)));
        assert_eq!(detector.observe(slow_page_with_the_mark(0)), None);
        super::detail::TEST_BUDGET.with(|budget| budget.set(None));
        let covered = blank.clone().under_own_window(true);
        detector.rebase_at(covered, std::time::Duration::ZERO);
        assert_eq!(detector.observe(blank), None, "the last route's picture");
        assert_eq!(
            detector.snapshot_showing().map(|judged| judged.showing),
            Some(false)
        );
    }

    /// Review of `#220`, round 1, finding 1: a snapshot given back to a
    /// restarted watcher is searched by *Ignore the background* as it is
    /// now, in both directions, whatever it was when the snapshot was taken.
    #[test]
    fn a_restored_snapshot_follows_the_switch_as_it_is_now() {
        let (light, dark, red) = ([235, 235, 235], [30, 40, 70], [220, 30, 30]);
        let bar = |left: u32, top: u32| -> Vec<(u32, u32, [u8; 3])> {
            (0..10)
                .flat_map(|x| (0..4).map(move |y| (left + x, top + y, red)))
                .collect()
        };
        for taken_ignoring in [false, true] {
            let tuned = |on| Tuning {
                ignore_background: on,
                ..Tuning::default()
            };
            let mut first = snapshot_detector(tuned(taken_ignoring));
            assert_eq!(first.observe(painted((30, 30), light, &bar(10, 13))), None);
            let (number, reference) = first.snapshot().unwrap_or_else(|| unreachable!("taken"));
            let reference = reference.clone();
            // The switch flipped, and the watcher started again.
            let now = !taken_ignoring;
            let mut again = snapshot_detector(tuned(now));
            again.restore_snapshot(number, reference, None);
            assert_eq!(again.observe(painted((200, 150), dark, &[])), None);
            let found = again.observe(painted((200, 150), dark, &bar(121, 67)));
            assert_eq!(found == Some(Event::Matched), now, "switch now {now}");
        }
    }

    /// *Allow small differences* (roadmap `1.77`) reaches the search by every
    /// way the area's settings do: a snapshot whose pixels came back a little
    /// off is told of with it on and not with it off, whether it was on when
    /// the snapshot was taken, turned later, or the watcher started again; and
    /// turning it is no report.
    #[test]
    fn small_differences_are_allowed_as_the_area_is_set() {
        let (light, red) = ([235, 235, 235], [220, 30, 30]);
        let tuned = |on| Tuning {
            small_differences: on,
            ..Tuning::default()
        };
        // A red square, and the same with each pixel 7 brighter or darker.
        let square = |left: u32, top: u32, off: u8| -> Vec<_> {
            (0..30 * 30_u32)
                .map(|at| {
                    let (x, y) = (at % 30, at / 30);
                    let colour = if (x + y) % 2 == 0 {
                        red.map(|channel| channel + off)
                    } else {
                        red.map(|channel| channel - off)
                    };
                    (left + x, top + y, colour)
                })
                .collect()
        };
        let snapshot = || painted((60, 60), light, &square(15, 15, 0));
        let blank = || painted((200, 150), light, &[]);
        let worn = || painted((200, 150), light, &square(121, 67, 7));
        for on in [false, true] {
            // On when it was taken.
            let mut taken = snapshot_detector(tuned(on));
            assert_eq!(taken.observe(snapshot()), None);
            assert_eq!(taken.observe(blank()), None);
            assert_eq!(taken.observe(worn()) == Some(Event::Matched), on);
            // Turned after it was taken, and that said nothing.
            let mut turned = snapshot_detector(tuned(!on));
            assert_eq!(turned.observe(snapshot()), None);
            assert_eq!(turned.observe(blank()), None);
            turned.tune(Watch::Snapshot, tuned(on));
            assert_eq!(turned.observe(blank()), None);
            assert_eq!(turned.observe(worn()) == Some(Event::Matched), on);
            // Started again with it the other way.
            let mut first = snapshot_detector(tuned(!on));
            assert_eq!(first.observe(snapshot()), None);
            let (number, reference) = first.snapshot().unwrap_or_else(|| unreachable!("taken"));
            let mut again = snapshot_detector(tuned(on));
            again.restore_snapshot(number, reference.clone(), None);
            assert_eq!(again.observe(blank()), None);
            assert_eq!(again.observe(worn()) == Some(Event::Matched), on);
            // On the screen while it is turned: no report.
            let mut still = snapshot_detector(tuned(!on));
            assert_eq!(still.observe(snapshot()), None);
            assert_eq!(still.observe(worn()), None);
            still.tune(Watch::Snapshot, tuned(on));
            assert_eq!(still.observe(worn()), None);
        }
    }

    /// And whether it showed is taken up only from a judgement made with the
    /// switch as it is now: one made the other way says nothing.
    #[test]
    fn a_judgement_made_with_the_switch_the_other_way_says_nothing() {
        let (light, red) = ([235, 235, 235], [220, 30, 30]);
        let bar: Vec<_> = (0..10)
            .flat_map(|x| (0..4).map(move |y| (10 + x, 13 + y, red)))
            .collect();
        let mut first = snapshot_detector(Tuning::default());
        assert_eq!(first.observe(painted((30, 30), light, &bar)), None);
        let (number, reference) = first.snapshot().unwrap_or_else(|| unreachable!("taken"));
        let reference = reference.clone();
        for (judged_ignoring, judged_allowing, told) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let mut again = snapshot_detector(Tuning::default());
            again.restore_snapshot(
                number,
                reference.clone(),
                Some(super::Judgement {
                    similarity_permille: Tuning::default().similarity_permille,
                    ignore_background: judged_ignoring,
                    small_differences: judged_allowing,
                    showing: false,
                }),
            );
            let found = again.observe(painted((30, 30), light, &bar));
            assert_eq!(
                found == Some(Event::Matched),
                told,
                "judged ignoring {judged_ignoring}, allowing {judged_allowing}"
            );
        }
    }

    #[test]
    fn the_snapshot_is_found_at_any_pixel_offset() {
        for (x, y) in [
            (0, 0),
            (1, 0),
            (0, 1),
            (3, 2),
            (5, 7),
            (10, 85),
            (37, 41),
            (120, 77),
            (159, 87),
        ] {
            let mut detector = snapshot_detector(Tuning::default());
            // Taken in an area drawn round the picture.
            assert_eq!(
                detector.observe(pixel_reading((40, 32), Some((0, 0, false)))),
                None
            );
            // The area made larger, the picture gone, and back at (x, y).
            assert_eq!(detector.observe(pixel_reading((200, 120), None)), None);
            assert_eq!(
                detector.observe(pixel_reading((200, 120), Some((x, y, false)))),
                Some(Event::Matched),
                "back at ({x}, {y})"
            );
            assert_eq!(
                detector.observe(pixel_reading((200, 120), Some((x, y, false)))),
                None,
                "once, at ({x}, {y})"
            );
            // And not another picture of the same shape, there or elsewhere.
            let mut other = snapshot_detector(Tuning::default());
            assert_eq!(
                other.observe(pixel_reading((40, 32), Some((0, 0, false)))),
                None
            );
            assert_eq!(other.observe(pixel_reading((200, 120), None)), None);
            assert_eq!(
                other.observe(pixel_reading((200, 120), Some((x, y, true)))),
                None,
                "a different picture at ({x}, {y})"
            );
        }
    }

    /// A different picture of the same size is not the snapshot, and a
    /// sprite only partly in view is not either at the default similarity.
    #[test]
    fn something_else_in_the_area_is_not_the_snapshot() {
        let sprite = sprite();
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(scene((32, 16), 0, Some((&sprite, 0, 0)))),
            None
        );
        assert_eq!(detector.observe(scene((128, 64), 90, None)), None);
        let flipped = {
            let mut pixels = Vec::new();
            for pixel in sprite.pixels().chunks_exact(4).rev() {
                pixels.extend_from_slice(pixel);
            }
            RgbaBitmap::from_pixels(Size::new(32, 16), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"))
        };
        assert_eq!(
            detector.observe(scene((128, 64), 200, Some((&flipped, 36, 24)))),
            None
        );
    }

    /// An area smaller than its reference cannot match without *Ignore the
    /// background*, however it is smaller, and does not fail; made big enough
    /// again, it finds it.
    #[test]
    fn an_area_smaller_than_the_snapshot_cannot_match() {
        let sprite = sprite();
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(
            detector.observe(scene((32, 16), 0, Some((&sprite, 0, 0)))),
            None
        );
        assert_eq!(detector.observe(scene((16, 16), 20, None)), None);
        assert_eq!(detector.observe(scene((64, 8), 20, None)), None);
        assert_eq!(detector.observe(scene((4, 4), 20, None)), None);
        assert_eq!(
            detector.observe(scene((64, 32), 90, Some((&sprite, 8, 8)))),
            Some(Event::Matched)
        );
    }

    /// `width` by `height` grey pixels of noise, RGBA, the same for a seed.
    fn noise_pixels(width: u32, height: u32, seed: u32) -> Vec<u8> {
        let mut state = seed;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let value = (state >> 24) as u8;
            pixels.extend_from_slice(&[value, value, value, 255]);
        }
        pixels
    }

    /// Copies `from`, `from_width` pixels across, into `into`, `into_width`
    /// across, with its top left at `left, top`.
    fn paste(into: &mut [u8], into_width: u32, from: &[u8], from_width: u32, left: u32, top: u32) {
        for (row, line) in from.chunks_exact((from_width * 4) as usize).enumerate() {
            let at = (((top + row as u32) * into_width + left) * 4) as usize;
            into[at..at + line.len()].copy_from_slice(line);
        }
    }

    /// A reading as the host makes it for a snapshot area: its cells, and its
    /// pixels for the search at every offset.
    fn searched(width: u32, height: u32, pixels: &[u8]) -> Fingerprint {
        let bitmap = RgbaBitmap::from_pixels(Size::new(width, height), pixels.to_vec())
            .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
        Fingerprint::of(&bitmap)
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
            .with_pixels(&bitmap, Size::new(width, height), &[])
    }

    /// Review of `#211`, round 1, finding 2: the search gave a position up
    /// when a sample of 64 of the reference's cells missed more than its
    /// share, though the share is the whole reference's. Here eight of the
    /// sample's cells changed and nothing else, 1592 of 1600 cells alike,
    /// 99.5 %, at an offset where only the search finds it: a match at 95 %.
    #[test]
    fn the_search_never_rejects_a_position_the_full_comparison_accepts() {
        let picture = noise_pixels(160, 160, 3);
        let reference = searched(160, 160, &picture).as_reference();
        // Every 25th cell in the order tried, as the sample took them.
        let changed: Vec<(u32, u32)> = reference
            .cells
            .iter()
            .step_by(25)
            .take(8)
            .map(|&(column, row, _, _)| (column, row))
            .collect();
        let (width, height) = (200, 170);
        let mut area = noise_pixels(width, height, 11);
        paste(&mut area, width, &picture, 160, 4, 0);
        for (column, row) in changed {
            let (left, top) = (4 + column * CELL, row * CELL);
            let at = |x: u32, y: u32| ((y * width + x) * 4) as usize;
            let sum: u32 = (0..CELL * CELL)
                .map(|i| u32::from(area[at(left + i % CELL, top + i / CELL)]))
                .sum();
            let far = if sum / (CELL * CELL) >= 128 { 0 } else { 255 };
            for i in 0..CELL * CELL {
                let pixel = at(left + i % CELL, top + i / CELL);
                area[pixel..pixel + 3].copy_from_slice(&[far, far, far]);
            }
        }
        assert!(searched(width, height, &area).holds(&reference, SIMILARITY_PERMILLE_DEFAULT));
    }

    /// Review of `#211`, round 2, finding 1: a snapshot whose sides are not a
    /// multiple of [`CELL`] kept only its whole squares, so a 15 by 15
    /// picture was 12 by 12. Every pixel of the snapshot counts. Since the
    /// founder's rig pass of 2026-12-16 the snapshot is taken from inside its
    /// reading, [`super::snapshot_margin`] in from each edge (2 pixels on a
    /// 15 pixel side, leaving 11): the margin is not compared, and an area
    /// smaller than the reading but not than the snapshot holds it.
    #[test]
    fn every_pixel_of_a_snapshot_counts() {
        assert_eq!(super::snapshot_margin(15), 2);
        let picture = noise_pixels(15, 15, 21);
        let reference = searched(15, 15, &picture).as_reference();
        assert!(searched(15, 15, &picture).holds(&reference, 1000));
        let flipped = |inside: &dyn Fn(usize, usize) -> bool| {
            let mut edged = picture.clone();
            for (at, pixel) in edged.chunks_exact_mut(4).enumerate() {
                if inside(at % 15, at / 15) {
                    let far = 255 - pixel[0];
                    pixel[..3].copy_from_slice(&[far, far, far]);
                }
            }
            edged
        };
        // The snapshot's own last column and row of pixels, 12, flush with
        // its edge at 2 + 11.
        let edge = flipped(&|x, y| x == 12 || y == 12);
        assert!(
            !searched(15, 15, &edge).holds(&reference, 1000),
            "its edge changed"
        );
        let margin = flipped(&|x, y| x < 2 || y < 2 || x > 12 || y > 12);
        assert!(
            searched(15, 15, &margin).holds(&reference, 1000),
            "only the margin changed"
        );
        let cut = |side: usize| -> Vec<u8> {
            picture
                .chunks_exact(15 * 4)
                .skip(1)
                .take(side)
                .flat_map(|line| line[4..4 + side * 4].to_vec())
                .collect()
        };
        assert!(
            searched(13, 13, &cut(13)).holds(&reference, 1000),
            "an area put back one pixel off on each side still holds it"
        );
        assert!(
            !searched(10, 10, &cut(10)).holds(&reference, SIMILARITY_PERMILLE.0),
            "an area smaller than the snapshot cannot hold it"
        );
        let mut area = noise_pixels(40, 30, 22);
        paste(&mut area, 40, &picture, 15, 3, 5);
        assert!(
            searched(40, 30, &area).holds(&reference, 1000),
            "found at +3,+5"
        );
    }

    /// Review of `#211`, round 1, finding 3: the last search's answer was
    /// reused for a reading with the same cells, but the search reads the
    /// pixels at every offset. Two readings alike cell by cell, one with
    /// the snapshot two pixels across and one with every cell mirrored, so
    /// it is nowhere: the second is searched again.
    #[test]
    fn a_reading_alike_cell_by_cell_is_searched_again() {
        let picture = noise_pixels(20, 20, 5);
        let mut there = noise_pixels(24, 20, 6);
        paste(&mut there, 24, &picture, 20, 2, 0);
        let mut mirrored = there.clone();
        for y in 0..20_u32 {
            for cell in 0..6_u32 {
                for i in 0..CELL / 2 {
                    let (a, b) = (cell * CELL + i, cell * CELL + CELL - 1 - i);
                    for channel in 0..4 {
                        mirrored.swap(
                            ((y * 24 + a) * 4 + channel) as usize,
                            ((y * 24 + b) * 4 + channel) as usize,
                        );
                    }
                }
            }
        }
        let (away, back) = (searched(24, 20, &mirrored), searched(24, 20, &there));
        assert!(away.same_picture(&back), "alike cell by cell");
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(detector.observe(searched(20, 20, &picture)), None);
        assert_eq!(detector.observe(away), None, "nowhere");
        assert_eq!(detector.observe(back), Some(Event::Matched));
    }

    /// Review of `#211`, round 1, finding 4: a reading with one of UP-TAKE's
    /// own windows over the area found nothing and re-armed it, so the
    /// window going away was reported as the snapshot coming back. A
    /// covered reading leaves the judgement as it was, as the colour's does.
    #[test]
    fn a_window_over_the_area_keeps_whether_the_snapshot_showed() {
        let covered = Fingerprint::of_hiding(&bitmap(200, 0, 0), &[Rect::new(0, 0, 64, 32)])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
            .under_own_window(true);
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(detector.observe(picture(200, 0, 0)), None);
        assert_eq!(detector.observe(covered.clone()), None);
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "the window going is not the snapshot coming back"
        );
        assert_eq!(detector.observe(picture(200, 64, 40)), None);
        assert_eq!(detector.observe(covered), None);
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            Some(Event::Matched),
            "gone before the window came, there after it went"
        );
    }

    /// One reading of a monitor-sized area costs little (his rule: reading
    /// well first, and no more CPU than it needs). The snapshots that cost
    /// most, a large and a small busy one and a flat one with a mark, each
    /// searched for at full detail in a full-HD area: mostly where it is NOT,
    /// which is the search that has to look everywhere, once where it is, and
    /// once on a pattern that stops a search at its cap. Run `cargo test --release -p uptake-core
    /// snapshot_search_cost -- --nocapture` for the numbers.
    ///
    /// # Workflow check
    ///
    /// Measured on MAIN, 2026-12-15, with the search of review `#211` round
    /// 1's fix (every position of a row compared together, none given up
    /// before its misses pass the whole share):
    ///
    /// 1. **Cost per run:** 0.52 s for the whole test in release, the slowest
    ///    search 142 ms (a busy half-HD snapshot nowhere in a full-HD area),
    ///    the others 133 ms, 81 ms and 32 ms. The same test took 27 s in
    ///    debug, the slowest search 10 s. **Since `1.77` the search
    ///    is at full detail and in colour** ([`detail`]). Measured on MAIN,
    ///    2026-12-25, other builds running: 10 to 15 ms on ordinary pages,
    ///    40 to 100 ms on a page all of the mark's colour, 225 ms for a
    ///    large flat mark found far from where it was taken with *Ignore the
    ///    background* off, 330 to 430 ms for one go that stops at its cap.
    ///    Until that day every search ranked all positions through the
    ///    Fourier transform first: 120 to 340 ms. **With the sampled
    ///    search** (`#230`), measured on MAIN, 2026-12-25, other builds
    ///    running, release, the whole test took 2.92 s (it draws a full-HD
    ///    picture for each case), the slowest search 547 ms (the fine pattern
    ///    that reaches the cap) and the ordinary ones 10 to 18 ms.
    /// 2. **What the limit rests on:** 1 s a search is over twice the
    ///    slowest measured (430 ms), room for a slower CI runner and no more,
    ///    so a search that got several times slower fails here.
    /// 3. **Total:** CI's release job on every push to a pull request, about
    ///    ten pushes a pull request, and one run in the merge queue and one on
    ///    `main` after it: twelve runs of 2.92 s, some 35 s a pull request.
    /// 4. **Debug and release:** not both. Debug ran the same cases with a
    ///    20 s limit, half of it already spent by the 10 s search: it cost
    ///    27 s of every CI run and would fail on a runner half as fast,
    ///    while showing nothing the release run does not. So it runs in
    ///    release only, where CI runs it too (`cargo test (release)`), which
    ///    also checks every answer found or not found.
    /// 5. **Cheapest equivalent:** this one test, in release, on the six
    ///    cases that cost most: a busy snapshot, a flat one with its mark
    ///    absent, present, and on an area all of the mark's colour, a fine
    ///    pattern (the only one to reach the cap, so the only one to time a
    ///    whole go), and a small busy one; the small cases are the other tests here.
    /// 6. **Stop:** if a search passes 1 s twice in a row on CI with no change
    ///    to the search, the limit is not raised: the work stops and the
    ///    numbers go to the founder.
    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "a cost measured in release only; see the workflow check"
    )]
    #[allow(clippy::print_stderr)]
    fn snapshot_search_cost() {
        use super::detail::{Progress, Search};

        fn noise(seed: u32) -> impl FnMut() -> u8 {
            let mut state = seed;
            move || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            }
        }
        // The reading as the host makes it for a snapshot area: cells and
        // pixels. The pixel tables are built once per reading, so what that
        // costs is printed too.
        let with_pixels = |bitmap: &RgbaBitmap| {
            let size = Size::new(bitmap.width(), bitmap.height());
            let start = std::time::Instant::now();
            let print = Fingerprint::of(bitmap)
                .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
                .with_pixels(bitmap, size, &[]);
            eprintln!(
                "snapshot reading {size:?} with pixels: {:?}",
                start.elapsed()
            );
            print
        };
        // 1920 by 1080 pixels is 480 by 270 cells.
        let area = |level: u8, mark: Option<(u32, u32)>, busy: bool| {
            let mut next = noise(7);
            let mut pixels = Vec::with_capacity(1920 * 1080 * 4);
            for y in 0..1080_u32 {
                for x in 0..1920_u32 {
                    let marked = mark.is_some_and(|(left, top)| {
                        (left..left + 400).contains(&x) && (top..top + 300).contains(&y)
                    });
                    let value = if busy {
                        next()
                    } else if marked {
                        30
                    } else {
                        level
                    };
                    pixels.extend_from_slice(&[value, value, value, 255]);
                }
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(1920, 1080), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        // `on` is what the search must answer with the switch on, once it has
        // finished: a search that stops at its cap goes on, each go timed.
        let timed = |what: &str,
                     reference: &Fingerprint,
                     reading: &Fingerprint,
                     on: Search<Progress>| {
            let reference = reference.as_reference();
            let start = std::time::Instant::now();
            let found = reading.holds(&reference, 950);
            let took = start.elapsed();
            // Again, as every later search of the same area runs: the
            // snapshot's own transforms are kept from the first (`1.77`).
            let again = std::time::Instant::now();
            let found_again = reading.holds(&reference, 950);
            let again = again.elapsed();
            assert_eq!(
                found, found_again,
                "{what}: the second search answered otherwise"
            );
            // With *Ignore the background* on (`1.77`): ranked by the mark's
            // colours and checked by the rule.
            let mut ignoring = reference.clone();
            ignoring.only_mark = true;
            let mut goes = Vec::new();
            let mut from = Progress::START;
            let answer = loop {
                let start = std::time::Instant::now();
                let done = reading.search(&ignoring, 950, from);
                goes.push(start.elapsed());
                match done {
                    Search::Unfinished(checked) => {
                        assert!(
                            from == Progress::START || checked > from,
                            "{what}: each go gets further"
                        );
                        from = checked;
                    }
                    done => break done,
                }
            };
            assert_eq!(answer, on, "{what}: with the background ignored");
            // Once more from the start, the transforms kept.
            let start = std::time::Instant::now();
            let _ = reading.search(&ignoring, 950, Progress::START);
            goes.push(start.elapsed());
            eprintln!(
                "snapshot search, {what}: {took:?} the first time, {again:?} again; background ignored, each go until it finished and one more: {goes:?}; for a {:?} reference in {:?} cells, found {found}",
                reference.grid(),
                reading.grid()
            );
            (found, goes.into_iter().fold(took.max(again), Ord::max))
        };
        let limit = std::time::Duration::from_secs(1);
        // Half the area's size, busy: another busy picture is nowhere.
        let busy = area(0, None, true);
        let half_busy = {
            // The top-left 960 by 540 pixels of a busy area, as its own area.
            let mut next = noise(7);
            let mut pixels = Vec::new();
            for _ in 0..960 * 540_u32 {
                let value = next();
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(960, 540), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        let other_busy = {
            let mut next = noise(99);
            let mut pixels = Vec::new();
            for _ in 0..1920 * 1080_u32 {
                let value = next();
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(1920, 1080), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        let (found, took) = timed(
            "busy, half the area",
            &half_busy,
            &other_busy,
            Search::Absent,
        );
        assert!(!found && took < limit);
        // A flat 960 by 540 snapshot with a 400 by 300 pixel mark, in an area
        // that is flat too but without the mark: nowhere, though most of the
        // snapshot is flat everywhere.
        let flat_marked = {
            let mut pixels = Vec::new();
            for y in 0..540_u32 {
                for x in 0..960_u32 {
                    let value = if (100..500).contains(&x) && (100..400).contains(&y) {
                        30
                    } else {
                        200
                    };
                    pixels.extend_from_slice(&[value, value, value, 255]);
                }
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(960, 540), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        let flat = area(200, None, false);
        let (found, took) = timed(
            "flat with a mark, half the area",
            &flat_marked,
            &flat,
            Search::Absent,
        );
        assert!(!found && took < limit);
        // And where it is: found, wherever the mark sits.
        let there = area(200, Some((800, 400)), false);
        let (found, took) = timed(
            "flat with a mark, mark present",
            &flat_marked,
            &there,
            Search::Found,
        );
        assert!(found && took < limit);
        // An area all of the mark's own colour: with *Ignore the background*
        // every place matches the mark and must be given up by its edge.
        let mark_coloured = area(30, None, false);
        let (found, took) = timed(
            "flat with a mark, area all the mark's colour",
            &flat_marked,
            &mark_coloured,
            Search::Absent,
        );
        assert!(!found && took < limit);
        // One go of a search that stops at its cap: a fine pattern all over
        // the area, near the mark's colour and full of edges.
        let pattern = {
            let mut pixels = Vec::with_capacity(1920 * 1080 * 4);
            for y in 0..1080_u32 {
                for x in 0..1920_u32 {
                    let value = 30 + 8 * ((x + y) % 2) as u8;
                    pixels.extend_from_slice(&[value, value, value, 255]);
                }
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(1920, 1080), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        let mut ignoring = flat_marked.as_reference();
        ignoring.only_mark = true;
        let start = std::time::Instant::now();
        let done = pattern.search(&ignoring, 950, Progress::START);
        let took = start.elapsed();
        eprintln!("snapshot search, a fine pattern, one go to the cap: {took:?}, {done:?}");
        assert!(matches!(done, Search::Unfinished(_)) && took < limit);
        // And a late one, which ranks the area again and sorts its way past
        // what the ones before it checked (review of `#220`, round 13).
        // The mark fits at 1_187_901 places.
        for checked in [600_000, 1_180_000] {
            let start = std::time::Instant::now();
            let checked = Progress::exact(checked);
            let done = pattern.search(&ignoring, 950, checked);
            let took = start.elapsed();
            eprintln!("snapshot search, the same, going on after {checked:?}: {took:?}, {done:?}");
            assert!(
                matches!(done, Search::Unfinished(now) if now > checked),
                "{done:?}"
            );
            assert!(took < limit);
        }
        // A small busy snapshot (a 160 by 120 pixel icon) in a busy area.
        let small = {
            let mut next = noise(5);
            let mut pixels = Vec::new();
            for _ in 0..160 * 120_u32 {
                let value = next();
                pixels.extend_from_slice(&[value, value, value, 255]);
            }
            let bitmap = RgbaBitmap::from_pixels(Size::new(160, 120), pixels)
                .unwrap_or_else(|| unreachable!("a well-formed bitmap"));
            with_pixels(&bitmap)
        };
        let (found, took) = timed("busy icon, 160x120 px", &small, &busy, Search::Absent);
        assert!(!found && took < limit);
    }

    /// A reading with one of UP-TAKE's own windows over the area is never
    /// taken as the snapshot; the next clear one is.
    #[test]
    fn a_reading_under_an_own_window_is_not_the_snapshot() {
        let mut detector = snapshot_detector(Tuning::default());
        let carded = Fingerprint::of_hiding(&bitmap(30, 0, 0), &[Rect::new(0, 0, 8, 8)])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"))
            .under_own_window(true);
        assert_eq!(detector.observe(carded), None);
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "this one is taken"
        );
        assert_eq!(detector.observe(picture(30, 0, 0)), None);
        assert_eq!(detector.observe(picture(200, 0, 0)), Some(Event::Matched));
    }

    /// Review of `#211`, round 6: a reading whose every square is hidden
    /// (a 10 by 10 area with *Show UP-TAKE in screen recordings* on, all of
    /// it under the border mask) has nothing to compare, so it is not the
    /// snapshot. The area still wants one, and the first reading that shows
    /// something, such as after it is made larger, is taken.
    #[test]
    fn a_reading_with_nothing_to_compare_is_not_the_snapshot() {
        let mut detector = snapshot_detector(Tuning::default());
        let hidden = Fingerprint::of_hiding(&bitmap(200, 0, 0), &[Rect::new(0, 0, 64, 32)])
            .unwrap_or_else(|| unreachable!("a non-empty bitmap"));
        assert!(hidden.as_reference().cells.is_empty(), "nothing to compare");
        assert_eq!(detector.observe(hidden), None);
        assert!(detector.wants_snapshot(), "no snapshot is kept");
        assert_eq!(
            detector.observe(picture(200, 0, 0)),
            None,
            "this one is taken"
        );
        assert!(!detector.wants_snapshot());
        assert_eq!(detector.observe(picture(30, 0, 0)), None);
        assert_eq!(detector.observe(picture(200, 0, 0)), Some(Event::Matched));
    }

    /// A `width` by `height` picture of the page colour `page` with a
    /// `size` pixel square of `ink` whose top left is at `x, y`, and a
    /// one-pixel line of `ink` through it, as a mark on a page is drawn.
    fn marked(
        (width, height): (u32, u32),
        page: [u8; 3],
        ink: [u8; 3],
        (x, y, size): (u32, u32, u32),
    ) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for py in 0..height {
            for px in 0..width {
                let inside = (x..x + size).contains(&px) && (y..y + size).contains(&py);
                let line = py == y + size / 2 && (x.saturating_sub(4)..x + size + 4).contains(&px);
                let [r, g, b] = if inside || line { ink } else { page };
                pixels.extend_from_slice(&[r, g, b, 255]);
            }
        }
        pixels
    }

    /// The founder's rig pass of 2026-12-16: a checkmark's snapshot, a small
    /// green mark on a dark page, notified over the empty page, at the
    /// default similarity and at 100 %. The empty page scored 80.9 % against
    /// it, all of it page. What stands out must look as it did on its own.
    #[test]
    fn a_blank_page_is_not_a_mark_on_it() {
        const PAGE: [u8; 3] = [23, 30, 38];
        let check = marked((27, 28), PAGE, [63, 185, 80], (10, 10, 7));
        let reference = searched(27, 28, &check).as_reference();
        assert!(reference.stands_out());
        let blank = marked((27, 28), PAGE, PAGE, (0, 0, 0));
        for needed in [SIMILARITY_PERMILLE.0, SIMILARITY_PERMILLE_DEFAULT, 1000] {
            assert!(
                !searched(27, 28, &blank).holds(&reference, needed),
                "the empty page at {needed}"
            );
        }
        assert!(searched(27, 28, &check).holds(&reference, 1000));
        // And the empty page is never taken as a snapshot.
        let mut detector = snapshot_detector(Tuning::default());
        assert_eq!(detector.observe(searched(27, 28, &blank)), None);
        assert!(detector.wants_snapshot(), "nothing stands out");
        assert_eq!(detector.observe(searched(27, 28, &check)), None);
        assert!(!detector.wants_snapshot(), "the mark is taken");
    }

    /// The same rig pass: an area put back over its label by hand, a few
    /// pixels off, never found it, since the snapshot was the whole area and
    /// a move keeps the size. Taken from inside the area, it is found
    /// wherever the area lands within its margin.
    #[test]
    fn an_area_put_back_a_few_pixels_off_finds_its_snapshot() {
        const PAGE: [u8; 3] = [23, 30, 38];
        let screen = marked((200, 80), PAGE, [46, 160, 67], (60, 30, 20));
        let area = |left: u32, top: u32| -> Vec<u8> {
            screen
                .chunks_exact(200 * 4)
                .skip(top as usize)
                .take(37)
                .flat_map(|line| line[(left * 4) as usize..((left + 86) * 4) as usize].to_vec())
                .collect()
        };
        let reference = searched(86, 37, &area(27, 22)).as_reference();
        for (left, top) in [(27, 22), (28, 22), (27, 23), (25, 20), (33, 26)] {
            assert!(
                searched(86, 37, &area(left, top)).holds(&reference, SIMILARITY_PERMILLE_DEFAULT),
                "put back at {left}, {top}"
            );
        }
        assert!(
            !searched(86, 37, &area(100, 22)).holds(&reference, SIMILARITY_PERMILLE.0),
            "moved off the mark, it is nowhere in the area"
        );
    }

    /// The founder, 2026-12-16 (fix C): a green mark and a grey one of the
    /// same brightness are not alike, and the same green is. At a very low
    /// similarity they still are: the squares along the mark's edge are
    /// mostly page, and their colours differ by less than [`super::COLOUR_DELTA`].
    #[test]
    fn a_mark_of_another_colour_is_not_the_snapshot() {
        const PAGE: [u8; 3] = [23, 30, 38];
        let green = [46, 160, 67];
        let grey = [super::luma(46, 160, 67); 3];
        let reference =
            searched(40, 40, &marked((40, 40), PAGE, green, (14, 14, 12))).as_reference();
        assert!(
            !searched(40, 40, &marked((40, 40), PAGE, grey, (14, 14, 12)))
                .holds(&reference, SIMILARITY_PERMILLE_DEFAULT),
            "grey of the same brightness"
        );
        assert!(
            searched(40, 40, &marked((40, 40), PAGE, green, (14, 14, 12))).holds(&reference, 1000)
        );
    }

    /// The similarity is kept in its range, and only this mode notifies of a
    /// match.
    #[test]
    fn similarity_is_clamped_and_only_this_mode_notifies_of_a_match() {
        let low = Tuning {
            similarity_permille: 0,
            ..Tuning::default()
        }
        .clamped();
        assert_eq!(low.similarity_permille, SIMILARITY_PERMILLE.0);
        let high = Tuning {
            similarity_permille: u16::MAX,
            ..Tuning::default()
        }
        .clamped();
        assert_eq!(high.similarity_permille, SIMILARITY_PERMILLE.1);
        assert!(Watch::Snapshot.notifies(Event::Matched));
        assert!(!Watch::Colour.notifies(Event::Matched));
        assert!(!Watch::Snapshot.notifies(Event::Changed));
    }
}

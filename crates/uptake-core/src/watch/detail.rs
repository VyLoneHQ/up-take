//! A snapshot at full detail, and the search for it (roadmap `1.77`, the
//! founder's decision of 2026-12-17: *"Every snapshot"*).
//!
//! # Why this exists
//!
//! The snapshot used to be compared as averaged [`CELL`](super::CELL) squares.
//! A square of a thin mark (a checkmark) mixes in the page around it, so the
//! mark could not be told from its background, and comparing every pixel the
//! old way cost 2.2 s a search in a full-HD area (measured 2026-12-17,
//! `Projects/UP-TAKE/evidence/1.77-search/`).
//!
//! # How the search works
//!
//! **Every position is looked at, cheapest question first** ([`Detail::scan`];
//! 2026-12-25, after the founder's hands-on pass: ranking every position
//! through the Fourier transform before comparing any cost 4 to 10 times the
//! squares' search, and the watch rests 49 times what a search costs).
//!
//! 1. A fixed, scattered sample of the mark's pixels is compared by
//!    brightness, a row of positions at a time. A position where more of the
//!    sample misses than a match could show is given up ([`too_many`]: a
//!    position that matches is given up so once in a million million).
//! 2. What is left is compared with more of the sample, colour included, in
//!    the same way.
//! 3. What is still left is compared pixel by pixel with the rule the squares
//!    had ([`Detail::matches_at`]): a pixel misses when its brightness is more
//!    than [`CELL_DELTA`](super::CELL_DELTA) off or a channel of its colour
//!    more than [`COLOUR_DELTA`](super::COLOUR_DELTA). Only this step says that
//!    the snapshot is there.
//!
//! Steps 2 and 3 are capped ([`READ_BUDGET`], [`SCAN_BUDGET`]). A page of very
//! many near-copies of the snapshot gets there, and only then are the
//! positions ranked by the Fourier transform, whose cost depends on the
//! reading's size and not on the snapshot's:
//!
//! - *Ignore the background* off: the normalized cross-correlation in colour
//!   (the three channels' covariances summed over the product of their summed
//!   spreads; review of `#219`, finding 2), the best [`CANDIDATES`] positions,
//!   each at least [`APART`] pixels from the others, are compared, and the
//!   walk over every position goes on at the next reading.
//! - On: the mark's colours alone, and every position that could match is
//!   checked by the rule, nearest first (`Detail::found_by_rule`), wherever
//!   the mark itself fits in the reading, whether or not the rest of the
//!   snapshot would.
//!
//! With *Allow small differences* on, a snapshot not found so is searched for
//! once more in the same way with both pictures averaged ([`Averaged`]), each
//! pixel with its neighbours: a look then costs about two and a half times as
//! much. Off, nothing is averaged ([`Detail::search_with`]).
//!
//! # The limits, stated
//!
//! - A search that reaches its cap ([`READ_BUDGET`]) goes on at later
//!   readings, and the watch rests between readings in proportion to what one
//!   costs. Only a page with very many near-copies of the snapshot gets
//!   there; on one, a mark can be reported late, and one that goes and comes
//!   back while an older search is under way can be missed. How late depends
//!   on the page: with *Ignore the background* on, a fine pattern of nearly
//!   the mark's colour all over a full-HD area takes some 900 goes, each with
//!   its rest after it: hours.
//! - The comparison is pixel for pixel. The same icon drawn a fraction of a
//!   pixel further along has other pixels all along its lines, and is not
//!   found; nor is one under noise of more than the rule's tolerance, as in a
//!   compressed video. *Allow small differences* finds most compressed ones
//!   and those under noise of some 8 levels, not those drawn a fraction of a
//!   pixel off, and takes one changed letter or digit for the same more often.
//! - With *Ignore the background* on, a mark on a background of nearly its
//!   own colour (by the comparison rule the two do not differ) has nothing to
//!   be told by, and is not found. Nor is one that blends in along more of its
//!   outline than the similarity allows to be missing (half of a two-coloured
//!   bar on a page of one of its colours, at 95%; a lower similarity finds
//!   it), nor one whose outline only ever fades, no two neighbouring pixels
//!   of it differing.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use super::{CELL_DELTA, COLOUR_DELTA, luma};

/// How many of the best-correlated positions are compared first once a walk
/// over every position has reached its cap (*Ignore the background* off).
pub(super) const CANDIDATES: usize = 32;

/// How far apart two candidates must be, in pixels on each axis, so the
/// candidates are not 32 neighbours of one peak.
pub(super) const APART: i64 = 2;

/// What one search of a reading found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Search<At = usize> {
    Found,
    Absent,
    /// The search stopped at its cap ([`READ_BUDGET`]) after checking this
    /// many positions; the same reading searched again goes on from there.
    Unfinished(At),
}

/// How far the search of one reading got: the positions checked pixel by
/// pixel, and those checked in the averaged pictures (*Allow small
/// differences*, [`Detail::search_with`]); `None` for one that is finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Progress {
    exact: Option<usize>,
    average: Option<usize>,
}

impl Progress {
    pub(crate) const START: Self = Self {
        exact: Some(0),
        average: Some(0),
    };

    /// So far pixel by pixel, with nothing left to look at in the averages.
    #[cfg(test)]
    pub(crate) const fn exact(checked: usize) -> Self {
        Self {
            exact: Some(checked),
            average: None,
        }
    }
}

/// With *Ignore the background*, how many of the nearest positions are
/// sorted and checked first, each batch after twice the one before
/// ([`Detail::found_by_rule`]).
const BATCH: usize = 4096;

/// With *Ignore the background*, the most pixels one search reads while it
/// checks positions by the rule: a page of very many near-copies of the mark
/// is given up at that, and searched on at the next reading
/// ([`Detail::found_by_rule`]; the founder's decision of 2026-12-17, *"a fixed cap on positions checked so it never hangs"*). It is
/// looked at after each position, so a search may read past it by the one
/// position it was at, and the place the snapshot was taken is checked
/// before it counts: a few pixels each where the mark is not, at most three
/// reads or so for every pixel of the snapshot where it is.
const READ_BUDGET: u64 = 20_000_000;

/// With *Ignore the background*, the most pixels the walk over every position
/// ([`Detail::scan`]) reads before the positions are ranked instead and
/// checked nearest first ([`Detail::found_by_rule`]): less than a ranking
/// costs, so a page of look-alikes is not paid for twice.
const SCAN_BUDGET: u64 = 4_000_000;

/// How many of the mark's scattered pixels every position is compared with, a
/// row of positions at a time, before any is looked at on its own.
const FIRST: usize = 24;

/// How many scattered pixels a position is compared with at most before the
/// whole comparison ([`Detail::sampled`]). Enough to tell 7 % of misses from
/// the 5 % a match at 95 % may have: beside a large mark's own place lie
/// hundreds where few of its pixels miss, and each compared whole made a
/// find in a full-HD area cost 300 ms.
const SAMPLE: usize = 8192;

/// With *Ignore the background*, after how many positions looked at on their
/// own the reading's contrast is summed ([`Contrast`]), to give up a flat
/// stretch of the mark's colour without reading it.
const FLAT_AFTER: u32 = 256;

/// How many pixels a cut-out picture's soft edge may take to fade out, for
/// what lies beyond it to be found ([`Detail::beyond`]). A smooth icon's takes
/// one or two; three leaves one to spare.
const SOFT_EDGE: i64 = 3;

#[cfg(test)]
thread_local! {
    /// A smaller cap than [`READ_BUDGET`] for this thread's searches, so a
    /// test can stop one at its cap without twenty million reads.
    pub(super) static TEST_BUDGET: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
    /// How often this thread ranked a reading's positions
    /// ([`Detail::scores`]), most of what a search costs.
    static TEST_RANKINGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How many pictures this thread averaged ([`Averaged::of`]).
    pub(super) static TEST_AVERAGES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A snapshot's pixels at full size, and which of them make up its mark.
#[derive(Debug)]
pub(super) struct Detail {
    pub(super) width: u32,
    pub(super) height: u32,
    /// Brightness of every pixel, row-major.
    pub(super) luma: Vec<u8>,
    /// Colour of every pixel, row-major.
    pub(super) colour: Vec<[u8; 3]>,
    /// Pixels that stand out from the snapshot's background: the level most
    /// pixels of its largest group of near colours have, and their average
    /// colour. They must match on their own, so a blank page is never taken
    /// for a mark on one.
    pub(super) mark: Vec<bool>,
    /// Pixels the search may compare: every pixel no window of UP-TAKE's hid
    /// when the snapshot was taken. With *Ignore the background* on, only
    /// those of [`Self::mark`] are compared.
    pub(super) mask: Vec<bool>,
    /// The known pixels listed once, in the order a check takes them.
    order: Order,
    /// The rectangle the mark's known pixels span: left, top, width, height,
    /// all nought with no mark. With *Ignore the background* it is all that
    /// has to lie inside a reading.
    mark_box: (u32, u32, u32, u32),
    /// How opaque each pixel is, for a picture with transparent pixels
    /// ([`Self::cut_out`]); `None` for any other.
    alpha: Option<Vec<u8>>,
    /// The snapshot's transforms for a reading of a given size, kept from the
    /// last search: an area that keeps its size transforms the snapshot once.
    spectra: Mutex<Option<Arc<Spectra>>>,
    /// The snapshot's colours with the largest part of its mark gone
    /// ([`Self::holds_without_its_largest_part`]), made when first asked for.
    without_part: OnceLock<Vec<[u8; 3]>>,
    /// This snapshot averaged ([`Averaged`]), as *Allow small differences*
    /// compares it; made when first asked for.
    average: OnceLock<Arc<Detail>>,
}

/// A snapshot's known pixels by index ([`Detail::listed`]): the mark's
/// first, so a position where the mark is not is given up at once; the rest;
/// the edge, each pixel with the mark pixel beside it; the mark's own inner
/// edges, neighbours in it that differed when taken; and the places just
/// outside the snapshot, left and top counted from its own, and those a
/// cut-out picture leaves transparent, each with the mark pixel beside it.
#[derive(Debug, Clone, Default)]
struct Order {
    marks: Vec<u32>,
    rest: Vec<u32>,
    edge: Vec<(u32, u32)>,
    inner: Vec<(u32, u32)>,
    beyond: Vec<((i64, i64), u32)>,
    /// At most [`SAMPLE`] of [`Self::marks`], and of the marks and the rest
    /// together, scattered ([`scattered`]).
    marks_sample: Vec<u32>,
    all_sample: Vec<u32>,
}

/// At most [`SAMPLE`] of `places`, in an order that has nothing to do with
/// where they lie, the same for the same places: what a page does to one
/// part of the snapshot then says nothing about which of them it hits.
fn scattered(places: &[u32]) -> Vec<u32> {
    let mut left = places.to_vec();
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let wanted = SAMPLE.min(left.len());
    for at in 0..wanted {
        // A step of xorshift, then one place from those left.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let from = at + (state % (left.len() - at) as u64) as usize;
        left.swap(at, from);
    }
    left.truncate(wanted);
    left
}

/// How many misses among `sampled` scattered pixels show that more than
/// `lost_permille` of all of them miss: a place where no more do has that
/// many in fewer than one of a million million samples (Chernoff's bound).
/// More than `sampled` when no count shows it.
fn too_many(sampled: usize, lost_permille: u64) -> usize {
    let lost = lost_permille.min(1000) as f64 / 1000.0;
    let n = sampled as f64;
    let least = 1e12_f64.ln();
    (1..=sampled)
        .find(|&missed| {
            let share = missed as f64 / n;
            if share <= lost {
                return false;
            }
            let part = |a: f64, b: f64| if a > 0.0 { a * (a / b).ln() } else { 0.0 };
            n * (part(share, lost) + part(1.0 - share, 1.0 - lost)) >= least
        })
        .unwrap_or(sampled + 1)
}

/// The counts at which a position is looked at while it is compared with a
/// sample, each with the misses that give it up ([`too_many`]).
fn stops(sample: usize, lost_permille: u64) -> Vec<(usize, usize)> {
    [8, 12, 16, FIRST, 32, 48, 64, 96, 128, 192, 256, 384, 512]
        .into_iter()
        .chain([768, 1024, 1536, 2048, 3072, 4096, 6144])
        .filter(|&count| count < sample)
        .chain([sample])
        .map(|count| (count, too_many(count, lost_permille)))
        .collect()
}

/// How far apart two pixels of the mark may lie and still be of one part of
/// it ([`Detail::largest_part`]): the letters of a word are, two words of
/// ordinary text are not.
const TOGETHER: i64 = 2;

/// A snapshot's own picture with other colours.
struct Own<'a> {
    detail: &'a Detail,
    colour: &'a [[u8; 3]],
    /// Whether the pixels a cut-out picture leaves clear can be read.
    clear_shows: bool,
}

impl Picture for Own<'_> {
    fn size(&self) -> (u32, u32) {
        (self.detail.width, self.detail.height)
    }

    fn luma_at(&self, x: u32, y: u32) -> u8 {
        luma_of(self.colour_of(x, y))
    }

    fn colour_of(&self, x: u32, y: u32) -> [u8; 3] {
        self.colour[(y * self.detail.width + x) as usize]
    }

    fn hidden_at(&self, x: u32, y: u32) -> bool {
        let known = self.detail.mask[(y * self.detail.width + x) as usize];
        let clear_shows = self.clear_shows && self.detail.alpha.is_some();
        !known && !clear_shows
    }

    fn colours(&self) -> &[[u8; 3]] {
        self.colour
    }
}

/// A picture with every pixel the average of itself and its neighbours, at
/// most nine, those that are hidden left out: what *Allow small differences*
/// compares besides the picture itself (roadmap `1.77`). Compression and
/// noise make single pixels differ and hardly move an average.
struct Averaged {
    size: (u32, u32),
    luma: Vec<u8>,
    colour: Vec<[u8; 3]>,
    hidden: Option<Vec<bool>>,
}

impl Averaged {
    fn of(picture: &impl Picture) -> Self {
        #[cfg(test)]
        TEST_AVERAGES.with(|made| made.set(made.get() + 1));
        let size = picture.size();
        let (w, h) = (size.0 as usize, size.1 as usize);
        let from = picture.colours();
        let mut colour = vec![[0_u8; 3]; w * h];
        // The sums of three beside each other, of the last three rows: a
        // running sum down the picture then costs one row each.
        let mut rows: [Vec<u16>; 3] = std::array::from_fn(|_| vec![0; w * 3]);
        for y in 0..=h {
            if y < h {
                sum_across(from[y * w..(y + 1) * w].as_flattened(), &mut rows[y % 3]);
            } else {
                rows[y % 3].fill(0);
            }
            if y == 0 {
                continue;
            }
            // The row before is complete. Its first has no row above it.
            let to = colour[(y - 1) * w..y * w].as_flattened_mut();
            let down = 1 + usize::from(y > 1) + usize::from(y < h);
            let [a, b, c] = &rows;
            for (((to, a), b), c) in to.iter_mut().zip(a).zip(b).zip(c) {
                *to = share(a + b + c, down * 3);
            }
            // The first and the last of a row have a neighbour less.
            for x in [0, w - 1] {
                let across = 1 + usize::from(x > 0) + usize::from(x + 1 < w);
                for at in x * 3..x * 3 + 3 {
                    to[at] = share(a[at] + b[at] + c[at], down * across);
                }
            }
        }
        let hidden = picture.hides_any().then(|| {
            (0..size.1)
                .flat_map(|y| (0..size.0).map(move |x| (x, y)))
                .map(|(x, y)| picture.hidden_at(x, y))
                .collect::<Vec<_>>()
        });
        if let Some(hidden) = &hidden {
            leave_out(hidden, from, &mut colour, w);
        }
        Self {
            size,
            luma: colour.iter().map(|&colour| luma_of(colour)).collect(),
            colour,
            hidden,
        }
    }
}

/// `sum` shared out over `count`, at most nine values of a byte, rounded
/// down: by a multiplication, which many are done of at a time.
fn share(sum: u16, count: usize) -> u8 {
    const BY: [u32; 10] = [
        0, 65536, 32768, 21846, 16384, 13108, 10923, 9363, 8192, 7282,
    ];
    ((u32::from(sum) * BY[count]) >> 16) as u8
}

/// The sum of each value of a row of colours with the same channel of the
/// pixels left and right of it.
fn sum_across(from: &[u8], to: &mut [u16]) {
    for (to, &here) in to.iter_mut().zip(from) {
        *to = u16::from(here);
    }
    for (to, &right) in to.iter_mut().zip(from.iter().skip(3)) {
        *to += u16::from(right);
    }
    for (to, &left) in to.iter_mut().skip(3).zip(from) {
        *to += u16::from(left);
    }
}

/// Averages anew the pixels of `colour`, `w` in a row, with a hidden one
/// beside them, leaving those out.
fn leave_out(hidden: &[bool], from: &[[u8; 3]], colour: &mut [[u8; 3]], w: usize) {
    let h = hidden.len() / w.max(1);
    let round = |x: usize, y: usize| {
        (y.saturating_sub(1)..(y + 2).min(h))
            .flat_map(move |b| (x.saturating_sub(1)..(x + 2).min(w)).map(move |a| b * w + a))
    };
    for y in 0..h {
        for x in 0..w {
            if hidden[y * w + x] || !round(x, y).any(|at| hidden[at]) {
                continue;
            }
            let (mut sum, mut count) = ([0_u16; 3], 0);
            for at in round(x, y).filter(|&at| !hidden[at]) {
                for (sum, channel) in sum.iter_mut().zip(from[at]) {
                    *sum += u16::from(channel);
                }
                count += 1;
            }
            colour[y * w + x] = sum.map(|sum| share(sum, count));
        }
    }
}

impl Picture for Averaged {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn luma_at(&self, x: u32, y: u32) -> u8 {
        self.luma[(y * self.size.0 + x) as usize]
    }

    fn colour_of(&self, x: u32, y: u32) -> [u8; 3] {
        self.colour[(y * self.size.0 + x) as usize]
    }

    fn hidden_at(&self, x: u32, y: u32) -> bool {
        self.hidden
            .as_ref()
            .is_some_and(|hidden| hidden[(y * self.size.0 + x) as usize])
    }

    fn colours(&self) -> &[[u8; 3]] {
        &self.colour
    }

    fn hides_any(&self) -> bool {
        self.hidden.is_some()
    }
}

/// Two neighbouring places, from the snapshot's top left.
type Pair = ((i64, i64), (i64, i64));

impl Clone for Detail {
    fn clone(&self) -> Self {
        Self {
            width: self.width,
            height: self.height,
            luma: self.luma.clone(),
            colour: self.colour.clone(),
            mark: self.mark.clone(),
            mask: self.mask.clone(),
            order: self.order.clone(),
            mark_box: self.mark_box,
            alpha: self.alpha.clone(),
            spectra: Mutex::new(None),
            without_part: OnceLock::new(),
            average: OnceLock::new(),
        }
    }
}

impl PartialEq for Detail {
    fn eq(&self, other: &Self) -> bool {
        // The transforms are a cache of the rest and do not count.
        (self.width, self.height) == (other.width, other.height)
            && self.luma == other.luma
            && self.colour == other.colour
            && self.mark == other.mark
            && self.mask == other.mask
            && self.alpha == other.alpha
    }
}

impl Eq for Detail {}

/// Those of `stops` at `count` pixels or fewer.
fn up_to(stops: &[(usize, usize)], count: usize) -> &[(usize, usize)] {
    &stops[..stops.partition_point(|&(at, _)| at <= count)]
}

/// The snapshot's transforms for one reading size, and its sums.
///
/// The correlation is in colour (review of `#219`, finding 2: a red mark on
/// a green page of the same brightness has no brightness to rank by). Each
/// channel is correlated over the whole snapshot; pixels a window of
/// UP-TAKE's hid when it was taken are filled with the snapshot's
/// background colour for the ranking only, since the comparison after it
/// leaves them out exactly.
#[derive(Debug)]
struct Spectra {
    size: (usize, usize),
    /// Transform of the red channel plus `i` times the green, and of the
    /// blue, each laid at the top left of a reading-sized plane.
    red_green: Vec<Complex<f32>>,
    blue: Vec<Complex<f32>>,
    /// The snapshot's pixel count, and per channel the sum of its values and
    /// the spread (sum of squares less the squared sum over the count).
    count: f32,
    sum: [f32; 3],
    spread: f32,
    /// With *Ignore the background*: the transform of the mark's shape (one
    /// where the mark is, nought elsewhere), the planes above then holding
    /// the mark's colours alone, and `spread` the sum of their squares.
    mark_shape: Option<Vec<Complex<f32>>>,
    /// With *Ignore the background*: per channel the sum of the template's
    /// values (−2 times the mark's colours), to give back what centring the
    /// reading took away.
    mark_weight_sums: [f64; 3],
}

/// What a reading must offer the search: its size, each pixel's brightness
/// and colour, and whether one of UP-TAKE's own windows hides it.
pub(super) trait Picture {
    fn size(&self) -> (u32, u32);
    fn luma_at(&self, x: u32, y: u32) -> u8;
    fn colour_of(&self, x: u32, y: u32) -> [u8; 3];
    fn hidden_at(&self, x: u32, y: u32) -> bool;
    /// Every pixel's colour, row-major.
    fn colours(&self) -> &[[u8; 3]];
    /// Whether [`Self::hidden_at`] can be true anywhere.
    fn hides_any(&self) -> bool {
        true
    }
}

impl Detail {
    /// The region `left, top, width, height` of `picture` at full detail.
    /// Pixels under one of UP-TAKE's own windows are left out of the mask.
    pub(super) fn of(
        picture: &impl Picture,
        (left, top): (u32, u32),
        (width, height): (u32, u32),
    ) -> Self {
        let n = (width * height) as usize;
        let (mut luma, mut colour, mut known) = (
            Vec::with_capacity(n),
            Vec::with_capacity(n),
            Vec::with_capacity(n),
        );
        for y in top..top + height {
            for x in left..left + width {
                luma.push(picture.luma_at(x, y));
                colour.push(picture.colour_of(x, y));
                known.push(!picture.hidden_at(x, y));
            }
        }
        let mark = marks(&luma, &colour, &known);
        let mut detail = Self {
            width,
            height,
            luma,
            colour,
            mark,
            mask: known,
            order: Order::default(),
            mark_box: (0, 0, 0, 0),
            alpha: None,
            spectra: Mutex::new(None),
            without_part: OnceLock::new(),
            average: OnceLock::new(),
        };
        detail.order = detail.listed();
        detail.mark_box = detail.mark_extents();
        detail
    }

    /// This picture with only its wholly opaque pixels in it, `alpha` saying
    /// how opaque each is: they are its mark, and the others its background,
    /// whatever colours the file gives them (roadmap `1.77`, the founder's decision of 2026-12-17: *"The
    /// background is the transparent pixels of a picked PNG"*). What lies
    /// round such a mark on the screen is never known, so it is always
    /// searched for as with *Ignore the background* on.
    pub(super) fn cut_out(mut self, alpha: Vec<u8>) -> Self {
        self.mask = alpha.iter().map(|&alpha| alpha == u8::MAX).collect();
        self.mark.clone_from(&self.mask);
        self.alpha = Some(alpha);
        self.order = self.listed();
        self.mark_box = self.mark_extents();
        self.spectra = Mutex::new(None);
        self.without_part = OnceLock::new();
        self.average = OnceLock::new();
        self
    }

    /// Whether the snapshot would still count as there with the largest part
    /// of its mark gone from the screen and nothing else changed: the area
    /// then never sees that part go, and does not tell of its return. Asked of
    /// the comparison rule itself ([`Self::matches_at`]) on the snapshot's own
    /// picture, so it follows the similarity, *Ignore the background* and
    /// whatever else the area was drawn around.
    pub(super) fn holds_without_its_largest_part(
        &self,
        needed_permille: u16,
        only_mark: bool,
        small_differences: bool,
    ) -> bool {
        let without = Own {
            detail: self,
            colour: self.without_part.get_or_init(|| {
                let mut colour = self.colour.clone();
                let page = self.background_colour();
                for at in self.largest_part() {
                    let at = at as usize;
                    colour[at] = if self.alpha.is_some() {
                        // What is behind a cut-out picture is not known, only
                        // that it is not the mark.
                        self.colour[at].map(|channel| channel ^ 0x80)
                    } else {
                        page
                    };
                }
                colour
            }),
            // A cut-out picture's clear pixels are compared nowhere, but its
            // edge is judged by them.
            clear_shows: true,
        };
        let only_mark = only_mark || self.alpha.is_some();
        self.matches_at(&without, 0, 0, needed_permille, only_mark)
            || small_differences
                && self.average().matches_at(
                    &Averaged::of(&without),
                    0,
                    0,
                    needed_permille,
                    only_mark,
                )
    }

    /// See [`Self::average`]. Only what is known of it is averaged: the
    /// opaque pixels of a cut-out picture, and none a window hid.
    fn average(&self) -> &Self {
        self.average.get_or_init(|| {
            let averaged = Averaged::of(&Own {
                detail: self,
                colour: &self.colour,
                clear_shows: false,
            });
            let average = Self::of(&averaged, (0, 0), (self.width, self.height));
            Arc::new(match &self.alpha {
                Some(alpha) => average.cut_out(alpha.clone()),
                None => average,
            })
        })
    }

    /// The most of the mark's pixels that lie together, no more than
    /// [`TOGETHER`] pixels from one to the next: an icon, a word, a button.
    fn largest_part(&self) -> Vec<u32> {
        let (w, h) = (i64::from(self.width), i64::from(self.height));
        let mut left: Vec<bool> = vec![false; self.mark.len()];
        for &at in &self.order.marks {
            left[at as usize] = true;
        }
        let mut largest = Vec::new();
        for &start in &self.order.marks {
            if !std::mem::take(&mut left[start as usize]) {
                continue;
            }
            let mut part = vec![start];
            let mut next = 0;
            while let Some(&at) = part.get(next) {
                next += 1;
                let (x, y) = (i64::from(at) % w, i64::from(at) / w);
                for ny in (y - TOGETHER).max(0)..=(y + TOGETHER).min(h - 1) {
                    for nx in (x - TOGETHER).max(0)..=(x + TOGETHER).min(w - 1) {
                        let near = (ny * w + nx) as usize;
                        if std::mem::take(&mut left[near]) {
                            part.push(near as u32);
                        }
                    }
                }
            }
            if part.len() > largest.len() {
                largest = part;
            }
        }
        largest
    }

    /// See [`Self::mark_box`].
    fn mark_extents(&self) -> (u32, u32, u32, u32) {
        let places = || {
            self.order
                .marks
                .iter()
                .map(|&at| (at % self.width, at / self.width))
        };
        let (Some(left), Some(right), Some(top), Some(bottom)) = (
            places().map(|(x, _)| x).min(),
            places().map(|(x, _)| x).max(),
            places().map(|(_, y)| y).min(),
            places().map(|(_, y)| y).max(),
        ) else {
            return (0, 0, 0, 0);
        };
        (left, top, right - left + 1, bottom - top + 1)
    }

    /// The part of the snapshot that must lie inside a reading, as
    /// [`Self::mark_box`]: the mark with *Ignore the background* on, else all
    /// of it.
    const fn needed_part(&self, only_mark: bool) -> (u32, u32, u32, u32) {
        if only_mark {
            self.mark_box
        } else {
            (0, 0, self.width, self.height)
        }
    }

    /// The mark's known pixels, the rest of the known pixels, the edge
    /// ([`Self::edge_neighbour`]) and the mark's inner edges, each by index.
    fn listed(&self) -> Order {
        let mut order = Order::default();
        for (at, (&known, &mark)) in self.mask.iter().zip(&self.mark).enumerate() {
            match (known, mark) {
                (true, true) => order.marks.push(at as u32),
                (true, false) => order.rest.push(at as u32),
                _ => {}
            }
        }
        let w = self.width as usize;
        for at in 0..self.mask.len() {
            if let Some(near) = self.edge_neighbour(at % w, at / w) {
                order.edge.push((at as u32, near as u32));
            }
            if !self.mask[at] || !self.mark[at] {
                continue;
            }
            let (x, y) = ((at % w) as i64, (at / w) as i64);
            for (dx, dy) in [(0, -1), (-1, 0), (1, 0), (0, 1)] {
                if let Some(out) = self.beyond((x, y), (dx, dy)) {
                    order.beyond.push((out, at as u32));
                }
            }
            let right = (at % w + 1 < w).then_some(at + 1);
            for next in [right, Some(at + w)].into_iter().flatten() {
                if next < self.mask.len() && self.mark[next] && self.differed(at, next) {
                    order.inner.push((at as u32, next as u32));
                }
            }
        }
        order.marks_sample = scattered(&order.marks);
        order.all_sample = scattered(&[&order.marks[..], &order.rest[..]].concat());
        order
    }

    /// The place beyond the picture's own content next to its pixel at
    /// `x, y`, the way `dx, dy` points: just outside its border, or, in a
    /// cut-out picture, where it is clearest. A soft edge fades out over a
    /// pixel or two, and on the screen the first of them looks much like the
    /// mark: judged by that one, a smooth icon stood out nowhere and was
    /// never found (review of `#225`, round 2, finding 2). So the clearest of
    /// the next [`SOFT_EDGE`] pixels counts, up to the first wholly clear one
    /// or the next opaque one.
    fn beyond(&self, (x, y): (i64, i64), (dx, dy): (i64, i64)) -> Option<(i64, i64)> {
        let mut clearest: Option<(u8, (i64, i64))> = None;
        for step in 1..=SOFT_EDGE {
            let (nx, ny) = (x + dx * step, y + dy * step);
            let outside =
                nx < 0 || ny < 0 || nx >= i64::from(self.width) || ny >= i64::from(self.height);
            // What is outside the picture is wholly clear.
            let alpha = if outside {
                0
            } else {
                self.alpha.as_ref()?[(ny * i64::from(self.width) + nx) as usize]
            };
            if alpha == u8::MAX {
                break;
            }
            if clearest.is_none_or(|(least, _)| alpha < least) {
                clearest = Some((alpha, (nx, ny)));
            }
            if alpha == 0 {
                break;
            }
        }
        clearest.map(|(_, place)| place)
    }

    /// Whether the snapshot is at `x, y` in `picture` by the comparison rule
    /// (module docs, step 2): the share of its compared pixels that look as
    /// they did, and the share of its mark's, both reach `needed_permille`.
    /// Pixels the reading hides are left out of both.
    ///
    /// With `only_mark` (*Ignore the background*) only the mark's pixels are
    /// compared, so the share of the whole is the share of the mark; and the
    /// mark must still stand out from what is round it ([`Self::edge_holds`]),
    /// or a page the mark's own colour would match.
    pub(super) fn matches_at(
        &self,
        picture: &impl Picture,
        x: u32,
        y: u32,
        needed_permille: u16,
        only_mark: bool,
    ) -> bool {
        let at = (i64::from(x), i64::from(y));
        self.check(picture, at, needed_permille, only_mark, &mut 0)
    }

    /// [`Self::matches_at`], adding the pixels it read to `reads`. With
    /// `only_mark` the snapshot's top left may lie outside the reading, as
    /// long as the mark lies inside it.
    fn check(
        &self,
        picture: &impl Picture,
        (x, y): (i64, i64),
        needed_permille: u16,
        only_mark: bool,
        reads: &mut u64,
    ) -> bool {
        let (pw, ph) = picture.size();
        let (left, top, width, height) = self.needed_part(only_mark);
        let (from_x, from_y) = (x + i64::from(left), y + i64::from(top));
        if from_x < 0
            || from_y < 0
            || from_x + i64::from(width) > i64::from(pw)
            || from_y + i64::from(height) > i64::from(ph)
        {
            return false;
        }
        let needed = u64::from(needed_permille.min(1000));
        if only_mark && !self.edge_holds(picture, (x, y), needed, reads) {
            return false;
        }
        // The mark first: a position where it is not is given up within a
        // few of its pixels, whatever the rest of the snapshot holds.
        let rest: &[u32] = if only_mark { &[] } else { &self.order.rest };
        let lost = 1000 - needed;
        let allowed = (self.order.marks.len() + rest.len()) as u64 * lost;
        let marks_allowed = self.order.marks.len() as u64 * lost;
        let w = self.width;
        let (mut known, mut missed, mut marked, mut marks_missed) = (0_u64, 0_u64, 0_u64, 0_u64);
        for (is_mark, &at) in self
            .order
            .marks
            .iter()
            .map(|at| (true, at))
            .chain(rest.iter().map(|at| (false, at)))
        {
            // Inside the reading: every pixel compared is in the part
            // checked above.
            let (px, py) = (
                (x + i64::from(at % w)) as u32,
                (y + i64::from(at / w)) as u32,
            );
            *reads += 1;
            if picture.hidden_at(px, py) {
                continue;
            }
            let at = at as usize;
            known += 1;
            marked += u64::from(is_mark);
            if differs(picture, px, py, self.luma[at], self.colour[at]) {
                missed += 1;
                marks_missed += u64::from(is_mark);
                // No later pixel can undo this many misses.
                if missed * 1000 > allowed || marks_missed * 1000 > marks_allowed {
                    return false;
                }
            }
        }
        marked > 0
            && (marked - marks_missed) * 1000 >= marked * needed
            && (known - missed) * 1000 >= known * needed
    }

    /// Whether the mark, placed at `x, y`, still stands out from what is
    /// round it in the reading: of the snapshot's pixels next to the mark
    /// that differed from their mark neighbour when it was taken, the share
    /// that differ from that neighbour **in the reading** reaches `needed`
    /// (permille). The two pixels are both read now, so a flat page, of any
    /// colour, has no edge (review of `#220`, round 2, finding 1: compared
    /// with the mark's stored colour, a grey page passed beside a mark's
    /// black outline). What they differ by does not matter, so the
    /// background may be any other. A mark with no such edge has nothing to
    /// stand out by and holds nowhere. A pixel beside the mark that lies
    /// outside the reading is left out, like a hidden one: a mark at the
    /// area's very edge is judged by the sides that show (review of `#220`,
    /// round 7, finding 3). Where none shows, the mark filling the reading,
    /// it is judged by its own inner edges in the same way (round 8, finding
    /// 2). A mark of one flat colour has none: where the snapshot's border
    /// cut it off, it is judged by what now lies beyond that border, which
    /// the snapshot does not know but which must differ from the mark (round
    /// 10, finding 1). With nothing of that to be seen either, a page of the
    /// mark's colour cannot be told from it, and it holds nowhere.
    fn edge_holds(
        &self,
        picture: &impl Picture,
        at: (i64, i64),
        needed: u64,
        reads: &mut u64,
    ) -> bool {
        let w = self.width;
        let place = |at: u32| (i64::from(at % w), i64::from(at / w));
        let inside = |&(a, b): &(u32, u32)| (place(a), place(b));
        let order = &self.order;
        let mut hold = |pairs: &mut dyn ExactSizeIterator<Item = Pair>| {
            Self::pairs_hold(picture, at, pairs, needed, reads)
        };
        hold(&mut order.edge.iter().map(inside))
            .or_else(|| hold(&mut order.inner.iter().map(inside)))
            .or_else(|| hold(&mut order.beyond.iter().map(|&(out, near)| (out, place(near)))))
            .unwrap_or(false)
    }

    /// Whether, of `pairs` of places counted from the snapshot's top left,
    /// with that at `x, y`, the share that differ from each other in the reading reaches `needed`;
    /// `None` when no pair can be seen.
    fn pairs_hold(
        picture: &impl Picture,
        (x, y): (i64, i64),
        pairs: &mut dyn ExactSizeIterator<Item = Pair>,
        needed: u64,
        reads: &mut u64,
    ) -> Option<bool> {
        let (pw, ph) = picture.size();
        let place = |(px, py): (i64, i64)| -> Option<(u32, u32)> {
            let px = u32::try_from(x + px).ok()?;
            let py = u32::try_from(y + py).ok()?;
            (px < pw && py < ph).then_some((px, py))
        };
        let allowed = pairs.len() as u64 * (1000 - needed);
        let (mut edge, mut kept) = (0_u64, 0_u64);
        for (at, near) in pairs {
            *reads += 2;
            let (Some((px, py)), Some((qx, qy))) = (place(at), place(near)) else {
                continue;
            };
            if picture.hidden_at(px, py) || picture.hidden_at(qx, qy) {
                continue;
            }
            edge += 1;
            if differs(
                picture,
                px,
                py,
                picture.luma_at(qx, qy),
                picture.colour_of(qx, qy),
            ) {
                kept += 1;
            } else if (edge - kept) * 1000 > allowed {
                // No later pair can make up for this many lost.
                return Some(false);
            }
        }
        (edge > 0).then_some(kept * 1000 >= edge * needed)
    }

    /// Whether the snapshot's pixels `a` and `b` differ from each other by
    /// the comparison rule.
    fn differed(&self, a: usize, b: usize) -> bool {
        self.luma[a].abs_diff(self.luma[b]) > CELL_DELTA
            || self.colour[a]
                .iter()
                .zip(self.colour[b])
                .any(|(&a, b)| a.abs_diff(b) > COLOUR_DELTA)
    }

    /// For a pixel of the snapshot's edge, a known pixel that is not the mark
    /// beside one of the mark's that it differed from when taken: that mark
    /// pixel's index. `None` for every other pixel.
    fn edge_neighbour(&self, tx: usize, ty: usize) -> Option<usize> {
        let (w, h) = (self.width as usize, self.height as usize);
        let at = ty * w + tx;
        if !self.mask[at] || self.mark[at] {
            return None;
        }
        [(0, -1), (-1, 0), (1, 0), (0, 1)]
            .into_iter()
            .filter_map(|(dx, dy): (isize, isize)| {
                let (nx, ny) = (tx.checked_add_signed(dx)?, ty.checked_add_signed(dy)?);
                (nx < w && ny < h).then_some(ny * w + nx)
            })
            .find(|&near| self.mark[near] && self.differed(at, near))
    }

    /// Whether the snapshot is anywhere in `picture`: at `first` (where it was
    /// taken), else at one of the best-correlated positions (module docs).
    #[cfg(test)]
    pub(super) fn found_in(
        &self,
        picture: &impl Picture,
        first: (u32, u32),
        needed_permille: u16,
        only_mark: bool,
    ) -> bool {
        self.search(picture, first, needed_permille, only_mark, 0) == Search::Found
    }

    /// What ranking the positions and checking them nearest first answers,
    /// without the walk over every position before it (*Ignore the
    /// background* on): also places where the snapshot's top left lies
    /// outside the reading.
    #[cfg(test)]
    fn found_in_by_rank(&self, picture: &impl Picture, needed_permille: u16) -> bool {
        self.found_by_rule(picture, needed_permille, 0, u64::MAX) == Search::Found
    }

    /// [`Self::search`], and with `small_differences` (*Allow small
    /// differences*, roadmap `1.77`) also the same search with both pictures
    /// averaged ([`Averaged`]): the snapshot is there if either finds it.
    /// Each has its own cap and goes on from where it stopped. Without it,
    /// [`Self::search`] and nothing else.
    pub(super) fn search_with(
        &self,
        picture: &impl Picture,
        first: (u32, u32),
        needed_permille: u16,
        (only_mark, small_differences): (bool, bool),
        from: Progress,
    ) -> Search<Progress> {
        let exact = from.exact.map_or(Search::Absent, |from| {
            self.search(picture, first, needed_permille, only_mark, from)
        });
        let average = match from.average {
            Some(from) if small_differences && exact != Search::Found => self.average().search(
                &Averaged::of(picture),
                first,
                needed_permille,
                only_mark,
                from,
            ),
            _ => Search::Absent,
        };
        let stopped = |search| match search {
            Search::Unfinished(at) => Some(at),
            _ => None,
        };
        match (exact, average) {
            (Search::Found, _) | (_, Search::Found) => Search::Found,
            (Search::Absent, Search::Absent) => Search::Absent,
            _ => Search::Unfinished(Progress {
                exact: stopped(exact),
                average: stopped(average),
            }),
        }
    }

    /// [`Self::found_in`], told how far an unfinished search of the same
    /// reading got (`from`, see [`Self::found_by_rule`]), and saying when it
    /// did not finish.
    pub(super) fn search(
        &self,
        picture: &impl Picture,
        first: (u32, u32),
        needed_permille: u16,
        only_mark: bool,
        from: usize,
    ) -> Search {
        let only_mark = only_mark || self.alpha.is_some();
        #[cfg(test)]
        let budget = TEST_BUDGET
            .with(std::cell::Cell::get)
            .unwrap_or(READ_BUDGET);
        #[cfg(not(test))]
        let budget = READ_BUDGET;
        self.search_capped(picture, first, needed_permille, only_mark, from, budget)
    }

    /// [`Self::search`] with the cap on pixel reads given.
    fn search_capped(
        &self,
        picture: &impl Picture,
        first: (u32, u32),
        needed_permille: u16,
        only_mark: bool,
        from: usize,
        budget: u64,
    ) -> Search {
        let (pw, ph) = picture.size();
        let (_, _, width, height) = self.needed_part(only_mark);
        if width > pw || height > ph || self.order.marks.is_empty() {
            return Search::Absent;
        }
        // A search that goes on has checked it already.
        if from == 0 && self.matches_at(picture, first.0, first.1, needed_permille, only_mark) {
            return Search::Found;
        }
        if only_mark {
            // One that goes on was ranked already.
            if from == 0 {
                let scanned = self.scan(picture, needed_permille, true, 0, budget.min(SCAN_BUDGET));
                if !matches!(scanned, Search::Unfinished(_)) {
                    return scanned;
                }
            }
            return self.found_by_rule(picture, needed_permille, from, budget);
        }
        let scanned = self.scan(picture, needed_permille, false, from, budget);
        // Past the cap: the likeliest places at once, the others in turn at
        // the next readings.
        if from == 0
            && matches!(scanned, Search::Unfinished(_))
            && self
                .candidates(picture)
                .into_iter()
                .any(|(x, y)| self.matches_at(picture, x, y, needed_permille, false))
        {
            return Search::Found;
        }
        scanned
    }

    /// Whether the snapshot is anywhere in `picture`, looking at every
    /// position in turn from position `from` on (module docs). The answer is
    /// the comparison rule's; [`Search::Unfinished`] with the position to go
    /// on from once `budget` pixels were read.
    fn scan(
        &self,
        picture: &impl Picture,
        needed_permille: u16,
        only_mark: bool,
        from: usize,
        budget: u64,
    ) -> Search {
        let (pw, ph) = picture.size();
        let (w, h) = (pw as usize, ph as usize);
        let (left, top, width, height) = self.needed_part(only_mark);
        let lost = 1000 - u64::from(needed_permille.min(1000));
        let mark_stops = stops(self.order.marks_sample.len(), lost);
        let all_stops = stops(self.order.all_sample.len(), lost);
        let first = &self.order.marks_sample[..FIRST.min(self.order.marks_sample.len())];
        let given_up = too_many(first.len(), lost) as u8;
        // The reading's brightness, and where UP-TAKE's windows hide it, as
        // planes: a row of positions is then compared sixteen at a time.
        let mut luma = Vec::with_capacity(w * h);
        let mut shows = Vec::with_capacity(w * h);
        let mut any_hidden = false;
        for y in 0..ph {
            for x in 0..pw {
                let gone = picture.hidden_at(x, y);
                any_hidden |= gone;
                luma.push(picture.luma_at(x, y));
                shows.push(u8::from(!gone));
            }
        }
        let across = (pw - width + 1) as usize;
        let down = (ph - height + 1) as usize;
        let mut missed = vec![0_u8; across];
        let mut reads = 0_u64;
        let mut looked = 0_u32;
        let mut contrast: Option<Contrast> = None;
        for y in from / across..down {
            missed.fill(0);
            for &at in first {
                let (tx, ty) = (
                    (at % self.width - left) as usize,
                    (at / self.width - top) as usize,
                );
                let start = (y + ty) * w + tx;
                let level = self.luma[at as usize];
                let row = &luma[start..start + across];
                if any_hidden {
                    let seen = &shows[start..start + across];
                    for ((count, &here), &seen) in missed.iter_mut().zip(row).zip(seen) {
                        *count += u8::from(here.abs_diff(level) > CELL_DELTA) & seen;
                    }
                } else {
                    for (count, &here) in missed.iter_mut().zip(row) {
                        *count += u8::from(here.abs_diff(level) > CELL_DELTA);
                    }
                }
            }
            for (x, &count) in missed.iter().enumerate() {
                if count >= given_up {
                    continue;
                }
                let place = y * across + x;
                if place < from {
                    continue;
                }
                if reads > budget {
                    return Search::Unfinished(place);
                }
                if only_mark {
                    // Most of a flat stretch of the mark's colour, once it is
                    // clear that the page has one: four reads of a table.
                    looked += 1;
                    if looked > FLAT_AFTER {
                        let contrast =
                            contrast.get_or_insert_with(|| Contrast::of(picture, self.reach()));
                        if !self.may_stand_out(contrast, x as u32, y as u32, needed_permille) {
                            continue;
                        }
                    }
                }
                let origin = (x as i64 - i64::from(left), y as i64 - i64::from(top));
                let (all, marks) = (&self.order.all_sample, &self.order.marks_sample);
                let mut could = |sample: &[u32], stops: &[(usize, usize)]| {
                    self.sampled(picture, origin, sample, stops, &mut reads)
                };
                // Turn about, a few pixels at first: a flat stretch of the
                // mark's colour has all of the mark and little of what was
                // round it, a page of the background's the other way round,
                // and beside a large mark's own place the whole hardly
                // misses and the mark does.
                let could_be = (only_mark || could(all, up_to(&all_stops, 32)))
                    && could(marks, up_to(&mark_stops, 64))
                    && (only_mark || could(all, up_to(&all_stops, 512)))
                    && could(marks, &mark_stops)
                    && (only_mark || could(all, &all_stops));
                if could_be && self.check(picture, origin, needed_permille, only_mark, &mut reads) {
                    return Search::Found;
                }
            }
        }
        Search::Absent
    }

    /// Whether the snapshot could be at `x, y` by `sample` of its pixels:
    /// `false` only where so many of them miss that it is not there
    /// ([`too_many`]). The place must hold the part that is compared. A hidden
    /// pixel is no miss.
    fn sampled(
        &self,
        picture: &impl Picture,
        (x, y): (i64, i64),
        sample: &[u32],
        stops: &[(usize, usize)],
        reads: &mut u64,
    ) -> bool {
        let (mut done, mut missed) = (0, 0);
        for &(count, given_up) in stops {
            for &at in &sample[done..count] {
                let (px, py) = (
                    (x + i64::from(at % self.width)) as u32,
                    (y + i64::from(at / self.width)) as u32,
                );
                let at = at as usize;
                missed += usize::from(
                    differs(picture, px, py, self.luma[at], self.colour[at])
                        && !picture.hidden_at(px, py),
                );
            }
            *reads += (count - done) as u64;
            done = count;
            if missed >= given_up {
                return false;
            }
        }
        true
    }

    /// The best-correlated positions, best first, at most [`CANDIDATES`],
    /// each at least [`APART`] from the ones before it (*Ignore the
    /// background* off).
    ///
    /// The score is the colour form of the normalized cross-correlation: the
    /// three channels' covariances summed over the product of their summed
    /// spreads. The reading's window sums come from summed-area tables, and
    /// the products with the snapshot from four transforms (two channels to a
    /// transform, both ways), whatever the snapshot's size.
    pub(super) fn candidates(&self, picture: &impl Picture) -> Vec<(u32, u32)> {
        let mut scored = self.scores(picture, false, 0);
        // Only the best few are wanted: pick them out without sorting every
        // position, then sort those. Enough are taken that spacing them
        // [`APART`] still leaves [`CANDIDATES`].
        let pool = (CANDIDATES * 64).min(scored.len());
        if pool > 0 && pool < scored.len() {
            scored.select_nth_unstable_by(pool - 1, |a, b| b.0.total_cmp(&a.0));
            scored.truncate(pool);
        }
        scored.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let mut kept: Vec<(u32, u32)> = Vec::with_capacity(CANDIDATES);
        for (_, x, y) in scored {
            if kept.len() == CANDIDATES {
                break;
            }
            let near = kept.iter().any(|&(kx, ky)| {
                (i64::from(kx) - i64::from(x)).abs() < APART
                    && (i64::from(ky) - i64::from(y)).abs() < APART
            });
            if !near {
                kept.push((x, y));
            }
        }
        kept
    }

    /// With *Ignore the background* on: whether the mark is anywhere in
    /// `picture`, by the comparison rule itself (the founder's decision of
    /// 2026-12-17, *"Check by the rule"*, after review rounds 2 to 5 of
    /// `#220` each found a page whose look-alikes filled a shortlist of best
    /// guesses and hid the real mark).
    ///
    /// Every position that could match is checked, nearest the mark's
    /// colours first ([`Self::scores`]), until one matches: a position is
    /// left out only when its colours are too far from the mark's for any
    /// match (the bound there), or when there is too little contrast round it
    /// for the edge rule to hold ([`Contrast`]), so no look-alike can hide the
    /// mark, and a flat stretch of the mark's colour costs four reads of a
    /// table a position. The checks stop after [`READ_BUDGET`]
    /// pixel reads, so a page of very many near-copies of the mark cannot
    /// hold the watch up: the search is then [`Search::Unfinished`], with
    /// how many positions it checked, and the same reading searched again
    /// goes on from there (`from`), the order being the same each time
    /// (review of `#220`, round 6, finding 1: given up as not found, an
    /// unchanged screen was never searched past the cap).
    fn found_by_rule(
        &self,
        picture: &impl Picture,
        needed_permille: u16,
        from: usize,
        budget: u64,
    ) -> Search {
        // The positions are the mark's own ([`Self::mark_box`]); the
        // snapshot's top left lies up and left of it.
        let (left, top, _, _) = self.mark_box;
        let contrast = Contrast::of(picture, self.reach());
        // A flat reading holds no mark, and is not ranked to learn it (review
        // of `#220`, round 12, finding 2).
        if needed_permille > 0 && contrast.within((0, 0), (contrast.width, contrast.height)) == 0 {
            return Search::Absent;
        }
        let mut near = self.scores(picture, true, needed_permille);
        near.retain(|&(_, x, y)| self.may_stand_out(&contrast, x, y, needed_permille));
        let mut reads = 0_u64;
        let mut checked = 0_usize;
        let mut rest = &mut near[..];
        let mut size = BATCH;
        while !rest.is_empty() {
            // The nearest batch, sorted, without sorting every position; each
            // batch twice the last, so a page with millions of places to
            // check is picked through a few times, not thousands.
            let batch = size.min(rest.len());
            size = size.saturating_mul(2);
            if batch < rest.len() {
                rest.select_nth_unstable_by(batch - 1, |a, b| a.0.total_cmp(&b.0));
            }
            let (now, later) = rest.split_at_mut(batch);
            now.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            for &(_, x, y) in now.iter() {
                checked += 1;
                if checked <= from {
                    continue;
                }
                let origin = (
                    i64::from(x) - i64::from(left),
                    i64::from(y) - i64::from(top),
                );
                if self.check(picture, origin, needed_permille, true, &mut reads) {
                    return Search::Found;
                }
                if reads > budget {
                    return Search::Unfinished(checked);
                }
            }
            rest = later;
        }
        Search::Absent
    }

    /// How far apart the two pixels of a pair the edge rule counts can be: a
    /// cut-out picture's soft edge is judged by pixels further out
    /// ([`Self::beyond`]).
    const fn reach(&self) -> u32 {
        if self.alpha.is_some() {
            SOFT_EDGE as u32
        } else {
            1
        }
    }

    /// Whether the edge rule ([`Self::edge_holds`]) can hold with the mark's
    /// box at `x, y`: `false` only where it cannot. The pairs it counts lie
    /// in the box and [`Self::reach`] pixels round it, no further apart than
    /// that, so no more of them differ than there are such pairs there. With all of them to
    /// be seen that must reach the needed share of them; otherwise at least
    /// one must differ.
    fn may_stand_out(&self, contrast: &Contrast, x: u32, y: u32, needed_permille: u16) -> bool {
        let needed = u64::from(needed_permille.min(1000));
        let (_, _, width, height) = self.mark_box;
        let round = self.reach();
        let (right, bottom) = (x + width + round, y + height + round);
        let whole = x > 0
            && y > 0
            && right <= contrast.width
            && bottom <= contrast.height
            && !contrast.any_hidden;
        let differing = contrast.within(
            (x.saturating_sub(round), y.saturating_sub(round)),
            (right.min(contrast.width), bottom.min(contrast.height)),
        );
        if whole && !self.order.edge.is_empty() {
            differing * 1000 >= self.order.edge.len() as u64 * needed
        } else {
            needed == 0 || differing > 0
        }
    }

    /// Every position's score, from the Fourier transform.
    ///
    /// Off: the colour normalized cross-correlation ([`Self::candidates`]),
    /// higher better, at every position. On (`only_mark`): the sum of
    /// squared colour differences over the mark's pixels, lower better, at
    /// the positions where it is at most what a match at `needed_permille`
    /// allows: every pixel that is no miss differs by at most
    /// [`COLOUR_DELTA`] in each channel, and at most the misses the share
    /// allows, and the pixels UP-TAKE's windows hide, by anything. Rounding
    /// in the transforms is allowed for on top. The positions are then the
    /// top left of [`Self::mark_box`], not of the snapshot, so every place
    /// the whole mark fits is among them.
    fn scores(
        &self,
        picture: &impl Picture,
        only_mark: bool,
        needed_permille: u16,
    ) -> Vec<(f32, u32, u32)> {
        #[cfg(test)]
        TEST_RANKINGS.with(|count| count.set(count.get() + 1));
        let (pw, ph) = picture.size();
        let (w, h) = (pw as usize, ph as usize);
        let spectra = self.spectra_for(w, h, only_mark);
        let fft = Transforms::new(w, h);
        let (_, _, sw, sh) = self.needed_part(only_mark);
        let (sw, sh) = (sw as usize, sh as usize);
        // The reading's channels, and their summed-area tables of values and
        // of squares, for every window's sums.
        let stride = w + 1;
        let mut sums = [
            vec![0_f64; stride * (h + 1)],
            vec![0_f64; stride * (h + 1)],
            vec![0_f64; stride * (h + 1)],
        ];
        let mut square_table = vec![0_f64; stride * (h + 1)];
        let mut red_green = Vec::with_capacity(w * h);
        let mut blue = Vec::with_capacity(w * h);
        // A pixel one of UP-TAKE's windows hides is ranked as the snapshot's
        // background, like a hidden pixel of the snapshot's own, so what the
        // window shows cannot push the real position out of the candidates
        // (review of `#219`, round 2, finding 2); the comparison after leaves
        // it out exactly.
        let background = self.background_colour();
        let mut hidden = 0_u64;
        for y in 0..h {
            let mut row = [0_f64; 3];
            let mut squares = 0.0_f64;
            for x in 0..w {
                let c = if picture.hidden_at(x as u32, y as u32) {
                    hidden += 1;
                    background
                } else {
                    picture.colour_of(x as u32, y as u32)
                };
                let v = c.map(f32::from);
                red_green.push(Complex::new(v[0], v[1]));
                let energy = if only_mark {
                    v.iter().map(|&a| a * a).sum()
                } else {
                    0.0
                };
                blue.push(Complex::new(v[2], energy));
                for (channel, table) in sums.iter_mut().enumerate() {
                    row[channel] += f64::from(v[channel]);
                    table[(y + 1) * stride + x + 1] = table[y * stride + x + 1] + row[channel];
                }
                squares += v.iter().map(|&a| f64::from(a * a)).sum::<f64>();
                square_table[(y + 1) * stride + x + 1] = square_table[y * stride + x + 1] + squares;
            }
        }
        let window = |table: &[f64], x: usize, y: usize| -> f64 {
            table[(y + sh) * stride + x + sw]
                - table[y * stride + x + sw]
                - table[(y + sh) * stride + x]
                + table[y * stride + x]
        };
        // With the switch on, every plane less its mean, added back after
        // exactly: the transforms then carry the differences between
        // positions, not a large shared sum whose rounding could push a
        // match over the bound.
        let means = only_mark.then(|| (centre(&mut red_green), centre(&mut blue)));
        fft.forward(&mut red_green);
        fft.forward(&mut blue);
        // The products with the snapshot, red and green packed into one
        // inverse transform (both correlations are real, so the red comes
        // back in the real part and the green in the imaginary). Written to a
        // plane of their own: each position reads its mirror's transform.
        let mut packed = vec![Complex::default(); w * h];
        for v in 0..h {
            for u in 0..w {
                let at = v * w + u;
                let mirror = ((h - v) % h) * w + (w - u) % w;
                let (z, zc) = (red_green[at], red_green[mirror].conj());
                let (t, tc) = (spectra.red_green[at], spectra.red_green[mirror].conj());
                let (red, green) = ((z + zc) * 0.5, (z - zc) * Complex::new(0.0, -0.5));
                let (t_red, t_green) = ((t + tc) * 0.5, (t - tc) * Complex::new(0.0, -0.5));
                packed[at] = red * t_red.conj() + Complex::new(0.0, 1.0) * (green * t_green.conj());
            }
        }
        drop(red_green);
        // The blue product, and with `only_mark` the reading's squares under
        // the mark's shape in the imaginary half; unpacked like the above.
        if let Some(shape) = &spectra.mark_shape {
            let mut second = vec![Complex::default(); w * h];
            for v in 0..h {
                for u in 0..w {
                    let at = v * w + u;
                    let mirror = ((h - v) % h) * w + (w - u) % w;
                    let (z, zc) = (blue[at], blue[mirror].conj());
                    let (b, q) = ((z + zc) * 0.5, (z - zc) * Complex::new(0.0, -0.5));
                    second[at] = b * spectra.blue[at].conj()
                        + Complex::new(0.0, 1.0) * (q * shape[at].conj());
                }
            }
            blue = second;
        } else {
            for (at, value) in blue.iter_mut().enumerate() {
                *value *= spectra.blue[at].conj();
            }
        }
        fft.inverse(&mut packed);
        fft.inverse(&mut blue);
        let scale = 1.0 / (w * h) as f64;
        let n = f64::from(spectra.count);
        let snapshot_sum = spectra.sum.map(f64::from);
        let snapshot_spread = f64::from(spectra.spread);
        // With the switch on: what the centring took away, given back, and
        // the bound on the squared differences of any position that could
        // match (see above).
        let (restore, bound) = match means {
            Some((red_green_mean, blue_mean)) => {
                let marks = self.order.marks.len() as u64;
                let weights = spectra.mark_weight_sums;
                let restore = f64::from(red_green_mean.re) * weights[0]
                    + f64::from(red_green_mean.im) * weights[1]
                    + f64::from(blue_mean.re) * weights[2]
                    + f64::from(blue_mean.im) * marks as f64;
                let misses = marks * (1000 - u64::from(needed_permille.min(1000))) / 1000;
                let anything = (misses + hidden).min(marks);
                let close = (3 * u64::from(COLOUR_DELTA).pow(2)) as f64;
                let far = (3 * 255_u64.pow(2)) as f64;
                let bound = (marks - anything) as f64 * close + anything as f64 * far;
                (restore, bound * 1.05 + 10_000.0)
            }
            None => (0.0, 0.0),
        };
        let mut scored: Vec<(f32, u32, u32)> = Vec::new();
        for y in 0..=(h - sh) {
            for x in 0..=(w - sw) {
                let at = y * w + x;
                let cross = [
                    f64::from(packed[at].re) * scale,
                    f64::from(packed[at].im) * scale,
                    f64::from(blue[at].re) * scale,
                ];
                if only_mark {
                    // Σ (reading − mark)² over the mark: the reading's
                    // squares under it, less twice the cross terms (the
                    // template holds −2 times the mark's colours), plus the
                    // mark's own squares.
                    let squares = f64::from(blue[at].im) * scale;
                    let differences =
                        squares + cross.iter().sum::<f64>() + snapshot_spread + restore;
                    if differences <= bound {
                        scored.push((differences as f32, x as u32, y as u32));
                    }
                    continue;
                }
                let mut covariance = 0.0;
                let mut reading_sq_of_sums = 0.0;
                for channel in 0..3 {
                    let f = window(&sums[channel], x, y);
                    covariance += cross[channel] - f * snapshot_sum[channel] / n;
                    reading_sq_of_sums += f * f / n;
                }
                let reading_spread = window(&square_table, x, y) - reading_sq_of_sums;
                let spread = reading_spread * snapshot_spread;
                // A flat stretch of the reading has no spread and no shape to
                // compare: it ranks last rather than dividing by zero.
                let score = if spread > 1e-3 {
                    covariance / spread.sqrt()
                } else {
                    -1.0
                };
                scored.push((score as f32, x as u32, y as u32));
            }
        }
        scored
    }

    /// The snapshot's transforms for a reading `w` by `h`, made once per size.
    fn spectra_for(&self, w: usize, h: usize, only_mark: bool) -> Arc<Spectra> {
        let mut cache = self
            .spectra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(spectra) = cache
            .as_ref()
            .filter(|s| s.size == (w, h) && s.mark_shape.is_some() == only_mark)
        {
            return Arc::clone(spectra);
        }
        let fft = Transforms::new(w, h);
        let background = self.background_colour();
        let (mut red_green, mut blue) = (
            vec![Complex::default(); w * h],
            vec![Complex::default(); w * h],
        );
        let (mut sum, mut sum_sq) = ([0.0_f64; 3], 0.0_f64);
        let mut mark_shape = None;
        let mut mark_weight_sums = [0.0_f64; 3];
        if only_mark {
            // The mark's colours, times −2, its shape, and its own squares:
            // the three parts of Σ (reading − mark)² over the mark.
            // Laid with [`Self::mark_box`] at the top left.
            let (left, top, _, _) = self.mark_box;
            let mut shape = vec![Complex::default(); w * h];
            for &at in &self.order.marks {
                let (tx, ty) = (at % self.width - left, at / self.width - top);
                let place = ty as usize * w + tx as usize;
                let at = at as usize;
                let c = self.colour[at].map(f32::from);
                red_green[place] = Complex::new(-2.0 * c[0], -2.0 * c[1]);
                blue[place] = Complex::new(-2.0 * c[2], 0.0);
                shape[place] = Complex::new(1.0, 0.0);
                for (total, &a) in mark_weight_sums.iter_mut().zip(&c) {
                    *total += f64::from(-2.0 * a);
                }
                sum_sq += c.iter().map(|&a| f64::from(a * a)).sum::<f64>();
            }
            fft.forward(&mut shape);
            mark_shape = Some(shape);
        } else {
            for ty in 0..self.height as usize {
                for tx in 0..self.width as usize {
                    let at = ty * self.width as usize + tx;
                    let c = if self.mask[at] {
                        self.colour[at]
                    } else {
                        background
                    }
                    .map(f32::from);
                    red_green[ty * w + tx] = Complex::new(c[0], c[1]);
                    blue[ty * w + tx] = Complex::new(c[2], 0.0);
                    for channel in 0..3 {
                        sum[channel] += f64::from(c[channel]);
                        sum_sq += f64::from(c[channel] * c[channel]);
                    }
                }
            }
        }
        fft.forward(&mut red_green);
        fft.forward(&mut blue);
        let count = f64::from(self.width * self.height);
        let spread = if only_mark {
            sum_sq
        } else {
            sum_sq - sum.iter().map(|s| s * s / count).sum::<f64>()
        };
        let spectra = Arc::new(Spectra {
            size: (w, h),
            red_green,
            blue,
            count: count as f32,
            sum: sum.map(|s| s as f32),
            spread: spread as f32,
            mark_shape,
            mark_weight_sums,
        });
        *cache = Some(Arc::clone(&spectra));
        spectra
    }

    /// The average colour of the snapshot's pixels that are not its mark.
    fn background_colour(&self) -> [u8; 3] {
        let (mut sum, mut count) = ([0_u64; 3], 0_u64);
        for (at, colour) in self.colour.iter().enumerate() {
            if self.mask[at] && !self.mark[at] {
                for (total, &channel) in sum.iter_mut().zip(colour) {
                    *total += u64::from(channel);
                }
                count += 1;
            }
        }
        sum.map(|total| (total / count.max(1)) as u8)
    }

    /// The snapshot's pixels as RGBA, hidden ones transparent.
    pub(super) fn picture(&self) -> Option<crate::bitmap::RgbaBitmap> {
        let mut rgba = Vec::with_capacity(self.colour.len() * 4);
        for (colour, &known) in self.colour.iter().zip(&self.mask) {
            rgba.extend_from_slice(&[colour[0], colour[1], colour[2], if known { 255 } else { 0 }]);
        }
        crate::bitmap::RgbaBitmap::from_pixels(
            crate::geometry::Size::new(self.width, self.height),
            rgba,
        )
    }

    /// Whether any pixel stands out from the snapshot's background: a
    /// snapshot with none would be found on any blank page of its colour.
    pub(super) fn stands_out(&self) -> bool {
        self.mark.iter().any(|&m| m)
    }
}

/// Takes each half of `plane`, real and imaginary, less its own mean, and
/// gives the means taken.
fn centre(plane: &mut [Complex<f32>]) -> Complex<f32> {
    let count = plane.len().max(1) as f64;
    let (re, im) = plane.iter().fold((0.0_f64, 0.0_f64), |(re, im), z| {
        (re + f64::from(z.re), im + f64::from(z.im))
    });
    let mean = Complex::new((re / count) as f32, (im / count) as f32);
    for z in plane {
        *z -= mean;
    }
    mean
}

/// Where a reading's nearby pixels differ from each other by the
/// comparison rule, summed, so the count in any rectangle takes four reads.
struct Contrast {
    width: u32,
    height: u32,
    /// `(width + 1) * (height + 1)` sums, row-major, of how many of the
    /// pixels right of it and below it, up to the reach it was made for, each
    /// pixel differs from.
    sums: Vec<u32>,
    /// Whether any pixel is hidden: a pair with one is not counted by the
    /// edge rule, so how many it counts is then not known here.
    any_hidden: bool,
}

impl Contrast {
    /// Of pixels up to `reach` apart in a row or a column.
    fn of(picture: &impl Picture, reach: u32) -> Self {
        let (width, height) = picture.size();
        let stride = width as usize + 1;
        let mut sums = vec![0_u32; stride * (height as usize + 1)];
        let mut any_hidden = false;
        for y in 0..height {
            let mut row = 0;
            for x in 0..width {
                any_hidden |= picture.hidden_at(x, y);
                let (luma, colour) = (picture.luma_at(x, y), picture.colour_of(x, y));
                for away in 1..=reach {
                    let (right, below) = (x + away, y + away);
                    row += u32::from(right < width && differs(picture, right, y, luma, colour));
                    row += u32::from(below < height && differs(picture, x, below, luma, colour));
                }
                let at = (y as usize + 1) * stride + x as usize + 1;
                sums[at] = sums[at - stride] + row;
            }
        }
        Self {
            width,
            height,
            sums,
            any_hidden,
        }
    }

    /// How many differing neighbours the pixels from `from` up to, not
    /// including, `to` have.
    fn within(&self, from: (u32, u32), to: (u32, u32)) -> u64 {
        let at = |x: u32, y: u32| {
            u64::from(self.sums[y as usize * (self.width as usize + 1) + x as usize])
        };
        at(to.0, to.1) + at(from.0, from.1) - at(from.0, to.1) - at(to.0, from.1)
    }
}

/// Whether the reading's pixel at `x, y` differs from `luma` and `colour` by
/// the comparison rule: brightness by more than [`CELL_DELTA`], or a channel
/// by more than [`COLOUR_DELTA`].
fn differs(picture: &impl Picture, x: u32, y: u32, luma: u8, colour: [u8; 3]) -> bool {
    picture.luma_at(x, y).abs_diff(luma) > CELL_DELTA
        || picture
            .colour_of(x, y)
            .iter()
            .zip(colour)
            .any(|(&a, b)| a.abs_diff(b) > COLOUR_DELTA)
}

/// The known pixels of the group of near colours that holds most of them:
/// the page, whatever else shares its brightness, and also when noise or a
/// gradient gives each of its pixels a colour of its own. Colours are counted
/// in steps of [`GROUP`] a channel, a step together with its neighbours.
fn largest_group(colour: &[[u8; 3]], known: &[bool]) -> Vec<bool> {
    const GROUP: usize = 16;
    const STEPS: usize = 256 / GROUP;
    let step = |c: &[u8; 3]| c.map(|channel| usize::from(channel) / GROUP);
    let index = |[r, g, b]: [usize; 3]| (r * STEPS + g) * STEPS + b;
    let mut own = vec![0_u64; STEPS * STEPS * STEPS];
    for (c, _) in colour.iter().zip(known).filter(|(_, k)| **k) {
        own[index(step(c))] += 1;
    }
    let near = |at: usize| at.saturating_sub(1)..(at + 2).min(STEPS);
    let mut largest = ((0, 0), [0; 3]);
    for r in 0..STEPS {
        for g in 0..STEPS {
            for b in 0..STEPS {
                let mut around = 0;
                for r in near(r) {
                    for g in near(g) {
                        around += near(b).map(|b| own[index([r, g, b])]).sum::<u64>();
                    }
                }
                // Of steps with the same pixels around them, the fullest.
                let held = (around, own[index([r, g, b])]);
                if held > largest.0 {
                    largest = (held, [r, g, b]);
                }
            }
        }
    }
    colour
        .iter()
        .zip(known)
        .map(|(c, &k)| {
            k && step(c)
                .iter()
                .zip(largest.1)
                .all(|(a, b)| a.abs_diff(b) <= 1)
        })
        .collect()
}

/// Which pixels stand out from the background: of the largest group of near
/// colours ([`largest_group`]), the brightness most of its pixels have, and
/// the average colour of the pixels at it that are near the colour most of
/// them have. The squares ([`super::Reference`]) judge by brightness alone.
fn marks(luma: &[u8], colour: &[[u8; 3]], known: &[bool]) -> Vec<bool> {
    let page = largest_group(colour, known);
    let mut levels = [0_u64; 256];
    for (&level, _) in luma.iter().zip(&page).filter(|(_, p)| **p) {
        levels[usize::from(level)] += 1;
    }
    let background = levels
        .iter()
        .enumerate()
        .max_by_key(|&(level, &count)| (count, std::cmp::Reverse(level)))
        .map_or(0, |(level, _)| level as u8);
    // The colour most of those pixels have, and then the average of the ones
    // near it: two colours of one brightness (red on green at 76) are two
    // backgrounds, and their average is neither (review of `#220`, round 18).
    let at_background = || {
        luma.iter()
            .zip(colour)
            .zip(&page)
            .filter(move |&((&level, _), &p)| p && level == background)
            .map(|((_, c), _)| c)
    };
    let mut shares = std::collections::HashMap::<[u8; 3], u64>::new();
    for c in at_background() {
        *shares.entry(*c).or_default() += 1;
    }
    let commonest = shares
        .into_iter()
        .max_by_key(|&(c, count)| (count, std::cmp::Reverse(c)))
        .map_or([0; 3], |(c, _)| c);
    let (mut sum, mut count) = ([0_u64; 3], 0_u64);
    for c in at_background().filter(|c| {
        c.iter()
            .zip(commonest)
            .all(|(&a, b)| a.abs_diff(b) <= COLOUR_DELTA)
    }) {
        for (total, &channel) in sum.iter_mut().zip(c) {
            *total += u64::from(channel);
        }
        count += 1;
    }
    let back = sum.map(|total| (total / count.max(1)) as u8);
    luma.iter()
        .zip(colour)
        .zip(known)
        .map(|((&level, c), &k)| {
            k && (level.abs_diff(background) > CELL_DELTA
                || c.iter()
                    .zip(back)
                    .any(|(&a, b)| a.abs_diff(b) > COLOUR_DELTA))
        })
        .collect()
}

thread_local! {
    /// One planner per thread: planning a size again reuses its plan.
    static PLANNER: RefCell<FftPlanner<f32>> = RefCell::new(FftPlanner::new());
}

/// A two-dimensional transform of a `w` by `h` picture: every row, then
/// every column.
struct Transforms {
    w: usize,
    h: usize,
    rows: Arc<dyn Fft<f32>>,
    columns: Arc<dyn Fft<f32>>,
    rows_back: Arc<dyn Fft<f32>>,
    columns_back: Arc<dyn Fft<f32>>,
}

impl Transforms {
    fn new(w: usize, h: usize) -> Self {
        PLANNER.with(|planner| {
            let mut planner = planner.borrow_mut();
            Self {
                w,
                h,
                rows: planner.plan_fft_forward(w),
                columns: planner.plan_fft_forward(h),
                rows_back: planner.plan_fft_inverse(w),
                columns_back: planner.plan_fft_inverse(h),
            }
        })
    }

    fn forward(&self, data: &mut [Complex<f32>]) {
        self.run(data, &self.rows, &self.columns);
    }

    /// Unscaled: the caller divides by `w * h`.
    fn inverse(&self, data: &mut [Complex<f32>]) {
        self.run(data, &self.rows_back, &self.columns_back);
    }

    fn run(
        &self,
        data: &mut [Complex<f32>],
        rows: &Arc<dyn Fft<f32>>,
        columns: &Arc<dyn Fft<f32>>,
    ) {
        rows.process(data);
        let mut turned = vec![Complex::default(); data.len()];
        transpose(data, &mut turned, self.w, self.h);
        columns.process(&mut turned);
        transpose(&turned, data, self.h, self.w);
    }
}

/// `from`, `w` wide and `h` tall, written turned into `to`, in tiles so both
/// stay in the cache.
fn transpose(from: &[Complex<f32>], to: &mut [Complex<f32>], w: usize, h: usize) {
    const TILE: usize = 32;
    for y0 in (0..h).step_by(TILE) {
        for x0 in (0..w).step_by(TILE) {
            for y in y0..(y0 + TILE).min(h) {
                for x in x0..(x0 + TILE).min(w) {
                    to[x * h + y] = from[y * w + x];
                }
            }
        }
    }
}

/// [`luma`] of a colour, for pictures that keep only colours.
pub(super) const fn luma_of([r, g, b]: [u8; 3]) -> u8 {
    luma(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::{Averaged, Detail, Picture, Progress, Search, TEST_AVERAGES, TEST_BUDGET, share};

    /// A plain picture for the tests: colours, row-major, and hidden pixels.
    struct Plain {
        width: u32,
        height: u32,
        colour: Vec<[u8; 3]>,
        hidden: Vec<bool>,
    }

    impl Plain {
        fn filled(width: u32, height: u32, colour: [u8; 3]) -> Self {
            let n = (width * height) as usize;
            Self {
                width,
                height,
                colour: vec![colour; n],
                hidden: vec![false; n],
            }
        }

        fn set(&mut self, x: u32, y: u32, colour: [u8; 3]) {
            self.colour[(y * self.width + x) as usize] = colour;
        }

        /// A checkmark one or two pixels thin, its corner at `x, y`: the
        /// shape whose 4 by 4 squares mix in the page.
        fn checkmark(&mut self, x: u32, y: u32, colour: [u8; 3]) {
            for i in 0..6 {
                self.set(x + i, y + 6 + i, colour);
            }
            for i in 0..12 {
                self.set(x + 6 + i, y + 11 - i, colour);
                self.set(x + 6 + i, y + 12 - i, colour);
            }
        }
    }

    impl Picture for Plain {
        fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }
        fn luma_at(&self, x: u32, y: u32) -> u8 {
            super::luma_of(self.colour_of(x, y))
        }
        fn colour_of(&self, x: u32, y: u32) -> [u8; 3] {
            self.colour[(y * self.width + x) as usize]
        }
        fn hidden_at(&self, x: u32, y: u32) -> bool {
            self.hidden[(y * self.width + x) as usize]
        }
        fn colours(&self) -> &[[u8; 3]] {
            &self.colour
        }
    }

    const PAGE: [u8; 3] = [240, 240, 240];
    const GREEN: [u8; 3] = [20, 160, 60];

    /// Lines of words, each a run of bars, on a page of `width` by `height`,
    /// and a solid mark of `side` at `at` where the words leave room.
    fn page_with_a_mark(width: u32, height: u32, at: (u32, u32), side: u32) -> Plain {
        let mut taken = Plain::filled(width, height, PAGE);
        for y in (2..height.saturating_sub(8)).step_by(16) {
            for x in (2..width.saturating_sub(2)).filter(|x| x % 30 < 24 && x % 3 == 0) {
                let near =
                    x + 6 > at.0 && x < at.0 + side + 6 && y + 14 > at.1 && y < at.1 + side + 6;
                for dy in (0..8).filter(|_| !near) {
                    taken.set(x, y + dy, [30, 30, 30]);
                }
            }
        }
        for y in at.1..at.1 + side {
            for x in at.0..at.0 + side {
                taken.set(x, y, GREEN);
            }
        }
        taken
    }

    /// The founder's hands-on pass of 2026-12-25: a small icon in a large area
    /// of text was never told of. Its area says so, by the rule itself: not
    /// once it is drawn close, nor at a similarity that sees the icon go.
    #[test]
    fn a_small_mark_in_a_large_area_could_go_unnoticed() {
        // 144 of some 6,500 pixels that stand out: one in forty-five.
        let large = page_with_a_mark(300, 160, (120, 60), 12);
        let large = Detail::of(&large, (0, 0), (300, 160));
        for only_mark in [false, true] {
            assert!(large.holds_without_its_largest_part(950, only_mark, false));
            assert!(!large.holds_without_its_largest_part(990, only_mark, false));
        }
        let close = page_with_a_mark(30, 30, (5, 5), 20);
        let close = Detail::of(&close, (0, 0), (30, 30));
        assert!(!close.holds_without_its_largest_part(950, false, true));
        assert!(!close.holds_without_its_largest_part(950, true, true));
    }

    /// What the hint says is what the search does: the same page with the
    /// mark gone is found exactly when the hint is shown.
    #[test]
    fn the_hint_agrees_with_the_search() {
        for side in [6, 12, 20, 40, 60] {
            let taken = page_with_a_mark(200, 120, (70, 30), side);
            let detail = Detail::of(&taken, (0, 0), (200, 120));
            let mut gone = taken;
            for y in 30..30 + side {
                for x in 70..70 + side {
                    gone.set(x, y, PAGE);
                }
            }
            for needed in [500, 800, 900, 950, 990, 1000] {
                for only_mark in [false, true] {
                    for small in [false, true] {
                        let switches = (only_mark, small);
                        assert_eq!(
                            detail.holds_without_its_largest_part(needed, only_mark, small),
                            detail.search_with(&gone, (0, 0), needed, switches, Progress::START)
                                == Search::Found,
                            "{side} px, {needed}, {switches:?}"
                        );
                    }
                }
            }
        }
    }

    /// `picture` with every pixel up to `levels` brighter or darker, as a
    /// camera or a compressed picture has it.
    fn noisy(mut picture: Plain, levels: u32) -> Plain {
        let mut next = numbers(5);
        for pixel in &mut picture.colour {
            let by = next(2 * levels + 1) as i32 - levels as i32;
            *pixel = pixel.map(|channel| (i32::from(channel) + by).clamp(0, 255) as u8);
        }
        picture
    }

    /// A green square on a page, its top left at `at`, one corner of it `corner`.
    fn green_square(at: (u32, u32), corner: [u8; 3]) -> Plain {
        let mut page = Plain::filled(120, 90, PAGE);
        for y in 0..32 {
            for x in 0..32 {
                let colour = if x + y < 24 { corner } else { GREEN };
                page.set(at.0 + x, at.1 + y, colour);
            }
        }
        page
    }

    /// *Allow small differences*: a mark whose pixels are all a little off is
    /// found with the switch on, on either setting of *Ignore the
    /// background*, and not with it off; another mark, and a page without
    /// one, are found with neither.
    #[test]
    fn small_differences_are_allowed_only_with_the_switch() {
        const CORNER: [u8; 3] = [90, 200, 250];
        let snapshot = Detail::of(&green_square((10, 10), CORNER), (0, 0), (52, 52));
        let finds = |picture: &Plain, only_mark, small| {
            snapshot.search_with(picture, (0, 0), 900, (only_mark, small), Progress::START)
                == Search::Found
        };
        let moved = noisy(green_square((61, 33), CORNER), 8);
        let other = noisy(green_square((61, 33), [230, 120, 40]), 8);
        let without = noisy(Plain::filled(120, 90, PAGE), 8);
        for only_mark in [false, true] {
            assert!(!finds(&moved, only_mark, false), "off, {only_mark}");
            assert!(finds(&moved, only_mark, true), "on, {only_mark}");
            for small in [false, true] {
                assert!(!finds(&other, only_mark, small), "another mark");
                assert!(!finds(&without, only_mark, small), "no mark");
            }
        }
    }

    /// With the switch off nothing is averaged and the search is the one
    /// there was before it, down to where it stops at its cap: the same
    /// answers at the same cost.
    #[test]
    fn with_the_switch_off_nothing_is_averaged() {
        let snapshot = Detail::of(&green_square((10, 10), GREEN), (0, 0), (52, 52));
        let averages = || TEST_AVERAGES.with(std::cell::Cell::get);
        let before = averages();
        let pages = [
            green_square((61, 33), GREEN),
            noisy(green_square((61, 33), GREEN), 8),
            noisy(Plain::filled(120, 90, GREEN), 3),
            Plain::filled(120, 90, PAGE),
        ];
        let mut stopped = 0;
        for budget in [None, Some(500)] {
            TEST_BUDGET.with(|cap| cap.set(budget));
            for page in &pages {
                for only_mark in [false, true] {
                    let was = snapshot.search(page, (0, 0), 950, only_mark, 0);
                    let is = snapshot.search_with(
                        page,
                        (0, 0),
                        950,
                        (only_mark, false),
                        Progress::START,
                    );
                    let same = match was {
                        Search::Found => Search::Found,
                        Search::Absent => Search::Absent,
                        Search::Unfinished(at) => {
                            stopped += 1;
                            Search::Unfinished(Progress::exact(at))
                        }
                    };
                    assert_eq!(is, same);
                }
            }
        }
        TEST_BUDGET.with(|cap| cap.set(None));
        assert!(stopped > 0, "a search that stops is among them");
        assert_eq!(averages(), before);
        assert!(snapshot.average.get().is_none());
        // Nor is anything with it on where the picture itself is found.
        let on = snapshot.search_with(&pages[0], (0, 0), 950, (false, true), Progress::START);
        assert_eq!((on, averages()), (Search::Found, before));
    }

    /// A search of the averages stopped at its cap goes on where it stopped,
    /// as the other does, until the mark is found.
    #[test]
    fn a_stopped_search_of_the_averages_goes_on() {
        let square = |page: &mut Plain, (left, top): (u32, u32), grey: fn(u32, u32) -> u8| {
            for (x, y) in (0..30).flat_map(|y| (0..30).map(move |x| (x, y))) {
                page.set(left + x, top + y, [grey(x, y); 3]);
            }
        };
        let mut taken = Plain::filled(40, 40, PAGE);
        square(&mut taken, (5, 5), |_, _| 100);
        let snapshot = Detail::of(&taken, (0, 0), (40, 40));
        // Squares with a few rows too bright by a little more than the rule
        // allows, and the snapshot last: all its pixels off by more than
        // that, and by the ranking in worse shape than all of them.
        let mut page = Plain::filled(600, 320, PAGE);
        for at in 0..119_u32 {
            let place = (at % 15 * 40 + 5, at / 15 * 40 + 5);
            square(&mut page, place, |_, y| if y < 6 { 107 } else { 100 });
        }
        square(&mut page, (565, 285), |x, y| match (x, y) {
            (8 | 20, 8 | 20) => 250,
            _ if (x + y) % 2 == 0 => 108,
            _ => 92,
        });
        assert!(!snapshot.found_in(&page, (0, 0), 950, false));
        TEST_BUDGET.with(|cap| cap.set(Some(200_000)));
        let (mut from, mut goes) = (Progress::START, 1);
        while let Search::Unfinished(now) =
            snapshot.search_with(&page, (0, 0), 950, (false, true), from)
        {
            assert_ne!(now, from, "each go gets further");
            (from, goes) = (now, goes + 1);
        }
        let last = snapshot.search_with(&page, (0, 0), 950, (false, true), from);
        TEST_BUDGET.with(|cap| cap.set(None));
        assert_eq!(last, Search::Found);
        assert!(goes > 1, "the cap stopped it, {goes}");
    }

    /// The averages are the plain sums over plain counts, at every edge, in
    /// pictures a pixel wide or high, and beside hidden pixels.
    #[test]
    fn an_average_is_of_the_neighbours_that_show() {
        let mut next = numbers(3);
        for (w, h) in [(1, 1), (1, 5), (5, 1), (2, 2), (3, 7), (19, 11)] {
            for hiding in [false, true] {
                let mut picture = Plain::filled(w, h, PAGE);
                for at in 0..(w * h) as usize {
                    picture.colour[at] = std::array::from_fn(|_| next(256) as u8);
                    picture.hidden[at] = hiding && next(4) == 0;
                }
                let averaged = Averaged::of(&picture);
                for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
                    assert_eq!(averaged.hidden_at(x, y), picture.hidden_at(x, y));
                    if picture.hidden_at(x, y) {
                        continue;
                    }
                    let near: Vec<[u8; 3]> = (y.saturating_sub(1)..(y + 2).min(h))
                        .flat_map(|b| (x.saturating_sub(1)..(x + 2).min(w)).map(move |a| (a, b)))
                        .filter(|&(a, b)| !picture.hidden_at(a, b))
                        .map(|(a, b)| picture.colour_of(a, b))
                        .collect();
                    let mean: [u8; 3] = std::array::from_fn(|channel| {
                        let sum: usize =
                            near.iter().map(|colour| usize::from(colour[channel])).sum();
                        (sum / near.len()) as u8
                    });
                    assert_eq!(averaged.colour_of(x, y), mean, "{x}, {y} of {w} by {h}");
                    assert_eq!(averaged.luma_at(x, y), super::luma_of(mean));
                }
            }
        }
        for count in 1..=9_u16 {
            for sum in 0..=255 * count {
                assert_eq!(u16::from(share(sum, count.into())), sum / count);
            }
        }
    }

    /// The background is the colour most of the picture has, not a colour of
    /// the commonest brightness: a badge of two colours of one brightness,
    /// together more than the page, is the mark and is found on another page.
    #[test]
    fn two_colours_of_one_brightness_do_not_outvote_the_page() {
        let badge = |page: [u8; 3], side: u32, at: u32| {
            let mut picture = Plain::filled(side, side, page);
            for y in 0..16 {
                for x in 0..16 {
                    let colour = if x < 8 { [255, 0, 0] } else { [0, 130, 0] };
                    picture.set(at + x, at + y, colour);
                }
            }
            picture
        };
        let detail = Detail::of(&badge([30, 60, 200], 20, 2), (0, 0), (20, 20));
        assert_eq!(detail.mark.iter().filter(|&&m| m).count(), 256);
        assert!(detail.found_in(&badge([255; 3], 60, 31), (0, 0), 950, true));
        assert!(!detail.found_in(&Plain::filled(60, 60, [255; 3]), (0, 0), 950, true));
    }

    /// A page whose every pixel is a little off, as under noise or
    /// compression, is still the background beside a mark of one flat colour
    /// that is commoner than any single colour or brightness of the page.
    #[test]
    fn a_noisy_page_is_the_background_and_a_flat_mark_is_not() {
        let mut picture = noisy(Plain::filled(40, 40, PAGE), 5);
        for y in 10..30 {
            for x in 10..30 {
                picture.set(x, y, GREEN);
            }
        }
        let detail = Detail::of(&picture, (0, 0), (40, 40));
        let on_mark = |x: u32, y: u32| (10..30).contains(&x) && (10..30).contains(&y);
        for y in 0..40 {
            for x in 0..40 {
                if on_mark(x, y) {
                    assert!(detail.mark[(y * 40 + x) as usize], "{x}, {y} is the mark");
                }
            }
        }
    }

    fn snapshot_of_a_checkmark() -> Detail {
        let mut taken = Plain::filled(24, 18, PAGE);
        taken.checkmark(3, 2, GREEN);
        Detail::of(&taken, (0, 0), (24, 18))
    }

    #[test]
    fn a_thin_checkmark_is_found_where_it_moved_to() {
        // The case the squares could not tell from its page: strokes one and
        // two pixels thin, found at a new position in a larger reading.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        reading.checkmark(3 + 211, 2 + 137, GREEN);
        assert!(snapshot.found_in(&reading, (0, 0), 950, false));
        assert!(snapshot.matches_at(&reading, 211, 137, 950, false));
    }

    #[test]
    fn a_page_without_the_mark_is_not_a_match() {
        let snapshot = snapshot_of_a_checkmark();
        let reading = Plain::filled(300, 200, PAGE);
        assert!(!snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn the_same_shape_in_another_colour_is_not_a_match() {
        // Correlation ignores brightness and colour; the pixel comparison
        // after it does not, so a grey checkmark is not the green one.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        reading.checkmark(3 + 50, 2 + 40, [90, 90, 90]);
        assert!(!snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn the_mark_is_found_among_others_like_it() {
        // Decoys of other colours have the exact shape, so on shape alone
        // they rank ABOVE the real mark, which has one pixel worn off (a miss
        // the share allows). The candidates must still reach it: with one
        // candidate this fails (drilled).
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        reading.checkmark(20, 20, [200, 30, 30]);
        reading.checkmark(120, 60, [30, 30, 200]);
        reading.checkmark(60, 120, [150, 150, 20]);
        reading.checkmark(3 + 230, 2 + 150, GREEN);
        reading.set(3 + 230 + 8, 2 + 150 + 9, PAGE);
        assert!(snapshot.matches_at(&reading, 230, 150, 950, false));
        assert!(snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn hidden_pixels_are_left_out_not_counted_as_misses() {
        // One of UP-TAKE's own windows over a third of the mark: what is left
        // still matches, as with the squares.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        reading.checkmark(3 + 100, 2 + 100, GREEN);
        for y in 100..118 {
            for x in 100..108 {
                reading.hidden[(y * 300 + x) as usize] = true;
                reading.colour[(y * 300 + x) as usize] = [0, 0, 0];
            }
        }
        assert!(snapshot.matches_at(&reading, 100, 100, 950, false));
    }

    #[test]
    fn with_the_background_ignored_the_mark_is_found_on_another_page() {
        // Roadmap 1.77, *Ignore the background*: the checkmark taken on a
        // light page is found on a dark highlighted row with the switch on,
        // and not with it off, where the page around it must match too.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        for y in 120..150 {
            for x in 0..300 {
                reading.set(x, y, [40, 60, 110]);
            }
        }
        reading.checkmark(3 + 140, 2 + 124, GREEN);
        assert!(snapshot.found_in(&reading, (0, 0), 950, true));
        assert!(!snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn with_the_background_ignored_a_page_alone_is_still_no_match() {
        // Ignoring the background must not make an empty page, of either
        // colour, a match: the mark is all that is compared, and it is not
        // there.
        let snapshot = snapshot_of_a_checkmark();
        for page in [PAGE, [40, 60, 110], GREEN] {
            let reading = Plain::filled(300, 200, page);
            assert!(!snapshot.found_in(&reading, (0, 0), 950, true), "{page:?}");
        }
    }

    #[test]
    fn a_window_over_part_of_the_mark_does_not_hide_where_it_moved() {
        // Review of #219, round 2, finding 2, its case: one of UP-TAKE's
        // windows, drawn black, hides most of the moved snapshot. What is
        // left matches, and the ranking must still offer the position.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(100, 80, PAGE);
        reading.checkmark(53, 42, GREEN);
        for y in 40..58 {
            for x in 50..70 {
                reading.hidden[(y * 100 + x) as usize] = true;
                reading.colour[(y * 100 + x) as usize] = [0, 0, 0];
            }
        }
        assert!(snapshot.matches_at(&reading, 50, 40, 950, false));
        assert!(snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn with_the_background_ignored_a_flat_page_is_no_match_beside_an_outline() {
        // Review of #220, round 2, finding 1, its case: a grey square with a
        // one-pixel black outline on a light page. A page all of the square's
        // grey matches 96% of the mark, and its pixels differ from the stored
        // black outline; but nothing in it stands out from anything.
        let mut taken = Plain::filled(220, 220, [240, 240, 240]);
        for y in 50..150 {
            for x in 50..150 {
                let outline = x == 50 || x == 149 || y == 50 || y == 149;
                taken.set(x, y, if outline { [0, 0, 0] } else { [100, 100, 100] });
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (220, 220));
        let flat = Plain::filled(220, 220, [100, 100, 100]);
        assert!(!snapshot.found_in(&flat, (0, 0), 950, true));
        // The same square on a dark page is the mark, and is found.
        let mut dark = Plain::filled(220, 220, [30, 40, 70]);
        for y in 50..150 {
            for x in 50..150 {
                let outline = x == 50 || x == 149 || y == 50 || y == 149;
                dark.set(x, y, if outline { [0, 0, 0] } else { [100, 100, 100] });
            }
        }
        assert!(snapshot.found_in(&dark, (0, 0), 950, true));
    }

    #[test]
    fn with_the_background_ignored_flat_stretches_do_not_crowd_out_the_mark() {
        // Review of #220, round 3, finding 2, its case: a wide stretch of the
        // mark's own grey offers thousands of places that match the mark
        // and have no edge; the mark itself, a little lighter, on a dark
        // page beside it, must still be among the candidates.
        let mut taken = Plain::filled(16, 12, [240, 240, 240]);
        for y in 4..8 {
            for x in 6..10 {
                taken.set(x, y, [100, 100, 100]);
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (16, 12));
        let mut reading = Plain::filled(300, 100, [30, 30, 30]);
        // Wide enough that more places of the flat grey come before the
        // mark than one batch checks.
        for y in 0..100 {
            for x in 0..200 {
                reading.set(x, y, [100, 100, 100]);
            }
        }
        for y in 50..54 {
            for x in 250..254 {
                reading.set(x, y, [106, 106, 106]);
            }
        }
        assert!(snapshot.matches_at(&reading, 244, 46, 950, true));
        assert!(snapshot.found_in(&reading, (0, 0), 950, true));
    }

    #[test]
    fn with_the_background_ignored_a_moved_outlined_mark_beats_a_flat_stretch() {
        // Review of #220, round 4, its case: the outlined grey square, moved,
        // on a dark page, beside a wide stretch of its own grey.
        let square = |page: &mut Plain, left: u32, top: u32| {
            for y in top..top + 100 {
                for x in left..left + 100 {
                    let outline = x == left || x == left + 99 || y == top || y == top + 99;
                    page.set(x, y, if outline { [0, 0, 0] } else { [100, 100, 100] });
                }
            }
        };
        let mut taken = Plain::filled(220, 220, [240, 240, 240]);
        square(&mut taken, 50, 50);
        let snapshot = Detail::of(&taken, (0, 0), (220, 220));
        let mut reading = Plain::filled(700, 250, [30, 30, 30]);
        for y in 0..250 {
            for x in 0..400 {
                reading.set(x, y, [100, 100, 100]);
            }
        }
        square(&mut reading, 520, 70);
        assert!(snapshot.matches_at(&reading, 470, 20, 950, true));
        assert!(snapshot.found_in(&reading, (0, 0), 950, true));
    }

    #[test]
    fn with_the_background_ignored_stronger_look_alikes_do_not_hide_the_mark() {
        // Review of #220, round 5, its case: forty grey squares a little
        // lighter than the mark, each in a black frame, and the exact mark on
        // a page only ten levels darker than it. Every look-alike outranked
        // the mark on any score of its edge; checked by the rule, they fail
        // and the mark is found (the founder's decision of 2026-12-17).
        let mut taken = Plain::filled(16, 12, [240, 240, 240]);
        for y in 4..8 {
            for x in 6..10 {
                taken.set(x, y, [100, 100, 100]);
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (16, 12));
        let mut reading = Plain::filled(400, 100, [90, 90, 90]);
        for row in 0..5 {
            for column in 0..8 {
                let (left, top) = (12 + 24 * column, 8 + 18 * row);
                for y in top - 1..top + 5 {
                    for x in left - 1..left + 5 {
                        reading.set(x, y, [0, 0, 0]);
                    }
                }
                for y in top..top + 4 {
                    for x in left..left + 4 {
                        reading.set(x, y, [110, 110, 110]);
                    }
                }
            }
        }
        // The mark, a tint off, so that all forty come before it by colour:
        // on a shortlist of the nearest it would not be (round 11).
        for y in 46..50 {
            for x in 360..364 {
                reading.set(x, y, [100, 100, 124]);
            }
        }
        let scores = snapshot.scores(&reading, true, 950);
        let of_the_mark = scores.iter().find(|&&(_, x, y)| (x, y) == (360, 46));
        let of_the_mark = of_the_mark.map_or(0.0, |&(score, _, _)| score);
        let nearer = scores.iter().filter(|s| s.0 < of_the_mark).count();
        assert!(nearer >= 40, "{nearer} places nearer than the mark");
        assert!(snapshot.matches_at(&reading, 354, 42, 950, true));
        assert!(snapshot.found_in(&reading, (0, 0), 950, true));
    }

    #[test]
    fn with_the_background_ignored_a_worn_mark_is_still_found() {
        // A mark with four of its hundred pixels far off, within the 5% a
        // match at 95% allows: the search must not leave it out for the
        // size of those differences.
        let mut taken = Plain::filled(30, 30, [240, 240, 240]);
        for y in 10..20 {
            for x in 10..20 {
                taken.set(x, y, [100, 100, 100]);
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (30, 30));
        let mut reading = Plain::filled(200, 120, [30, 30, 30]);
        for y in 70..80 {
            for x in 130..140 {
                reading.set(x, y, [100, 100, 100]);
            }
        }
        for (x, y) in [(131, 71), (135, 74), (137, 77), (133, 78)] {
            reading.set(x, y, [255, 255, 255]);
        }
        assert!(snapshot.matches_at(&reading, 120, 60, 950, true));
        assert!(snapshot.found_in(&reading, (0, 0), 950, true));
    }

    #[test]
    fn a_search_stopped_at_its_cap_goes_on_where_it_stopped() {
        // Review of #220, round 6, finding 1: a page of a fine pattern nearer
        // the mark's colour than the mark itself, which comes first,
        // searched with a cap that stops each search after a few hundred
        // positions. Each search of the same picture goes on from the last,
        // and one finds the mark; started from the beginning each time,
        // none would.
        let mut taken = Plain::filled(16, 12, [240, 240, 240]);
        for y in 4..8 {
            for x in 6..10 {
                taken.set(x, y, [100, 100, 100]);
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (16, 12));
        let mut reading = Plain::filled(400, 100, [99, 99, 99]);
        for y in 0..100 {
            for x in 0..400 {
                if (x + y) % 2 == 0 {
                    reading.set(x, y, [107, 107, 107]);
                }
            }
        }
        for y in 46..50 {
            for x in 360..364 {
                reading.set(x, y, [106, 106, 106]);
            }
        }
        for y in 45..51 {
            for x in [359, 364] {
                reading.set(x, y, [20, 20, 20]);
            }
        }
        for x in 359..365 {
            for y in [45, 50] {
                reading.set(x, y, [20, 20, 20]);
            }
        }
        let budget = 100_000;
        let first = snapshot.search_capped(&reading, (0, 0), 950, true, 0, budget);
        let super::Search::Unfinished(mut from) = first else {
            unreachable!("the cap stops the first search: {first:?}");
        };
        assert_eq!(
            snapshot.search_capped(&reading, (0, 0), 950, true, 0, budget),
            first,
            "from the beginning, the same stop",
        );
        let mut searches = 1;
        loop {
            match snapshot.search_capped(&reading, (0, 0), 950, true, from, budget) {
                super::Search::Found => break,
                super::Search::Unfinished(checked) => {
                    assert!(checked > from, "each search gets further");
                    from = checked;
                }
                super::Search::Absent => unreachable!("the mark is there"),
            }
            searches += 1;
            assert!(searches < 1_000, "found in the end");
        }
        assert!(searches > 1);
    }

    #[test]
    fn a_flat_page_of_the_marks_colour_costs_no_search() {
        // Review of #220, round 9, finding 3: thousands of places match the
        // mark and have no edge. Each is left out by the contrast round it,
        // at the default similarity and at the lowest, so even a search that
        // may read next to nothing answers at once.
        let snapshot = snapshot_of_a_bar();
        let flat = Plain::filled(300, 200, [220, 30, 30]);
        let ranked = || super::TEST_RANKINGS.with(std::cell::Cell::get);
        let before = ranked();
        for similarity in [950, 10] {
            assert_eq!(
                snapshot.search_capped(&flat, (5, 5), similarity, true, 0, 1),
                super::Search::Absent
            );
        }
        // Nor is it ranked, which is what a search costs most (round 12).
        assert_eq!(ranked(), before);
        // One mark-coloured shape on it, and it is.
        let mut shaped = flat;
        shaped.set(100, 100, PAGE);
        assert_eq!(
            snapshot.search_capped(&shaped, (5, 5), 950, true, 0, 1),
            super::Search::Absent
        );
        assert_eq!(ranked(), before + 1);
    }

    #[test]
    fn no_place_the_edge_rule_accepts_is_left_out_by_its_contrast() {
        // The contrast count may only leave out what the edge rule refuses.
        // A busy page of few colours, so that every kind of place turns up,
        // also at its borders, with nothing hidden and with a window over it.
        // The bar whole, and cut off by the snapshot's border.
        for snapshot in [snapshot_of_a_bar(), snapshot_of_a_cut_off_bar()] {
            contrast_leaves_out_only_what_the_edge_rule_refuses(&snapshot);
        }
    }

    fn contrast_leaves_out_only_what_the_edge_rule_refuses(snapshot: &Detail) {
        let (left, top, width, height) = snapshot.mark_box;
        let mut state = 7_u32;
        for case in 0..40 {
            let mut page = Plain::filled(24, 16, PAGE);
            for y in 0..16 {
                for x in 0..24 {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    if (state >> 24) % 40 < case {
                        page.set(x, y, [220, 30, 30]);
                    }
                }
            }
            page.hidden[30] = case % 2 == 1;
            let contrast = super::Contrast::of(&page, 1);
            for similarity in [10_u16, 300, 600] {
                for y in 0..=16 - height {
                    for x in 0..=24 - width {
                        let origin = (
                            i64::from(x) - i64::from(left),
                            i64::from(y) - i64::from(top),
                        );
                        let holds =
                            snapshot.edge_holds(&page, origin, u64::from(similarity), &mut 0);
                        assert!(
                            !holds || snapshot.may_stand_out(&contrast, x, y, similarity),
                            "case {case}, {similarity} at ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_mark_with_one_side_to_be_seen_is_not_left_out_by_its_contrast() {
        // One of UP-TAKE's windows, of the bar's own colour, lies round the
        // bar on all sides but the left: four pairs are all there is to
        // judge, all four hold, and too few differ for a whole outline.
        let snapshot = snapshot_of_a_bar();
        let mut reading = Plain::filled(60, 40, [30, 40, 70]);
        for y in 10..30 {
            for x in 30..60 {
                reading.set(x, y, [220, 30, 30]);
                let on_bar = (30..40).contains(&x) && (18..22).contains(&y);
                reading.hidden[(y * 60 + x) as usize] = !on_bar;
            }
        }
        assert!(snapshot.found_in(&reading, (5, 5), 950, true));
    }

    #[test]
    fn a_cut_out_picture_is_found_on_any_background_and_on_none() {
        // Roadmap 1.77: a PNG of the green checkmark on nothing. Its hidden
        // colours (black, as programs write them) count for nothing, and it
        // is searched for by its mark whatever the switch says.
        let mut file = Plain::filled(24, 18, [0, 0, 0]);
        file.checkmark(3, 2, GREEN);
        let opaque = |&c: &[u8; 3]| if c == GREEN { 255 } else { 0 };
        let alpha = file.colour.iter().map(opaque).collect();
        let snapshot = Detail::of(&file, (0, 0), (24, 18)).cut_out(alpha);
        for page in [PAGE, [30, 40, 70], [0, 0, 0]] {
            let mut reading = Plain::filled(120, 90, page);
            assert!(!snapshot.found_in(&reading, (0, 0), 950, false), "{page:?}");
            reading.checkmark(71, 43, GREEN);
            for switch in [false, true] {
                assert!(snapshot.found_in(&reading, (0, 0), 950, switch), "{page:?}");
            }
        }
        // A page of its own colour is not it.
        let flat = Plain::filled(120, 90, GREEN);
        assert!(!snapshot.found_in(&flat, (0, 0), 950, false));
    }

    /// A grey 10 by 4 bar at the bottom of a 10 by 14 snapshot whose border
    /// cuts it off on three sides.
    fn snapshot_of_a_cut_off_bar() -> Detail {
        let mut taken = Plain::filled(10, 14, PAGE);
        for y in 10..14 {
            for x in 0..10 {
                taken.set(x, y, [100, 100, 100]);
            }
        }
        Detail::of(&taken, (0, 0), (10, 14))
    }

    #[test]
    fn a_mark_the_snapshot_cut_off_is_found_with_its_known_side_out_of_sight() {
        // Review of #220, round 10, finding 1, its case: the bar at the very
        // top of the area, where the one side the snapshot knows is outside.
        let snapshot = snapshot_of_a_cut_off_bar();
        for top in [0, 1, 8] {
            let mut reading = Plain::filled(16, 12, [30, 30, 30]);
            for y in top..top + 4 {
                for x in 3..13 {
                    reading.set(x, y, [100, 100, 100]);
                }
            }
            assert!(snapshot.found_in(&reading, (0, 0), 950, true), "at {top}");
        }
        for (width, height) in [(16, 12), (10, 4), (40, 40)] {
            let flat = Plain::filled(width, height, [100, 100, 100]);
            assert!(!snapshot.found_in(&flat, (0, 0), 950, true));
        }
    }

    /// A 30 by 30 page with a 10 by 4 red bar at (10, 13), kept from five
    /// pixels in, as a snapshot is.
    fn snapshot_of_a_bar() -> Detail {
        let mut taken = Plain::filled(30, 30, PAGE);
        bar(&mut taken, 10, 13);
        Detail::of(&taken, (5, 5), (20, 20))
    }

    fn bar(page: &mut Plain, left: u32, top: u32) {
        for y in top..top + 4 {
            for x in left..left + 10 {
                page.set(x, y, [220, 30, 30]);
            }
        }
    }

    #[test]
    fn with_the_background_ignored_the_mark_is_found_at_the_areas_edges() {
        // Review of #220, round 7, finding 3, its case: the bar at the very
        // edge, where the snapshot's own background would lie outside.
        let snapshot = snapshot_of_a_bar();
        for (left, top) in [(0, 13), (20, 13), (10, 0), (10, 26), (0, 0), (20, 26)] {
            let mut reading = Plain::filled(30, 30, [30, 40, 70]);
            bar(&mut reading, left, top);
            assert!(
                snapshot.found_in(&reading, (5, 5), 950, true),
                "at ({left}, {top})"
            );
            assert!(!snapshot.found_in(&reading, (5, 5), 950, false));
        }
        // And in an area smaller than the snapshot, but not than the bar.
        let mut small = Plain::filled(14, 8, [30, 40, 70]);
        bar(&mut small, 2, 3);
        assert!(snapshot.found_in(&small, (5, 5), 950, true));
        // An area exactly the mark's size, with none of its background to be
        // seen (round 8, finding 2): a bar of two colours is told by the line
        // between them, and a page of either colour is not it.
        let halves = |page: &mut Plain, left: u32, top: u32| {
            bar(page, left, top);
            for y in top..top + 4 {
                for x in left + 5..left + 10 {
                    page.set(x, y, [30, 30, 220]);
                }
            }
        };
        let mut taken = Plain::filled(30, 30, PAGE);
        halves(&mut taken, 10, 13);
        let two = Detail::of(&taken, (5, 5), (20, 20));
        let mut exact = Plain::filled(10, 4, PAGE);
        halves(&mut exact, 0, 0);
        assert!(two.found_in(&exact, (5, 5), 950, true));
        for page in [[220, 30, 30], [30, 30, 220]] {
            let flat = Plain::filled(10, 4, page);
            assert!(!two.found_in(&flat, (5, 5), 500, true), "{page:?}");
            assert!(!two.found_in(&flat, (5, 5), 950, true), "{page:?}");
        }
        // A page of the bar's colour alone still holds nothing.
        let flat = Plain::filled(30, 30, [220, 30, 30]);
        assert!(!snapshot.found_in(&flat, (5, 5), 950, true));
    }

    #[test]
    fn with_the_switch_off_a_place_no_candidate_has_is_found() {
        // Review of #220, round 7, finding 4, its case: the place one to the
        // right of the best-ranked one matches by the rule, but is no
        // candidate, being next to it. Compared with the candidates alone
        // the snapshot was not found; since every place is looked at, it is.
        let level = |x: u32| [(20 + 8 * x) as u8; 3];
        let mut taken = Plain::filled(21, 10, PAGE);
        let mut reading = Plain::filled(22, 10, PAGE);
        for y in 0..10 {
            reading.set(0, y, [12; 3]);
            for x in 0..21 {
                taken.set(x, y, level(x));
                reading.set(x + 1, y, level(x));
            }
            reading.set(21, y, [174; 3]);
        }
        let snapshot = Detail::of(&taken, (0, 0), (21, 10));
        assert!(snapshot.matches_at(&reading, 1, 0, 950, false));
        assert_eq!(snapshot.candidates(&reading), [(0, 0)]);
        assert!(snapshot.found_in(&reading, (0, 0), 950, false));
    }

    /// Numbers with no pattern the search could lean on.
    fn numbers(seed: u32) -> impl FnMut(u32) -> u32 {
        let mut state = seed;
        move |below| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below
        }
    }

    /// The search answers what comparing every place by the rule answers,
    /// switch on and off: also for a snapshot worn by exactly what its
    /// similarity allows, in one corner or all over, and with part of the
    /// reading hidden.
    #[test]
    fn the_search_finds_what_the_rule_finds() {
        let (mut found, mut absent) = (0, 0);
        for seed in 0..120 {
            let mut next = numbers(seed);
            let (w, h) = (24 + next(20), 20 + next(16));
            let mut taken = Plain::filled(w, h, PAGE);
            for y in 5..h - 5 {
                for x in 5..w - 5 {
                    if next(3) > 0 {
                        let grey = 20 + next(120) as u8;
                        taken.set(x, y, [grey, grey / 2, 200 - grey]);
                    }
                }
            }
            let snapshot = Detail::of(&taken, (0, 0), (w, h));
            let needed = [950, 900, 700][next(3) as usize];
            let mut reading = Plain::filled(130, 90, PAGE);
            for _ in 0..600 {
                let grey = next(255) as u8;
                reading.set(next(130), next(90), [grey; 3]);
            }
            let (left, top) = (next(130 - w), next(90 - h));
            for y in 0..h {
                for x in 0..w {
                    let at = (y * w + x) as usize;
                    reading.set(left + x, top + y, taken.colour[at]);
                }
            }
            // Of the mark's pixels, as many as may miss, or one more.
            let marks = snapshot.order.marks.clone();
            let may = marks.len() * (1000 - usize::from(needed)) / 1000;
            let gone = may + usize::from(seed % 2 == 1);
            let step = if seed % 4 < 2 {
                1
            } else {
                marks.len() / gone.max(1)
            };
            for &at in marks.iter().step_by(step.max(1)).take(gone) {
                reading.set(left + at % w, top + at / w, [255, 0, 255]);
            }
            if seed % 5 == 0 {
                for x in 0..130 {
                    reading.hidden[(40 * 130 + x) as usize] = true;
                }
            }
            for only_mark in [false, true] {
                let by_rule = (0..=90 - h).any(|y| {
                    (0..=130 - w).any(|x| snapshot.matches_at(&reading, x, y, needed, only_mark))
                });
                assert_eq!(
                    snapshot.found_in(&reading, (0, 0), needed, only_mark),
                    by_rule || (only_mark && snapshot.found_in_by_rank(&reading, needed)),
                    "seed {seed}, only the mark: {only_mark}"
                );
                if by_rule {
                    found += 1;
                } else {
                    absent += 1;
                }
            }
        }
        assert!(found > 40 && absent > 40, "{found} found, {absent} not");
    }

    #[test]
    fn a_mark_mostly_under_a_window_is_found_by_what_shows() {
        // What a window hides is no miss in the sample either.
        let snapshot = snapshot_of_a_checkmark();
        let mut reading = Plain::filled(300, 200, PAGE);
        reading.checkmark(150, 90, GREEN);
        // The window, dark, over all but the mark's last columns.
        for y in 80..120 {
            for x in 140..163 {
                reading.set(x, y, [0, 0, 255]);
                reading.hidden[(y * 300 + x) as usize] = true;
            }
        }
        let by_rule = (0..180).any(|y| {
            (0..280)
                .filter(|x| x + snapshot.width <= 300 && y + snapshot.height <= 200)
                .any(|x| snapshot.matches_at(&reading, x, y, 950, false))
        });
        assert!(by_rule);
        assert!(snapshot.found_in(&reading, (0, 0), 950, false));
    }

    #[test]
    fn an_ordinary_page_is_searched_without_ranking_it() {
        // What made a search cost several times what the squares' did.
        let ranked = || super::TEST_RANKINGS.with(std::cell::Cell::get);
        let snapshot = snapshot_of_a_checkmark();
        let mut next = numbers(3);
        let mut page = Plain::filled(400, 300, PAGE);
        for _ in 0..9_000 {
            let grey = next(255) as u8;
            page.set(next(400), next(300), [grey; 3]);
        }
        let before = ranked();
        assert!(!snapshot.found_in(&page, (0, 0), 950, false));
        assert!(!snapshot.found_in(&page, (0, 0), 950, true));
        assert_eq!(ranked(), before);
    }

    #[test]
    fn with_the_switch_off_a_search_past_its_cap_goes_on() {
        // A page of pictures that differ from the snapshot by a little more
        // than it may, and the snapshot itself last, in worse shape by the
        // ranking than all of them.
        let mut taken = Plain::filled(20, 20, PAGE);
        for y in 5..15 {
            for x in 5..15 {
                taken.set(x, y, [100; 3]);
            }
        }
        let snapshot = Detail::of(&taken, (0, 0), (20, 20));
        let mut reading = Plain::filled(400, 200, PAGE);
        for at in 0..120_u32 {
            let (left, top) = (at % 15 * 26, at / 15 * 24);
            for y in 5..15 {
                for x in 5..15 {
                    reading.set(left + x, top + y, [100; 3]);
                }
            }
            // Six of its hundred pixels a little off; the last one has five
            // of them far off instead.
            let last = at == 119;
            for x in 5..if last { 10 } else { 11 } {
                let grey = if last { 0 } else { 109 };
                reading.set(left + x, top + 5, [grey; 3]);
            }
        }
        assert!(snapshot.matches_at(&reading, 14 * 26, 7 * 24, 950, false));
        let mut from = 0;
        let mut goes = 0;
        loop {
            let found = snapshot.search_capped(&reading, (0, 0), 950, false, from, 2_000);
            goes += 1;
            match found {
                super::Search::Unfinished(place) => {
                    assert!(place > from, "go {goes} got no further than {from}");
                    from = place;
                }
                found => {
                    assert_eq!(found, super::Search::Found);
                    break;
                }
            }
        }
        assert!(goes > 1, "the cap was never reached");
    }

    #[test]
    fn a_sample_gives_up_only_what_cannot_match() {
        use super::too_many;
        // None may miss: one does.
        assert_eq!(too_many(24, 0), 1);
        // Everything may miss: no count gives up.
        assert_eq!(too_many(24, 1000), 25);
        // Too few to tell anything at 5%.
        assert_eq!(too_many(4, 50), 5);
        // The chance that a place with exactly 5% of misses is given up at
        // each count looked at, by the binomial itself.
        for (count, given_up) in super::stops(1024, 50) {
            let mut term = 0.95_f64.powi(count as i32);
            let mut below = 0.0;
            let mut above = 0.0;
            for k in 0..=count {
                if k < given_up {
                    below += term;
                } else {
                    above += term;
                }
                term *= (count - k) as f64 / (k + 1) as f64 * 0.05 / 0.95;
            }
            assert!(above <= 1e-12, "{count}: {above} (and {below})");
        }
    }

    #[test]
    fn a_reading_smaller_than_the_snapshot_holds_nothing() {
        let snapshot = snapshot_of_a_checkmark();
        let reading = Plain::filled(20, 20, PAGE);
        assert!(!snapshot.found_in(&reading, (0, 0), 950, false));
    }
}

/// Review of `#220`, round 18: a red bar on green, both of brightness 76,
/// is a mark of 80 pixels on a background, not a mark of 400 pixels.
#[test]
fn a_background_of_the_marks_brightness_is_still_the_background() {
    let (red, green) = ([255, 0, 0], [0, 130, 0]);
    assert_eq!(
        luma(red[0], red[1], red[2]),
        luma(green[0], green[1], green[2])
    );
    let mut colour = vec![green; 400];
    for y in 6..14 {
        for x in 5..15 {
            colour[y * 20 + x] = red;
        }
    }
    let level: Vec<u8> = colour.iter().map(|c| luma(c[0], c[1], c[2])).collect();
    let marked = marks(&level, &colour, &vec![true; 400]);
    assert_eq!(marked.iter().filter(|&&m| m).count(), 80);
    assert!(marked[6 * 20 + 5] && !marked[0]);
}

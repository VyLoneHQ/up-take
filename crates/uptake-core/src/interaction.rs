//! What part of an area a pointer grabs, and how dragging that part moves the
//! area's bounds (roadmap task 1.6).
//!
//! This is the geometry half of area lifecycle — deliberately pure, so the
//! rules that decide "you grabbed the south-east corner, not the body" are unit
//! tested rather than discovered on a rig. The Win32 half (which button, when,
//! and swallowing it) lives in `placement`, and the two meet at
//! [`handle_at`].
//!
//! # Why an area's own chrome is hit-tested here rather than in the WebView
//!
//! The overlay is **click-through whenever it is visible** (ADR-0014), so the
//! WebView never receives a mouse event and a close button rendered as a DOM
//! element could never be clicked. Every control an area appears to have is
//! therefore a *rectangle Rust knows about*, hit-tested against the coordinates
//! the placement mouse hook reports; the WebView only draws it. Anything that
//! looks interactive on screen must have a match here or it is decoration
//! pretending to be a control.
//!
//! # Sizes are physical pixels, and adapt to small areas
//!
//! The bands below are physical device pixels, which is the space the hook
//! reports in. They are also *capped by the area's own size*: a fixed 8 px
//! resize band around a 20 px-tall area would leave no body to grab it by, so
//! every band shrinks with the area rather than swallowing it. This is why the
//! spans are functions and not constants.
//!
//! Since [`MIN_AREA_SPAN`] was raised to 72 those caps no longer bind for any
//! area the app can actually produce — every control is at full size at the
//! minimum. They are kept deliberately: they are what makes "the controls always
//! fit" true by construction rather than by an arithmetic argument that would
//! silently expire the next time a constant moves.

use crate::geometry::{Point, Rect};

/// The smallest an area may be on either axis, in physical pixels.
///
/// 10 px, a "has a point" floor rather than the old "can be closed" floor.
/// Small enough that a deliberately tiny selection — a word to OCR, a single
/// icon — is a legitimate area; large enough that a stray click or a one-pixel
/// twitch does not leave a speck on the screen that is fiddly to grab. Below
/// [`CHROME_INSIDE_SPAN`] such an area is still dismissable, because its close
/// control sits *outside* it, so the reason the floor used to be 72 is gone; 10
/// is about whether an area that small is worth having, not whether it can be
/// removed.
///
/// A resize clamps to this rather than refusing, so shrinking an area stops at
/// the floor instead of the drag appearing to break. Creating one smaller is
/// refused outright ([`is_placeable`]).
pub const MIN_AREA_SPAN: u32 = 10;

/// The span, on both axes, at or above which an area's chrome is drawn
/// **inside** it rather than outside.
///
/// # Why there are two placements rather than one
///
/// Areas are persistent and often sit packed together, so for an ordinary area
/// the close control belongs tucked inside its own corner, where it can never
/// overlap the area next door. That stops working once the area approaches the
/// size of the control: chrome inside would cover the very thing being captured,
/// and below a point it does not fit at all. Small areas therefore put their
/// chrome just outside, which is what lets the minimum size be one pixel.
///
/// # Why this number
///
/// An inside control starts shrinking when the area falls below twice its own
/// size — 36 px, from the halving cap in [`close_control`]. 50 keeps headroom
/// above that floor, so the control is never drawn at a reduced size and a
/// resize does not sit oscillating on the boundary.
///
/// **This is a threshold, not a limit.** Nothing is forbidden below it.
pub const CHROME_INSIDE_SPAN: u32 = 50;

/// How wide the grab band along an area's edge is, before adapting to size.
const RESIZE_BAND: u32 = 8;

/// How large the close control is, before adapting to size.
const CLOSE_SPAN: u32 = 18;

/// How thick the grab bar is. [ADR-0028](../../../Projects/UP-TAKE/DECISIONS/ADR-0028-grabbable-chrome-for-a-pass-through-area.md)
/// D1.
///
/// The same 18 px as [`CLOSE_SPAN`], and that is a decision rather than a
/// coincidence: both are outside chrome aimed at by the same pointer at the same
/// distance from the same edge, so a bar thinner than the close control would be
/// the harder target of the two while being the one meant to be *easier* to hit
/// than a hairline border. They are separate constants because a later change to
/// one must not silently move the other.
const BAR_SPAN: u32 = 18;

/// How far a small area's resize band reaches **outside** its border.
/// [ADR-0056](../../../Projects/UP-TAKE/DECISIONS/ADR-0056-a-small-area-resizes-by-its-border.md).
///
/// The founder's decision of 2026-12-16: below [`CHROME_INSIDE_SPAN`] the band
/// straddles the edge, 4 px out and 4 px in, as Windows does for window edges,
/// so most of a small area stays free to move it. The outside half never
/// shrinks: it takes nothing from the area.
const SMALL_BAND_OUTSIDE: u32 = 4;

/// How far a small area's resize band reaches **inside** its border, before
/// adapting to size. ADR-0056; see [`SMALL_BAND_OUTSIDE`].
const SMALL_BAND_INSIDE: u32 = 4;

/// Which part of an area a point falls on.
///
/// Order of precedence is decided in [`handle_at`], not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// The close control: dismisses the area (PRODUCT-VISION §4.3 — closing one
    /// area is a deliberate gesture with its own control, never `Esc`).
    Close,
    /// An edge or corner: drag to resize from that side.
    Resize(Resize),
    /// Anywhere else inside: drag to move the whole area.
    Body,
    /// The grab bar outside the area's top (or bottom) edge: drag to move the
    /// whole area, exactly as [`Handle::Body`] does.
    ///
    /// # Why a second move grab rather than widening `Body`
    ///
    /// `Body` is *the area's own rectangle*, and a pass-through area's rectangle
    /// is precisely what it gives away
    /// ([ADR-0024](../../../Projects/UP-TAKE/DECISIONS/ADR-0024-direct-manipulation-in-living.md)
    /// §2). Every rule that distinguishes chrome from body is written as
    /// "is it `Body`?", which covers [`is_chrome_at`] here,
    /// `AreaStore::grab_test` in `area`, and the region list they must agree
    /// with. So a bar reported as
    /// `Body` would be filtered out for the one kind of area it exists to
    /// rescue. As a distinct variant it is chrome by construction, and every one
    /// of those rules admits it without being edited.
    ///
    /// It is a separate variant rather than `Resize`-like data on `Body` for the
    /// same reason: the callers that turn a handle into a gesture and into a
    /// cursor shape are exhaustive matches, so this variant makes them fail to
    /// compile until each has said what a bar grab means. Roadmap 1.27's record
    /// of *two call sites that must move together or neither does* is why that
    /// is worth a variant.
    Bar,
}

/// Which edge or corner a resize is anchored to. The *other* side stays put.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resize {
    /// Top edge.
    North,
    /// Bottom edge.
    South,
    /// Right edge.
    East,
    /// Left edge.
    West,
    /// Top-right corner.
    NorthEast,
    /// Top-left corner.
    NorthWest,
    /// Bottom-right corner.
    SouthEast,
    /// Bottom-left corner.
    SouthWest,
}

impl Resize {
    /// Whether this resize moves the given edge.
    const fn moves_north(self) -> bool {
        matches!(self, Self::North | Self::NorthEast | Self::NorthWest)
    }
    const fn moves_south(self) -> bool {
        matches!(self, Self::South | Self::SouthEast | Self::SouthWest)
    }
    const fn moves_west(self) -> bool {
        matches!(self, Self::West | Self::NorthWest | Self::SouthWest)
    }
    const fn moves_east(self) -> bool {
        matches!(self, Self::East | Self::NorthEast | Self::SouthEast)
    }
}

/// Whether this area is small enough that its chrome goes outside it.
#[must_use]
pub fn chrome_is_outside(bounds: Rect) -> bool {
    bounds.size.width < CHROME_INSIDE_SPAN || bounds.size.height < CHROME_INSIDE_SPAN
}

/// An area's resize band: how far it reaches inside the border and how far
/// outside it, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Band {
    /// Inside the border. Never under 1, and never more than a third of the
    /// area's shorter side, so a body is always left to move it by.
    inside: i64,
    /// Outside the border. `0` for an area of [`CHROME_INSIDE_SPAN`] or more.
    outside: i64,
}

/// The resize band of this area.
///
/// Extracted from [`handle_at`] rather than duplicated, because
/// [`chrome_rects`] and [`grab_bar`] have to describe the *same* band or they
/// disagree about where an area can be grabbed — the exact class of drift
/// `hit_testing_and_the_region_list_agree` exists to catch.
///
/// # Two shapes, one rule
///
/// An area of [`CHROME_INSIDE_SPAN`] or more has its band inside, 8 px. A
/// smaller one has it straddling the border, 4 px out and 4 px in
/// ([ADR-0056](../../../Projects/UP-TAKE/DECISIONS/ADR-0056-a-small-area-resizes-by-its-border.md),
/// which replaced ADR-0028 D4's four midpoint handles). Both are the same band
/// with a different `outside`, so every rule below is written once.
fn resize_band(bounds: Rect) -> Band {
    let (cap, outside) = if chrome_is_outside(bounds) {
        (SMALL_BAND_INSIDE, SMALL_BAND_OUTSIDE)
    } else {
        (RESIZE_BAND, 0)
    };
    Band {
        inside: i64::from(
            cap.min(bounds.size.width / 3)
                .min(bounds.size.height / 3)
                .max(1),
        ),
        outside: i64::from(outside),
    }
}

/// The rectangle an area answers the pointer in: its bounds grown by the
/// outside half of its resize band. The bounds themselves for an area of
/// [`CHROME_INSIDE_SPAN`] or more.
///
/// The close control and the grab bar lie outside this and are tested on
/// their own; this is the area plus its border.
#[must_use]
pub fn reach(bounds: Rect) -> Rect {
    let out = resize_band(bounds).outside;
    Rect::new(
        clamp_to_i32(i64::from(bounds.origin.x) - out),
        clamp_to_i32(i64::from(bounds.origin.y) - out),
        clamp_to_u32(i64::from(bounds.size.width) + 2 * out),
        clamp_to_u32(i64::from(bounds.size.height) + 2 * out),
    )
}

/// The monitor an area's outside chrome is placed against: the one holding its
/// top-right pixel.
///
/// Factored out of [`close_control`] when [`grab_bar`] needed the same answer.
/// Two chrome surfaces disagreeing about which screen an area is *on* would put
/// them on different monitors, and `index_at` rather than a local `find` because
/// this repository already keeps one containment rule for exactly this reason
/// (`I-30`, `I-31`).
fn chrome_home(bounds: Rect, monitors: &[Rect]) -> Option<Rect> {
    let home_pixel = Point::new(clamp_to_i32(bounds.right() - 1), bounds.origin.y);
    crate::geometry::index_at(monitors.iter().copied(), home_pixel).map(|index| monitors[index])
}

/// The first candidate that lands on a screen, the area's own monitor first,
/// then the desktop.
///
/// Two passes, in that order, because a candidate that fits on a *neighbouring*
/// monitor reads as the chrome having wandered off when the area merely sits
/// near an internal seam. [`close_control`]'s doc carries the full argument;
/// this is that loop, shared rather than copied.
fn first_fitting(candidates: &[Rect], home: Option<Rect>, monitors: &[Rect]) -> Option<Rect> {
    for require_home in [true, false] {
        for &candidate in candidates {
            let fits = if require_home {
                home.is_some_and(|h| h.intersection(candidate) == Some(candidate))
            } else {
                is_on_desktop(candidate, monitors)
            };
            if fits {
                return Some(candidate);
            }
        }
    }
    None
}

/// The grab bar: a move target for an area whose body is not one
/// ([ADR-0028](../../../Projects/UP-TAKE/DECISIONS/ADR-0028-grabbable-chrome-for-a-pass-through-area.md)
/// D1 and D3).
///
/// Outside the area, running its full width, above the top edge where there is
/// room and below the bottom edge where there is not. `None` means neither
/// placement lands on a screen.
///
/// # Why `None` is a legitimate answer here and is not for the close control
///
/// [`close_control`] falls back to a shrunken control *inside* the area, because
/// an area that cannot be dismissed is permanent for the session. An area that
/// cannot be moved is not permanent. It can still be dismissed, and in
/// `Placement` its body moves it like any other. So the bar has no last resort:
/// where it does not fit, the area behaves exactly as it does today, which is a
/// gap rather than a trap.
///
/// # Why it is flush against the edge rather than nudged one pixel in
///
/// `close_control` overlaps the area's corner by a pixel so the cursor never
/// crosses a seam belonging to neither, and that is a **corner** problem: the
/// diagonal route from the area to the control passes outside both. A bar runs
/// the whole edge, so the row directly below it *is* the area, and there is no
/// seam to cover. Being flush also keeps the drawn rectangle and the hit-tested
/// one identical, where a nudged bar would have to be trimmed for
/// [`chrome_rects`] and drawn untrimmed, which is the F-13 split in miniature.
///
/// # Why it clears the outside half of the resize band
///
/// A small area's north band reaches 4 px above its top edge (ADR-0056). The
/// bar therefore sits that much further out, so the two are contiguous rather
/// than overlapping and neither has to win a precedence argument against the
/// other. On a large area the band has no outside half and the bar is flush.
#[must_use]
pub fn grab_bar(bounds: Rect, monitors: &[Rect]) -> Option<Rect> {
    let clearance = resize_band(bounds).outside;
    let span = i64::from(BAR_SPAN);
    let candidates = [
        Rect::new(
            bounds.origin.x,
            clamp_to_i32(i64::from(bounds.origin.y) - span - clearance),
            bounds.size.width,
            BAR_SPAN,
        ),
        Rect::new(
            bounds.origin.x,
            clamp_to_i32(bounds.bottom() + clearance),
            bounds.size.width,
            BAR_SPAN,
        ),
    ];
    first_fitting(&candidates, chrome_home(bounds, monitors), monitors)
}

/// Every rectangle of an area's **chrome** — the parts that are not its body.
///
/// # What this is for
///
/// [ADR-0024](../../../Projects/UP-TAKE/DECISIONS/ADR-0024-direct-manipulation-in-living.md) §2
/// redefines `Input::PassThrough` from *"invisible to the cursor"* to **"the body
/// passes clicks through; the chrome does not"**. Without that, an area flipped
/// to pass-through — which `Filter` and `Record` are by default — could not be
/// touched at all until the user re-entered PLACEMENT, so making one
/// pass-through stranded it.
///
/// # It must agree with `handle_at`, exactly
///
/// This is the same surface [`handle_at`] reports a non-[`Handle::Body`] answer
/// for, expressed as rectangles instead of as a predicate. The two are derived
/// from one band ([`resize_band`]) precisely so they cannot drift; a point is in
/// one of these rects **iff** `handle_at` there is `Some(Close)` or
/// `Some(Resize(_))`.
///
/// Returns the close control plus the four edge bands. Their union is the ring
/// — the corners are covered twice, which costs a redundant `contains` test and
/// buys not having to special-case eight rects instead of four.
///
/// On an area below [`CHROME_INSIDE_SPAN`] the ring straddles the border, so its
/// bands run along [`reach`] rather than the bounds (ADR-0056). Before that a
/// small area had four outside handles on its edge midpoints (ADR-0028 D4).
///
/// Every area also contributes its [`grab_bar`] when one fits, which is what
/// makes a pass-through area movable in `Living` (ADR-0028 D1/D3).
#[must_use]
pub fn chrome_rects(bounds: Rect, monitors: &[Rect]) -> Vec<Rect> {
    let mut rects = Vec::with_capacity(6);
    rects.push(close_control(bounds, monitors));
    rects.extend(grab_bar(bounds, monitors));
    let band = resize_band(bounds);
    let outer = reach(bounds);
    let thick = clamp_to_u32(band.outside + band.inside);
    let (w, h) = (outer.size.width, outer.size.height);
    // North and south run the full width; east and west the full height. The
    // corners therefore belong to two rects each, which is harmless for a
    // containment test.
    rects.push(Rect::new(outer.origin.x, outer.origin.y, w, thick));
    rects.push(Rect::new(
        outer.origin.x,
        clamp_to_i32(bounds.bottom() - band.inside),
        w,
        thick,
    ));
    rects.push(Rect::new(outer.origin.x, outer.origin.y, thick, h));
    rects.push(Rect::new(
        clamp_to_i32(bounds.right() - band.inside),
        outer.origin.y,
        thick,
        h,
    ));
    rects
}

/// Whether `point` grabs this area's chrome rather than its body — the test a
/// pass-through area's hit test uses (ADR-0024 §2).
///
/// Reads [`handle_at`] rather than [`chrome_rects`] so the authority is the
/// predicate and the rect list is the derived view, not the other way round.
#[must_use]
pub fn is_chrome_at(bounds: Rect, point: Point, monitors: &[Rect]) -> bool {
    matches!(
        handle_at(bounds, point, monitors),
        Some(Handle::Close | Handle::Resize(_) | Handle::Bar)
    )
}

/// The close control's rectangle — inside the area's top-right corner when
/// there is room, otherwise just outside one of its four corners.
///
/// # No gap between the area and the control
///
/// Every placement overlaps the area's corner by one pixel. Without it the
/// control sits corner-to-corner with the area, so the cursor travelling from
/// inside the area to the control crosses a one-pixel seam that belongs to
/// neither — and because the control is only shown while the area is hovered,
/// that seam makes it flicker out of existence exactly as you reach for it.
///
/// # Choosing the outside corner
///
/// Two passes. First the corners are tried against the **area's own monitor** —
/// the one holding its top-right pixel — so a control never jumps to a
/// neighbouring screen when the area is near a shared edge but not at the
/// desktop's outer boundary. Only if none of the four fits on that monitor are
/// they tried against the whole desktop. The top-right is preferred in both
/// passes, matching where the control sits on a large area.
///
/// This matters because the earlier "any monitor will do" rule put the control
/// on the neighbour whenever the area hugged an internal edge, which reads as
/// the control having wandered off. Preferring the home monitor keeps it beside
/// the area it belongs to.
///
/// The last resort — no corner fits anywhere, which takes a degenerate area
/// such as a one-pixel-tall strip spanning a whole monitor — puts the control
/// back inside, shrunk to fit. It may then cover the area, which is ugly; it is
/// still reachable, which is the property that matters.
#[must_use]
pub fn close_control(bounds: Rect, monitors: &[Rect]) -> Rect {
    if !chrome_is_outside(bounds) {
        return Rect::new(
            // `right()` is exclusive, so the control's left edge is `span` back
            // from it. i64 throughout: an area can sit at a negative
            // virtual-desktop coordinate.
            clamp_to_i32(bounds.right() - i64::from(CLOSE_SPAN)),
            bounds.origin.y,
            CLOSE_SPAN,
            CLOSE_SPAN,
        );
    }
    let span = i64::from(CLOSE_SPAN);
    // Each corner is nudged one pixel *into* the area, so the control's near
    // corner overlaps the area's rather than merely touching it — see the note
    // on the gap above. [`grab_bar`] deliberately does **not** do this; its doc
    // says why a bar needs no nudge where a corner control does.
    let top = i64::from(bounds.origin.y) - span + 1;
    let bottom = bounds.bottom() - 1;
    let right = bounds.right() - 1;
    let left = i64::from(bounds.origin.x) - span + 1;
    let candidates = [
        Rect::new(
            clamp_to_i32(right),
            clamp_to_i32(top),
            CLOSE_SPAN,
            CLOSE_SPAN,
        ),
        Rect::new(
            clamp_to_i32(left),
            clamp_to_i32(top),
            CLOSE_SPAN,
            CLOSE_SPAN,
        ),
        Rect::new(
            clamp_to_i32(right),
            clamp_to_i32(bottom),
            CLOSE_SPAN,
            CLOSE_SPAN,
        ),
        Rect::new(
            clamp_to_i32(left),
            clamp_to_i32(bottom),
            CLOSE_SPAN,
            CLOSE_SPAN,
        ),
    ];
    if let Some(fitted) = first_fitting(&candidates, chrome_home(bounds, monitors), monitors) {
        return fitted;
    }
    let inside = CLOSE_SPAN
        .min(bounds.size.width)
        .min(bounds.size.height)
        .max(1);
    Rect::new(
        clamp_to_i32(bounds.right() - i64::from(inside)),
        bounds.origin.y,
        inside,
        inside,
    )
}

/// Which part of `bounds` the point grabs, or `None` if the point is outside
/// the area entirely.
///
/// # Precedence, and the one affordance it costs
///
/// The close control wins over the north-east resize corner they share. Losing
/// one of eight resize handles to an 18 px square is the cheaper trade: the
/// other seven still resize the same rectangle, while a close control that
/// competed with a resize band would be a dismiss gesture that sometimes
/// silently resizes instead — and dismissing is the gesture with no undo.
#[must_use]
pub fn handle_at(bounds: Rect, point: Point, monitors: &[Rect]) -> Option<Handle> {
    // Tested before the bounds check, because on a small area the control is
    // *outside* them: a point that grabs the close control need not be a point
    // inside the area at all.
    if close_control(bounds, monitors).contains(point) {
        return Some(Handle::Close);
    }
    let band = resize_band(bounds);
    if !reach(bounds).contains(point) {
        // The grab bar, and it is reached **only** here, after the reach check
        // has failed.
        //
        // ⚠️ **That ordering is a BELT on top of the braces.** `grab_bar` is
        // placed FLUSH against the reach, so it contains no point inside it to
        // begin with. Flushness is the guarantee; this order is what stops a
        // later nudge, the one `close_control` needs and the bar deliberately
        // does not, from turning into a silent regression. Nudge the bar and
        // reorder the two together and
        // `the_grab_bar_never_takes_a_pixel_of_the_area_itself` fails, which is
        // the case that matters: on a large area the first row is the north
        // resize band, so moving would quietly replace resizing along the whole
        // top edge.
        if grab_bar(bounds, monitors).is_some_and(|bar| bar.contains(point)) {
            return Some(Handle::Bar);
        }
        return None;
    }
    // A point in the reach but outside the bounds is in the band's outside half
    // (ADR-0056), and the distances below are then negative, so it always lands
    // on an edge or a corner. The inside half is capped at a third of the
    // shorter side, so the middle of even a 10 px area is body to move it by.
    let (x, y) = (i64::from(point.x), i64::from(point.y));
    let north = y - i64::from(bounds.origin.y) < band.inside;
    let west = x - i64::from(bounds.origin.x) < band.inside;
    // `right()`/`bottom()` are exclusive, so the last pixel *in* the area is one
    // less: without the `- 1` the band along the far edges would be one pixel
    // narrower than the band along the near ones.
    let south = bounds.bottom() - 1 - y < band.inside;
    let east = bounds.right() - 1 - x < band.inside;
    let resize = match (north, south, east, west) {
        // A corner takes precedence over either edge that forms it: at the
        // meeting point the user means the corner.
        (true, _, true, _) => Some(Resize::NorthEast),
        (true, _, _, true) => Some(Resize::NorthWest),
        (_, true, true, _) => Some(Resize::SouthEast),
        (_, true, _, true) => Some(Resize::SouthWest),
        (true, _, _, _) => Some(Resize::North),
        (_, true, _, _) => Some(Resize::South),
        (_, _, true, _) => Some(Resize::East),
        (_, _, _, true) => Some(Resize::West),
        _ => None,
    };
    Some(resize.map_or(Handle::Body, Handle::Resize))
}

/// Moves an area by a delta, keeping its size exactly.
///
/// Nothing constrains the result to the visible desktop: an area may legitimately
/// sit on a monitor at negative coordinates, and clamping to the current
/// arrangement would fight the display-change handling that already re-fits the
/// overlay when monitors move.
#[must_use]
pub fn move_by(bounds: Rect, dx: i32, dy: i32) -> Rect {
    Rect::new(
        clamp_to_i32(i64::from(bounds.origin.x) + i64::from(dx)),
        clamp_to_i32(i64::from(bounds.origin.y) + i64::from(dy)),
        bounds.size.width,
        bounds.size.height,
    )
}

/// Applies a resize drag of `(dx, dy)` to `bounds`, moving only the edges the
/// [`Resize`] names.
///
/// The opposite edges are fixed, so dragging the west edge right *shrinks* the
/// area rather than moving it. Both axes clamp at [`MIN_AREA_SPAN`]: pushing an
/// edge past its opposite pins it there instead of inverting the rectangle,
/// which is what makes a fast drag through the far edge harmless.
#[must_use]
pub fn resize_by(bounds: Rect, resize: Resize, dx: i32, dy: i32) -> Rect {
    let min = i64::from(MIN_AREA_SPAN);
    let (mut left, mut top) = (i64::from(bounds.origin.x), i64::from(bounds.origin.y));
    let (mut right, mut bottom) = (bounds.right(), bounds.bottom());
    let (dx, dy) = (i64::from(dx), i64::from(dy));

    if resize.moves_west() {
        left = (left + dx).min(right - min);
    }
    if resize.moves_east() {
        right = (right + dx).max(left + min);
    }
    if resize.moves_north() {
        top = (top + dy).min(bottom - min);
    }
    if resize.moves_south() {
        bottom = (bottom + dy).max(top + min);
    }
    Rect::new(
        clamp_to_i32(left),
        clamp_to_i32(top),
        clamp_to_u32(right - left),
        clamp_to_u32(bottom - top),
    )
}

/// Whether a freshly dragged rectangle can become an area.
///
/// Two ways to fail: an empty rectangle (a model invariant — it can never be
/// drawn or hit-tested) and anything below [`MIN_AREA_SPAN`] on either axis (a
/// policy — a speck too small to be worth having). Outside chrome removed the
/// *dismissability* reason for a minimum, not the "is this worth making" one, so
/// a 10 px floor remains while the old 72 px one is gone.
#[must_use]
pub fn is_placeable(bounds: Rect) -> bool {
    bounds.size.width >= MIN_AREA_SPAN && bounds.size.height >= MIN_AREA_SPAN
}

/// How close to a monitor edge an area's own edge must come before it snaps
/// flush, in physical pixels.
///
/// Small enough that deliberate placement a few pixels off an edge is still
/// possible, large enough that "put it against the edge" needs no precision.
/// Raised from 12 after hardware testing found it fussier than it looked; the
/// escape hatch for the remaining cases is holding `Alt`, which suppresses
/// snapping entirely for that drag.
pub const SNAP_DISTANCE: u32 = 15;

/// How much of an area must stay on a monitor, in physical pixels per axis.
pub const MIN_VISIBLE_SPAN: u32 = 48;

/// The monitor an area belongs to: the one it overlaps most, or — when it
/// overlaps none, which is what happens in the gap between mismatched monitors —
/// the one whose centre is nearest.
///
/// Never `None` for a non-empty monitor list, because every caller here needs
/// *some* monitor to reason against and "no answer" would mean leaving an area
/// wherever it landed.
fn host_monitor(bounds: Rect, monitors: &[Rect]) -> Option<Rect> {
    let overlapping = monitors
        .iter()
        .filter_map(|monitor| {
            let overlap = bounds.intersection(*monitor)?;
            Some((
                u64::from(overlap.size.width) * u64::from(overlap.size.height),
                *monitor,
            ))
        })
        .max_by_key(|(area, _)| *area);
    if let Some((_, monitor)) = overlapping {
        return Some(monitor);
    }
    monitors
        .iter()
        .min_by_key(|monitor| centre_distance_squared(bounds, **monitor))
        .copied()
}

/// Squared distance between two rectangles' centres, in i128 so that two
/// far-apart virtual-desktop coordinates cannot overflow the comparison.
fn centre_distance_squared(a: Rect, b: Rect) -> i128 {
    let ax = i128::from(a.origin.x) * 2 + i128::from(a.size.width);
    let ay = i128::from(a.origin.y) * 2 + i128::from(a.size.height);
    let bx = i128::from(b.origin.x) * 2 + i128::from(b.size.width);
    let by = i128::from(b.origin.y) * 2 + i128::from(b.size.height);
    (ax - bx).pow(2) + (ay - by).pow(2)
}

/// Snaps a moved area flush to its monitor's edges when it comes within
/// [`SNAP_DISTANCE`], preserving its size exactly.
///
/// Each axis snaps independently and to at most one edge — the nearer of the
/// two, so an area narrower than the monitor cannot be pulled toward both.
#[must_use]
pub fn snap_move(bounds: Rect, monitors: &[Rect]) -> Rect {
    let Some(monitor) = host_monitor(bounds, monitors) else {
        return bounds;
    };
    let snap = i64::from(SNAP_DISTANCE);
    let dx = nearest_snap(
        i64::from(bounds.origin.x) - i64::from(monitor.origin.x),
        bounds.right() - monitor.right(),
        snap,
    );
    let dy = nearest_snap(
        i64::from(bounds.origin.y) - i64::from(monitor.origin.y),
        bounds.bottom() - monitor.bottom(),
        snap,
    );
    Rect::new(
        clamp_to_i32(i64::from(bounds.origin.x) - dx),
        clamp_to_i32(i64::from(bounds.origin.y) - dy),
        bounds.size.width,
        bounds.size.height,
    )
}

/// The smaller of two edge offsets, if either is within `snap`; `0` otherwise.
fn nearest_snap(near: i64, far: i64, snap: i64) -> i64 {
    let near_hit = near.abs() <= snap;
    let far_hit = far.abs() <= snap;
    match (near_hit, far_hit) {
        (true, true) => {
            if near.abs() <= far.abs() {
                near
            } else {
                far
            }
        }
        (true, false) => near,
        (false, true) => far,
        (false, false) => 0,
    }
}

/// Snaps the edges a resize actually moved flush to the monitor, leaving the
/// fixed edges alone.
///
/// A snap that would take the area below [`MIN_AREA_SPAN`] is dropped rather
/// than clamped: clamping would move the edge somewhere the user did not drag it
/// *and* somewhere it is not flush, which is the worst of both.
#[must_use]
pub fn snap_resize(bounds: Rect, resize: Resize, monitors: &[Rect]) -> Rect {
    let Some(monitor) = host_monitor(bounds, monitors) else {
        return bounds;
    };
    let snap = i64::from(SNAP_DISTANCE);
    let (mut left, mut top) = (i64::from(bounds.origin.x), i64::from(bounds.origin.y));
    let (mut right, mut bottom) = (bounds.right(), bounds.bottom());

    if resize.moves_west() && (left - i64::from(monitor.origin.x)).abs() <= snap {
        left = i64::from(monitor.origin.x);
    }
    if resize.moves_east() && (right - monitor.right()).abs() <= snap {
        right = monitor.right();
    }
    if resize.moves_north() && (top - i64::from(monitor.origin.y)).abs() <= snap {
        top = i64::from(monitor.origin.y);
    }
    if resize.moves_south() && (bottom - monitor.bottom()).abs() <= snap {
        bottom = monitor.bottom();
    }
    let min = i64::from(MIN_AREA_SPAN);
    if right - left < min || bottom - top < min {
        return bounds;
    }
    Rect::new(
        clamp_to_i32(left),
        clamp_to_i32(top),
        clamp_to_u32(right - left),
        clamp_to_u32(bottom - top),
    )
}

/// Whether every pixel of `rect` is covered by some monitor.
///
/// Not "does it touch a monitor" and not "is it inside one": an area straddling
/// the seam between two adjacent monitors is wholly on the desktop even though
/// no single monitor contains it, and that case is ordinary rather than
/// exceptional on a multi-monitor rig.
///
/// Exact rather than approximate. The monitors' own edges are projected onto
/// `rect` to cut it into a grid of cells whose interiors are each either wholly
/// covered or wholly uncovered, and every cell is tested. Testing a handful of
/// sample points instead would pass an area draped over a gap whose corners
/// happen to land on screens — which is precisely the case worth catching.
#[must_use]
pub fn is_on_desktop(rect: Rect, monitors: &[Rect]) -> bool {
    if rect.size.is_empty() {
        return true;
    }
    let (left, right) = (i64::from(rect.origin.x), rect.right());
    let (top, bottom) = (i64::from(rect.origin.y), rect.bottom());

    let mut xs = vec![left, right];
    let mut ys = vec![top, bottom];
    for monitor in monitors {
        for edge in [i64::from(monitor.origin.x), monitor.right()] {
            if edge > left && edge < right {
                xs.push(edge);
            }
        }
        for edge in [i64::from(monitor.origin.y), monitor.bottom()] {
            if edge > top && edge < bottom {
                ys.push(edge);
            }
        }
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();

    for pair_x in xs.windows(2) {
        for pair_y in ys.windows(2) {
            // The cell's midpoint stands for the whole cell: no monitor edge
            // falls strictly inside a cell, so the cell cannot be part covered.
            //
            // `div_euclid`, not `/`. Integer division truncates toward zero, so
            // the midpoint of a cell spanning `[-1, 0)` comes out as `0` — a
            // point outside the cell it is meant to represent, and on the wrong
            // side of the boundary. Every cell at or left of the origin is
            // affected, which on this project's own hardware means the portrait
            // monitor at x < 0. Found by a property test, not by reading.
            let cx = (pair_x[0] + pair_x[1]).div_euclid(2);
            let cy = (pair_y[0] + pair_y[1]).div_euclid(2);
            let centre = Point::new(clamp_to_i32(cx), clamp_to_i32(cy));
            if !monitors.iter().any(|monitor| monitor.contains(centre)) {
                return false;
            }
        }
    }
    true
}

/// Pushes an area back until it sits on real desktop, and returns it unchanged
/// if it already does.
///
/// # The rule
///
/// **An area may not cross a monitor edge that does not continue into another
/// monitor.** Spanning the seam between two adjacent monitors is fine — that is
/// a boundary the desktop continues across. Hanging off the outer edge of the
/// arrangement, or into the dead space beside a shorter monitor, is not.
///
/// # Why this is a correctness rule and not a nicety
///
/// An area left in that dead space cannot be moved back and cannot be dismissed,
/// while still costing memory and compositing — so it is permanent for the
/// session. An earlier version of this function guaranteed something weaker,
/// that the *close control* stayed on a monitor, and the weakness was visible on
/// hardware: because the control sits at the top-right, dragging an area right
/// or up stopped where you would expect, while dragging it left or down let it
/// sail almost entirely off the screen before anything objected.
///
/// The area is only ever *translated*, never resized: a resize would silently
/// change something the user set.
#[must_use]
pub fn contain(bounds: Rect, monitors: &[Rect]) -> Rect {
    if monitors.is_empty() || is_on_desktop(bounds, monitors) {
        return bounds;
    }
    let Some(host) = host_monitor(bounds, monitors) else {
        return bounds;
    };
    // Push in only from the sides whose overhang is genuinely off the desktop,
    // so an area deliberately spanning a seam is not dragged back off it.
    let pushed = move_by(
        bounds,
        clamp_to_i32(uncovered_push_x(bounds, host, monitors)),
        clamp_to_i32(uncovered_push_y(bounds, host, monitors)),
    );
    if is_on_desktop(pushed, monitors) {
        return pushed;
    }
    // One directional push cannot always land an L-shaped overhang on covered
    // ground — a corner can be pulled off one edge and straight onto another.
    // Sitting wholly inside a single monitor always can, and it is a result the
    // user can predict.
    //
    // The monitor is chosen from those large enough to *hold* the area, not from
    // all of them. The host is merely whichever the area overlaps most, and may
    // be the smallest one on the rig; clamping into a monitor too small to
    // contain the area leaves it overhanging exactly as before. That was a real
    // bug here, found by the property test rather than by reading the code.
    let roomy: Vec<Rect> = monitors
        .iter()
        .copied()
        .filter(|monitor| holds(*monitor, bounds))
        .collect();
    if let Some(target) = host_monitor(bounds, &roomy) {
        let inside = clamp_into(bounds, target);
        if is_on_desktop(inside, monitors) {
            return inside;
        }
    }
    // Larger than any monitor, so full coverage is unreachable. Fall back to the
    // weaker promise that still matters: it can be grabbed and dismissed.
    keep_reachable(bounds, host, monitors)
}

/// The horizontal shift that pulls `bounds` off any uncovered overhang.
fn uncovered_push_x(bounds: Rect, host: Rect, monitors: &[Rect]) -> i64 {
    let (left, right) = (i64::from(bounds.origin.x), bounds.right());
    let (host_left, host_right) = (i64::from(host.origin.x), host.right());
    let over_left = left < host_left
        && !is_on_desktop(
            span(left, host_left, i64::from(bounds.origin.y), bounds.bottom()),
            monitors,
        );
    let over_right = right > host_right
        && !is_on_desktop(
            span(
                host_right,
                right,
                i64::from(bounds.origin.y),
                bounds.bottom(),
            ),
            monitors,
        );
    match (over_left, over_right) {
        // Wider than the host with nowhere to spill: align the left edge, the
        // same choice a window manager makes for an oversized window.
        (true, _) => host_left - left,
        (false, true) => host_right - right,
        (false, false) => 0,
    }
}

/// The vertical shift that pulls `bounds` off any uncovered overhang.
fn uncovered_push_y(bounds: Rect, host: Rect, monitors: &[Rect]) -> i64 {
    let (top, bottom) = (i64::from(bounds.origin.y), bounds.bottom());
    let (host_top, host_bottom) = (i64::from(host.origin.y), host.bottom());
    let over_top = top < host_top
        && !is_on_desktop(
            span(i64::from(bounds.origin.x), bounds.right(), top, host_top),
            monitors,
        );
    let over_bottom = bottom > host_bottom
        && !is_on_desktop(
            span(
                i64::from(bounds.origin.x),
                bounds.right(),
                host_bottom,
                bottom,
            ),
            monitors,
        );
    match (over_top, over_bottom) {
        (true, _) => host_top - top,
        (false, true) => host_bottom - bottom,
        (false, false) => 0,
    }
}

/// The rectangle between two x and two y bounds, empty if either pair is
/// inverted.
fn span(left: i64, right: i64, top: i64, bottom: i64) -> Rect {
    Rect::new(
        clamp_to_i32(left),
        clamp_to_i32(top),
        clamp_to_u32(right - left),
        clamp_to_u32(bottom - top),
    )
}

/// Whether a monitor is large enough to contain an area at all.
fn holds(monitor: Rect, bounds: Rect) -> bool {
    monitor.size.width >= bounds.size.width && monitor.size.height >= bounds.size.height
}

/// Translates `bounds` so it lies wholly inside `host`, aligning to the
/// top-left when it is too large to fit.
fn clamp_into(bounds: Rect, host: Rect) -> Rect {
    let dx = axis_contain(
        i64::from(bounds.origin.x),
        bounds.right(),
        i64::from(host.origin.x),
        host.right(),
    );
    let dy = axis_contain(
        i64::from(bounds.origin.y),
        bounds.bottom(),
        i64::from(host.origin.y),
        host.bottom(),
    );
    move_by(bounds, clamp_to_i32(dx), clamp_to_i32(dy))
}

/// The last-resort guarantee for an area too large to place on the desktop at
/// all: keep its close control on the host monitor, and keep enough of its body
/// there to grab.
fn keep_reachable(bounds: Rect, host: Rect, monitors: &[Rect]) -> Rect {
    let visible_x = i64::from(MIN_VISIBLE_SPAN.min(bounds.size.width));
    let visible_y = i64::from(MIN_VISIBLE_SPAN.min(bounds.size.height));
    let mut dx = axis_push(
        i64::from(bounds.origin.x),
        bounds.right(),
        i64::from(host.origin.x),
        host.right(),
        visible_x,
    );
    let mut dy = axis_push(
        i64::from(bounds.origin.y),
        bounds.bottom(),
        i64::from(host.origin.y),
        host.bottom(),
        visible_y,
    );
    // The close control decides ties: an area that can be reached but not closed
    // is still permanent.
    let control = close_control(bounds, monitors);
    dx += axis_contain(
        i64::from(control.origin.x) + dx,
        control.right() + dx,
        i64::from(host.origin.x),
        host.right(),
    );
    dy += axis_contain(
        i64::from(control.origin.y) + dy,
        control.bottom() + dy,
        i64::from(host.origin.y),
        host.bottom(),
    );
    move_by(bounds, clamp_to_i32(dx), clamp_to_i32(dy))
}

/// The shift needed so at least `visible` of `[low, high)` overlaps
/// `[bound_low, bound_high)`. Zero when it already does.
fn axis_push(low: i64, high: i64, bound_low: i64, bound_high: i64, visible: i64) -> i64 {
    if high < bound_low + visible {
        return bound_low + visible - high;
    }
    if low > bound_high - visible {
        return bound_high - visible - low;
    }
    0
}

/// The shift needed so `[low, high)` lies wholly inside `[bound_low, bound_high)`.
/// Zero when it already does. When it cannot fit, the low edge wins — for the
/// close control that keeps its clickable corner on screen.
fn axis_contain(low: i64, high: i64, bound_low: i64, bound_high: i64) -> i64 {
    if high > bound_high {
        let shifted = bound_high - high;
        if low + shifted < bound_low {
            return bound_low - low;
        }
        return shifted;
    }
    if low < bound_low {
        return bound_low - low;
    }
    0
}

/// Everything a committed move or resize must satisfy: snap to the edges, then
/// guarantee reachability.
///
/// Snapping runs first on purpose. Doing it the other way round would let a snap
/// pull an area back off the edge that [`contain`] had just rescued it from,
/// which would make the guarantee conditional on the order two features happened
/// to run in.
#[must_use]
pub fn settle_move(bounds: Rect, monitors: &[Rect]) -> Rect {
    contain(snap_move(bounds, monitors), monitors)
}

/// [`settle_move`] for a resize: the snap follows the dragged edges.
#[must_use]
pub fn settle_resize(bounds: Rect, resize: Resize, monitors: &[Rect]) -> Rect {
    contain(snap_resize(bounds, resize, monitors), monitors)
}

/// Height of one area-menu row, **logical** pixels.
pub const MENU_ITEM_HEIGHT: u32 = 28;

/// Width of the area menu, **logical** pixels.
///
/// Widened from 176 on 2026-08-25. 176 left roughly 18 px of slack under
/// `Type: Screenshot` at 100%, and the slack was computed from an *estimate* of
/// the label's rendered width rather than a measurement -- nothing in this
/// repository can measure a rendered string, so the honest response to an
/// estimate that tight is headroom, not a tighter estimate.
pub const MENU_WIDTH: u32 = 200;

/// Padding above and below the area menu's rows, **logical** pixels.
pub const MENU_PADDING: u32 = 5;

/// Turns a logical menu metric into physical pixels on a monitor at `scale`.
///
/// # Why these three constants are logical and every rectangle is physical
///
/// The menu is hit-tested in Rust against physical rectangles and *drawn* by the
/// WebView, which divides every rect it is given by its own `devicePixelRatio`
/// (`overlay-state.ts`, ADR-0011). The text inside those rows is sized in CSS
/// pixels and nothing scales it. So a menu whose width is a physical constant
/// **shrinks in CSS pixels as the monitor's scale rises while its text does
/// not**, and above 100% the labels run out of room.
///
/// Measured on the rig 2026-08-25, primary monitor 2560x1440 at **125%**:
/// `MENU_WIDTH` of 176 physical px arrived as 140.8 CSS px, leaving 88.8 px of
/// label track after the padding, tick, gaps and arrow -- and `Type: Screenshot`
/// rendered as `Type: Screens...`. The row height fell the same way, from 28 px
/// to 22.4 px.
///
/// Scaling here rather than in CSS is what keeps the picture and the hit test
/// the same rectangle, which is the property the menu's own module docs call
/// load-bearing: a row can never be drawn anywhere other than where a click on
/// it is detected.
///
/// # The guard on `scale`
///
/// A non-finite or below-1.0 scale returns the logical value unchanged rather
/// than collapsing the menu toward zero. A monitor that reports nonsense should
/// cost the user a menu that is the wrong size, not a menu with no rows in it.
#[must_use]
pub fn scale_metric(logical: u32, scale: f64) -> u32 {
    if !scale.is_finite() || scale <= 1.0 {
        return logical;
    }
    let scaled = f64::from(logical) * scale;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive, and bounded by MENU_WIDTH * a monitor scale factor"
    )]
    let rounded = scaled
        .round()
        .clamp(f64::from(logical), f64::from(u32::MAX)) as u32;
    rounded
}

/// Where an area menu opened at `anchor` should sit so that it stays on the
/// monitor holding the cursor.
///
/// The menu opens with its top-left at the anchor, and **flips** rather than
/// slides when it would overflow: past the right edge it opens leftward, past
/// the bottom it opens upward. Flipping keeps the anchor on a corner of the
/// menu, so the item under the cursor is predictable; sliding would put a
/// different item there depending on how close to the edge you clicked.
///
/// `monitor` is the monitor under the cursor, never the whole virtual desktop.
/// That is F-13's rule: overlay chrome positioned against the desktop as a whole
/// can land in a dead zone between monitors, where the cursor cannot reach it.
#[must_use]
pub fn menu_bounds(anchor: Point, items: u32, monitor: Rect, scale: f64) -> Rect {
    let width = scale_metric(MENU_WIDTH, scale);
    let height =
        items * scale_metric(MENU_ITEM_HEIGHT, scale) + 2 * scale_metric(MENU_PADDING, scale);
    let (width_i, height_i) = (i64::from(width), i64::from(height));
    let (ax, ay) = (i64::from(anchor.x), i64::from(anchor.y));

    let x = if ax + width_i > monitor.right() {
        ax - width_i
    } else {
        ax
    };
    let y = if ay + height_i > monitor.bottom() {
        ay - height_i
    } else {
        ay
    };
    // A menu taller or wider than the monitor cannot be fully placed; clamping
    // after the flip keeps its top-left on screen, which is the half the user
    // reads first.
    let x = x.clamp(
        i64::from(monitor.origin.x),
        (monitor.right() - width_i).max(i64::from(monitor.origin.x)),
    );
    let y = y.clamp(
        i64::from(monitor.origin.y),
        (monitor.bottom() - height_i).max(i64::from(monitor.origin.y)),
    );
    Rect::new(clamp_to_i32(x), clamp_to_i32(y), width, height)
}

/// Where the child list of an area-menu row should sit (roadmap 1.28).
///
/// It opens **flush against the right edge of `parent_row`**, top-aligned so the
/// child list's first row lines up with the parent row, and **flips to the left
/// edge** when opening rightward would overflow the monitor. Flush on both sides
/// is not cosmetic: a gap between the two lists is a strip where the pointer is
/// inside neither, and every pointer travelling from the parent row to a child
/// row has to cross it.
///
/// **Vertically it slides rather than flipping.** [`menu_bounds`] flips, because
/// its anchor is the cursor and a flip keeps the cursor on a corner. This
/// anchor is a row the pointer has to travel *from*, and a vertical flip would
/// move the list away from it for no gain.
///
/// `monitor` is the monitor under the cursor, never the whole virtual desktop.
/// That is F-13's rule, the same one [`menu_bounds`] follows, and it is the
/// reason this lives here beside it rather than being open-coded at the call
/// site: a child list placed against the desktop opens off-screen on a
/// right-hand monitor.
#[must_use]
pub fn submenu_bounds(parent_row: Rect, items: u32, monitor: Rect, scale: f64) -> Rect {
    let width = scale_metric(MENU_WIDTH, scale);
    let padding = scale_metric(MENU_PADDING, scale);
    let height = items * scale_metric(MENU_ITEM_HEIGHT, scale) + 2 * padding;
    let (width_i, height_i) = (i64::from(width), i64::from(height));

    let x = if parent_row.right() + width_i > monitor.right() {
        i64::from(parent_row.origin.x) - width_i
    } else {
        parent_row.right()
    };
    // The parent row sits one padding below its own list's top edge, so the
    // child list starts that much higher for its first row to line up with it.
    let y = i64::from(parent_row.origin.y) - i64::from(padding);

    // A list taller or wider than the monitor cannot be fully placed; clamping
    // after the flip keeps its top-left on screen, as [`menu_bounds`] does.
    let x = x.clamp(
        i64::from(monitor.origin.x),
        (monitor.right() - width_i).max(i64::from(monitor.origin.x)),
    );
    let y = y.clamp(
        i64::from(monitor.origin.y),
        (monitor.bottom() - height_i).max(i64::from(monitor.origin.y)),
    );
    Rect::new(clamp_to_i32(x), clamp_to_i32(y), width, height)
}

/// The rectangle of the `index`-th row of a menu occupying `menu`.
#[must_use]
pub fn menu_item_bounds(menu: Rect, index: u32, scale: f64) -> Rect {
    let item_height = scale_metric(MENU_ITEM_HEIGHT, scale);
    Rect::new(
        menu.origin.x,
        clamp_to_i32(
            i64::from(menu.origin.y)
                + i64::from(scale_metric(MENU_PADDING, scale))
                + i64::from(index * item_height),
        ),
        menu.size.width,
        item_height,
    )
}

fn clamp_to_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn clamp_to_u32(value: i64) -> u32 {
    value.clamp(0, i64::from(u32::MAX)) as u32
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ALL_RESIZES: [Resize; 8] = [
        Resize::North,
        Resize::South,
        Resize::East,
        Resize::West,
        Resize::NorthEast,
        Resize::NorthWest,
        Resize::SouthEast,
        Resize::SouthWest,
    ];

    fn area() -> Rect {
        Rect::new(100, 100, 200, 150)
    }

    #[test]
    fn a_point_outside_the_area_grabs_nothing() {
        assert_eq!(handle_at(area(), Point::new(99, 150), &[]), None);
        assert_eq!(handle_at(area(), Point::new(300, 150), &[]), None);
        assert_eq!(handle_at(area(), Point::new(150, 250), &[]), None);
    }

    #[test]
    fn the_middle_of_an_area_is_the_body() {
        assert_eq!(
            handle_at(area(), Point::new(200, 175), &[]),
            Some(Handle::Body)
        );
    }

    #[test]
    fn each_edge_and_corner_grabs_its_own_resize() {
        let a = area();
        let cases = [
            (Point::new(200, 101), Resize::North),
            (Point::new(200, 248), Resize::South),
            (Point::new(298, 175), Resize::East),
            (Point::new(101, 175), Resize::West),
            (Point::new(101, 101), Resize::NorthWest),
            (Point::new(101, 248), Resize::SouthWest),
            (Point::new(298, 248), Resize::SouthEast),
        ];
        for (point, expected) in cases {
            assert_eq!(
                handle_at(a, point, &[]),
                Some(Handle::Resize(expected)),
                "at {point:?}"
            );
        }
    }

    #[test]
    fn the_close_control_wins_the_corner_it_shares_with_the_north_east_resize() {
        // Documented precedence, pinned: dismissing has no undo, so it must not
        // be the gesture that sometimes resizes by accident.
        let a = area();
        assert_eq!(handle_at(a, Point::new(298, 101), &[]), Some(Handle::Close));
        assert!(close_control(a, &[]).contains(Point::new(298, 101)));
    }

    #[test]
    fn the_close_control_sits_inside_the_areas_top_right() {
        let control = close_control(area(), &[]);
        assert_eq!(control.right(), area().right());
        assert_eq!(control.origin.y, area().origin.y);
        assert_eq!(control.size, control.size);
        assert!(control.size.width <= CLOSE_SPAN);
    }

    #[test]
    fn an_area_at_the_threshold_keeps_its_chrome_inside_and_full_size() {
        // CHROME_INSIDE_SPAN's whole job: at the boundary the control is inside,
        // at full size, and there is still body to grab. If it has to shrink
        // here, the threshold has been set too low.
        let smallest_inside = Rect::new(0, 0, CHROME_INSIDE_SPAN, CHROME_INSIDE_SPAN);
        assert!(!chrome_is_outside(smallest_inside));
        let control = close_control(smallest_inside, &[]);
        assert_eq!(control.size.width, CLOSE_SPAN);
        assert_eq!(control.size.height, CLOSE_SPAN);
        assert_eq!(smallest_inside.intersection(control), Some(control));
        let centre = Point::new(
            i32::try_from(CHROME_INSIDE_SPAN / 2).unwrap(),
            i32::try_from(CHROME_INSIDE_SPAN / 2).unwrap(),
        );
        assert_eq!(handle_at(smallest_inside, centre, &[]), Some(Handle::Body));
    }

    #[test]
    fn a_small_area_puts_its_close_control_outside_itself_touching_the_corner() {
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let tiny = Rect::new(900, 500, 20, 14);
        assert!(chrome_is_outside(tiny));
        let control = close_control(tiny, &monitors);
        assert_eq!(control.size.width, CLOSE_SPAN, "outside, so never shrunk");
        // The preferred corner, nudged one pixel into the area's top-right so
        // there is no gap for the cursor to fall through on the way to it.
        assert_eq!(control.origin, Point::new(919, 483));
        assert_eq!(
            tiny.intersection(control),
            Some(Rect::new(919, 500, 1, 1)),
            "control must touch the area, not float a pixel off it"
        );
        // Clickable even though it lies (almost entirely) outside the bounds.
        assert_eq!(
            handle_at(tiny, Point::new(925, 488), &monitors),
            Some(Handle::Close)
        );
    }

    #[test]
    fn every_area_a_resize_can_produce_keeps_a_hittable_close_control() {
        // UP-TAKE backlog I-1: a side dragged toward its opposite one left an area
        // that could not be closed. Dismiss is the one gesture with no undo and no
        // alternative route, so this sweeps the whole space a resize can reach —
        // every span from the MIN_AREA_SPAN floor up past CHROME_INSIDE_SPAN, on
        // both axes, at positions including the screen corners where the outside
        // control has the least room.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let spans = [
            MIN_AREA_SPAN,
            MIN_AREA_SPAN + 1,
            12,
            17,
            18,
            19,
            30,
            CHROME_INSIDE_SPAN - 1,
            CHROME_INSIDE_SPAN,
            CHROME_INSIDE_SPAN + 1,
            200,
        ];
        let origins = [
            (0, 0),
            (1, 1),
            (960, 540),
            (1919 - 200, 0),
            (0, 1079 - 200),
            (1919 - 200, 1079 - 200),
        ];
        for (x, y) in origins {
            for w in spans {
                for h in spans {
                    let bounds = Rect::new(x, y, w, h);
                    let control = close_control(bounds, &monitors);
                    // Centre of the control, which is what a user aims at.
                    let aim = Point::new(
                        control.origin.x + i32::try_from(control.size.width / 2).unwrap(),
                        control.origin.y + i32::try_from(control.size.height / 2).unwrap(),
                    );
                    assert_eq!(
                        handle_at(bounds, aim, &monitors),
                        Some(Handle::Close),
                        "a {w}x{h} area at ({x}, {y}) cannot be closed: control {control:?}, aim {aim:?}"
                    );
                    // And the control has to be somewhere the user can actually
                    // put a cursor — off the desktop is drawn nowhere.
                    assert!(
                        is_on_desktop(control, &monitors)
                            || bounds.intersection(control) == Some(control),
                        "a {w}x{h} area at ({x}, {y}) put its control off-desktop: {control:?}"
                    );
                    // **The assertion that is not true by construction.** The
                    // `handle_at` one above is weaker than it looks: that function
                    // resolves `Close` by testing
                    // `close_control(bounds, monitors).contains(point)`, and `aim`
                    // is the centre of that very rectangle — so it reduces to "the
                    // centre of R is inside R", true for any non-empty R however
                    // badly placed. This one is independent of the function's own
                    // output: it checks the contract `close_control`'s docs state,
                    // that every placement overlaps the area's corner. That is what
                    // stops a one-pixel seam belonging to neither, which would make
                    // the control flicker out of existence exactly as the cursor
                    // reaches for it.
                    assert!(
                        bounds.intersection(control).is_some(),
                        "a {w}x{h} area at ({x}, {y}) left a gap between itself and its control: {control:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_area_in_a_screen_corner_moves_its_control_to_a_corner_that_exists() {
        // The failure this rule prevents: an area in the top-right of a monitor
        // would put a top-right control past the edge, drawn nowhere and clicked
        // never, leaving the area permanently undismissable.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let corner = Rect::new(1906, 0, 14, 12);
        let control = close_control(corner, &monitors);
        assert!(
            is_on_desktop(control, &monitors),
            "control landed off-screen at {control:?}"
        );
        // It still touches the area — just at a different corner.
        assert!(corner.intersection(control).is_some());
    }

    #[test]
    fn a_small_area_keeps_its_control_on_its_own_monitor_near_an_internal_seam() {
        // Two monitors side by side. An area hugging the primary's right edge
        // must not fling its control onto the neighbour: the top-right corner
        // fits on the desktop *there*, but it is not where the area is.
        let monitors = vec![Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1920, 1080)];
        let area = Rect::new(1906, 500, 14, 12); // right edge flush with x=1920
        let control = close_control(area, &monitors);
        assert!(
            Rect::new(0, 0, 1920, 1080).intersection(control) == Some(control),
            "control left the area's own monitor: {control:?}"
        );
    }

    #[test]
    fn a_small_area_resizes_by_its_border_and_moves_by_its_middle() {
        // ADR-0056 (it replaced "a small area is all body", ADR-0028 D4): a
        // 20x14 area's band straddles its border, 4 px out and 4 px in (4 is a
        // third of 14, rounded down, so not capped further), and its middle is
        // still body to drag it by.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let tiny = Rect::new(900, 500, 20, 14);
        for point in [
            Point::new(910, 506),
            Point::new(905, 504),
            Point::new(914, 509),
        ] {
            assert_eq!(
                handle_at(tiny, point, &monitors),
                Some(Handle::Body),
                "{point:?}"
            );
        }
        for (point, resize) in [
            (Point::new(910, 496), Resize::North),
            (Point::new(910, 503), Resize::North),
            (Point::new(910, 517), Resize::South),
            (Point::new(910, 510), Resize::South),
            (Point::new(896, 506), Resize::West),
            (Point::new(923, 506), Resize::East),
            (Point::new(897, 497), Resize::NorthWest),
            (Point::new(922, 516), Resize::SouthEast),
            (Point::new(897, 516), Resize::SouthWest),
        ] {
            assert_eq!(
                handle_at(tiny, point, &monitors),
                Some(Handle::Resize(resize)),
                "{point:?}"
            );
        }
        // One pixel past the outside half answers for nothing of this area.
        assert_eq!(handle_at(tiny, Point::new(895, 506), &monitors), None);
        assert_eq!(handle_at(tiny, Point::new(924, 506), &monitors), None);
    }

    #[test]
    fn the_smallest_area_keeps_a_body() {
        // At MIN_AREA_SPAN the inside half is capped at a third of the side
        // (3 px), so the 4 px middle still moves the area.
        let area = Rect::new(100, 100, MIN_AREA_SPAN, MIN_AREA_SPAN);
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        for xy in 103..107 {
            assert_eq!(
                handle_at(area, Point::new(xy, xy), &monitors),
                Some(Handle::Body)
            );
        }
        assert_eq!(
            handle_at(area, Point::new(102, 104), &monitors),
            Some(Handle::Resize(Resize::West))
        );
    }

    #[test]
    fn a_degenerate_area_with_no_free_corner_falls_back_to_a_shrunken_inside_control() {
        // A one-pixel-tall strip spanning a whole monitor has no outside corner
        // on the desktop at all. The control goes back inside and shrinks to
        // fit: ugly, still clickable, and still on screen.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let strip = Rect::new(0, 0, 1920, 1);
        let control = close_control(strip, &monitors);
        assert!(is_on_desktop(control, &monitors));
        assert_eq!(control.size.height, 1);
    }

    #[test]
    fn a_move_changes_the_origin_and_never_the_size() {
        let moved = move_by(area(), -250, 40);
        assert_eq!(moved.origin, Point::new(-150, 140));
        assert_eq!(moved.size, area().size);
    }

    #[test]
    fn resizing_moves_only_the_named_edges() {
        let a = area();
        // East: the left edge is fixed, the width grows.
        let east = resize_by(a, Resize::East, 50, 999);
        assert_eq!(east, Rect::new(100, 100, 250, 150));
        // West: the right edge is fixed, so dragging right shrinks it.
        let west = resize_by(a, Resize::West, 50, 999);
        assert_eq!(west, Rect::new(150, 100, 150, 150));
        // A corner moves both of its edges.
        let nw = resize_by(a, Resize::NorthWest, -20, -10);
        assert_eq!(nw, Rect::new(80, 90, 220, 160));
    }

    #[test]
    fn a_resize_dragged_through_the_opposite_edge_pins_at_the_minimum() {
        let a = area();
        for resize in ALL_RESIZES {
            // Deliberately far enough to invert the rectangle if unclamped.
            let big = resize_by(a, resize, -10_000, -10_000);
            assert!(big.size.width >= MIN_AREA_SPAN, "{resize:?} width");
            assert!(big.size.height >= MIN_AREA_SPAN, "{resize:?} height");
            let other = resize_by(a, resize, 10_000, 10_000);
            assert!(other.size.width >= MIN_AREA_SPAN, "{resize:?} width");
            assert!(other.size.height >= MIN_AREA_SPAN, "{resize:?} height");
        }
    }

    #[test]
    fn a_drag_below_the_minimum_is_not_placeable() {
        // 10 px is a "worth having" floor, not the old "can be closed" one —
        // outside chrome handles closability well below it.
        assert!(is_placeable(Rect::new(0, 0, MIN_AREA_SPAN, MIN_AREA_SPAN)));
        assert!(!is_placeable(Rect::new(0, 0, MIN_AREA_SPAN - 1, 400)));
        assert!(!is_placeable(Rect::new(0, 0, 400, MIN_AREA_SPAN - 1)));
        assert!(!is_placeable(Rect::new(0, 0, 0, 0)));
    }

    /// The dev rig: a 2560×1440 primary, two 1920×1080, and a portrait monitor
    /// left of the primary at negative coordinates.
    fn rig() -> Vec<Rect> {
        vec![
            Rect::new(0, 0, 2560, 1440),
            Rect::new(2560, 0, 1920, 1080),
            Rect::new(0, -1080, 1920, 1080),
            Rect::new(-1080, -267, 1080, 1920),
        ]
    }

    /// Whether an area is reachable: written independently of `contain` so the
    /// properties below check the *guarantee* rather than restating the code.
    ///
    /// Every pixel on real desktop is the rule, so this is just full coverage.
    fn is_reachable(bounds: Rect, monitors: &[Rect]) -> bool {
        // Both halves: the area itself on real desktop, and — now that chrome
        // can sit outside a small area — the control that dismisses it too.
        is_on_desktop(bounds, monitors) && is_on_desktop(close_control(bounds, monitors), monitors)
    }

    /// Whether some single monitor is large enough to hold the area.
    ///
    /// The precondition for full coverage being achievable at all: when it
    /// holds, `contain` can always fall back to placing the area inside that
    /// monitor. A resize can exceed it — nothing caps an area at the size of the
    /// desktop — and the guarantee degrades to [`is_grabbable`] there.
    fn fits_anywhere(bounds: Rect, monitors: &[Rect]) -> bool {
        monitors
            .iter()
            .any(|m| m.size.width >= bounds.size.width && m.size.height >= bounds.size.height)
    }

    /// The weaker promise for an area too large to place: it can still be
    /// grabbed and, above all, closed.
    fn is_grabbable(bounds: Rect, monitors: &[Rect]) -> bool {
        // The two conditions are checked against the desktop separately, not
        // against one monitor each. Outside chrome may legitimately sit on a
        // *different* monitor from the body it belongs to — an area along a
        // shared edge puts its control over the border — and demanding a single
        // monitor satisfy both was an artefact of this helper, not a real
        // requirement. The property test found it.
        is_on_desktop(close_control(bounds, monitors), monitors)
            && monitors.iter().any(|monitor| {
                monitor.intersection(bounds).is_some_and(|overlap| {
                    overlap.size.width >= MIN_VISIBLE_SPAN.min(bounds.size.width)
                        && overlap.size.height >= MIN_VISIBLE_SPAN.min(bounds.size.height)
                })
            })
    }

    #[test]
    fn an_area_already_on_screen_is_left_exactly_where_it_is() {
        let bounds = Rect::new(500, 400, 300, 200);
        assert_eq!(contain(bounds, &rig()), bounds);
    }

    #[test]
    fn an_area_spanning_the_seam_between_two_adjacent_monitors_is_left_alone() {
        // The case the rule must NOT break. The primary and the monitor to its
        // right both cover y = 400, so an area straddling x = 2560 is wholly on
        // desktop even though no single monitor contains it. An implementation
        // that clamped to one monitor would yank it back for no reason.
        let straddling = Rect::new(2400, 400, 400, 300);
        assert!(is_on_desktop(straddling, &rig()));
        assert_eq!(contain(straddling, &rig()), straddling);
    }

    #[test]
    fn an_area_hanging_past_a_shorter_neighbour_is_pushed_back() {
        // The monitor right of the primary is 1080 tall against the primary's
        // 1440, so x > 2560 below y = 1080 is dead space. An area draped across
        // that corner has its corners on real screens and its middle nowhere —
        // the case sampling a few points would wave through.
        let draped = Rect::new(2400, 950, 400, 300);
        assert!(!is_on_desktop(draped, &rig()));
        let settled = contain(draped, &rig());
        assert!(is_on_desktop(settled, &rig()));
        assert_eq!(settled.size, draped.size);
    }

    #[test]
    fn an_area_dragged_off_the_left_edge_is_pushed_back() {
        // The asymmetry hardware testing exposed: the close control sits at the
        // top-right, so a rule anchored on it stopped rightward and upward drags
        // while letting leftward and downward ones sail off the screen.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let lost = Rect::new(-280, 500, 300, 200);
        assert!(!is_on_desktop(lost, &monitors));
        let settled = contain(lost, &monitors);
        assert!(is_on_desktop(settled, &monitors));
        assert_eq!(settled.origin.x, 0);
    }

    #[test]
    fn an_area_dragged_off_the_bottom_edge_is_pushed_back() {
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let lost = Rect::new(500, 1000, 300, 200);
        assert!(!is_on_desktop(lost, &monitors));
        let settled = contain(lost, &monitors);
        assert!(is_on_desktop(settled, &monitors));
        assert_eq!(settled.bottom(), 1080);
    }

    #[test]
    fn an_area_dragged_off_the_right_edge_is_pushed_back_into_reach() {
        // The failure the containment rule exists for: past the edge, the close
        // control goes with it and the area can never be dismissed again.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let lost = Rect::new(1900, 500, 300, 200);
        assert!(!is_reachable(lost, &monitors));
        let settled = contain(lost, &monitors);
        assert!(is_reachable(settled, &monitors));
        assert_eq!(settled.size, lost.size, "containment must never resize");
    }

    #[test]
    fn an_area_dragged_above_the_top_edge_comes_back_down() {
        // The close control sits along the top edge, so "above the screen" is
        // the direction that loses it first — the same reason Windows will not
        // let a title bar go above the desktop.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let lost = Rect::new(600, -190, 300, 200);
        assert!(!is_reachable(lost, &monitors));
        assert!(is_reachable(contain(lost, &monitors), &monitors));
    }

    #[test]
    fn an_area_left_in_the_gap_between_monitors_is_pulled_onto_one() {
        // The dev rig's portrait monitor spans y −267..1653 while the monitor
        // above the primary spans y −1080..0, so x < 0 above y = −267 is desktop
        // that no monitor covers. F-13 is the same class of dead zone.
        let stranded = Rect::new(-700, -800, 300, 200);
        assert!(!is_reachable(stranded, &rig()));
        assert!(is_reachable(contain(stranded, &rig()), &rig()));
    }

    #[test]
    fn an_area_near_a_monitor_edge_snaps_flush_to_it() {
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let near = Rect::new(7, 500, 300, 200);
        assert_eq!(snap_move(near, &monitors).origin.x, 0);
        // And the far edge snaps too, without changing the size.
        let near_right = Rect::new(1615, 500, 300, 200);
        let snapped = snap_move(near_right, &monitors);
        assert_eq!(snapped.right(), 1920);
        assert_eq!(snapped.size, near_right.size);
    }

    #[test]
    fn an_area_clear_of_every_edge_does_not_snap() {
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let free = Rect::new(400, 400, 300, 200);
        assert_eq!(snap_move(free, &monitors), free);
    }

    #[test]
    fn snapping_works_on_a_monitor_at_negative_coordinates() {
        // The portrait monitor starts at (−1080, −267): an implementation that
        // reasoned in absolute values or assumed a zero origin would snap to the
        // wrong screen entirely.
        let near = Rect::new(-1074, 200, 300, 200);
        assert_eq!(snap_move(near, &rig()).origin.x, -1080);
    }

    #[test]
    fn a_resize_snaps_only_the_edge_it_dragged() {
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        // The west edge is near x = 0 and is the one being dragged.
        let bounds = Rect::new(6, 500, 300, 200);
        let snapped = snap_resize(bounds, Resize::West, &monitors);
        assert_eq!(snapped.origin.x, 0);
        assert_eq!(snapped.right(), bounds.right(), "the east edge is fixed");
        // Dragging the east edge leaves the near west edge alone.
        assert_eq!(
            snap_resize(bounds, Resize::East, &monitors).origin.x,
            bounds.origin.x
        );
    }

    #[test]
    fn a_snap_that_would_invert_an_area_is_dropped() {
        // Pulling this area's west edge flush would push it past its own east
        // edge — not a small area but a backwards one. Dropping the snap is
        // right: clamping instead would put the edge somewhere the user did not
        // drag it *and* not flush either.
        let monitors = vec![Rect::new(0, 0, 1920, 1080)];
        let narrow = Rect::new(-8, 500, 4, 200);
        const { assert!(8 < SNAP_DISTANCE, "the west edge must be inside snap range") };
        assert_eq!(snap_resize(narrow, Resize::West, &monitors), narrow);
    }

    #[test]
    fn a_menu_with_room_opens_down_and_right_from_the_anchor() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        let menu = menu_bounds(Point::new(400, 300), 4, monitor, 1.0);
        assert_eq!(menu.origin, Point::new(400, 300));
        assert_eq!(menu.size.width, MENU_WIDTH);
        assert_eq!(menu.size.height, 4 * MENU_ITEM_HEIGHT + 2 * MENU_PADDING);
    }

    #[test]
    fn a_menu_near_an_edge_flips_instead_of_spilling_off_the_monitor() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        let menu = menu_bounds(Point::new(1900, 1070), 4, monitor, 1.0);
        assert!(menu.right() <= monitor.right());
        assert!(menu.bottom() <= monitor.bottom());
        assert!(menu.origin.x >= monitor.origin.x);
        assert!(menu.origin.y >= monitor.origin.y);
    }

    #[test]
    fn a_menu_stays_on_a_monitor_at_negative_coordinates() {
        // The portrait monitor left of the primary on the dev rig. A menu that
        // clamped to zero here would jump to another screen entirely.
        let monitor = Rect::new(-1080, -267, 1080, 1920);
        let menu = menu_bounds(Point::new(-1000, -200), 4, monitor, 1.0);
        assert!(menu.origin.x >= monitor.origin.x);
        assert!(menu.origin.y >= monitor.origin.y);
        assert!(menu.right() <= monitor.right());
    }

    #[test]
    fn menu_rows_tile_the_menu_top_to_bottom_without_gaps() {
        let menu = menu_bounds(Point::new(0, 0), 4, Rect::new(0, 0, 1920, 1080), 1.0);
        let mut previous = menu_item_bounds(menu, 0, 1.0);
        assert_eq!(previous.origin.y, menu.origin.y + MENU_PADDING as i32);
        for index in 1..4 {
            let row = menu_item_bounds(menu, index, 1.0);
            assert_eq!(row.origin.y as i64, previous.bottom());
            assert_eq!(row.size.width, menu.size.width);
            previous = row;
        }
        assert_eq!(previous.bottom(), menu.bottom() - i64::from(MENU_PADDING));
    }

    #[test]
    fn a_child_list_with_room_opens_flush_to_the_right_of_its_parent_row() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        let menu = menu_bounds(Point::new(400, 300), 8, monitor, 1.0);
        let parent = menu_item_bounds(menu, 2, 1.0);
        let child = submenu_bounds(parent, 3, monitor, 1.0);
        // Flush, not merely near: any gap is a strip belonging to neither list
        // that every pointer crossing from parent to child passes through.
        assert_eq!(i64::from(child.origin.x), parent.right());
        assert_eq!(child.size.height, 3 * MENU_ITEM_HEIGHT + 2 * MENU_PADDING);
        // The first child row lines up with the parent row it opened from.
        assert_eq!(menu_item_bounds(child, 0, 1.0).origin.y, parent.origin.y);
    }

    #[test]
    fn a_child_list_flips_to_the_left_rather_than_spilling_off_the_monitor() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        // A menu opened close enough to the right edge that the parent list
        // fits and a second list beside it does not.
        let menu = menu_bounds(Point::new(1800, 300), 8, monitor, 1.0);
        let parent = menu_item_bounds(menu, 2, 1.0);
        let child = submenu_bounds(parent, 3, monitor, 1.0);
        assert!(child.right() <= monitor.right());
        assert!(child.origin.x >= monitor.origin.x);
        // Flush on the other side, for the same reason as above.
        assert_eq!(child.right(), i64::from(parent.origin.x));
    }

    #[test]
    fn a_child_list_slides_up_rather_than_off_the_bottom() {
        // Vertically it slides, where `menu_bounds` flips: the anchor here is a
        // row the pointer travels from, so moving the list away from it is the
        // wrong answer even when it fits.
        let monitor = Rect::new(0, 0, 1920, 1080);
        let menu = menu_bounds(Point::new(400, 1000), 3, monitor, 1.0);
        let parent = menu_item_bounds(menu, 2, 1.0);
        let child = submenu_bounds(parent, 6, monitor, 1.0);
        assert!(child.bottom() <= monitor.bottom());
        assert!(child.origin.y >= monitor.origin.y);
        // Still beside the parent row rather than above or below it.
        assert!(child.origin.y <= parent.origin.y);
        assert!(child.bottom() >= i64::from(parent.origin.y));
        // **The assertion that separates a slide from a flip**, and the reason
        // this test exists at all. Everything above is satisfied by a vertical
        // flip too: the flipped rectangle ends exactly at the parent row's top
        // edge, so `child.bottom() >= parent.origin.y` holds with equality and
        // the list is on the monitor either way. An independent review gave
        // `submenu_bounds` `menu_bounds`' flip and this test stayed green.
        //
        // A slide moves the list up by the overflow and no more, so the parent
        // row still falls inside it. A flip puts the whole list above the row.
        assert!(
            child.origin.y <= parent.origin.y && child.bottom() > i64::from(parent.origin.y),
            "the parent row must still be inside its own list: a flip puts it above"
        );
    }

    #[test]
    fn a_child_list_stays_on_a_monitor_at_negative_coordinates() {
        // The portrait monitor left of the primary on the dev rig (F-13). A
        // child list clamped against the virtual desktop instead of against
        // this monitor would open on a different screen from its parent.
        let monitor = Rect::new(-1080, -267, 1080, 1920);
        let menu = menu_bounds(Point::new(-1000, -200), 8, monitor, 1.0);
        let parent = menu_item_bounds(menu, 2, 1.0);
        let child = submenu_bounds(parent, 3, monitor, 1.0);
        assert!(child.origin.x >= monitor.origin.x);
        assert!(child.origin.y >= monitor.origin.y);
        assert!(child.right() <= monitor.right());
        assert!(child.bottom() <= monitor.bottom());
    }

    /// The rig defect of 2026-08-25: at 125% the menu kept its physical size, so
    /// its CSS size shrank while the 13px labels did not, and
    /// `Type: Screenshot` rendered as `Type: Screens...`.
    ///
    /// The property is that a menu's size in **CSS** pixels -- physical divided
    /// by the monitor's scale, which is exactly what `overlay-state.ts` does --
    /// is the same on every monitor. Asserted that way round rather than as
    /// "220 at 1.25" so it states the invariant instead of restating the
    /// arithmetic of the function under test.
    #[test]
    fn the_menu_is_the_same_size_in_css_pixels_at_every_scale() {
        let monitor = Rect::new(0, 0, 4000, 3000);
        for scale in [1.0_f64, 1.25, 1.5, 1.75, 2.0] {
            let menu = menu_bounds(Point::new(400, 300), 6, monitor, scale);
            let css_width = f64::from(menu.size.width) / scale;
            let css_height = f64::from(menu.size.height) / scale;
            assert!(
                (css_width - f64::from(MENU_WIDTH)).abs() <= 1.0,
                "width at {scale}x: {css_width} css px, want {MENU_WIDTH}"
            );
            let want_height = f64::from(6 * MENU_ITEM_HEIGHT + 2 * MENU_PADDING);
            assert!(
                (css_height - want_height).abs() <= 2.0,
                "height at {scale}x: {css_height} css px, want {want_height}"
            );
        }
    }

    /// Rows must still tile the panel exactly at a fractional scale. Rounding
    /// each metric independently is where a scaled layout grows a one-pixel seam
    /// between rows -- a gap the pointer can rest in, which reads as the menu
    /// losing the hover for no reason.
    #[test]
    fn scaled_rows_tile_without_a_seam_or_an_overlap() {
        let monitor = Rect::new(0, 0, 4000, 3000);
        for scale in [1.0_f64, 1.25, 1.5, 1.75, 2.0] {
            let menu = menu_bounds(Point::new(400, 300), 6, monitor, scale);
            let mut previous = menu_item_bounds(menu, 0, scale);
            assert!(
                previous.origin.y >= menu.origin.y,
                "first row inside at {scale}x"
            );
            for index in 1..6 {
                let row = menu_item_bounds(menu, index, scale);
                assert_eq!(
                    i64::from(row.origin.y),
                    previous.bottom(),
                    "seam at {scale}x row {index}"
                );
                assert_eq!(row.size.width, menu.size.width, "row width at {scale}x");
                previous = row;
            }
            assert!(
                previous.bottom() <= menu.bottom(),
                "last row overflows the panel at {scale}x"
            );
            // **The cross-check, and the reason the loop above is not enough.**
            // Every value in it comes from `menu_item_bounds`, so a row height
            // that is uniformly wrong stays contiguous and slips through --
            // measured, by mutating that function's height and watching this
            // test stay green (2026-08-25). This ties the rows back to
            // `menu_bounds`, which is a different function, so the two now have
            // to agree about what a row is.
            assert_eq!(
                previous.bottom(),
                menu.bottom() - i64::from(scale_metric(MENU_PADDING, scale)),
                "rows do not fill the panel at {scale}x"
            );
        }
    }

    /// The guard, driven rather than reasoned about (`UT-F-75`): a control whose
    /// refusal arm never executes is a check that cannot go red. A monitor
    /// reporting nonsense must cost the user a wrongly-sized menu, never a menu
    /// with no rows in it.
    #[test]
    fn a_nonsense_scale_falls_back_to_the_logical_metric() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -2.0, 0.5] {
            assert_eq!(
                scale_metric(MENU_WIDTH, bad),
                MENU_WIDTH,
                "scale {bad} must not shrink the menu"
            );
            assert_eq!(scale_metric(MENU_ITEM_HEIGHT, bad), MENU_ITEM_HEIGHT);
        }
        // And a real scale does something, so the test above cannot pass by the
        // function having been reduced to the identity.
        assert!(scale_metric(MENU_WIDTH, 1.25) > MENU_WIDTH);
    }

    prop_compose! {
        fn any_area()(
            x in -3000i32..3000,
            y in -3000i32..3000,
            width in MIN_AREA_SPAN..1000,
            height in MIN_AREA_SPAN..1000,
        ) -> Rect {
            Rect::new(x, y, width, height)
        }
    }

    prop_compose! {
        /// An area **on the rig**, sized across the [`CHROME_INSIDE_SPAN`]
        /// boundary in both directions.
        ///
        /// [`any_area`] is deliberately not reused here and the difference is
        /// what makes these properties able to fail. It ranges over
        /// ±3000 px, mostly off every monitor, so `close_control` and
        /// `grab_bar` fall through to placements that barely exercise the
        /// fitting logic, and sizes `MIN_AREA_SPAN..1000`, which is
        /// overwhelmingly *large*, so the band has no outside half for almost
        /// every case it generates. A property about small-area chrome drawn
        /// from that strategy is a property about an empty set.
        fn any_chromed_area()(
            x in 100i32..2000,
            y in 100i32..1100,
            width in MIN_AREA_SPAN..120,
            height in MIN_AREA_SPAN..120,
        ) -> Rect {
            Rect::new(x, y, width, height)
        }
    }

    /// A point offset from an area's top-left corner, reaching every chrome
    /// surface an area can have.
    ///
    /// The bar sits at most `BAR_SPAN + SMALL_BAND_OUTSIDE` (22 px) beyond an
    /// edge, so ±60 covers every outside rectangle with room to spare while
    /// keeping the sampling **dense enough to land on an 18 px target**. A
    /// uniform draw over the desktop does not: it left `the_chrome_rect_list_and_the_hit_test_agree_exactly`
    /// green while `chrome_rects` had been stripped of all four outside handles.
    fn chrome_neighbourhood() -> impl Strategy<Value = (i32, i32)> {
        (-60i32..180, -60i32..180)
    }

    fn any_resize() -> impl Strategy<Value = Resize> {
        prop::sample::select(ALL_RESIZES.as_slice())
    }

    proptest! {
        #[test]
        fn every_point_inside_an_area_grabs_something(
            bounds in any_area(),
            fx in 0.0f64..1.0,
            fy in 0.0f64..1.0,
        ) {
            // No dead pixels: an area the cursor is over always offers a
            // gesture. A hole would read as "the overlay ignored me".
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let point = Point::new(
                bounds.origin.x + (f64::from(bounds.size.width - 1) * fx) as i32,
                bounds.origin.y + (f64::from(bounds.size.height - 1) * fy) as i32,
            );
            prop_assert!(bounds.contains(point));
            prop_assert!(handle_at(bounds, point, &[]).is_some());
        }

        #[test]
        fn a_resize_never_produces_an_area_too_small_to_grab(
            bounds in any_area(),
            resize in any_resize(),
            dx in -2000i32..2000,
            dy in -2000i32..2000,
        ) {
            // The invariant that keeps `MIN_AREA_SPAN`'s promise: however
            // violently the drag moves, the result stays grabbable — and
            // therefore dismissable.
            let resized = resize_by(bounds, resize, dx, dy);
            prop_assert!(resized.size.width >= MIN_AREA_SPAN);
            prop_assert!(resized.size.height >= MIN_AREA_SPAN);
            prop_assert!(is_placeable(resized));
        }

        #[test]
        fn a_resize_holds_the_edges_it_does_not_name(
            bounds in any_area(),
            resize in any_resize(),
            dx in -200i32..200,
            dy in -200i32..200,
        ) {
            let resized = resize_by(bounds, resize, dx, dy);
            if !resize.moves_west() {
                prop_assert_eq!(resized.origin.x, bounds.origin.x);
            }
            if !resize.moves_north() {
                prop_assert_eq!(resized.origin.y, bounds.origin.y);
            }
            if !resize.moves_east() {
                prop_assert_eq!(resized.right(), bounds.right());
            }
            if !resize.moves_south() {
                prop_assert_eq!(resized.bottom(), bounds.bottom());
            }
        }

        #[test]
        fn a_settled_move_can_always_be_reached_again(
            bounds in any_area(),
            dx in -8000i32..8000,
            dy in -8000i32..8000,
        ) {
            // The guarantee, as a property rather than as four hand-picked
            // cases: **however violently an area is dragged, it lands somewhere
            // the user can still grab and dismiss it.** An area that fails this
            // is permanent for the session — it cannot be moved back and it
            // cannot be closed, while still costing memory and compositing.
            let monitors = rig();
            let settled = settle_move(move_by(bounds, dx, dy), &monitors);
            prop_assert!(
                is_reachable(settled, &monitors),
                "unreachable after settling: {:?}",
                settled
            );
            prop_assert_eq!(settled.size, bounds.size, "a move must never resize");
        }

        #[test]
        fn a_settled_resize_can_always_be_reached_again(
            bounds in any_area(),
            resize in any_resize(),
            dx in -8000i32..8000,
            dy in -8000i32..8000,
        ) {
            // Two tiers, because a resize is the one gesture that can produce an
            // area larger than any monitor — the deltas here are deliberately
            // wider than a real drag, whose reach is bounded by the cursor.
            // Where full coverage is possible it is required; where it is
            // arithmetically impossible, the area must still be closable.
            let monitors = rig();
            let settled = settle_resize(resize_by(bounds, resize, dx, dy), resize, &monitors);
            if fits_anywhere(settled, &monitors) {
                prop_assert!(
                    is_reachable(settled, &monitors),
                    "not fully on desktop despite fitting: {:?}",
                    settled
                );
            } else {
                prop_assert!(
                    is_grabbable(settled, &monitors),
                    "too large to place and not even grabbable: {:?}",
                    settled
                );
            }
            prop_assert!(settled.size.width >= MIN_AREA_SPAN);
            prop_assert!(settled.size.height >= MIN_AREA_SPAN);
        }

        #[test]
        fn settling_an_already_reachable_area_leaves_it_alone(
            x in 200i32..2000,
            y in 200i32..1000,
            width in 100u32..400,
            height in 100u32..300,
        ) {
            // Well inside the primary monitor and clear of every edge, so
            // neither the snap nor the containment has anything to do. Without
            // this, a `contain` that always recentred would pass the property
            // above while making the feature unusable.
            let monitors = rig();
            let bounds = Rect::new(x, y, width, height);
            prop_assert_eq!(settle_move(bounds, &monitors), bounds);
        }

        #[test]
        fn the_chrome_rect_list_and_the_hit_test_agree_exactly(
            bounds in any_chromed_area(),
            (dx, dy) in chrome_neighbourhood(),
        ) {
            // ADR-0028 D4's *"implementation constraint that is not optional"*,
            // as a property rather than as examples: a point is inside one of
            // `chrome_rects` **iff** `handle_at` answers with a chrome handle
            // there.
            //
            // This repository already had `hit_testing_and_the_region_list_agree`
            // in `area`, and it is NOT this: it compares `interactive_regions`
            // with `hit_test`, both of which branch on `is_interactive` and take
            // the *same* side of the branch, so an error shared by both is
            // invisible to it. This compares the rect list against the predicate
            // directly, which is where D4 says the drift would be: six
            // rectangles now come from three separate placement rules, and
            // `I-30`/`I-31` are what a containment rule with a second
            // implementation costs here.
            let monitors = rig();
            let point = Point::new(
                bounds.origin.x.saturating_add(dx),
                bounds.origin.y.saturating_add(dy),
            );
            prop_assert_eq!(
                crate::geometry::point_in_any(&chrome_rects(bounds, &monitors), point),
                is_chrome_at(bounds, point, &monitors),
                "bounds {:?} point {:?}",
                bounds,
                point
            );
        }

        #[test]
        fn every_chrome_rectangle_is_grabbable_at_its_own_centre(
            bounds in any_chromed_area(),
        ) {
            // The other direction of the same constraint, and the one uniform
            // point sampling cannot reach: a rectangle **listed** as chrome must
            // actually answer as chrome. Sampling points and hoping one lands on
            // an 18 px handle is not a test, it is a lottery. Measured, not
            // assumed: dropping the outside handles (ADR-0028 D4, since replaced) from `chrome_rects` left the
            // sampled property GREEN.
            //
            // Reading each rect's own centre makes the coverage exact rather
            // than probabilistic. Every rect in the list gets exactly one point
            // that must agree, so a rect that is listed and not hit-tested fails
            // here on the first case that produces it.
            let monitors = rig();
            for rect in chrome_rects(bounds, &monitors) {
                let centre = Point::new(
                    clamp_to_i32(i64::from(rect.origin.x) + i64::from(rect.size.width) / 2),
                    clamp_to_i32(i64::from(rect.origin.y) + i64::from(rect.size.height) / 2),
                );
                prop_assert!(
                    is_chrome_at(bounds, centre, &monitors),
                    "{:?} is listed as chrome of {:?} and its centre {:?} grabs {:?}",
                    rect,
                    bounds,
                    centre,
                    handle_at(bounds, centre, &monitors)
                );
            }
        }

        #[test]
        fn the_grab_bar_never_takes_a_pixel_of_the_area_itself(
            bounds in any_chromed_area(),
            fx in 0.0f64..1.0,
            fy in 0.0f64..1.0,
            edge in 0usize..4,
        ) {
            // The precedence `handle_at` encodes, as a property. A bar drawn
            // flush against the top edge is one pixel away from the north resize
            // band, and testing it before the bounds check would hand it that
            // whole row: every large area would silently move instead of
            // resizing along its entire top edge.
            //
            // Written over the area's interior rather than over the bar, because
            // the defect is *inside* the area and a test that only ever looked
            // at the bar could not see it.
            //
            // ⚠️ **The interior is sampled with one coordinate PINNED to an
            // edge, and a version that scaled both by a float could not fail.**
            // The bar overlaps at most the area's first or last row, so the
            // defect lives on exactly two of the `height` rows; drawing `fy`
            // uniformly puts a case there with probability `1/height`, and the
            // mutation that nudges the bar inward *and* tests it before the
            // bounds check ran GREEN through 256 such cases. Pinning one
            // coordinate to an edge makes the boundary the common case instead
            // of the rare one.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let along = |span: u32, f: f64| (f64::from(span - 1) * f) as i32;
            let (dx, dy) = match edge {
                0 => (along(bounds.size.width, fx), 0),
                1 => (
                    along(bounds.size.width, fx),
                    clamp_to_i32(i64::from(bounds.size.height) - 1),
                ),
                2 => (0, along(bounds.size.height, fy)),
                _ => (
                    clamp_to_i32(i64::from(bounds.size.width) - 1),
                    along(bounds.size.height, fy),
                ),
            };
            let point = Point::new(bounds.origin.x + dx, bounds.origin.y + dy);
            let monitors = rig();
            prop_assert!(bounds.contains(point));
            prop_assert_ne!(
                handle_at(bounds, point, &monitors),
                Some(Handle::Bar),
                "the bar answered for a point inside the area: {:?} in {:?}",
                point,
                bounds
            );
        }

        #[test]
        fn the_grab_bar_never_overlaps_the_reach(
            bounds in any_chromed_area(),
        ) {
            // D1 and ADR-0056 both want the space above the top edge. They are
            // kept apart by the bar clearing the band's outside half, and this
            // is that clearance stated as the property it exists to buy, rather
            // than as the arithmetic, which is what it would restate.
            let monitors = rig();
            let Some(bar) = grab_bar(bounds, &monitors) else { return Ok(()) };
            prop_assert_eq!(
                bar.intersection(reach(bounds)),
                None,
                "the bar {:?} overlaps the reach of {:?}",
                bar,
                bounds
            );
        }

        #[test]
        fn a_small_areas_border_resizes_and_its_middle_moves(
            bounds in any_chromed_area(),
        ) {
            // ADR-0056 as a property: on every area below CHROME_INSIDE_SPAN,
            // down to MIN_AREA_SPAN, each edge and corner resizes from both
            // sides of the border, and the centre is a body to move it by.
            prop_assume!(chrome_is_outside(bounds));
            let monitors = rig();
            let (l, t) = (i64::from(bounds.origin.x), i64::from(bounds.origin.y));
            let (r, b) = (bounds.right() - 1, bounds.bottom() - 1);
            let (cx, cy) = (l + i64::from(bounds.size.width) / 2, t + i64::from(bounds.size.height) / 2);
            let at = |x: i64, y: i64| Point::new(clamp_to_i32(x), clamp_to_i32(y));
            // ADR-0056's number, written out rather than read from
            // `SMALL_BAND_OUTSIDE`: a property that read the constant passed
            // with it set to 0 (drilled).
            let out = 4i64;
            let cases = [
                (at(cx, t - out), at(cx, t), Resize::North),
                (at(cx, b + out), at(cx, b), Resize::South),
                (at(l - out, cy), at(l, cy), Resize::West),
                (at(r + out, cy), at(r, cy), Resize::East),
                (at(l - out, t - out), at(l, t), Resize::NorthWest),
                (at(r + out, b + out), at(r, b), Resize::SouthEast),
                (at(l - out, b + out), at(l, b), Resize::SouthWest),
            ];
            let close = close_control(bounds, &monitors);
            for (outside, inside, resize) in cases {
                for point in [outside, inside] {
                    if close.contains(point) {
                        continue; // the close control wins where it lies (ADR-0028)
                    }
                    prop_assert_eq!(
                        handle_at(bounds, point, &monitors),
                        Some(Handle::Resize(resize)),
                        "{:?} at {:?} of {:?}",
                        resize,
                        point,
                        bounds
                    );
                }
            }
            prop_assert_eq!(handle_at(bounds, at(cx, cy), &monitors), Some(Handle::Body));
            // One pixel past the outside half is not the area any more.
            let beyond = at(l - out - 1, cy);
            prop_assert!(matches!(handle_at(bounds, beyond, &monitors), None | Some(Handle::Bar | Handle::Close)));
        }

        #[test]
        fn a_move_is_reversible(
            bounds in any_area(),
            dx in -2000i32..2000,
            dy in -2000i32..2000,
        ) {
            prop_assert_eq!(move_by(move_by(bounds, dx, dy), -dx, -dy), bounds);
        }
    }
}

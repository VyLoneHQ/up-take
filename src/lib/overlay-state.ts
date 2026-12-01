/**
 * The overlay's side of the three-state interaction model (roadmap task 1.6,
 * ADR-0012). The Rust side owns the state machine and emits the current state
 * on `overlay://state`; this module holds the small, testable pieces the
 * component needs — the focus-indicator geometry and the escape intent — kept
 * out of the Svelte component so they need no DOM harness (as with `regions`).
 */

import type { CssRect, Invoke } from './regions';
import type { OcrBehaviour } from './settings-model';
import { type Language, text } from './strings';

/** Which of the three interaction states the overlay is in (ADR-0012). */
export type OverlayStateName = 'hidden' | 'placement' | 'living';

/**
 * A monitor's bounds in **physical virtual-desktop pixels**, as Rust sends them
 * — a `(x, y, width, height)` tuple, which serde encodes as a JSON array.
 */
export type PhysRect = [x: number, y: number, width: number, height: number];

/** The overlay's virtual-desktop origin (its inner top-left), physical px. */
export type Origin = [x: number, y: number];

/** The payload of the `overlay://state` event. */
export interface StatePayload {
  state: OverlayStateName;
  origin: Origin;
  monitors: PhysRect[];
  /**
   * The type armed for the next drag, or `null` for none (ADR-0018 §3).
   * **Absence means `Default`** — the indicator shows no type cue when nothing
   * is armed, rather than naming the resting state as if it were a choice.
   */
  armed: ArmableType | null;
  /**
   * Whether the screen is frozen (task 1.9d, ADR-0026). Only true in placement.
   */
  frozen: boolean;
  /**
   * Each frozen still: its monitor rect in physical px, plus the URL its image
   * is served at. Empty whenever {@link frozen} is false.
   *
   * The URL ends `.png` regardless of what the still is actually encoded as —
   * an opaque versioned identifier, and since ADR-0027 the display format
   * defaults to JPEG. Nothing here may infer the format from the suffix.
   *
   * Rust derives both from one read, so a payload cannot claim frozen with no
   * stills — which would render as a live screen the app believes is frozen.
   */
  stills: FrozenStill[];
  /**
   * The `Ctrl+Space` → painted probe, or `null`.
   *
   * Present on exactly one payload per freeze — the one carrying the new
   * stills — and always `null` in a release build, where Rust stamps none.
   * Echo it with {@link reportFreezeLatency}, never with
   * {@link reportLatency}: the two measure different rows.
   */
  freeze_probe: number | null;
}

/** One monitor's frozen still: where it is, and where to fetch it. */
export interface FrozenStill {
  rect: PhysRect;
  url: string;
}

/**
 * Turns the wire form of the stills — `[x, y, w, h, url]` tuples, which is what
 * serde produces for a Rust tuple — into rects the layout helpers accept.
 *
 * Kept as a tuple on the wire rather than a struct because the monitor list
 * beside it already travels that way; converting in one place here is cheaper
 * than a second convention.
 */
export function stillsFromWire(
  wire: [number, number, number, number, string][],
): FrozenStill[] {
  return wire.map(([x, y, width, height, url]) => ({
    rect: [x, y, width, height],
    url,
  }));
}

/** An area's stacking tier (ADR-0013). */
export type LayerName = 'front' | 'auto' | 'back';

/**
 * Whether an area follows a window (roadmap 1.47). `free` is anchored to the
 * screen, as every new area is. `following` moves with its window. `paused`
 * is anchored to a window that is minimised, hidden or closed: the area waits
 * where it was (pulled back onto the desktop if it hung off it), out of sight
 * unless the user is placing areas (see {@link areaInSight}), and follows
 * again when the window is back.
 */
export type StickyState = 'free' | 'following' | 'paused';

/**
 * What a watch area tells the user about (roadmap 1.58): a change, the end
 * of one, a progress bar that is full (`fills`), a colour that appears
 * (`colour`) or a snapshot it looks like again (`snapshot`, all three roadmap
 * 1.61). It is Rust's `Watch` as the overlay payload sends it. There is no
 * `off` since ADR-0053: a watch area watches from the moment it is made, and
 * pausing it is {@link AreaView.held}.
 */
export type WatchState =
  | 'changes'
  | 'settles'
  | 'fills'
  | 'colour'
  | 'snapshot';

/**
 * Whether an area is drawn at all in this overlay state (roadmap 1.47, the
 * maintainer's decision of 2026-10-12). A paused area's window is minimised,
 * hidden or closed, so while the user works the area is out of sight. It is
 * drawn only in placement, where it can be freed, moved or removed. Rust
 * holds the same rule for input (`Area::waits_out_of_sight`): an area this
 * hides takes no press either.
 */
export function areaInSight(
  sticky: StickyState,
  state: OverlayStateName,
): boolean {
  return sticky !== 'paused' || state === 'placement';
}

/**
 * Every area type on the wire, matching `type_name` in `overlay.rs`.
 *
 * Every type is listed because Rust sends every type, not only the ones a
 * gesture can create. {@link ArmableType} is the narrower set a key can arm.
 *
 * This union is still hand-written, and it is no longer unchecked. UP-TAKE
 * `I-55` was that an eighth `AreaType` forces an arm in `type_name`'s exhaustive
 * match and leaves this file silent, so the new name would arrive at runtime
 * outside the union with no type error and no failing test, and the area would
 * draw as a default one. `area-kinds.test.ts` reads `type_name` out of the Rust
 * source and compares the two sets, so that change now goes red here as well.
 *
 * ⚠️ **The check is a text comparison, not a generated file.** It fails loudly
 * if `type_name` is renamed or its `match` reshaped, rather than passing on an
 * empty extraction, but it cannot see a name that reaches the frontend by any
 * route other than that function.
 */
export type AreaKind =
  | 'default'
  | 'screenshot'
  | 'record'
  | 'ocr'
  | 'upscale'
  | 'analysis'
  | 'filter'
  | 'watch';

/**
 * One area as Rust sends it. Every rectangle is **physical** and already laid
 * out by Rust, including the close control's: the overlay is click-through, so
 * that control is hit-tested against the Rust-side rectangle rather than as a
 * DOM element, and computing a second one here is how it would end up drawn
 * somewhere it cannot be clicked.
 */
export interface AreaView {
  id: number;
  rect: PhysRect;
  close: PhysRect;
  layer: LayerName;
  kind: AreaKind;
  /**
   * How the area shows what it read (roadmap 1.45, ADR-0046 decision 9):
   * `in_place` or `rendered`. Every area carries one, and only an OCR area's
   * means anything. Before 1.45 the page took it from the settings, for every
   * OCR area at once; the setting is now only what a new OCR area starts with.
   */
  ocr_behaviour: OcrBehaviour;
  /** Whether the area follows a window. See {@link StickyState}. */
  sticky: StickyState;
  /** What a watch area watches for. See {@link WatchState}. */
  watch: WatchState;
  /**
   * Whether the user paused the area's ongoing work (ADR-0053). Rust only
   * sets it on a type that keeps working, so the page says *paused* on any
   * area that carries it.
   */
  held: boolean;
  /**
   * Whether the area reads its region now (roadmap 1.58). Rust's
   * `Area::is_watching`, the answer the watcher reads by, so the page draws
   * the mark from that and never works it out for itself (ADR-0048; review
   * of #154, round 1, found the two disagreeing when it did).
   */
  watching: boolean;
  /** The name the user gave the area, or `null` (the founder, 2026-11-03). */
  name: string | null;
  /**
   * Magnification (§3.4), `1` at natural size.
   *
   * **Nothing here scales by it.** The magnified pixels arrive as a pin sized
   * to fill the area, so the ratio is already in the image; this is what lets
   * the area *say* how far it is zoomed, which is what makes scrolling back
   * discoverable.
   */
  zoom: number;
  /**
   * The grab bar's rectangle, or `null` when neither placement fits on a
   * screen. Roadmap 1.17(b2), ADR-0028 D1.
   *
   * Laid out by Rust for the same reason {@link AreaView.close} is, and the
   * consequence of getting it wrong is worse rather than equal: the hook
   * hit-tests this exact rectangle, so a bar drawn from a second calculation
   * here would be a bar the user can see and cannot grab. That failure is
   * silent: the area simply refuses to move.
   *
   * `null` is a real state, not an error. The area then behaves as it did
   * before 1.17(b2): dismissable, resizable, and movable only from its body.
   */
  bar: PhysRect | null;
  /**
   * The outside resize handles: four below `CHROME_INSIDE_SPAN`, and **empty
   * above it**, where the bands are part of the area's own drawn border
   * (ADR-0028 D4).
   *
   * Empty is the common case and means *this area resizes from its edges*, not
   * *this area cannot be resized*.
   */
  handles: PhysRect[];
}

/** The payload of the `overlay://areas` event: every area, bottom-first. */
export interface AreasPayload {
  areas: AreaView[];
}

/**
 * The payload of `overlay://flash`: a user-initiated action on this area
 * succeeded, and the area should acknowledge it.
 *
 * `nonce` changes on every emit so a repeat of the same action on the same area
 * restarts the animation instead of being coalesced into no visible change —
 * which would fail in exactly the way this feature exists to fix.
 */
export interface FlashPayload {
  id: number;
  nonce: number;
}

/**
 * The payload of `overlay://active-monitor`: which monitor holds the cursor.
 *
 * An index into the `monitors` array of the last {@link StatePayload}. `null`
 * when the cursor is in a dead zone between mismatched monitors.
 */
export interface ActiveMonitorPayload {
  index: number | null;
}

/**
 * The payload of the `overlay://pin` event: one area's capture is ready.
 *
 * Carries a **URL, not bytes**. The `uptake-area://` scheme exists precisely so
 * a ~270 KB capture never crosses this JSON bridge — see the Rust `captures`
 * module.
 */
/**
 * One area's OCR state, as `overlay://ocr` reports it (roadmap 1.26).
 *
 * Kept in step with `Status::as_str` in `src-tauri/src/ocr.rs` by hand, for the
 * reason {@link ArmableType} is: the wire has no shared schema. The failure
 * mode differs, though, and it is worth naming. A name Rust sends and this
 * union does not carry is **not** refused anywhere -- unlike an arm, which Rust
 * rejects -- it simply falls through {@link ocrLine}'s switch. That is why the
 * default arm there renders the raw status rather than nothing.
 */
export type OcrStatus = 'working' | 'text' | 'empty' | 'unavailable' | 'failed';

/**
 * The payload of the `overlay://ocr` event: one area's recognition state.
 *
 * A separate event from `overlay://areas` for the reason {@link PinPayload} is
 * separate: an area exists the instant the drag ends and its text lands
 * hundreds of milliseconds later.
 */
export interface OcrPayload {
  id: number;
  status: OcrStatus;
  /**
   * The recognised text, or the reason there is none.
   *
   * One field for both, because {@link OcrPayload.status} already says which it
   * is and both render in the same place -- the area's own rectangle. Two
   * nullable fields would let a payload carry both or neither, which is two
   * states nothing can draw.
   */
  detail: string | null;
  /**
   * The CHARACTERS, in reading order, when `status` is `text`; empty otherwise.
   * Each carries the word it belongs to (roadmap 1.44; the name `words` is kept
   * from 1.41, when each entry was a word). An OCR area that reads in place
   * draws from these: one mark per word, a band over the selected characters.
   */
  words: OcrWordPayload[];
}

/**
 * One recognised CHARACTER: Rust's `OcrWordPayload` (roadmap 1.44; before it,
 * one word, and the name was kept so the contract changed by one field).
 *
 * `word` says which word it belongs to, from `0` across the reading: the marks
 * are drawn one per word by grouping on it, and a selection is made of these
 * characters. A word or block the engine could not split further is one entry
 * holding its whole text. `outline` is the character's four corners, clockwise
 * from the top-left, as `[x, y]` pairs in **area-local physical pixels**:
 * `(0, 0)` is the area's top-left when it was read.
 */
export interface OcrWordPayload {
  text: string;
  word: number;
  line: number;
  outline: [number, number][];
}

/**
 * The payload of `overlay://ocr-selection`: which characters of one area are
 * selected, as the first and last index into its latest `words` (characters
 * since roadmap 1.44), or `null`.
 */
export interface OcrSelectionPayload {
  id: number;
  range: [number, number] | null;
}

/**
 * Where each word sits inside its area, in CSS pixels (roadmap 1.41).
 *
 * The box around each outline, divided by the WebView's own scale (ADR-0011)
 * and shifted by `inset`, the area's border width: an absolutely positioned
 * child is measured from inside the border, while the words were measured from
 * the area's outer edge.
 */
export function ocrWordBoxes(
  words: readonly OcrWordPayload[],
  dpr: number,
  inset: number,
): CssRect[] {
  const byWord = new Map<number, OcrWordPayload[]>();
  for (const unit of words) {
    const group = byWord.get(unit.word);
    if (group) group.push(unit);
    else byWord.set(unit.word, [unit]);
  }
  return [...byWord.values()].map((group) => boxOf(group, dpr, inset));
}

/**
 * The selection drawn as ONE connected band per line, gaps included, the way
 * a phone draws a text selection (`ADR-0046` decision 3, the founder's
 * reference being Samsung's).
 *
 * Each band spans from the first selected character of its line to the last,
 * top to bottom over those characters. `range` may be in either order.
 */
export function ocrSelectionBands(
  words: readonly OcrWordPayload[],
  range: readonly [number, number] | null,
  dpr: number,
  inset: number,
): CssRect[] {
  if (range === null || words.length === 0) return [];
  const first = Math.max(0, Math.min(range[0], range[1]));
  const last = Math.min(words.length - 1, Math.max(range[0], range[1]));
  const byLine = new Map<number, OcrWordPayload[]>();
  for (const word of words.slice(first, last + 1)) {
    const line = byLine.get(word.line);
    if (line) line.push(word);
    else byLine.set(word.line, [word]);
  }
  return [...byLine.values()].map((line) => boxOf(line, dpr, inset));
}

/** One selection handle: where it hangs from, and which way it points. */
export interface OcrHandle {
  /** `start` hangs down-left of the first character, `end` down-right of the last. */
  end: 'start' | 'end';
  x: number;
  y: number;
  size: number;
}

/**
 * The two handles of a selection, Samsung style, at the corners the hook
 * hit-tests (`ocr_words::handle_at`): the start handle below the first
 * selected character's bottom-left corner, the end handle below the last one's
 * bottom-right. `reach` is the handle's size in physical pixels, the hook's
 * `SELECTION_HANDLE_REACH`. The hook's grab target around each corner is
 * deliberately larger than the teardrop drawn here, so a press slightly off
 * the handle still takes it.
 */
export function ocrSelectionHandles(
  words: readonly OcrWordPayload[],
  range: readonly [number, number] | null,
  dpr: number,
  inset: number,
  reach: number,
): OcrHandle[] {
  if (range === null || words.length === 0) return [];
  const first = words[Math.max(0, Math.min(range[0], range[1]))];
  const last = words[Math.min(words.length - 1, Math.max(range[0], range[1]))];
  if (!first || !last) return [];
  const size = reach / dpr;
  const [startX, startY] = first.outline[3] ?? [0, 0];
  const [endX, endY] = last.outline[2] ?? [0, 0];
  return [
    {
      end: 'start',
      x: startX / dpr - inset - size,
      y: startY / dpr - inset,
      size,
    },
    { end: 'end', x: endX / dpr - inset, y: endY / dpr - inset, size },
  ];
}

/** The CSS box around every corner of `words`. */
function boxOf(
  words: readonly OcrWordPayload[],
  dpr: number,
  inset: number,
): CssRect {
  const xs = words.flatMap((word) => word.outline.map(([x]) => x));
  const ys = words.flatMap((word) => word.outline.map(([, y]) => y));
  const left = Math.min(...xs);
  const top = Math.min(...ys);
  return {
    x: left / dpr - inset,
    y: top / dpr - inset,
    width: (Math.max(...xs) - left) / dpr,
    height: (Math.max(...ys) - top) / dpr,
  };
}

/** `Ctrl+C` in Placement: copy the OCR area under the cursor (roadmap 1.41). */
export function isCopyKey(
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'altKey' | 'metaKey'>,
): boolean {
  return (
    event.ctrlKey &&
    !event.altKey &&
    !event.metaKey &&
    event.key.toLowerCase() === 'c'
  );
}

/** `Ctrl+A` in Placement: select all the text of the OCR area under the cursor. */
export function isSelectAllKey(
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'altKey' | 'metaKey'>,
): boolean {
  return (
    event.ctrlKey &&
    !event.altKey &&
    !event.metaKey &&
    event.key.toLowerCase() === 'a'
  );
}

/**
 * What an area shows for a given OCR state.
 *
 * The recognised text is returned unchanged; every other state gets a sentence,
 * in the user's language (roadmap 1.38). A reason Rust gives for `unavailable`
 * or `failed` is shown as it arrives, in the language it was produced in, the
 * same way a failure dialog shows its reason.
 * **`empty` is a success and reads like one** -- an area drawn over a picture
 * legitimately has no text in it, and wording that as a failure would teach the
 * user to ignore the message that matters.
 */
export function ocrLine(language: Language, payload: OcrPayload): string {
  switch (payload.status) {
    case 'working':
      return text(language, 'ocr.reading');
    case 'text':
      return payload.detail ?? '';
    case 'empty':
      return text(language, 'ocr.empty');
    case 'unavailable':
      return payload.detail ?? text(language, 'ocr.unavailable');
    case 'failed':
      return payload.detail ?? text(language, 'ocr.failed');
    default:
      // Unreachable while this union matches `Status::as_str`, and deliberately
      // not `never`-asserted into a crash: a Rust-side status this build does
      // not know about should degrade to showing its name, not blank the area.
      return payload.status;
  }
}

export interface PinPayload {
  id: number;
  /**
   * `null` means this area's pixels are **gone** and it must draw the live
   * screen again. Two cases produce it: a scroll back to natural size (§3.4's
   * floor), and a type conversion away from **any magnified area** or from a
   * `Screenshot` whose pin was its whole content (roadmap 1.27). Before zoom
   * existed a pin was only ever dropped along with its area, so this event never
   * had to say so.
   *
   * The second case said "a magnified `Default`" until 2026-08-22, when roadmap
   * 1.24 made it under-describe its own set. It is wider again under roadmap
   * 1.29, and for a different reason: an `Upscale` area is no longer magnified,
   * it holds a **sharpened** still, and converting away from it drops that.
   * `set_kind`'s condition names no type at all now -- it compares the capture
   * the area WANTS against the one it HAS (`Area::retake`), so a type is
   * covered by answering that question rather than by being listed here.
   */
  url: string | null;
}

/**
 * The payload of the `overlay://hover` event: the area under the cursor.
 *
 * **It carries no cursor**, and that is settled rather than missing. This
 * interface briefly had a `cursor` keyword for the frontend to apply; it never
 * did anything, because the overlay is `WS_EX_TRANSPARENT` in every visible
 * state (ADR-0016) and so receives no `WM_SETCURSOR` at any position. ADR-0025
 * chose the surviving route — a narrow `SetSystemCursor` override on the Rust
 * side — and deleted this half rather than leave it looking functional.
 */
/**
 * The payload of `overlay://drawn` (roadmap 1.58): the generation of what Rust
 * has just sent that changes the drawing. The page echoes it with its mark
 * confirmations, and Rust counts only a confirmation that echoes the latest
 * (`watch.rs`, `emit_redraw`).
 */
export interface DrawnPayload {
  generation: number;
}

export interface HoverPayload {
  id: number | null;
  /**
   * Reveal the hovered area's close control without lighting the area up.
   *
   * Set when the cursor is merely inside a pass-through area rather than on
   * something it would grab. The highlight means *this is what a press will
   * take* (see the `.area.hovered` rule's own comment), which a pass-through
   * body does not honour, so one id cannot carry both facts. Rust decides it;
   * this side must not re-derive it, because the rule that produces it is the
   * Living input rule and that lives in one place on purpose.
   */
  chromeOnly: boolean;
}

/** One row of the per-area menu, positioned by Rust. */
export interface MenuItemView {
  rect: PhysRect;
  label: string;
  checked: boolean;
  /**
   * A press on this row does something. `false` on a row that would do nothing
   * right now, such as "Stick to window" with no window under the area: Rust
   * ignores a click there and never reports the row hovered, and the page
   * draws it greyed out.
   */
  enabled: boolean;
  /**
   * This row opens a child list, so it draws the marker that says so.
   *
   * One lowercase word, like every other key in this payload, and that is
   * deliberate rather than incidental: `UT-F-72` is a payload key that reached
   * this side only because of a `#[serde(rename_all)]` that, at the time, no
   * gate in the repository could see being removed. `#56` has since covered that
   * one struct, so it is the eleven payloads without a rename that carry the
   * open class now. A name that is identical in both conventions needs no
   * attribute and so has nothing to lose either way.
   */
  parent: boolean;
}

/** The open child list of one parent row (roadmap 1.28). */
export interface ChildMenuView {
  rect: PhysRect;
  items: MenuItemView[];
  hovered: number | null;
  /**
   * Index into {@link MenuView.items} of the row this list belongs to, drawn as
   * open. Separate from `hovered` because both are true at once: while the
   * pointer is in this list nothing at the top level is hovered, and the row it
   * came from still has to read as its source.
   */
  owner: number;
}

/** The open per-area menu (ADR-0013's Layer control). */
export interface MenuView {
  rect: PhysRect;
  items: MenuItemView[];
  hovered: number | null;
  /** The open child list, drawn on top of the rows beneath it. */
  child: ChildMenuView | null;
}

/** The payload of the `overlay://menu` event; `menu` is null when none is open. */
export interface MenuPayload {
  menu: MenuView | null;
}

/**
 * The first-run coach as Rust asks for it drawn (roadmap 1.18, ADR-0043).
 *
 * Rust owns the tour: which step, whether it shows, which monitor it belongs
 * on. This side draws the panel and reports back where it drew it, because
 * only the WebView knows how tall wrapped prose is. See
 * `src-tauri/src/first_run.rs` for why the geometry flows this way round.
 */
export interface CoachView {
  /** 1 to 4. */
  step: number;
  /** Whether the overlay is in Living, which changes step 3's closing line. */
  living: boolean;
  /** The monitor the panel belongs on, physical px. */
  monitor: PhysRect;
  /** Echoed back with the layout report, so Rust can refuse a stale one. */
  generation: number;
}

/** The payload of `overlay://coach`; `coach` is null when nothing is shown. */
export interface CoachPayload {
  coach: CoachView | null;
}

/**
 * A magnification as the badge prints it: `2×`, `1.25×`, `3.5×`.
 *
 * **Trailing zeros are dropped rather than padded to a fixed width.** The
 * factor moves in quarters, so a fixed two decimals prints `2.00×` for the
 * commonest value in the range and reads as a measurement rather than as a
 * setting. `toFixed(2)` first, then trim, because the value has crossed a JSON
 * bridge as an IEEE double and `1.25 * 3` is not exactly `3.75`.
 */
export function formatZoom(factor: number): string {
  const fixed = factor.toFixed(2).replace(/\.?0+$/, '');
  return `${fixed}×`;
}

/** An area ready to draw: CSS geometry plus the state that styles it. */
export interface AreaFrame {
  id: number;
  rect: CssRect;
  close: CssRect;
  layer: LayerName;
  kind: AreaKind;
  /** How an OCR area shows what it read. See {@link AreaView.ocr_behaviour}. */
  ocrBehaviour: OcrBehaviour;
  /** Whether the area follows a window. See {@link StickyState}. */
  sticky: StickyState;
  /** The area is reading its region now: draw its watching mark. */
  watching: boolean;
  /** The area's name, shown on it, or `null`. */
  name: string | null;
  /** The user paused the area (ADR-0053): draw its paused mark. */
  held: boolean;
  /** Magnification (§3.4), `1` at natural size. See {@link AreaView.zoom}. */
  zoom: number;
  /** Draw this area as the one a press would grab: brighter, lit border. */
  hovered: boolean;
  /** Draw this area's close control. A superset of {@link AreaFrame.hovered}:
   * every highlighted area shows its control, and a pass-through area the cursor
   * is inside shows the control alone. */
  showClose: boolean;
  /** The grab bar ready to draw, or `null` when this area has none. */
  bar: CssRect | null;
  /** The outside resize handles ready to draw; empty for a large area. */
  handles: CssRect[];
  /** Draw this area's grab bar and outside handles. The same rule as
   * {@link AreaFrame.showClose}. The whole of an area's outside chrome appears
   * and disappears together, so a hover cannot leave half of it on screen. */
  showBar: boolean;
  /** What the grab bar says: this area's type, in words (ADR-0028 D3). */
  label: string;
  /** This area is the source of a live move or resize: draw it as where the
   * area is coming *from*, not as a second area. */
  source: boolean;
}

/**
 * What the grab bar calls each area type (ADR-0028 D3).
 *
 * # Why a `Record` and not a `switch`
 *
 * `Record<AreaKind, string>` is exhaustive at COMPILE time: a ninth member of
 * {@link AreaKind} fails to typecheck here rather than silently drawing a blank
 * bar. That matters more than usual in this repository: `UT-F-76` is the record
 * of five separate enumerations of one type set each coming back short, and
 * `I-62` is `AreaType::ALL` being hand-maintained with every test that would
 * catch a short list reading the short list.
 *
 * This adds no new enumeration of the type vocabulary. {@link AreaKind} is
 * already pinned against Rust's `type_name` by `area-kinds.test.ts`, so the keys
 * here are checked against the Rust source by a test that already exists, and
 * only the *words* are new.
 *
 * # The words are shared with the first-run tour
 *
 * ADR-0028 left *"what the type label says"* open and assigned it to roadmap
 * 1.18, because the same words have to teach the model in the tutorial. 1.18's
 * tour now reads its type names from here (`coach-copy.ts`, pinned by
 * `coach-copy.test.ts`), so the tour, the bar and the area menu say one word
 * for each type. These match `conversion_label`'s spelling in `placement.rs`
 * for the types that have behaviour. Whether `ocr` should read "Text" for
 * the ordinary user, as the 1.18 mockup had it, is an open naming question and
 * would change all three at once.
 *
 * # In the user's language
 *
 * Since roadmap 1.38 the words come from `locales/strings.json`, the file the
 * Rust menu reads too, in the language Rust chose.
 */
export function kindLabels(language: Language): Record<AreaKind, string> {
  return {
    default: text(language, 'kind.default'),
    screenshot: text(language, 'kind.screenshot'),
    record: text(language, 'kind.record'),
    ocr: text(language, 'kind.ocr'),
    upscale: text(language, 'kind.upscale'),
    analysis: text(language, 'kind.analysis'),
    filter: text(language, 'kind.filter'),
    watch: text(language, 'kind.watch'),
  };
}

/** One drawable row. */
export interface MenuItemFrame {
  rect: CssRect;
  label: string;
  checked: boolean;
  hovered: boolean;
  /** Draw the row greyed out: a press on it does nothing right now. */
  disabled: boolean;
  /** Draw the marker that says this row opens a child list. */
  parent: boolean;
  /** This row's child list is open, so draw it as the list's source. */
  open: boolean;
}

/** The open menu ready to draw. */
export interface MenuFrame {
  rect: CssRect;
  items: MenuItemFrame[];
  /** The open child list, or null when no parent row has one open. */
  child: { rect: CssRect; items: MenuItemFrame[] } | null;
}

/**
 * Converts the area set into drawable frames, marking the hovered one.
 *
 * Returns nothing when the `dpr` is unusable, matching {@link physRectsToCss} —
 * an area drawn at a `NaN` position is worse than an area not drawn, because it
 * still cannot be clicked but now also hides what is underneath.
 *
 * `labels` are the type names in the user's language, from {@link kindLabels}.
 * The page passes them; the English default is for tests that do not care.
 */
export function areaFramesCss(
  areas: readonly AreaView[],
  origin: Origin,
  dpr: number,
  hoveredId: number | null,
  draggedId: number | null = null,
  hoverChromeOnly = false,
  labels: Readonly<Record<AreaKind, string>> = kindLabels('en'),
): AreaFrame[] {
  const rects = physRectsToCss(
    areas.map((area) => area.rect),
    origin,
    dpr,
  );
  const closes = physRectsToCss(
    areas.map((area) => area.close),
    origin,
    dpr,
  );
  if (rects.length !== areas.length || closes.length !== areas.length)
    return [];
  // The bar is nullable and the handle list has no fixed length, so neither can
  // ride along in a same-length array the way `rect` and `close` do. Converted
  // per area instead, which keeps the null a null rather than turning it into a
  // fabricated rectangle: `physRectsToCss` also returns `[]` for an unusable
  // `dpr`, and a bar drawn at `NaN` is exactly the "visible and ungrabbable"
  // state `AreaView.bar` warns about.
  const barOf = (area: AreaView): CssRect | null =>
    area.bar === null
      ? null
      : (physRectsToCss([area.bar], origin, dpr)[0] ?? null);
  return areas.map((area, index) => ({
    id: area.id,
    // Checked above, so these are present; the non-null assertions keep the
    // types honest without a second guard per element.
    rect: rects[index] as CssRect,
    close: closes[index] as CssRect,
    layer: area.layer,
    kind: area.kind,
    ocrBehaviour: area.ocr_behaviour,
    sticky: area.sticky,
    watching: area.watching,
    name: area.name,
    held: area.held,
    zoom: area.zoom,
    // A dragged area is not also "hovered": the hover chrome invites a gesture
    // that is already under way, and its close control would sit at the source
    // position while the cursor is somewhere else entirely.
    //
    // `hoverChromeOnly` splits what used to be one flag. The highlight is a
    // claim about what a press will grab, so it is withheld when the hover came
    // from containment alone; the control is not a claim about anything and is
    // shown either way. Without the split a large Filter area sat permanently
    // lit with a permanent close control over the user's content.
    hovered: area.id === hoveredId && area.id !== draggedId && !hoverChromeOnly,
    showClose: area.id === hoveredId && area.id !== draggedId,
    bar: barOf(area),
    handles: physRectsToCss(area.handles, origin, dpr),
    // Deliberately the same condition as `showClose` rather than a second rule.
    // The bar, the handles and the close control are one surface as far as the
    // user is concerned (all of an area's outside chrome), and a hover that
    // revealed two of the three would read as chrome failing to draw.
    showBar: area.id === hoveredId && area.id !== draggedId,
    label: labels[area.kind],
    source: area.id === draggedId,
  }));
}

/** One list's rows in CSS geometry, or `null` when the conversion fails. */
function menuItemsCss(
  view: { items: MenuItemView[]; hovered: number | null },
  origin: Origin,
  dpr: number,
  openIndex: number | null = null,
): MenuItemFrame[] | null {
  const rects = physRectsToCss(
    view.items.map((item) => item.rect),
    origin,
    dpr,
  );
  if (rects.length !== view.items.length) return null;
  return view.items.map((item, index) => ({
    rect: rects[index] as CssRect,
    label: item.label,
    checked: item.checked,
    hovered: index === view.hovered,
    disabled: !item.enabled,
    parent: item.parent,
    open: index === openIndex,
  }));
}

/**
 * Converts the open menu into drawable geometry, or `null` when none is open.
 *
 * The child list's own `null` checks are **forced by the types and unreachable
 * in practice**, and saying so is the point. The only way a conversion fails is
 * an unusable `dpr` ({@link physRectsToCss}), `dpr` is one scalar shared by both
 * lists, and the parent is converted first, so there is no input for which the
 * parent succeeds and the child does not.
 *
 * An earlier version of this comment claimed the branch *"drops the whole menu,
 * rather than drawing the parent alone"*, and a test asserted it. Both were
 * describing behaviour no input can produce: an independent review mutated the
 * branch to draw the parent alone and the whole suite stayed green, because the
 * only case reaching it is the `dpr` case that returns two lines earlier. The
 * claim is gone and the test with it; the `null` handling stays because
 * TypeScript requires it, which is a different and honest reason.
 */
export function menuFrameCss(
  menu: MenuView | null,
  origin: Origin,
  dpr: number,
): MenuFrame | null {
  if (menu === null) return null;
  const rect = physRectToCss(menu.rect, origin, dpr);
  if (rect === null) return null;
  const items = menuItemsCss(menu, origin, dpr, menu.child?.owner ?? null);
  if (items === null) return null;
  let child: MenuFrame['child'] = null;
  if (menu.child !== null) {
    const childRect = physRectToCss(menu.child.rect, origin, dpr);
    const childItems = menuItemsCss(menu.child, origin, dpr);
    if (childRect === null || childItems === null) return null;
    child = { rect: childRect, items: childItems };
  }
  return { rect, items, child };
}

/**
 * The payload of the `placement://selection` event: the live drag rectangle, or
 * `null` when nothing is being dragged.
 */
export interface SelectionPayload {
  rect: PhysRect | null;
  /**
   * A latency probe on sampled frames, or null. Echo it back **after this frame
   * has painted** and Rust closes the loop on its own clock — the value is
   * opaque here on purpose, so no epoch has to be reconciled across the bridge.
   */
  probe: number | null;
  /**
   * The area being moved or resized, if any. It is drawn as the drag's *source*
   * — where the area is coming from — rather than as a normal area, so a move
   * does not look like two areas existing at once.
   */
  source: number | null;
}

/**
 * Converts physical virtual-desktop rects into CSS rects in the overlay's
 * viewport. The one conversion shared by every physical rect the overlay draws
 * — the per-monitor focus frames, the persistent area borders, and the live
 * placement selection box.
 *
 * It uses **the WebView's own `devicePixelRatio`**, not a value from Rust: the
 * WebView is the authority on the scale it laid out in (ADR-0011), and deriving
 * it anywhere else reintroduces the scale-mismatch bug that ADR exists to
 * prevent. CSS `(0, 0)` is the overlay's top-left, which is the virtual-desktop
 * origin, so a rect at physical `(x, y)` sits at `((x − ox) / dpr, (y − oy) / dpr)`.
 *
 * Returns nothing for a non-finite or non-positive `dpr` rather than emitting
 * `NaN`-positioned rectangles — the same fail-safe posture the Rust scale check
 * takes. Better nothing drawn than a garbage rectangle.
 */
export function physRectsToCss(
  rects: readonly PhysRect[],
  origin: Origin,
  dpr: number,
): CssRect[] {
  if (!Number.isFinite(dpr) || dpr <= 0) return [];
  const [ox, oy] = origin;
  return rects.map(([x, y, width, height]) => ({
    x: (x - ox) / dpr,
    y: (y - oy) / dpr,
    width: width / dpr,
    height: height / dpr,
  }));
}

/**
 * Converts the monitor rects into the per-monitor focus frames (Placement).
 * A thin wrapper over {@link physRectsToCss} kept for the component's clarity.
 */
export function monitorFramesCss(
  monitors: readonly PhysRect[],
  origin: Origin,
  dpr: number,
): CssRect[] {
  return physRectsToCss(monitors, origin, dpr);
}

/**
 * Converts a single physical rect (the live selection box) into a CSS rect, or
 * `null` when there is nothing to draw or the `dpr` is unusable.
 */
export function physRectToCss(
  rect: PhysRect | null,
  origin: Origin,
  dpr: number,
): CssRect | null {
  if (rect === null) return null;
  return physRectsToCss([rect], origin, dpr)[0] ?? null;
}

/**
 * The inverse of {@link physRectToCss}: a rect in the overlay's CSS viewport,
 * as physical virtual-desktop pixels.
 *
 * Used for the first-run coach's layout report (roadmap 1.18), and it has to
 * be THE inverse rather than a second derivation: Rust hit-tests presses
 * against what this returns, so a rect off by the origin would put a button
 * somewhere the user is not aiming. The round trip is tested.
 *
 * Rounded outward, so a button is never a pixel smaller as a target than it
 * looks. Returns null for a `dpr` the forward conversion also refuses.
 */
export function cssRectToPhys(
  rect: CssRect,
  origin: Origin,
  dpr: number,
): PhysRect | null {
  if (!Number.isFinite(dpr) || dpr <= 0) return null;
  const [ox, oy] = origin;
  const left = Math.floor(rect.x * dpr + ox);
  const top = Math.floor(rect.y * dpr + oy);
  const right = Math.ceil((rect.x + rect.width) * dpr + ox);
  const bottom = Math.ceil((rect.y + rect.height) * dpr + oy);
  return [left, top, Math.max(0, right - left), Math.max(0, bottom - top)];
}

/**
 * Tells Rust where the coach's panel and buttons were drawn. Never throws, for
 * the reason {@link escapeOverlay} does not: the coach is on screen either
 * way, and a rejection here would be an unhandled promise in a render effect.
 */
export async function reportCoachLayout(
  invoke: Invoke,
  generation: number,
  panel: PhysRect,
  next: PhysRect,
  skip: PhysRect | null,
): Promise<boolean> {
  try {
    await invoke('overlay_report_coach', { generation, panel, next, skip });
    return true;
  } catch (error) {
    console.error('Failed to report the coach layout:', error);
    return false;
  }
}

/**
 * A CSS rect reduced to a comparison key.
 *
 * The `{#each}` over the monitor frames already keys on exactly this, so the
 * two cannot disagree about what "the same monitor" means.
 */
export function frameKey(frame: CssRect): string {
  return `${frame.x},${frame.y},${frame.width},${frame.height}`;
}

/**
 * The frames that are showing a frozen still, as {@link frameKey}s.
 *
 * # Why this exists, and why a boolean was wrong
 *
 * Until 2026-08-05 the component asked one question — *are there any stills?* —
 * and painted the `frozen` badge on **every** monitor frame if the answer was
 * yes. That was correct for exactly as long as a freeze covered the whole
 * desktop. [ADR-0026]'s third amendment narrows a freeze to the cursor's
 * monitor, so on a four-monitor desktop one still would have put the word
 * *frozen* on three live screens.
 *
 * **That is the inverse of the thing the amendment was for.** Its *Honesty at
 * the boundary* argument is that the un-frozen monitors visibly stay live, so
 * the user can see what they will get rather than being told something false.
 * A badge derived from a count told them something false. Found in the
 * independent review of PR #42, before the narrowing shipped.
 *
 * Derived from the **converted** frames rather than from the raw stills, which
 * preserves a property the conversion's own comment relies on: a still whose
 * rect will not convert is dropped rather than drawn at a fallback position,
 * and that monitor must then read as live, because it is.
 *
 * [ADR-0026]: the private planning repo's
 * `DECISIONS/ADR-0026-freeze-on-demand-trigger.md`
 */
export function frozenFrameKeys(
  stillFrames: readonly { frame: CssRect }[],
): Set<string> {
  return new Set(stillFrames.map((still) => frameKey(still.frame)));
}

/** Whether this state dims the screen and shows the focus frames (Placement). */
export function showsTint(state: OverlayStateName): boolean {
  return state === 'placement';
}

/**
 * Whether this state may show the per-area menu — any visible state. The menu
 * is reachable from Living too (ADR-0016: right-click on the topmost
 * interactive area), not just from Placement; only a hidden overlay can never
 * legitimately have one, and Rust closes the menu on every transition to
 * hidden anyway, so this is the belt to that suspender.
 */
export function showsMenu(state: OverlayStateName): boolean {
  return state !== 'hidden';
}

/**
 * Emits the `Esc` intent. Never throws: `Esc` is a dismiss path, and an
 * unhandled rejection here would strand the user with the overlay holding
 * focus. Returns whether the intent landed.
 */
export async function escapeOverlay(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_escape');
    return true;
  } catch (error) {
    console.error('Failed to emit the escape intent:', error);
    return false;
  }
}

/**
 * Whether this key removes the area under the cursor (PRODUCT-VISION §4.3:
 * `Delete` removes, `Esc` never does).
 *
 * `Backspace` is deliberately **not** included. On a keyboard without a
 * dedicated `Delete` key it is the obvious substitute, but it is also the key
 * people press reflexively to undo their last input — and dismissing an area
 * has no undo.
 */
export function isRemoveKey(key: string): boolean {
  return key === 'Delete';
}

/**
 * Whether this key pauses or resumes the area under the cursor (ADR-0053):
 * `P` in either case, bare. A chord is not it, for the reason
 * {@link armedTypeForKey} gives. Rust's `placement_key` matches the same rule
 * for the hook route.
 */
export function isHoldKey(
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'altKey' | 'metaKey'>,
): boolean {
  return (
    !event.ctrlKey &&
    !event.altKey &&
    !event.metaKey &&
    event.key.toLowerCase() === 'p'
  );
}

/**
 * Pauses or resumes the area under the cursor (ADR-0053). Never throws, for
 * the same reason {@link dismissFocusedArea} does not; over empty overlay or
 * an area with nothing to pause, Rust does nothing.
 */
export async function toggleHeldFocusedArea(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_toggle_held_focused');
    return true;
  } catch (error) {
    console.error('Failed to pause or resume the focused area:', error);
    return false;
  }
}

/**
 * Whether this event is the freeze toggle — `Ctrl+Space` (ADR-0026).
 *
 * # Why a chord where arming uses a bare letter
 *
 * Bare single letters are the *arming* namespace: `s` is Screenshot, `f` is
 * Filter and `u` is Upscale today, and OCR, Analysis and Record each want their
 * initial. A view toggle taking one would spend a slot the type system needs.
 * `armedTypeForKey` below rejects every `Ctrl`/`Alt`/`Meta` chord by
 * construction, so this chord **cannot** collide with arming however many types
 * are added.
 *
 * This listed Filter and Upscale among the types that merely *want* an initial
 * until 2026-08-21, 54 lines above the arms that give them one. Roadmap 1.23
 * spent `f` and 1.24 spent `u`; since 1.26 and 1.58 five letters are claimed
 * (`S F U O W`), not one.
 *
 * `Space` alone was the better key on ergonomics and was deliberately left
 * unclaimed for a future area-level action (ADR-0026 decision 8).
 *
 * `Alt` is excluded because it already means "suppress snapping" during
 * placement; `Meta` because `Win+Space` is the Windows layout switcher.
 */
export function isFreezeKey(
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'altKey' | 'metaKey'>,
): boolean {
  // `event.key` for the space bar is a single space, not `'Space'` — that is
  // `event.code`. Testing the wrong one is a binding that never fires and looks
  // like a dead feature.
  return event.key === ' ' && event.ctrlKey && !event.altKey && !event.metaKey;
}

/**
 * An area type a direct key can arm for the next drag (ADR-0018 §1).
 *
 * Kept in step with `armable_type` in `overlay.rs` by hand, because the wire
 * has no shared schema. Rust rejects a name it does not know, so a drift here
 * fails as a refused arm rather than as an area of the wrong type.
 */
export type ArmableType = Extract<
  AreaKind,
  'screenshot' | 'filter' | 'upscale' | 'ocr' | 'watch'
>;

/**
 * Which type this key arms, or `null` if it arms nothing.
 *
 * Takes the event rather than the bare key, unlike {@link isRemoveKey} — and
 * the difference is deliberate. Arming changes what the *next gesture means*,
 * so a chord the user pressed for some other reason must not trigger it, and
 * `Alt` in particular already has a meaning during placement (it suppresses
 * snapping). A guard that lives in the predicate cannot be forgotten at a call
 * site; one that lives in the handler can.
 *
 * `Shift` is not excluded: `Shift+S` is just how a capital `S` is typed.
 */
export function armedTypeForKey(
  event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'altKey' | 'metaKey'>,
): ArmableType | null {
  if (event.ctrlKey || event.altKey || event.metaKey) {
    return null;
  }
  switch (event.key.toLowerCase()) {
    case 's':
      return 'screenshot';
    case 'f':
      return 'filter';
    // Roadmap 1.24. `U` for Upscale; roadmap 1.29 made it sharpen in place
    // rather than magnify (ADR-0031). This arms it and nothing here knows
    // either -- the enhancement is entirely Rust-side, which is why the change
    // reached no frontend behaviour.
    case 'u':
      return 'upscale';
    // Roadmap 1.26. `O` for OCR, the fourth type to earn a gesture. Unlike
    // `U`'s note above, this one does reach frontend behaviour: an OCR area
    // renders its recognised text rather than pixels, so {@link OcrPayload} and
    // the `overlay://ocr` listener are the other half of this key.
    case 'o':
      return 'ocr';
    // Roadmap 1.58. `W` for Watch. The area watches from the moment it is
    // made, and `P` pauses it (ADR-0053).
    case 'w':
      return 'watch';
    default:
      return null;
  }
}

/**
 * `overlay://rename`: show the name field over area `id` (the founder,
 * 2026-11-03). Rust's `RenamePayload`.
 */
export interface RenamePayload {
  /** The area to name. */
  id: number;
  /** Its name now, to edit, or empty. */
  name: string;
}

/**
 * Confirms (`cancel` false) or closes (`cancel` true) the name field. Rust
 * names the area its menu asked about; the page sends only the text. Never
 * throws, for the same reason {@link escapeOverlay} does not.
 */
export async function finishRename(
  invoke: Invoke,
  name: string,
  cancel: boolean,
): Promise<boolean> {
  try {
    await invoke('overlay_rename_area', { name, cancel });
    return true;
  } catch (error) {
    console.error('Failed to name the area:', error);
    return false;
  }
}

/**
 * Arms the type of the next drag. Never throws, for the same reason
 * {@link escapeOverlay} does not.
 *
 * Rust rejects arming outside placement, and that rejection is **expected**
 * rather than exceptional — the key handler is live in `living` too. Logging it
 * as an error would train the reader to ignore the console.
 */
export async function armAreaType(
  invoke: Invoke,
  kind: ArmableType,
): Promise<boolean> {
  try {
    await invoke('overlay_arm_type', { kind });
    return true;
  } catch {
    return false;
  }
}

/**
 * Toggles the frozen view (task 1.9d, ADR-0026). Never throws, for the same
 * reason {@link armAreaType} does not.
 *
 * Rust decides whether the toggle applies — it is Placement-only — so this
 * sends the intent unconditionally rather than gating on a state the frontend
 * holds a copy of. Two places deciding one thing is how the stale-menu defect
 * of 1.6c happened.
 */
export async function toggleFreeze(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_toggle_freeze');
    return true;
  } catch {
    return false;
  }
}

/**
 * Returns a latency probe once the frame carrying it has actually painted.
 *
 * **Two nested `requestAnimationFrame` calls, not one.** A rAF callback runs
 * *before* the paint it belongs to, so measuring there would stop the clock
 * early and flatter the result. The second callback runs on the following
 * frame, by which point the first has been painted — the standard way to
 * observe "after paint" from script.
 *
 * Never throws: this is instrumentation, and a failed measurement must not
 * disturb the thing it measures.
 */
export function reportLatency(invoke: Invoke, probe: number): void {
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      void invoke('overlay_report_latency', { probe }).catch(() => {});
    });
  });
}

/**
 * Returns the freeze probe once every still has **decoded** and the following
 * frame has painted — `quality-bars.md` §1's *`Ctrl+Space` → frozen view
 * painted* row.
 *
 * **Why this is not {@link reportLatency}.** A double `requestAnimationFrame`
 * resolves as soon as the DOM has updated, and for freeze the DOM updates the
 * instant the `<img>` elements are inserted — while four full-monitor stills
 * are still decoding. Decode is precisely the cost this row exists to capture, and
 * 1.9f's measured `72–78 ms` stops at the encode, so timing the rAF pair alone
 * would report a comfortable number excluding the only unmeasured stage. That
 * is `UT-F-41`: an instrument whose summary says the opposite of the thing it
 * was built to settle.
 *
 * So `decode()` is awaited on every image first, and the clock stops after
 * *decoded and painted* rather than after *inserted*.
 *
 * A rejected `decode()` — a still whose image 404s — counts as decoded rather
 * than aborting the measurement. The alternative is silence, and a probe that
 * reports nothing when something is wrong is indistinguishable from one that is
 * switched off (`I-11`). A broken still instead shows as an implausibly fast
 * figure beside a visibly broken screen, which is readable.
 *
 * Never throws: instrumentation must not disturb what it measures.
 */
export async function reportFreezeLatency(
  invoke: Invoke,
  probe: number,
  images: HTMLImageElement[],
): Promise<void> {
  await Promise.all(images.map((image) => image.decode().catch(() => {})));
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      void invoke('overlay_report_freeze_latency', { probe }).catch(() => {});
    });
  });
}

/**
 * Removes the area under the cursor. Never throws, for the same reason
 * {@link escapeOverlay} does not: an unhandled rejection in a key handler is a
 * silent failure the user reads as the overlay having hung.
 */
/** Asks Rust to copy the OCR area under the cursor (roadmap 1.41). */
export async function copyFocusedOcr(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_ocr_copy_focused');
    return true;
  } catch (error) {
    console.error('Failed to copy the OCR area:', error);
    return false;
  }
}

/** Asks Rust to select all the text of the OCR area under the cursor. */
export async function selectAllFocusedOcr(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_ocr_select_all_focused');
    return true;
  } catch (error) {
    console.error('Failed to select the OCR area:', error);
    return false;
  }
}

export async function dismissFocusedArea(invoke: Invoke): Promise<boolean> {
  try {
    await invoke('overlay_dismiss_focused');
    return true;
  } catch (error) {
    console.error('Failed to dismiss the focused area:', error);
    return false;
  }
}

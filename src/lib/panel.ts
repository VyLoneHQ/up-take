/**
 * The area settings panel (roadmap 1.60), the page side of
 * `src-tauri/src/panel.rs`. Rust opens, places and closes the panel's window
 * beside its area; the page reads the area with `panel_view` whenever
 * `panel://changed` arrives and sets it through the `panel_set_*` commands.
 */

/** What a watch area tells the user about. */
export type PanelWatch =
  | 'changes'
  | 'settles'
  | 'fills'
  | 'colour'
  | 'snapshot';

/** The watch choices, in the order the panel shows them (the menu's). */
export const WATCHES: readonly PanelWatch[] = [
  'changes',
  'settles',
  'fills',
  'colour',
  'snapshot',
];

/** Which end a bar fills from, for "fills" (roadmap 1.61). */
export type PanelDirection =
  | 'auto'
  | 'left_to_right'
  | 'right_to_left'
  | 'top_to_bottom'
  | 'bottom_to_top';

/** The directions, in the order the panel shows them. */
export const DIRECTIONS: readonly PanelDirection[] = [
  'auto',
  'left_to_right',
  'right_to_left',
  'top_to_bottom',
  'bottom_to_top',
];

/** How many percentages a bar may notify at on the way (Rust's `MARKS`). */
export const MARKS = 4;

/** Which of a watch area's events become a card while its notifications are
 * on (roadmap 1.65). */
export type PanelNotify = 'once' | 'each';

/** The event behaviours, in the order the panel shows them. */
export const NOTIFY: readonly PanelNotify[] = ['once', 'each'];

/** How a watch area reads and reports, as Rust's `Tuning` sends it. */
export interface PanelTuning {
  /** Whether the area shows any card at all (roadmap 1.81). */
  notifications: boolean;
  /** Which events become a card, while `notifications` is on. */
  notify: PanelNotify;
  /** For `once`: how long without an event ends a burst, in ms. */
  calm_ms: number;
  /** The minimum gap after an event before the next may fire; 0 is none. */
  gap_ms: number;
  /** The least time between two readings; 0 is realtime. */
  sample_ms: number;
  /** The tolerance (roadmap 1.61): the share of the area, in thousandths,
   * that must change before it counts; 0 is any change, 1000 the whole area. */
  share_permille: number;
  /** For "stops changing": how long the area must hold still, in ms. */
  settle_ms: number;
  /** For "fills": which end the bar fills from. */
  direction: PanelDirection;
  /** For "fills": the percentages it also notifies at, 1 to 99; 0 is an
   * unused slot. Always {@link MARKS} long. */
  marks: number[];
  /** For "colour": the colour to look for, red, green and blue, 0 to 255. */
  colour: number[];
  /** For "colour": how close a cell must be, in thousandths of the largest
   * distance, 10 to 1000 (Rust's `CLOSENESS_PERMILLE`). */
  closeness_permille: number;
  /** For "snapshot": how much of the snapshot must look as it did, or with
   * {@link PanelTuning.ignore_background} of its mark, in thousandths,
   * 10 to 1000 (Rust's `SIMILARITY_PERMILLE`). */
  similarity_permille: number;
  /** For "snapshot": which snapshot; counting it up asks for a new one. */
  snapshot: number;
  /** For "colour": the colour was taken with *Area's main colour*, so the
   * first reading is a baseline (Rust's `Tuning::colour_from_area`). */
  colour_from_area: boolean;
  /** For "snapshot": *Ignore the background*, only the mark must look as it
   * did (Rust's `Tuning::ignore_background`, roadmap 1.77). */
  ignore_background: boolean;
  /** For a snapshot area: small differences, as compression leaves them, do
   * not keep the snapshot from being found (Rust's
   * `Tuning::small_differences`, roadmap 1.77). */
  small_differences: boolean;
}

/** The minimum gaps the panel offers, in ms: none, 0.1 s, 1 s, 10 s, 1 min. */
export const GAPS_MS: readonly number[] = [0, 100, 1_000, 10_000, 60_000];

/** A slider over a range of values, the same way for every slider (the
 * maintainer, 2026-11-10): from the lowest valid value to the highest in
 * steps of one size, `step`, and ten steps at a time while Ctrl is held.
 * The step is uniform across the time sliders (100 ms, 1 s with Ctrl: his
 * *"make sure that the step size is einheitlich across them all"*), and
 * `min` is always a whole number of steps (*"the min must be either 0,
 * 100ms or multiple of 100ms"*), so every position is a round value. The
 * input itself runs from 0 to the number of steps; `reversed` runs the
 * values from `max` on the left to `min` on the right. */
export interface SliderRange {
  min: number;
  max: number;
  step: number;
  reversed?: boolean;
}

/** How many steps one step is while Ctrl is held. */
export const COARSE = 10;

/** One step of every time slider, in ms. */
export const TIME_STEP_MS = 100;

/** The fastest a watch area reads: one captured frame, about 30 a second
 * (`uptake-capture`'s `WATCH_FRAME_INTERVAL`, which throttles the capture
 * to save cost). Not the monitor's refresh rate. */
export const FRAME_MS = 34;

/** The calm slider, in ms: 100 ms to 10 s. Not from 0: a calm shorter than
 * one captured frame (about 34 ms) is no calm at all, so *Once* would do
 * what *Every time* does (*"0ms is NOT valid in this case"*), and the
 * lowest step above that is 100 ms. */
export const CALM_RANGE: SliderRange = {
  min: 100,
  max: 10_000,
  step: TIME_STEP_MS,
};

/** The sampling slider, in ms between readings: every five seconds on the
 * left to realtime (0) on the right. */
export const SAMPLE_RANGE: SliderRange = {
  min: 0,
  max: 5_000,
  step: TIME_STEP_MS,
  reversed: true,
};

/** The tolerance slider, in thousandths of the area: any change on the
 * left to the whole area on the right, 1 % a step. */
export const SHARE_RANGE: SliderRange = { min: 0, max: 1_000, step: 10 };

/** The "stops changing" slider, in ms of stillness: 100 ms to 30 s. While
 * a change settles the area is read every 50 ms (`SETTLE_POLL`), so a
 * shorter calm waits the same; the lowest step above that is 100 ms. */
export const SETTLE_RANGE: SliderRange = {
  min: 100,
  max: 30_000,
  step: TIME_STEP_MS,
};

/** A bar's extra percentage, for "fills" (roadmap 1.61): off (0) on the
 * left to 99 % on the right, 1 % a step, 10 % with Ctrl. 100 % is the full
 * bar itself, which always notifies. */
export const MARK_RANGE: SliderRange = { min: 0, max: 99, step: 1 };

/** The closeness slider, for "colour" (roadmap 1.61), in thousandths of the
 * largest distance: 1 % on the left to the whole distance on the right, 1 %
 * a step (Rust's `CLOSENESS_PERMILLE`). */
export const CLOSENESS_RANGE: SliderRange = { min: 10, max: 1_000, step: 10 };

/** The similarity slider, for "snapshot" (roadmap 1.61), in thousandths of
 * the snapshot, or of its mark alone with *Ignore the background* on: 1 % on
 * the left to all of it on the right, 1 % a step (Rust's
 * `SIMILARITY_PERMILLE`). */
export const SIMILARITY_RANGE: SliderRange = {
  min: 10,
  max: 1_000,
  step: 10,
};

/** `#rrggbb` for a colour as Rust sends it. */
export function toHex(colour: readonly number[]): string {
  return `#${[0, 1, 2]
    .map((at) =>
      Math.min(255, Math.max(0, Math.round(colour[at] ?? 0)))
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`;
}

/** The colour `#rrggbb` names, as Rust takes it; `null` for anything else. */
export function fromHex(hex: string): number[] | null {
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  if (!match) return null;
  return [match[1], match[2], match[3]].map((part) =>
    Number.parseInt(part ?? '0', 16),
  );
}

/** Which of a bar's percentage sliders the panel shows: the first always,
 * and each further one once the one before it, or itself, is set, so the
 * unused slots are one slider and not four. */
export function shownMarks(marks: readonly number[]): number[] {
  return marks
    .map((_, index) => index)
    .filter(
      (index) =>
        index === 0 ||
        (marks[index - 1] ?? 0) !== 0 ||
        (marks[index] ?? 0) !== 0,
    );
}

/** How many steps a slider has, counted from 0 and not from `min`: the
 * input's positions are whole steps from 0, so ten at a time (Ctrl) land on
 * whole multiples of ten steps, 1 s or 10 %, and reach `max` exactly (the
 * maintainer, 2026-11-10: counted from a `min` of 100 ms, Ctrl gave 14.1 s
 * and stopped at 29.1 s). A position below `min` reads as `min`. */
export function steps(range: SliderRange): number {
  return Math.round(range.max / range.step);
}

/** The input's own bounds: 0 to the number of steps. */
export function track(range: SliderRange): { min: number; max: number } {
  return { min: 0, max: steps(range) };
}

/** The input's step: one, or ten while Ctrl is held. */
export function stepOf(_range: SliderRange, coarse: boolean): number {
  return coarse ? COARSE : 1;
}

/** Where `value` sits on the input, the nearest step, kept in range. */
export function toPosition(range: SliderRange, value: number): number {
  const kept = Math.min(range.max, Math.max(range.min, value));
  const fromLeft = range.reversed ? range.max - kept : kept;
  return Math.round(fromLeft / range.step);
}

/** The value at input position `position`: a whole number of steps, kept
 * in range. */
export function fromPosition(range: SliderRange, position: number): number {
  const at = Math.min(steps(range), Math.max(0, Math.round(position)));
  const value = range.reversed ? range.max - at * range.step : at * range.step;
  return Math.min(range.max, Math.max(range.min, value));
}

/** How far along the track `value` sits, 0 at the left and 1 at the right,
 * for the drawn fill. */
export function fraction(range: SliderRange, value: number): number {
  return toPosition(range, value) / steps(range);
}

const isCount = (value: unknown): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= 0;

/** The largest value Rust's `u32` holds. */
const U32_MAX = 4_294_967_295;

/** Whether a value from Rust is a whole number inside `range`, as Rust clamps
 * it. */
const inRange = (value: unknown, range: SliderRange): value is number =>
  isCount(value) && value >= range.min && value <= range.max;

/** The next snapshot number after `snapshot`, wrapping at Rust's `u32` so a
 * new snapshot is always a different number. */
export function nextSnapshot(snapshot: number): number {
  return snapshot >= U32_MAX ? 0 : snapshot + 1;
}

/** Whether a value from Rust is a watch area's tuning. */
export function isPanelTuning(value: unknown): value is PanelTuning {
  if (typeof value !== 'object' || value === null) return false;
  const tuning = value as Record<string, unknown>;
  return (
    typeof tuning.notifications === 'boolean' &&
    typeof tuning.notify === 'string' &&
    (NOTIFY as readonly string[]).includes(tuning.notify) &&
    isCount(tuning.calm_ms) &&
    isCount(tuning.gap_ms) &&
    isCount(tuning.sample_ms) &&
    isCount(tuning.share_permille) &&
    isCount(tuning.settle_ms) &&
    typeof tuning.direction === 'string' &&
    (DIRECTIONS as readonly string[]).includes(tuning.direction) &&
    Array.isArray(tuning.marks) &&
    tuning.marks.length === MARKS &&
    tuning.marks.every((mark) => isCount(mark) && mark <= 99) &&
    Array.isArray(tuning.colour) &&
    tuning.colour.length === 3 &&
    tuning.colour.every((channel) => isCount(channel) && channel <= 255) &&
    inRange(tuning.closeness_permille, CLOSENESS_RANGE) &&
    inRange(tuning.similarity_permille, SIMILARITY_RANGE) &&
    isCount(tuning.snapshot) &&
    tuning.snapshot <= U32_MAX &&
    typeof tuning.colour_from_area === 'boolean' &&
    typeof tuning.ignore_background === 'boolean' &&
    typeof tuning.small_differences === 'boolean'
  );
}

/** How an OCR area shows what it read. */
export type PanelOcr = 'in_place' | 'rendered';

/** An area's depth tier. */
export type PanelDepth = 'front' | 'auto' | 'back';

/** What a sticky area does when its window is resized. */
export type PanelOnResize = 'scale' | 'scale_position' | 'corner' | 'top_left';

/** The tiers, in the order the panel shows them (the menu's order). */
export const DEPTHS: readonly PanelDepth[] = ['front', 'auto', 'back'];

/** The answers to a resize, in the order the panel shows them. */
export const ON_RESIZE: readonly PanelOnResize[] = [
  'scale',
  'scale_position',
  'corner',
  'top_left',
];

/** The open area, as Rust's `PanelView` sends it. */
export interface PanelView {
  /** The area's id. */
  id: number;
  /** Its type's wire name. */
  kind: string;
  /** Its name, or `null`. */
  name: string | null;
  /** What a watch area tells the user about; `null` for another type. */
  watch: PanelWatch | null;
  /** Whether it is paused; `null` for a type with nothing to pause. */
  held: boolean | null;
  /** How a watch area reads and reports; `null` for another type. */
  tuning: PanelTuning | null;
  /** The types it can be turned into, by wire name. */
  kinds: string[];
  /** How an OCR area shows what it read; `null` for another type. */
  ocr: PanelOcr | null;
  /** Its depth tier. */
  depth: PanelDepth;
  /** Whether it follows the window under it. */
  sticky: boolean;
  /** Whether the stick switch can be used (a window to stick to, or stuck). */
  can_stick: boolean;
  /** What a sticky area does on a resize; `null` when it is free. */
  on_resize: PanelOnResize | null;
  /** Whether clicks pass through it. */
  click_through: boolean;
  /** Whether it holds a capture to copy or save. */
  capture: boolean;
  /** For a snapshot area: which stored snapshot is its own, a number no other
   * capture has, whose picture `panel_snapshot` gives; `null` while it has
   * none (roadmap 1.77). */
  snapshot: number | null;
  /** Whether that snapshot would still count as there with the largest part of
   * what stands out in it gone. */
  snapshot_small: boolean;
}

/** The event that tells the page its area changed. */
export const PANEL_EVENT = 'panel://changed';

const oneOf = <T extends string>(
  allowed: readonly T[],
  value: unknown,
): value is T =>
  typeof value === 'string' && (allowed as readonly string[]).includes(value);

/** Whether a value from Rust is a panel view. */
export function isPanelView(value: unknown): value is PanelView {
  if (typeof value !== 'object' || value === null) return false;
  const view = value as Record<string, unknown>;
  return (
    typeof view.id === 'number' &&
    typeof view.kind === 'string' &&
    (view.name === null || typeof view.name === 'string') &&
    (view.watch === null || oneOf(WATCHES, view.watch)) &&
    (view.held === null || typeof view.held === 'boolean') &&
    (view.tuning === null || isPanelTuning(view.tuning)) &&
    Array.isArray(view.kinds) &&
    view.kinds.every((kind) => typeof kind === 'string') &&
    (view.ocr === null || oneOf(['in_place', 'rendered'], view.ocr)) &&
    oneOf(DEPTHS, view.depth) &&
    typeof view.sticky === 'boolean' &&
    typeof view.can_stick === 'boolean' &&
    (view.on_resize === null || oneOf(ON_RESIZE, view.on_resize)) &&
    typeof view.click_through === 'boolean' &&
    typeof view.capture === 'boolean' &&
    (view.snapshot === null || isCount(view.snapshot)) &&
    typeof view.snapshot_small === 'boolean'
  );
}

import { describe, expect, it } from 'vitest';
import { fromHex, isPanelView, nextSnapshot, shownMarks, toHex } from './panel';
import { toneOf } from './tones';

describe('the area settings panel (roadmap 1.60)', () => {
  const watch = {
    id: 1,
    kind: 'watch',
    name: null,
    watch: 'changes',
    held: false,
    tuning: {
      notifications: true,
      notify: 'each',
      calm_ms: 150,
      gap_ms: 0,
      sample_ms: 0,
      share_permille: 0,
      settle_ms: 1_000,
      direction: 'left_to_right',
      marks: [0, 0, 0, 0],
      colour: [0, 200, 0],
      closeness_permille: 100,
      similarity_permille: 950,
      snapshot: 0,
      colour_from_area: false,
      ignore_background: false,
      small_differences: false,
    },
    kinds: ['default', 'screenshot', 'watch'],
    ocr: null,
    depth: 'auto',
    sticky: false,
    can_stick: true,
    on_resize: null,
    click_through: false,
    capture: false,
    snapshot: null,
    snapshot_small: false,
  };

  it('reads a well-formed view and drops anything else', () => {
    expect(isPanelView(watch)).toBe(true);
    expect(isPanelView({ ...watch, name: 'Download watcher' })).toBe(true);
    expect(
      isPanelView({
        ...watch,
        id: 2,
        kind: 'ocr',
        watch: null,
        held: null,
        tuning: null,
        ocr: 'rendered',
        sticky: true,
        on_resize: 'top_left',
      }),
    ).toBe(true);
    expect(isPanelView({ ...watch, watch: 'off' })).toBe(false);
    // Roadmap 1.77: the stored snapshot's number, or none.
    expect(isPanelView({ ...watch, snapshot: 3 })).toBe(true);
    expect(isPanelView({ ...watch, snapshot: '3' })).toBe(false);
    expect(isPanelView({ ...watch, snapshot: -1 })).toBe(false);
    // And whether its largest part could go unnoticed.
    expect(isPanelView({ ...watch, snapshot_small: true })).toBe(true);
    expect(isPanelView({ ...watch, snapshot_small: null })).toBe(false);
    // Roadmap 1.61: the bar mode, its direction and its percentages.
    expect(isPanelView({ ...watch, watch: 'fills' })).toBe(true);
    // Roadmap 1.61: the colour mode, its colour and closeness.
    expect(isPanelView({ ...watch, watch: 'colour' })).toBe(true);
    for (const tuning of [
      { ...watch.tuning, direction: 'sideways' },
      { ...watch.tuning, marks: [20, 50, 0] },
      { ...watch.tuning, marks: [20, 50, 0, 100] },
      { ...watch.tuning, marks: [20, -1, 0, 0] },
      { ...watch.tuning, marks: undefined },
      { ...watch.tuning, colour: [0, 200] },
      { ...watch.tuning, colour: [0, 256, 0] },
      { ...watch.tuning, colour: undefined },
      { ...watch.tuning, closeness_permille: -1 },
      { ...watch.tuning, closeness_permille: 0 },
      { ...watch.tuning, closeness_permille: 9 },
      { ...watch.tuning, closeness_permille: 1001 },
      { ...watch.tuning, similarity_permille: 9 },
      { ...watch.tuning, similarity_permille: 1001 },
      { ...watch.tuning, snapshot: 4_294_967_296 },
      { ...watch.tuning, snapshot: -1 },
      { ...watch.tuning, colour_from_area: undefined },
      { ...watch.tuning, colour_from_area: 1 },
      { ...watch.tuning, ignore_background: undefined },
      { ...watch.tuning, ignore_background: 'yes' },
      { ...watch.tuning, small_differences: undefined },
      { ...watch.tuning, small_differences: 1 },
    ]) {
      expect(isPanelView({ ...watch, tuning }), JSON.stringify(tuning)).toBe(
        false,
      );
    }
    expect(isPanelView({ ...watch, held: 'no' })).toBe(false);
    expect(isPanelView(null)).toBe(false);
  });

  it('drops a view missing or mangling any of the menu rows it holds', () => {
    for (const key of [
      'tuning',
      'kinds',
      'ocr',
      'depth',
      'sticky',
      'can_stick',
      'on_resize',
      'click_through',
      'capture',
    ]) {
      const without: Record<string, unknown> = { ...watch };
      delete without[key];
      expect(isPanelView(without), `without ${key}`).toBe(false);
    }
    expect(isPanelView({ ...watch, kinds: [1] })).toBe(false);
    expect(isPanelView({ ...watch, depth: 'top' })).toBe(false);
    expect(isPanelView({ ...watch, ocr: 'aloud' })).toBe(false);
    expect(isPanelView({ ...watch, on_resize: 'stretch' })).toBe(false);
    expect(
      isPanelView({ ...watch, tuning: { ...watch.tuning, notify: 'never' } }),
    ).toBe(false);
    expect(
      isPanelView({ ...watch, tuning: { ...watch.tuning, gap_ms: -1 } }),
    ).toBe(false);
    expect(
      isPanelView({ ...watch, tuning: { ...watch.tuning, sample_ms: '0' } }),
    ).toBe(false);
    const { share_permille: _, ...noShare } = watch.tuning;
    expect(isPanelView({ ...watch, tuning: noShare })).toBe(false);
  });

  it('draws each type in its legend colour', () => {
    expect(toneOf('watch')).toBe('watch');
    expect(toneOf('filter')).toBe('filter');
    expect(toneOf('upscale')).toBe('upscale');
    expect(toneOf('ocr')).toBe('text');
    expect(toneOf('screenshot')).toBe('accent');
    expect(toneOf('default')).toBe('accent');
  });
});

describe("a watch area's tuning (roadmap 1.65)", () => {
  it('moves every time slider 100 ms a step and the tolerance 1 %, ten steps with Ctrl', async () => {
    const {
      CALM_RANGE,
      SAMPLE_RANGE,
      SETTLE_RANGE,
      SHARE_RANGE,
      stepOf,
      track,
    } = await import('./panel');
    for (const range of [CALM_RANGE, SAMPLE_RANGE, SETTLE_RANGE]) {
      expect(range.step).toBe(100);
      // The lowest value is a whole number of steps (2026-11-10).
      expect(range.min % range.step).toBe(0);
      expect(range.max % range.step).toBe(0);
    }
    expect(SHARE_RANGE.step).toBe(10);
    expect(track(CALM_RANGE)).toEqual({ min: 0, max: 100 });
    expect(track(SETTLE_RANGE)).toEqual({ min: 0, max: 300 });
    expect(track(SAMPLE_RANGE)).toEqual({ min: 0, max: 50 });
    expect(track(SHARE_RANGE)).toEqual({ min: 0, max: 100 });
    expect(stepOf(CALM_RANGE, false)).toBe(1);
    expect(stepOf(CALM_RANGE, true)).toBe(10);
  });

  it('starts each time slider at 100 ms and gives only whole steps', async () => {
    const { CALM_RANGE, SETTLE_RANGE, fromPosition } = await import('./panel');
    expect(fromPosition(CALM_RANGE, 0)).toBe(100);
    expect(fromPosition(CALM_RANGE, 1)).toBe(100);
    expect(fromPosition(CALM_RANGE, 2)).toBe(200);
    expect(fromPosition(CALM_RANGE, 100)).toBe(10_000);
    expect(fromPosition(SETTLE_RANGE, 0)).toBe(100);
    expect(fromPosition(SETTLE_RANGE, 300)).toBe(30_000);
  });

  // The maintainer, 2026-11-10: Ctrl gave 14.1 s and stopped at 29.1 s.
  // Ten steps at a time land on whole seconds and whole tens of percent,
  // and reach each slider's end exactly.
  it('moves ten steps at a time onto whole values, up to the end', async () => {
    const {
      CALM_RANGE,
      SAMPLE_RANGE,
      SETTLE_RANGE,
      SHARE_RANGE,
      fromPosition,
      steps,
    } = await import('./panel');
    for (const [range, unit] of [
      [CALM_RANGE, 1_000],
      [SETTLE_RANGE, 1_000],
      [SAMPLE_RANGE, 1_000],
      [SHARE_RANGE, 100],
    ] as const) {
      expect(steps(range) % 10, 'the end is ten steps away').toBe(0);
      for (let at = 10; at <= steps(range); at += 10) {
        expect(fromPosition(range, at) % unit).toBe(0);
      }
      expect(fromPosition(range, steps(range))).toBe(
        range.reversed ? range.min : range.max,
      );
    }
  });

  it('runs the sampling slider from every five seconds to realtime', async () => {
    const { SAMPLE_RANGE, toPosition, fromPosition, fraction } = await import(
      './panel'
    );
    expect(fromPosition(SAMPLE_RANGE, 0)).toBe(5_000);
    expect(fromPosition(SAMPLE_RANGE, 49)).toBe(100);
    expect(fromPosition(SAMPLE_RANGE, 50)).toBe(0);
    expect(toPosition(SAMPLE_RANGE, 0)).toBe(50);
    expect(fraction(SAMPLE_RANGE, 0)).toBe(1);
    expect(fraction(SAMPLE_RANGE, 5_000)).toBe(0);
  });

  it('keeps values from Rust and from the input in range', async () => {
    const { CALM_RANGE, SHARE_RANGE, toPosition, fromPosition, fraction } =
      await import('./panel');
    expect(fromPosition(SHARE_RANGE, 37)).toBe(370);
    expect(fromPosition(SHARE_RANGE, 190)).toBe(1_000);
    expect(toPosition(CALM_RANGE, 0)).toBe(1);
    expect(toPosition(CALM_RANGE, 200)).toBe(2);
    expect(fraction(SHARE_RANGE, 500)).toBe(0.5);
  });
});

describe("a bar's percentage sliders (roadmap 1.61)", () => {
  it('shows the first always, and each next once the one before is set', () => {
    expect(shownMarks([0, 0, 0, 0])).toEqual([0]);
    expect(shownMarks([20, 0, 0, 0])).toEqual([0, 1]);
    expect(shownMarks([20, 50, 0, 0])).toEqual([0, 1, 2]);
    expect(shownMarks([20, 50, 70, 90])).toEqual([0, 1, 2, 3]);
    // A slot set while the one before it was turned off stays on screen,
    // so it can be turned off too.
    expect(shownMarks([0, 50, 0, 0])).toEqual([0, 1, 2]);
  });
});

describe('the snapshot number (roadmap 1.61)', () => {
  it('counts up and wraps at u32', () => {
    expect(nextSnapshot(0)).toBe(1);
    expect(nextSnapshot(41)).toBe(42);
    expect(nextSnapshot(4_294_967_295)).toBe(0);
  });
});

describe('the colour helpers (roadmap 1.61)', () => {
  it('writes and reads #rrggbb', () => {
    expect(toHex([0, 200, 0])).toBe('#00c800');
    expect(toHex([255, 128, 0])).toBe('#ff8000');
    expect(fromHex('#ff8000')).toEqual([255, 128, 0]);
    expect(fromHex('#FF8000')).toEqual([255, 128, 0]);
    expect(fromHex('ff8000')).toBeNull();
    expect(fromHex('#ff80')).toBeNull();
  });
});

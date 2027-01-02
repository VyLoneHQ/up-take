// @vitest-environment jsdom

/**
 * The area settings panel's page (roadmap 1.60), rendered.
 *
 * `I-479`, the founder's rig, 2026-11-03: the panel was cut off below its
 * watch buttons. Rust sizes the window from the height the page reports, and
 * starts every newly opened panel at a first guess; the page reported only
 * when its height CHANGED, and the page outlives the panel (its window is
 * hidden, not closed). So the second panel to open was never measured and
 * kept the guess. These tests drive the page the way Rust does, through
 * `panel://changed`, and read what it sends back.
 */

import { invoke } from '@tauri-apps/api/core';
import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import {
  afterAll,
  afterEach,
  beforeAll,
  beforeEach,
  expect,
  test,
  vi,
} from 'vitest';

const handlers = new Map<string, () => void>();

vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, handler: () => void) => {
    handlers.set(name, handler);
    return Promise.resolve(() => handlers.delete(name));
  },
}));

const replies = new Map<string, unknown>();

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((command: string) => Promise.resolve(replies.get(command))),
}));

const Page = (await import('./+page.svelte')).default;

/** jsdom lays nothing out: the panel's height is given here. */
const PANEL_HEIGHT = 200;
/** The page's margin around the panel, both sides (`MARGIN` in the page). */
const MARGINS = 24;

const original = Object.getOwnPropertyDescriptor(
  HTMLElement.prototype,
  'offsetHeight',
);

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'offsetHeight', {
    configurable: true,
    get: () => PANEL_HEIGHT,
  });
  // jsdom has no ResizeObserver; the page's own report on mount is what is
  // under test, not the observer.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterAll(() => {
  if (original)
    Object.defineProperty(HTMLElement.prototype, 'offsetHeight', original);
});

afterEach(() => cleanup());

beforeEach(() => {
  handlers.clear();
  replies.clear();
  vi.mocked(invoke).mockClear();
  replies.set('panel_view', WATCH);
});

/** A watch area, free, on the menu's default depth. */
const WATCH = {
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
  kinds: ['default', 'screenshot', 'filter', 'upscale', 'ocr', 'watch'],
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

/** The last command the page sent other than its height. */
function lastSet() {
  return vi
    .mocked(invoke)
    .mock.calls.filter(
      ([command]) =>
        command !== 'panel_resize' && command !== 'panel_return_keyboard',
    )
    .at(-1);
}

function button(name: string): HTMLElement {
  const found = [...document.querySelectorAll<HTMLElement>('button')].find(
    (candidate) => candidate.textContent?.trim() === name,
  );
  if (!found) throw new Error(`no button "${name}"`);
  return found;
}

function switchNamed(name: string): HTMLElement {
  const found = [
    ...document.querySelectorAll<HTMLElement>('[role="switch"]'),
  ].find((candidate) => candidate.textContent?.trim() === name);
  if (!found) throw new Error(`no switch "${name}"`);
  return found;
}

// Roadmap 1.60, second slice: the menu's rows, in the panel he approved on
// 2026-11-05. Each control sends the command that runs the menu row's action.
test('each of the menu rows sends its own command', async () => {
  render(Page);
  await settle();
  button('Screenshot').click();
  expect(lastSet()).toEqual(['panel_set_type', { kind: 'screenshot' }]);
  button('Always on top').click();
  expect(lastSet()).toEqual(['panel_set_depth', { depth: 'front' }]);
  switchNamed('Stick to window').click();
  expect(lastSet()).toEqual(['panel_set_sticky', { sticky: true }]);
  switchNamed('Click-through').click();
  expect(lastSet()).toEqual(['panel_set_click_through', { on: true }]);
  // The panel offers no Dismiss: an area has its own close control, and
  // Ctrl+right-click keeps the menu that has one (his choice).
  expect(
    [...document.querySelectorAll('button')].some(
      (candidate) => candidate.textContent?.trim() === 'Dismiss',
    ),
  ).toBe(false);
});

// Review of #224, round 11: a read asked for before the click and answered
// after it put the switch back, and the next click then said "off" again.
test('a read from before a change does not put the switch back', async () => {
  const others = vi.mocked(invoke).getMockImplementation();
  render(Page);
  await settle();
  const waiting: ((view: unknown) => void)[] = [];
  vi.mocked(invoke).mockImplementation((command, args) =>
    command === 'panel_view'
      ? new Promise((resolve) => waiting.push(resolve))
      : (others?.(command, args) ?? Promise.resolve(null)),
  );
  const state = () => switchNamed('Notifications').getAttribute('aria-checked');
  try {
    handlers.get('panel://changed')?.();
    switchNamed('Notifications').click();
    waiting[0]?.(WATCH);
    await settle();
    expect(state()).toBe('false');
    // The read Rust asks for after the change is taken.
    handlers.get('panel://changed')?.();
    waiting[1]?.(WATCH);
    await settle();
    expect(state()).toBe('true');
  } finally {
    if (others) vi.mocked(invoke).mockImplementation(others);
  }
});

// Roadmap 1.81, his decisions of 2026-12-23: a switch for all of the area's
// cards, and the event behaviour beside it offers no "none" of its own.
// The founder, 2026-12-25: the Notifications switch sits at the bottom of the
// panel, with the other switches, and not above Event behaviour. The order in
// the page is the keyboard's order.
test('the notifications switch is the last of the switches, below the event behaviour', async () => {
  render(Page);
  await settle();
  const all = [...document.querySelectorAll('[role="switch"]')];
  const notifications = switchNamed('Notifications');
  expect(all.at(-1)).toBe(notifications);
  expect(all.length).toBeGreaterThan(1);
  const behaviour = [...document.querySelectorAll('.label')].find(
    (candidate) => candidate.textContent?.trim() === 'Event behaviour',
  );
  expect(behaviour).toBeTruthy();
  expect(
    (behaviour as Element).compareDocumentPosition(notifications) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
});

test("a watch area's notifications are one switch, and the event behaviour has no none", async () => {
  render(Page);
  await settle();
  expect(switchNamed('Notifications').getAttribute('aria-checked')).toBe(
    'true',
  );
  switchNamed('Notifications').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { notifications: false } },
  ]);
  await settle();
  expect(switchNamed('Notifications').getAttribute('aria-checked')).toBe(
    'false',
  );
  const label = [...document.querySelectorAll('.label')].find(
    (candidate) => candidate.textContent?.trim() === 'Event behaviour',
  );
  const choices = [
    ...(label?.parentElement?.querySelectorAll('[role="radio"]') ?? []),
  ].map((choice) => choice.textContent?.trim());
  expect(choices).toEqual(['Once', 'Every time']);
});

// Roadmap 1.65, his choices of 2026-11-07: which events become a card (once,
// every time), a quiet time for "once", a minimum gap, and a sampling slider.
test("of a watch area's tuning only the changed value is sent", async () => {
  render(Page);
  await settle();
  expect(document.body.textContent).not.toContain('Quiet time before the next');
  button('Once').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { notify: 'once' } },
  ]);
  await settle();
  expect(document.body.textContent).toContain('Quiet time before the next');
  button('1 s').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { gap_ms: 1_000 } },
  ]);
  const sliders = document.querySelectorAll<HTMLInputElement>(
    'input[type="range"]',
  );
  const sample = sliders[sliders.length - 1];
  expect(document.body.textContent).toContain('Realtime');
  sample.value = '0';
  sample.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    {
      id: 1,
      change: { sample_ms: 5_000 },
    },
  ]);
  await settle();
  expect(document.body.textContent).toContain('every 5 s');
});

test("a watch area's tolerance runs from any change to the whole area (1.61)", async () => {
  render(Page);
  await settle();
  expect(document.body.textContent).toContain('How much must change');
  expect(document.body.textContent).toContain('Any change');
  const share = document.querySelectorAll<HTMLInputElement>(
    'input[type="range"]',
  )[0];
  share.value = share.max;
  share.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { share_permille: 1_000 } },
  ]);
  await settle();
  expect(document.body.textContent).toContain('100% of the area');
});

test('stops changing shows its own calm, and only for that choice', async () => {
  render(Page);
  await settle();
  expect(document.body.textContent).not.toContain('Counts as stopped after');
  replies.set('panel_view', { ...WATCH, watch: 'settles' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(document.body.textContent).toContain('Counts as stopped after');
  expect(document.body.textContent).toContain('1 s');
});

test('every slider moves 1% a step, and 10% with Ctrl held', async () => {
  render(Page);
  await settle();
  const share = document.querySelectorAll<HTMLInputElement>(
    'input[type="range"]',
  )[0];
  expect(share.step).toBe('1');
  share.dispatchEvent(
    new PointerEvent('pointerdown', { bubbles: true, ctrlKey: true }),
  );
  await settle();
  expect(share.step).toBe('10');
  share.dispatchEvent(
    new PointerEvent('pointermove', { bubbles: true, ctrlKey: false }),
  );
  await settle();
  expect(share.step).toBe('1');
  // Ctrl let go on the keyboard, between two arrow keys (round 6).
  share.dispatchEvent(
    new KeyboardEvent('keydown', { bubbles: true, ctrlKey: true }),
  );
  await settle();
  expect(share.step).toBe('10');
  share.dispatchEvent(
    new KeyboardEvent('keyup', { bubbles: true, ctrlKey: false }),
  );
  await settle();
  expect(share.step).toBe('1');
  share.value = '37';
  share.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { share_permille: 370 } },
  ]);
  await settle();
  expect(document.body.textContent).toContain('37% of the area');
});

// Review of #168, round 9: every slider, the two that show only in some
// modes included, must take Ctrl itself. With "stops changing" and "Once"
// all four are on screen; each is given Ctrl on its own, and let go on its
// own, so a slider missing either handler leaves the step where it was.
test('each of the four sliders takes Ctrl, pressed and let go', async () => {
  replies.set('panel_view', {
    ...WATCH,
    watch: 'settles',
    tuning: { ...WATCH.tuning, notify: 'once' },
  });
  render(Page);
  await settle();
  const sliders = [
    ...document.querySelectorAll<HTMLInputElement>('input[type="range"]'),
  ];
  expect(sliders).toHaveLength(4);
  for (const [index, slider] of sliders.entries()) {
    slider.dispatchEvent(
      new PointerEvent('pointerdown', { bubbles: true, ctrlKey: true }),
    );
    await settle();
    expect(slider.step, `slider ${index} with Ctrl`).toBe('10');
    slider.dispatchEvent(
      new KeyboardEvent('keyup', { bubbles: true, ctrlKey: false }),
    );
    await settle();
    expect(slider.step, `slider ${index} without Ctrl`).toBe('1');
  }
});

// His rig pass of 2026-12-02: the mode buttons each began with "Notify when"
// and, wrapped, read as five identical cut-off buttons. The row says it once
// and each button says only what follows.
test('the watch modes sit under one "Notify when" label', async () => {
  render(Page);
  await settle();
  const label = [...document.querySelectorAll('.label')].find(
    (candidate) => candidate.textContent?.trim() === 'Notify when',
  );
  expect(label).toBeDefined();
  const names = [
    'It changes',
    'It stops changing',
    'The bar is full',
    'A colour appears',
    'It looks like a snapshot',
  ];
  for (const name of names) expect(button(name)).toBeDefined();
  const group = button('It changes').parentElement;
  const radios = [...(group?.querySelectorAll('[role="radio"]') ?? [])];
  expect(radios.map((radio) => radio.textContent?.trim())).toEqual(names);
});

// Roadmap 1.61, the bar mode on his design of 2026-11-10: a direction, and
// percentages to be told at on the way, each sent in the area's tuning; the
// tolerance slider, which the bar does not use, is not shown.
test('the bar mode shows its direction and its percentages', async () => {
  render(Page);
  await settle();
  button('The bar is full').click();
  expect(lastSet()).toEqual(['panel_set_watch', { watch: 'fills' }]);
  expect(document.body.textContent).not.toContain('Fills from');
  replies.set('panel_view', { ...WATCH, watch: 'fills' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(document.body.textContent).toContain('Fills from');
  expect(document.body.textContent).not.toContain('How much must change');
  button('Right').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { direction: 'right_to_left' } },
  ]);
  const marks = () => [
    ...document.querySelectorAll<HTMLInputElement>('input[type="range"]'),
  ];
  // The first percentage slider, then the sampling slider below.
  const first = marks()[0];
  if (!first) throw new Error('no percentage slider');
  expect(document.body.textContent).toContain('Also notify at');
  expect(document.body.textContent).toContain('Off');
  first.value = '20';
  first.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    {
      id: 1,
      change: {
        marks: [20, 0, 0, 0],
      },
    },
  ]);
  await settle();
  expect(document.body.textContent).toContain('20%');
  // A second slider for the next percentage.
  const labels = [...document.querySelectorAll('.label')].filter((label) =>
    label.textContent?.includes('Also notify at'),
  );
  expect(labels).toHaveLength(2);
});

// Roadmap 1.61, the colour target (set-up pass 2's match rules): a colour
// to pick and how close a cell must be, each sent in the area's tuning; the
// tolerance slider says it is the share that must show the colour.
test('the colour mode shows its colour, its closeness and its share', async () => {
  render(Page);
  await settle();
  button('A colour appears').click();
  expect(lastSet()).toEqual(['panel_set_watch', { watch: 'colour' }]);
  replies.set('panel_view', { ...WATCH, watch: 'colour' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(document.body.textContent).toContain('How close');
  expect(document.body.textContent).toContain('How much must show it');
  expect(document.body.textContent).toContain('Any amount');
  expect(document.body.textContent).not.toContain('How much must change');
  const picker = document.querySelector<HTMLInputElement>(
    'input[type="color"]',
  );
  if (!picker) throw new Error('no colour picker');
  expect(picker.value).toBe('#00c800');
  picker.value = '#ff8000';
  picker.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    {
      id: 1,
      change: {
        colour: [255, 128, 0],
        colour_from_area: false,
      },
    },
  ]);
  // Pick from screen and Area's main colour are Rust's to run; the page
  // only asks.
  button('Pick from screen').click();
  expect(lastSet()).toEqual(['panel_pick_colour', {}]);
  button("Area's main colour").click();
  expect(lastSet()).toEqual(['panel_area_main_colour', {}]);
  // The closeness slider comes first among the sliders.
  const closeness = document.querySelector<HTMLInputElement>(
    'input[type="range"]',
  );
  if (!closeness) throw new Error('no closeness slider');
  // Positions count whole steps from 0 (the shared slider helpers), so
  // position 25 is 25 %.
  closeness.value = '25';
  closeness.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    {
      id: 1,
      change: {
        closeness_permille: 250,
      },
    },
  ]);
  await settle();
  expect(document.body.textContent).toContain('25%');
});

// Roadmap 1.61, the snapshot target (the founder's decision of 2026-12-01):
// how alike the area must look, and a button that asks for a new snapshot by
// counting the area's snapshot number up; the tolerance slider is not shown.
test('the snapshot mode shows its similarity and takes a new snapshot', async () => {
  render(Page);
  await settle();
  button('It looks like a snapshot').click();
  expect(lastSet()).toEqual(['panel_set_watch', { watch: 'snapshot' }]);
  replies.set('panel_view', { ...WATCH, watch: 'snapshot' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(document.body.textContent).toContain('How alike');
  expect(document.body.textContent).toContain('95% of the area');
  expect(document.body.textContent).not.toContain('How much must change');
  button('Take a new snapshot').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { snapshot: 1 } },
  ]);
  const similarity = document.querySelector<HTMLInputElement>(
    'input[type="range"]',
  );
  if (!similarity) throw new Error('no similarity slider');
  similarity.value = '80';
  similarity.dispatchEvent(new Event('input', { bubbles: true }));
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { similarity_permille: 800 } },
  ]);
});

// Roadmap 1.77, chosen 2026-12-25: *Allow small differences* is a switch per
// snapshot area, off until turned on, and only on one.
test('a snapshot area has an allow-small-differences switch', async () => {
  render(Page);
  await settle();
  expect(document.body.textContent).not.toContain('Allow small differences');
  replies.set('panel_view', { ...WATCH, watch: 'snapshot' });
  handlers.get('panel://changed')?.();
  await settle();
  const allow = switchNamed('Allow small differences');
  expect(allow.getAttribute('aria-checked')).toBe('false');
  allow.click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { small_differences: true } },
  ]);
  await settle();
  expect(
    switchNamed('Allow small differences').getAttribute('aria-checked'),
  ).toBe('true');
  switchNamed('Allow small differences').click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { small_differences: false } },
  ]);
});

// Roadmap 1.77, the founder's choice of 2026-12-17: *Ignore the background*
// is a switch per snapshot area, off until turned on, and only on one.
test('a snapshot area has an ignore-the-background switch', async () => {
  replies.set('panel_view', { ...WATCH, watch: 'snapshot' });
  render(Page);
  await settle();
  const ignore = switchNamed('Ignore the background');
  expect(ignore.getAttribute('aria-checked')).toBe('false');
  ignore.click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { ignore_background: true } },
  ]);
  await settle();
  // The similarity is then of the mark, not of the area (review of #220,
  // round 9), and of the area again with the switch off.
  expect(document.body.textContent).toContain('95% without the background');
  expect(document.body.textContent).not.toContain('95% of the area');
  switchNamed('Ignore the background').click();
  await settle();
  expect(document.body.textContent).toContain('95% of the area');
  replies.set('panel_view', { ...WATCH, watch: 'fills' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(document.body.textContent).not.toContain('Ignore the background');
});

// Roadmap 1.77, the founder's choice of 2026-12-17, *Stored picture*: a
// snapshot area shows the snapshot it has stored, asked for by its own
// number, and nothing while it has none or once the panel is closed.
test('a snapshot area shows its own stored snapshot', async () => {
  // Each picture's address says which bytes it was made of, and is its own.
  const live = new Set<string>();
  const { createObjectURL, revokeObjectURL } = URL;
  let made = 0;
  URL.createObjectURL = (blob: Blob | MediaSource) => {
    made += 1;
    const url = `blob:${blob instanceof Blob ? blob.size : 'none'}#${made}`;
    live.add(url);
    return url;
  };
  URL.revokeObjectURL = (url: string) => {
    live.delete(url);
  };
  // The bytes of snapshot n are n long, and arrive when they are let go.
  const asked: number[] = [];
  let empty = false;
  let refused = false;
  const arrive = new Map<number, (() => void)[]>();
  const others = vi.mocked(invoke).getMockImplementation();
  vi.mocked(invoke).mockImplementation((command, args) => {
    if (command !== 'panel_snapshot') {
      return others?.(command, args) ?? Promise.resolve(null);
    }
    const { snapshot } = args as { snapshot: number };
    asked.push(snapshot);
    return new Promise((resolve, reject) => {
      const answer = () =>
        refused
          ? reject(new Error('refused'))
          : resolve(new Uint8Array(empty ? 0 : snapshot).buffer);
      arrive.set(snapshot, [...(arrive.get(snapshot) ?? []), answer]);
    });
  });
  const shown = () =>
    document
      .querySelector('img.snapshot')
      ?.getAttribute('src')
      ?.replace(/#.*/, '') ?? null;
  const show = async (view: unknown) => {
    replies.set('panel_view', view);
    handlers.get('panel://changed')?.();
    await settle();
  };
  const land = async (snapshot: number) => {
    for (const answer of arrive.get(snapshot) ?? []) answer();
    await settle();
  };
  const area = (id: number, snapshot: number | null) => ({
    ...WATCH,
    id,
    watch: 'snapshot',
    snapshot,
  });
  try {
    render(Page);
    await show(area(1, null));
    expect(shown()).toBeNull();
    expect(asked).toEqual([]);
    // A snapshot is stored; the same one is not asked for again.
    await show(area(1, 11));
    await land(11);
    expect(shown()).toBe('blob:11');
    expect(document.querySelector('img.snapshot')?.getAttribute('alt')).toBe(
      'The stored snapshot',
    );
    await show(area(1, 11));
    expect(asked).toEqual([11]);
    // Another area's, then a third's before that has arrived: the late one
    // is not shown, and neither is the last one meanwhile.
    await show(area(2, 12));
    expect(shown()).toBeNull();
    await show(area(3, 13));
    await land(13);
    await land(12);
    expect(shown()).toBe('blob:13');
    expect(live.size).toBe(1);
    // Dropped while the area stays a snapshot area.
    await show(area(3, null));
    expect(shown()).toBeNull();
    expect(live.size).toBe(0);
    // And the panel closed: the page, which outlives it, keeps none.
    await show(area(3, 14));
    await land(14);
    expect(shown()).toBe('blob:14');
    // A snapshot whose largest part could go unnoticed says so under its
    // picture, for as long as that is so.
    const small = 'This snapshot would still match without its main part.';
    expect(document.body.textContent).not.toContain(small);
    await show({ ...area(3, 14), snapshot_small: true });
    expect(
      document.querySelector('img.snapshot + .label')?.textContent,
    ).toContain(small);
    await show(area(3, 14));
    expect(document.body.textContent).not.toContain(small);
    await show(null);
    expect(live.size).toBe(0);
    // Answered with nothing, asked when another area was open: asked again,
    // with no refresh to wait for (rounds 4 and 5).
    empty = true;
    await show(area(4, 17));
    await land(17);
    expect(shown()).toBeNull();
    empty = false;
    await settle();
    await land(17);
    expect(shown()).toBe('blob:17');
    // Refused: asked again at the next refresh, not at once.
    await show(null);
    refused = true;
    await show(area(4, 17));
    await land(17);
    refused = false;
    const before = asked.length;
    await settle();
    expect(asked.length).toBe(before);
    await show(area(4, 17));
    await land(17);
    expect(shown()).toBe('blob:17');
    await show(null);
    // Away and back while its picture is still on its way: asked for twice,
    // kept once, and let go of with the panel (round 2).
    await show(area(4, 15));
    await show(area(5, 16));
    await show(area(4, 15));
    await land(15);
    expect(shown()).toBe('blob:15');
    expect(live.size).toBe(1);
    await show(null);
    expect(live.size).toBe(0);
  } finally {
    Object.assign(URL, { createObjectURL, revokeObjectURL });
    if (others) vi.mocked(invoke).mockImplementation(others);
  }
});

// Roadmap 1.77, *Choose an image...*: Rust opens the dialog, reads the file and
// tells the page, so the page only asks, says what size matters, and gives
// placing its keyboard back once the choice is over.
test('a snapshot area offers an image file as its snapshot', async () => {
  replies.set('panel_view', { ...WATCH, watch: 'snapshot', snapshot: null });
  render(Page);
  await settle();
  const choose = () =>
    [...document.querySelectorAll<HTMLButtonElement>('button')].find(
      (button) => button.textContent === 'Choose an image…',
    );
  expect(document.body.textContent).toContain('only at exactly this size');
  const calls = () => vi.mocked(invoke).mock.calls.map(([command]) => command);
  vi.mocked(invoke).mockClear();
  choose()?.click();
  await settle();
  expect(calls()).toEqual(['panel_choose_snapshot', 'panel_return_keyboard']);
  // Only where there is a snapshot to choose.
  replies.set('panel_view', { ...WATCH, watch: 'changes' });
  handlers.get('panel://changed')?.();
  await settle();
  expect(choose()).toBeUndefined();
});

// Review of #221, round 2: the views asked for one after another can be
// answered out of order. The last one asked for is what the panel shows.
test('a late answer does not bring back the area the panel left', async () => {
  const others = vi.mocked(invoke).getMockImplementation();
  const waiting: ((view: unknown) => void)[] = [];
  render(Page);
  await settle();
  vi.mocked(invoke).mockImplementation((command, args) =>
    command === 'panel_view'
      ? new Promise((resolve) => waiting.push(resolve))
      : (others?.(command, args) ?? Promise.resolve(null)),
  );
  const nameShown = () =>
    document.querySelector<HTMLInputElement>('input[type="text"], input.name')
      ?.value ?? null;
  try {
    handlers.get('panel://changed')?.();
    handlers.get('panel://changed')?.();
    waiting[1]?.({ ...WATCH, id: 8, name: 'second' });
    await settle();
    expect(nameShown()).toBe('second');
    waiting[0]?.({ ...WATCH, id: 7, name: 'first' });
    await settle();
    expect(nameShown()).toBe('second');
    // And not after the panel closed.
    handlers.get('panel://changed')?.();
    handlers.get('panel://changed')?.();
    waiting[3]?.(null);
    waiting[2]?.({ ...WATCH, id: 7, name: 'first' });
    await settle();
    expect(nameShown()).toBeNull();
  } finally {
    if (others) vi.mocked(invoke).mockImplementation(others);
  }
});

// Roadmap 1.74, the founder's wish of 2026-11-20: the direction can be found
// by itself. Auto is the first choice, and choosing it sends `auto`, the wire
// name of Rust's `Direction::Auto`.
test('the bar mode offers Auto first and sends it', async () => {
  replies.set('panel_view', {
    ...WATCH,
    watch: 'fills',
    tuning: { ...WATCH.tuning, direction: 'left_to_right' },
  });
  render(Page);
  await settle();
  const row = [...document.querySelectorAll('.field')].find(
    (field) => field.querySelector('.label')?.textContent === 'Fills from',
  );
  if (!row) throw new Error('no Fills from row');
  const radios = [...row.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  expect(radios.map((radio) => radio.textContent?.trim())).toEqual([
    'Auto',
    'Left',
    'Right',
    'Top',
    'Bottom',
  ]);
  radios[0]?.click();
  expect(lastSet()).toEqual([
    'panel_set_tuning',
    { id: 1, change: { direction: 'auto' } },
  ]);
});

test('a type shows only its own rows', async () => {
  replies.set('panel_view', {
    ...WATCH,
    kind: 'screenshot',
    watch: null,
    held: null,
    tuning: null,
    sticky: true,
    on_resize: 'corner',
    capture: true,
    snapshot: null,
  });
  render(Page);
  await settle();
  expect(document.body.textContent).not.toContain('Notify when');
  expect(document.body.textContent).not.toContain('Pause');
  expect(document.body.textContent).not.toContain('Sampling rate');
  button('Keep top left').click();
  expect(lastSet()).toEqual(['panel_set_on_resize', { onResize: 'top_left' }]);
  button('Copy').click();
  expect(lastSet()).toEqual(['panel_export', { save: false }]);
  button('Save image').click();
  expect(lastSet()).toEqual(['panel_export', { save: true }]);
});

test('with no window to stick to, the switch does nothing', async () => {
  replies.set('panel_view', { ...WATCH, can_stick: false });
  render(Page);
  await settle();
  vi.mocked(invoke).mockClear();
  switchNamed('Stick to window').click();
  expect(lastSet()).toBeUndefined();
});

async function settle() {
  for (let i = 0; i < 4; i += 1) {
    await Promise.resolve();
    await tick();
  }
}

function resizes() {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([command]) => command === 'panel_resize');
}

test('the first panel reports its height', async () => {
  render(Page);
  await settle();
  expect(resizes()).toEqual([
    ['panel_resize', { height: PANEL_HEIGHT + MARGINS }],
  ]);
});

test('a panel opened again reports its height again (I-479)', async () => {
  render(Page);
  await settle();
  vi.mocked(invoke).mockClear();
  // Rust closed the panel, opened it again at its first guess, and told the
  // page to read its area: the page has to say how tall it is.
  handlers.get('panel://changed')?.();
  await settle();
  expect(resizes()).toEqual([
    ['panel_resize', { height: PANEL_HEIGHT + MARGINS }],
  ]);
});

// Review of #161, round 1: a click outside closed the panel before the name
// field lost focus, and a name saved only then was dropped or could land on
// another area. It is saved as it is typed, by the area's own id.
test('a name is saved as it is typed, for its own area', async () => {
  render(Page);
  await settle();
  const field = document.querySelector('input') as HTMLInputElement;
  field.focus();
  field.value = 'Do';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(lastSet()).toEqual(['panel_set_name', { id: 1, name: 'Do' }]);
  field.value = 'Download';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(lastSet()).toEqual(['panel_set_name', { id: 1, name: 'Download' }]);
});

// Review of #161, round 1: a click on a panel button activated the panel, and
// placing went deaf to its keys. Each control hands the keyboard back; typing
// a name does not.
test('using a control gives the keyboard back, typing a name does not', async () => {
  render(Page);
  await settle();
  const returns = () =>
    vi
      .mocked(invoke)
      .mock.calls.filter(([command]) => command === 'panel_return_keyboard')
      .length;
  const field = document.querySelector('input') as HTMLInputElement;
  field.value = 'x';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  await settle();
  expect(returns()).toBe(0);
  button('Always on top').click();
  expect(returns()).toBe(1);
  button('It stops changing').click();
  expect(returns()).toBe(2);
  switchNamed('Click-through').click();
  expect(returns()).toBe(3);
});

// @vitest-environment jsdom

/**
 * The first component tests in this repository (UP-TAKE `I-23`).
 *
 * # What this closes
 *
 * `vitest` covered `src/lib/**` only, and nothing rendered a component. So
 * every `{#if}` in `+page.svelte` was unguarded, and this project's two worst
 * recent defects both lived on exactly that line:
 *
 * - **The frozen badge.** It asked `stills.length > 0` and rendered inside the
 *   per-monitor loop, so a freeze narrowed to the cursor's monitor would have
 *   printed *frozen* over three live screens. The fix moved the logic into
 *   `frozenFrameKeys`, which **is** tested. But a helper test proves the
 *   helper; it cannot prove the helper is CALLED, or called with the right
 *   argument. Rewriting the call site back to `frozenFrames.size > 0` restores
 *   the defect with the whole suite green. `I-23` says exactly this.
 * - **`F-38`'s broken-image pin**, which also passed a green suite.
 *
 * # The DOM environment is per file, not global
 *
 * The docblock at the top of this file is the whole of the ENVIRONMENT change,
 * so the existing DOM-free suite over `src/lib/**` keeps running in node at the
 * speed `I-23` names as a cost worth protecting. A project-wide `jsdom` would
 * have made every pure helper test pay for a DOM it never touches.
 *
 * ⚠️ **`vite.config.js` IS changed, and an earlier draft of this paragraph said
 * it was not.** One line, guarded on `process.env.VITEST`: Svelte has to
 * resolve its browser build or `render` dies with
 * `lifecycle_function_unavailable`. The claim being made here is narrower than
 * the one that was written: the DOM is per file, the module resolution is not
 * and cannot be. That file carries the reasoning.
 *
 * **What the split actually cost, measured rather than asserted**, since `I-23`
 * names the DOM-free suite's speed as the thing to protect:
 *
 * ```text
 *   src/lib alone   97 tests   751 ms wall   environment    1 ms
 *   whole suite    109 tests   3.6 s wall    environment 1.21 s
 * ```
 *
 * The `environment` column is the one the split was for: the pure helper tests
 * still pay **1 ms** for a DOM they never touch. The 2.9 s is jsdom starting up
 * and Svelte compiling an 800-line component, and it is paid by the file that
 * asked for it. A project-wide `jsdom` would have moved that cost onto all six
 * other files.
 *
 * # Why the tauri surface is mocked rather than stubbed at the boundary
 *
 * `+page.svelte` has no props. Every piece of its state arrives through
 * `listen()` from Rust, so a rendered component with nothing emitted into it is
 * a blank page and can assert nothing. {@link mount} captures the handlers the
 * component registers and {@link emit} calls them, which drives the component
 * **the way Rust drives it**: through the real payload shapes, on the real
 * event names. A test that reached inside the component instead would assert
 * against a structure this file is not allowed to know about (architecture §1:
 * Rust owns the state, this side renders it).
 *
 * # What this does NOT cover, counted rather than left to be assumed
 *
 * `+page.svelte` has **13** `{#if}` blocks and these **12** tests reach about
 * half of them. Untouched: the armed badge, the drag preview's `!area.source`
 * guard, the flash animation, `area.showClose`, the selection frame, and the
 * menu including its child list. **The harness is the deliverable here, not
 * coverage**, and nothing in this pull request claims otherwise, but a reader
 * arriving later should not read *"there are component tests now"* as *"the
 * template is guarded"*. Raised by the independent review of this pull request.
 *
 * ⚠️ **This said 14 until round 2 of that review, and how it was wrong is
 * worth more than the number.** It came from `grep -c '{#if'`, which counts a
 * **doc comment at line 443 quoting `{#if !area.source}` in prose** as a
 * fourteenth template block. Counting closing `{/if}` tags gives 13, and 13 is
 * right. A count meant to stop a reader over-trusting this file's coverage was
 * itself produced by a measurement that did not check what it was matching.
 *
 * ⚠️ **The event NAMES are duplicated here and nothing checks them against
 * Rust.** A rename on the Rust side leaves these tests green and testing
 * nothing, because a handler that is never registered is never called and the
 * assertions would run against a component in its initial state. That is a real
 * residue and it is `I-308`; `area-kinds.test.ts` is the shape that would fix
 * it, scraping the names out of `overlay.rs` the way it already scrapes the
 * type vocabulary. Not done here, because this file's job is to prove the
 * harness works.
 */

import { invoke } from '@tauri-apps/api/core';
import { render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, describe, expect, test, vi } from 'vitest';
import type { AreaKind } from '#lib/overlay-state';
import areaRs from '../../crates/uptake-core/src/area.rs?raw';
import overlayRs from '../../src-tauri/src/overlay.rs?raw';

/** Every handler the component registered, by event name. */
const handlers = new Map<string, (event: { payload: unknown }) => void>();

vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    handlers.set(name, handler);
    return Promise.resolve(() => handlers.delete(name));
  },
}));

/**
 * What `invoke` answers, by command name. Anything unlisted resolves undefined.
 *
 * Keyed by name rather than by call order: the component reads three values on
 * mount and a positional mock would silently re-order with the next one added.
 *
 * A promise may be stored here, which is how a test drives what happens *while*
 * the page is waiting for a reply. `Promise.resolve` flattens it.
 */
const invokeReplies = new Map<string, unknown>();

/** A reply the test holds open and resolves by hand. */
function deferred<T>() {
  let settle!: (value: T) => void;
  const promise = new Promise<T>((resolve) => {
    settle = resolve;
  });
  return { promise, settle };
}

// Resolves rather than rejects. The component calls `overlay_report_scale` on
// mount and swallows the failure on purpose (the endpoint is debug-only), so a
// rejecting mock would exercise a path every test would then be sharing with
// the thing it is actually asserting.
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((command: string) =>
    Promise.resolve(invokeReplies.get(command)),
  ),
}));

const Page = (await import('./+page.svelte')).default;

/** A monitor rect on the wire: `[x, y, width, height]`, physical pixels. */
type Wire = [number, number, number, number];

/** The four-monitor dev rig, which is where the frozen-badge defect lives. */
/**
 * A CSS value as these tests compare it, whichever jsdom serialised it.
 *
 * jsdom 31 writes computed-style text in CSS's canonical form: a zero length
 * keeps its unit (`translate3d(1px, 2px, 0px)`) and the commands of a `path()`
 * are spaced (`M 2560 0 h 1920 ...`). jsdom 30 kept what the page wrote
 * (`0`, `M2560 0h1920...`). The page did not change, so the tests read both
 * forms as the page's own.
 */
function asWritten(css: string | null | undefined): string {
  return (css ?? '')
    .replace(/(\(|,\s*)0px(?=[,)])/g, (_match, lead: string) => `${lead}0`)
    .replace(
      /path\(([^)]*)\)/g,
      (_match, body: string) =>
        `path(${body.replace(/\s*([MmHhVvLlZz])\s*/g, '$1')})`,
    );
}

const PRIMARY: Wire = [0, 0, 2560, 1440];
const SECOND: Wire = [2560, 0, 1920, 1080];
const THIRD: Wire = [-1080, 0, 1080, 1920];

/**
 * Renders the page and waits for its `onMount` to finish registering.
 *
 * The registration is asynchronous (`listen` returns a promise and the
 * component awaits them all), so a test that emitted immediately would emit
 * into an empty map and silently assert against a blank page. Two ticks: one
 * for the mount effect, one for the promise chain it starts.
 */
async function mount() {
  handlers.clear();
  const rendered = render(Page);
  await tick();
  await Promise.resolve();
  await tick();
  return rendered;
}

/** Delivers a payload the way Rust would, then lets Svelte re-render. */
async function emit(event: string, payload: unknown) {
  const handler = handlers.get(event);
  if (!handler) {
    // Loud rather than a no-op. A missing handler is the failure mode this
    // file's own header warns about, and swallowing it here would produce the
    // green-and-testing-nothing result described there.
    throw new Error(
      `nothing listened to ${event}; registered: ${[...handlers.keys()].join(', ')}`,
    );
  }
  handler({ payload });
  await tick();
}

/** A `overlay://state` payload with the fields a test does not care about. */
function state(overrides: Record<string, unknown> = {}) {
  return {
    state: 'placement',
    origin: [0, 0],
    monitors: [PRIMARY, SECOND, THIRD],
    armed: null,
    frozen: false,
    stills: [],
    freeze_probe: null,
    ...overrides,
  };
}

beforeEach(() => {
  handlers.clear();
  // Cleared with the handlers: a reply left over from another test is a
  // fixture nobody in the failing test can see.
  invokeReplies.clear();
  // jsdom reports 1; the component reads it on every state event and the
  // conversion is `physRectToCss`. Set explicitly so a jsdom default change
  // cannot quietly move every asserted rectangle.
  Object.defineProperty(window, 'devicePixelRatio', {
    value: 1,
    configurable: true,
  });
});

/**
 * Whether Rust's `AreaType::default_zoom` gives this kind a MAGNIFIED zoom.
 *
 * # Why this exists (UP-TAKE `I-309`)
 *
 * The `I-289` test that used to live in this file asserted *"an upscale area
 * shows no zoom badge"* by passing `{ kind: 'upscale' }` to a fixture that
 * defaults `zoom: 1`. **Nothing in the fixture derived `zoom` from `kind`**, so
 * it asserted *"a payload with `zoom: 1` shows no badge"*: trivially true,
 * already covered two tests above, and unable to fail for the payload Rust
 * actually sends. It was deleted rather than left green, and `I-309`'s durable
 * half is the sentence this function answers:
 *
 * > A mock payload can assert only what the mock encodes. Every relationship
 * > this file wants to rely on between two fields of an `AreaView` is a
 * > relationship **Rust owns** and this file has to be told.
 *
 * So it is told, by reading the relationship out of Rust rather than by
 * restating it. Same technique as `area-kinds.test.ts` and
 * `built-type-count.test.ts`, and the same reason: a hand-copied answer is a
 * second source that drifts silently.
 *
 * # It answers *magnified or not*, not *how far*
 *
 * `Zoom::UPSCALE` was **deleted** by roadmap 1.29 (ADR-0031), so every arm reads
 * `Zoom::NATURAL` today and there is no factor in the source to read. A scraper
 * that tried to compute one would be parsing a constant that does not exist,
 * which is more machinery for less truth. *Born magnified* is the whole of what
 * the badge condition (`area.zoom > 1`) turns on.
 *
 * # Why `source` is a parameter
 *
 * So the scraper itself can be put under test. Reading only the real `area.rs`
 * would leave it with **no positive case**: every arm there says
 * `Zoom::NATURAL`, so nothing could tell a working scraper from one hardwired
 * to `false`, and a sweep asserting `false` for every kind passes either
 * way. That is `UT-F-83` in miniature -- an assertion whose fixture cannot
 * distinguish the two hypotheses -- and it is caught here rather than shipped
 * because this file's own history is what the row is about.
 *
 * # It throws rather than answering when it cannot find the arm
 *
 * An unfound match must not read as *natural*. That is the direction that fails
 * silently: the defect this guards is a type quietly gaining a magnified
 * default, and a scraper that answered `false` for a renamed function would
 * report exactly that as fine. `built-type-count.test.ts` carries the same rule
 * in its own words.
 */
function bornMagnified(kind: AreaKind, source: string = areaRs): boolean {
  const start = source.indexOf('pub const fn default_zoom(');
  if (start === -1) {
    throw new Error(
      'could not find `pub const fn default_zoom(` in area.rs: has it been ' +
        'renamed or moved? An unfound function must not read as "natural".',
    );
  }
  const end = source.indexOf('\n    }\n', start);
  if (end === -1) throw new Error('could not find the end of `default_zoom`');

  // Comment lines are dropped before parsing: a doc comment inside the match may
  // quote an arm, and `payload-keys.test.ts` shipped that exact false positive.
  const body = source
    .slice(start, end)
    .split('\n')
    .filter((line) => !line.trimStart().startsWith('//'))
    .join('\n');

  // One arm: its `|`-separated variants on the left, its value on the right.
  // The arms ARE `|`-grouped today (all the variants share a single
  // `=> Zoom::NATURAL`), so a per-line reading would find no variant on the
  // line that carries the value: the body is split at each `=>` instead. An
  // arm's variants are the `Self::` names after the previous arm's comma; its
  // value runs to the next comma or line end.
  //
  // No regex spans an arm, on purpose. The first form,
  // `((?:\s*\|?\s*Self::\w+)+)\s*=>`, backtracked exponentially on a long run
  // of variants (CodeQL js/redos, alert 1), and an anchored rewrite was still
  // quadratic when the `=>` was missing (review of #184, round 1). A split is
  // linear in the body whatever shape it has.
  const pieces = body.split('=>');
  const arms = pieces.slice(1).map((after, index) => {
    const before = pieces[index] ?? '';
    const left = before.slice(before.lastIndexOf(',') + 1);
    const end = after.search(/[,\n]/);
    return [left, end === -1 ? after : after.slice(0, end)] as const;
  });
  for (const [left, value] of arms) {
    const variants = (left ?? '').match(/Self::(\w+)/g) ?? [];
    for (const variant of variants) {
      if (variant.slice('Self::'.length).toLowerCase() === kind) {
        return (value ?? '').trim() !== 'Zoom::NATURAL';
      }
    }
  }
  throw new Error(
    `no \`default_zoom\` arm found for area kind "${kind}". The match has been ` +
      'reshaped and this scraper can no longer read it; fix the scraper rather ' +
      'than deleting the test it serves.',
  );
}

/** Every area kind on the wire, in `AreaKind`'s own order. */
const KINDS = [
  'default',
  'screenshot',
  'record',
  'ocr',
  'upscale',
  'analysis',
  'filter',
  'watch',
] as const satisfies readonly AreaKind[];

describe('the overlay renders what Rust tells it and nothing more', () => {
  test('a hidden overlay draws no monitor frames at all', async () => {
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'hidden' }));
    expect(container.querySelectorAll('.monitor-frame')).toHaveLength(0);
  });

  test('placement draws one frame per monitor', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    expect(container.querySelectorAll('.monitor-frame')).toHaveLength(3);
  });

  /**
   * 🔴 **The defect `I-23` was opened for, now guarded at the call site.**
   *
   * A freeze covers the cursor's monitor (ADR-0026's third amendment), so
   * exactly one badge may appear on a three-monitor desktop. The helper
   * `frozenFrameKeys` is unit-tested; this asserts the template CALLS it, which
   * is the half no helper test can reach. Rewrite the `{#if}` back to
   * `frozenFrames.size > 0` and this goes red while every other test stays
   * green.
   */
  test('the frozen badge appears over the frozen monitor and no other', async () => {
    const { container } = await mount();
    await emit(
      'overlay://state',
      state({
        frozen: true,
        stills: [[...PRIMARY, 'uptake-still://1.png']],
      }),
    );
    expect(container.querySelectorAll('.frozen-badge')).toHaveLength(1);
    // And the still itself is drawn, once. A badge with no image would be the
    // inverse claim: the screen labelled frozen while showing live content.
    expect(container.querySelectorAll('img.frozen-still')).toHaveLength(1);
  });

  test('a live screen carries no frozen badge and no still', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    expect(container.querySelectorAll('.frozen-badge')).toHaveLength(0);
    expect(container.querySelectorAll('img.frozen-still')).toHaveLength(0);
  });

  test('two frozen monitors get two badges', async () => {
    // The negative half of the test above: it must count the stills rather
    // than cap at one, or a whole-desktop freeze would under-report.
    const { container } = await mount();
    await emit(
      'overlay://state',
      state({
        frozen: true,
        stills: [
          [...PRIMARY, 'uptake-still://1.png'],
          [...SECOND, 'uptake-still://2.png'],
        ],
      }),
    );
    expect(container.querySelectorAll('.frozen-badge')).toHaveLength(2);
  });
});

describe('an area renders the badges its state earns and no others', () => {
  /**
   * One area on the wire, with `zoom` DERIVED FROM `kind` the way Rust derives
   * it (UP-TAKE `I-309`).
   *
   * The literal `zoom: 1` this replaced is what made the deleted `I-289` test
   * unable to fail: it fixed the very field the assertion turned on, so
   * `{ kind: 'upscale' }` changed nothing about the payload and the test could
   * not tell a magnified Upscale area from a natural one. `zoom` is now read
   * from {@link bornMagnified}, so a kind that gains a magnified default in
   * Rust arrives here magnified too.
   *
   * An explicit `zoom` in `overrides` still wins, and that is deliberate rather
   * than an oversight: `a magnified area reports its factor` needs to send a
   * factor no type is born with, and it is asserting the BADGE, not the
   * kind-to-zoom relationship.
   */
  function area(overrides: Record<string, unknown> = {}) {
    const kind = (overrides.kind as AreaKind) ?? 'default';
    return {
      id: 1,
      rect: [100, 100, 400, 300],
      close: [492, 92, 18, 18],
      layer: 'auto',
      kind,
      sticky: 'free',
      watch: 'changes',
      held: false,
      watching: false,
      name: null,
      // 2 rather than some larger number because the badge turns on `> 1`; the
      // value only has to be magnified, and inventing a bigger one would imply
      // this file knows a factor Rust no longer defines.
      zoom: bornMagnified(kind) ? 2 : 1,
      // 400x300, so above `CHROME_INSIDE_SPAN` on both axes: a grab bar flush
      // above the top edge, and NO outside handles, because an area this size
      // resizes from the bands drawn on its own border (ADR-0028 D1/D4).
      bar: [100, 82, 400, 18],
      handles: [],
      ...overrides,
    };
  }

  test('an area at natural size shows no zoom badge', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area()] });
    expect(container.querySelectorAll('.area')).toHaveLength(1);
    expect(container.querySelectorAll('.zoom-badge')).toHaveLength(0);
  });

  test('a magnified area reports its factor', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ zoom: 2 })] });
    const badge = container.querySelector('.zoom-badge');
    expect(badge?.textContent).toBe('2×');
  });

  /**
   * 🔴 **THE `I-289` TEST THAT WAS HERE IS DELETED, AND THE REASON IS THE ONE
   * THING THIS FILE MOST NEEDED TO GET RIGHT.**
   *
   * It read:
   *
   * ```ts
   * test('an upscale area shows no zoom badge, because it does not magnify', ...)
   *   await emit('overlay://areas', { areas: [area({ kind: 'upscale' })] });
   *   expect(container.querySelectorAll('.zoom-badge')).toHaveLength(0);
   * ```
   *
   * …with a doc comment claiming `I-289` was dissolved because *"ADR-0031 makes
   * `Upscale` natural, so the badge cannot render"*, and that the test would
   * fail if `default_zoom` ever handed `Upscale` a factor again.
   *
   * **Every part of that was false on this branch.** `AreaType::default_zoom`
   * returns `Zoom::UPSCALE` for `Upscale` right now (`area.rs:297` at this
   * PR's base), whose factor is `2.0`, and `overlay.rs:799` puts it straight on
   * the wire. ADR-0031's change ships on a **separate, unmerged branch**. So
   * `I-289`'s actual defect, a permanent `2×` badge on every `Upscale` area
   * advertising a gesture `zoom_by` refuses in both directions, **is live in
   * the code this PR is based on.**
   *
   * The test could not see it. {@link area} defaults `zoom: 1` and **nothing in
   * it derives `zoom` from `kind`**; that relationship lives only in the real
   * `AreaType::default_zoom`, which a mock payload never consults. So the test
   * asserted *"a payload with `zoom: 1` shows no badge"*: trivially true,
   * already covered by `an area at natural size shows no zoom badge` two tests
   * above, and unable to fail for the payload Rust actually sends. Passing
   * `zoom: 2`, the real value, makes it fail.
   *
   * **A green that could not have been earned, on the one row this file cited
   * as closed.** Found by the independent review of this pull request; the
   * author had written the test for a world that exists on a different branch.
   *
   * ⚠️ **The test is owed and is NOT recreated here**, because on this base the
   * honest version of it would assert the defect rather than the fix. It
   * belongs with ADR-0031's change, where it is true. Recorded as `I-309` so it
   * is a tracked row rather than something a session has to remember.
   * `OS-F46` is this workspace's measurement of what happens to the second
   * kind.
   *
   * **The general lesson, which outlives `I-289`:** a mock payload can assert
   * only what the mock encodes. Every relationship this file wants to rely on
   * between two fields of an `AreaView` is a relationship Rust owns and this
   * file has to be told. `I-308` is the same gap for the event names.
   */

  test('an upscale area shows no zoom badge, because Rust does not magnify it', async () => {
    // 🟢 **`I-309` DISCHARGED: the test the tombstone above says is owed.**
    //
    // The difference from the deleted version is one line in {@link area} and it
    // is the whole difference: `zoom` is no longer a literal, it is read out of
    // `AreaType::default_zoom`. So this asserts the thing it names -- *an
    // Upscale area, at the zoom Rust gives it, shows no badge* -- rather than
    // *a payload with `zoom: 1` shows no badge*, which was true of every
    // payload and is why the old one could not fail.
    //
    // **Confirmed able to go red before being trusted**: pointing
    // `default_zoom`'s `Upscale` arm at a magnified `Zoom` makes `bornMagnified`
    // answer true, the fixture sends a magnified area, the badge renders, and
    // this fails. That is `I-289`'s actual defect -- a permanent `2×` badge
    // advertising a scroll gesture `zoom_by` refuses in both directions -- and
    // it is now guarded on the frontend rather than only in Rust.
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ kind: 'upscale' })] });

    expect(container.querySelectorAll('.area')).toHaveLength(1);
    expect(container.querySelectorAll('.zoom-badge')).toHaveLength(0);
  });

  test('no area type is born magnified, which is what the badge rule assumes', () => {
    // Rust's own `every_type_is_born_natural` asserts this about the same
    // function; this asserts that THIS FILE'S READING of it agrees. On its own
    // it is a weak test, and the two below are what make it worth having --
    // see the note on `source` in `bornMagnified`.
    for (const kind of KINDS) {
      expect(bornMagnified(kind), `${kind} is born magnified`).toBe(false);
    }
  });

  test('the scraper can actually SEE a magnified arm, not just report false', () => {
    // 🔴 **THE POSITIVE CONTROL, and without it everything above is unearned.**
    // The sweep asserts `false` for every kind, so a `bornMagnified`
    // hardwired to `return false` passes it, passes the Upscale badge test, and
    // guards nothing -- while reading as two green tests about magnification.
    //
    // The real `area.rs` cannot supply this case: every arm there says
    // `Zoom::NATURAL`, which is the fix working, so the only way to feed the
    // scraper a magnified arm is to hand it one.
    const magnified = [
      '    pub const fn default_zoom(self) -> Zoom {',
      '        match self {',
      '            Self::Default',
      '            | Self::Screenshot => Zoom::NATURAL,',
      '            Self::Upscale => Zoom::NATURAL.zoomed_in(4),',
      '        }',
      '    }',
      '',
    ].join('\n');

    expect(bornMagnified('upscale', magnified)).toBe(true);
    expect(bornMagnified('default', magnified)).toBe(false);
  });

  test('a renamed or reshaped default_zoom throws instead of answering "natural"', () => {
    // The direction that fails SILENTLY. The defect being guarded is a type
    // quietly gaining a magnified default; a scraper that answered `false` for
    // a function it could not find would report exactly that as fine, and every
    // test above would stay green through a rename.
    expect(() => bornMagnified('upscale', 'fn something_else() {}\n')).toThrow(
      /default_zoom/,
    );
    // Found, but with no arm for this kind: also a throw, not a `false`.
    const partial = [
      '    pub const fn default_zoom(self) -> Zoom {',
      '        match self {',
      '            Self::Default => Zoom::NATURAL,',
      '        }',
      '    }',
      '',
    ].join('\n');
    expect(() => bornMagnified('upscale', partial)).toThrow(
      /no `default_zoom` arm/,
    );
  });

  test('a filter area is marked as one, so the tint rule can reach it', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ kind: 'filter' })] });
    expect(container.querySelector('.area')?.classList).toContain('filter');
  });

  test('a pinned area shows its tier arrow, an auto one shows none', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ layer: 'front' })] });
    expect(container.querySelector('.layer-badge')?.textContent).toBe('▲');

    await emit('overlay://areas', { areas: [area({ layer: 'auto' })] });
    expect(container.querySelectorAll('.layer-badge')).toHaveLength(0);
  });

  /**
   * Roadmap 1.58, ADR-0048: the watching mark follows Rust's `watching` and
   * nothing else. A watch area switched on but not reading (a paused sticky
   * area, drawn in placement) carries no mark, which is the case round 1 of
   * the review of #154 found the page getting wrong when it decided for itself.
   */
  /**
   * The founder, 2026-11-03: an area can be named, and the name shows on it.
   * The menu asks Rust, Rust asks the page for a field, and the page sends
   * back only the text: Enter names, Escape cancels, and while the field is
   * open no key reaches placing.
   */
  test('an area shows its name, and the name field keeps its keys', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', {
      areas: [area({ name: 'Download watcher' })],
    });
    expect(container.querySelector('.name-badge')?.textContent).toBe(
      'Download watcher',
    );

    await emit('overlay://rename', { id: 1, name: 'Download watcher' });
    await tick();
    const field = container.querySelector<HTMLInputElement>('.rename');
    expect(field?.value).toBe('Download watcher');
    expect(container.querySelector('.name-badge')).toBeNull();

    vi.mocked(invoke).mockClear();
    // A letter that would arm a type while placing goes into the field: the
    // field keeps it, so it never reaches placing's handler on the window.
    if (!field) throw new Error('the field is open');
    field.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'w', bubbles: true }),
    );
    expect(vi.mocked(invoke)).not.toHaveBeenCalledWith(
      'overlay_arm_type',
      expect.anything(),
    );
    field.value = 'Renders';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    field.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    );
    await tick();
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('overlay_rename_area', {
      name: 'Renders',
      cancel: false,
    });
    expect(container.querySelector('.rename')).toBeNull();

    await emit('overlay://rename', { id: 1, name: '' });
    await tick();
    const again = container.querySelector<HTMLInputElement>('.rename');
    again?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
    );
    await tick();
    expect(vi.mocked(invoke)).toHaveBeenCalledWith('overlay_rename_area', {
      name: '',
      cancel: true,
    });
    // Escape in the field closed the field, not the overlay.
    expect(vi.mocked(invoke)).not.toHaveBeenCalledWith('overlay_escape');
  });

  // Review of #168, round 11: the dot pulses because a timer redraws it
  // every PULSE_EVERY_MS. A fake clock moves five seconds; the dot must be a
  // new element afterwards (a one-shot animation plays on a new element), and
  // the same one when less than that has passed.
  test('the watching dot is drawn anew every five seconds', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    try {
      const { container } = await mount();
      await emit('overlay://state', state());
      await emit('overlay://areas', {
        areas: [area({ kind: 'watch', watch: 'changes', watching: true })],
      });
      const first = container.querySelector('.watch-dot');
      expect(first).not.toBeNull();
      vi.advanceTimersByTime(4_000);
      await tick();
      expect(container.querySelector('.watch-dot')).toBe(first);
      vi.advanceTimersByTime(1_000);
      await tick();
      const second = container.querySelector('.watch-dot');
      expect(second).not.toBeNull();
      expect(second).not.toBe(first);
    } finally {
      vi.useRealTimers();
    }
  });

  test('a watch area says watching exactly when Rust says it reads', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());

    await emit('overlay://areas', {
      areas: [
        area({ kind: 'watch', watch: 'changes', held: true, watching: false }),
      ],
    });
    expect(container.querySelector('.area')?.classList).toContain('watch');
    expect(container.querySelectorAll('.watch-badge')).toHaveLength(0);
    // ADR-0053: a paused area says so where its watching mark was, as a
    // grey dot named for a screen reader (2026-11-10).
    expect(
      container.querySelector('.held-badge')?.getAttribute('aria-label'),
    ).toBe('paused');
    expect(container.querySelector('.held-badge .held-dot')).not.toBeNull();

    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', watch: 'changes', watching: true })],
    });
    expect(
      container.querySelector('.watch-badge')?.getAttribute('aria-label'),
    ).toBe('watching');
    expect(container.querySelector('.watch-badge')?.textContent?.trim()).toBe(
      '',
    );
    expect(container.querySelectorAll('.held-badge')).toHaveLength(0);

    await emit('overlay://areas', {
      areas: [
        area({
          kind: 'watch',
          watch: 'changes',
          sticky: 'paused',
          watching: false,
        }),
      ],
    });
    expect(container.querySelectorAll('.watch-badge')).toHaveLength(0);
  });

  /**
   * The founder's rig pass of 2026-12-02: a paused area looks paused. Its
   * border and glow turn grey and a small label at its top left names it,
   * `<name> // paused`, or `<type> // paused` when it has no name, so paused
   * areas can be told apart from each other.
   */
  test('a paused area wears the paused look and says which area it is', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());

    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', held: true, name: 'Build bar' })],
    });
    expect(container.querySelector('.area')?.classList).toContain('held');
    expect(container.querySelector('.paused-label')?.textContent?.trim()).toBe(
      'Build bar // paused',
    );

    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', held: true, name: null })],
    });
    expect(container.querySelector('.paused-label')?.textContent?.trim()).toBe(
      'Watch // paused',
    );

    // Not paused: nothing of it.
    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', watching: true, name: 'Build bar' })],
    });
    expect(container.querySelector('.area')?.classList).not.toContain('held');
    expect(container.querySelectorAll('.paused-label')).toHaveLength(0);
  });

  // Review of #210, rounds 1 to 4, on the founder's choice of 2026-12-10:
  // while an area's hover chrome is out (its close control, grab bar or
  // outside handles, on a small or a large area), its paused label is not
  // drawn, so no chrome is ever drawn over it; it is back once the pointer
  // leaves.
  test('a paused area hides its label while its hover chrome shows', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    const small = area({
      kind: 'watch',
      held: true,
      rect: [100, 100, 10, 10],
      close: [109, 81, 18, 18],
      bar: [100, 64, 10, 18],
      handles: [
        [96, 82, 18, 18],
        [96, 110, 18, 18],
        [82, 96, 18, 18],
        [110, 96, 18, 18],
      ],
    });
    const large = area({
      kind: 'watch',
      held: true,
      close: [482, 100, 18, 18],
      bar: [100, 82, 400, 18],
    });
    for (const shape of [small, large]) {
      await emit('overlay://areas', { areas: [shape] });
      await emit('overlay://hover', { id: null, chromeOnly: false });
      expect(container.querySelectorAll('.paused-label')).toHaveLength(1);
      await emit('overlay://hover', { id: 1, chromeOnly: false });
      expect(container.querySelector('.close, .grab-bar')).not.toBeNull();
      expect(container.querySelectorAll('.paused-label')).toHaveLength(0);
      await emit('overlay://hover', { id: null, chromeOnly: false });
      expect(container.querySelectorAll('.paused-label')).toHaveLength(1);
    }
  });

  // The same choice: a paused area draws no depth or sticky mark, whose
  // place kept moving around the label onto other chrome or off the screen.
  test('a paused area draws no depth or sticky mark', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', {
      areas: [
        area({
          kind: 'watch',
          held: true,
          layer: 'front',
          sticky: 'following',
        }),
      ],
    });
    expect(
      container.querySelectorAll('.layer-badge, .sticky-badge'),
    ).toHaveLength(0);
    await emit('overlay://areas', {
      areas: [
        area({
          kind: 'watch',
          held: false,
          layer: 'front',
          sticky: 'following',
        }),
      ],
    });
    expect(
      container.querySelectorAll('.layer-badge, .sticky-badge'),
    ).toHaveLength(2);
  });

  // Review of #210, rounds 1, 2, 5, 6 and 7: the paused label's whole box
  // stays on the monitor holding most of the area, whichever edge the area
  // is near, at any ratio, and with the area's corner between two monitors.
  // The box is the area's inner corner (1.5 px border) plus the label's
  // offsets, at its largest width.
  test('a paused label stays on the monitor holding most of its area', async () => {
    const { container } = await mount();
    const cases: {
      dpr: number;
      origin: [number, number];
      monitors: [number, number, number, number][];
      rect: [number, number, number, number];
      on: [number, number, number, number];
    }[] = [
      // Right edge, bottom edge, the border alone tipping it (CSS y 703).
      {
        dpr: 1,
        origin: [0, 0],
        monitors: [[0, 0, 2560, 1440]],
        rect: [2550, 100, 10, 10],
        on: [0, 0, 2560, 1440],
      },
      {
        dpr: 1,
        origin: [0, 0],
        monitors: [[0, 0, 2560, 1440]],
        rect: [200, 1430, 10, 10],
        on: [0, 0, 2560, 1440],
      },
      {
        dpr: 2,
        origin: [0, 0],
        monitors: [[0, 0, 2560, 1440]],
        rect: [200, 1406, 50, 50],
        on: [0, 0, 1280, 720],
      },
      // Too narrow for a full label on either side (1080 px at 250 %).
      {
        dpr: 2.5,
        origin: [0, 0],
        monitors: [[0, 0, 1080, 1920]],
        rect: [550, 100, 10, 10],
        on: [0, 0, 432, 768],
      },
      // The corner between two staggered monitors (round 7).
      {
        dpr: 1,
        origin: [0, -1080],
        monitors: [
          [0, 0, 1920, 1080],
          [1920, -1080, 1920, 1080],
        ],
        rect: [1500, -200, 800, 400],
        on: [0, 1080, 1920, 1080],
      },
    ];
    for (const { dpr, origin, monitors, rect, on } of cases) {
      Object.defineProperty(window, 'devicePixelRatio', {
        value: dpr,
        configurable: true,
      });
      await emit('overlay://state', state({ origin, monitors }));
      await emit('overlay://areas', {
        areas: [
          area({
            kind: 'watch',
            held: true,
            name: 'A name long enough to fill a whole paused label and more',
            rect,
          }),
        ],
      });
      const label = container.querySelector<HTMLElement>('.paused-label');
      const x =
        (rect[0] - origin[0]) / dpr +
        1.5 +
        Number.parseFloat(label?.style.left ?? '');
      const y =
        (rect[1] - origin[1]) / dpr +
        1.5 +
        Number.parseFloat(label?.style.top ?? '');
      const width = Number.parseFloat(label?.style.maxWidth ?? '');
      const where = `${rect} at ${dpr}`;
      expect(width, where).toBeGreaterThan(0);
      expect(x, where).toBeGreaterThanOrEqual(on[0]);
      expect(y, where).toBeGreaterThanOrEqual(on[1]);
      expect(x + width, where).toBeLessThanOrEqual(on[0] + on[2]);
      expect(y + 15, where).toBeLessThanOrEqual(on[1] + on[3]);
    }
    // Review of #210, round 8: over a grid of places and sizes on one
    // monitor, the box stays on it and never covers the paused ring (the
    // area's mark, 6 px at 1 in from inside the border).
    Object.defineProperty(window, 'devicePixelRatio', {
      value: 1,
      configurable: true,
    });
    await emit(
      'overlay://state',
      state({ origin: [0, 0], monitors: [[0, 0, 2560, 1440]] }),
    );
    for (const size of [10, 100]) {
      for (const ax of [0, 100, 2300, 2400, 2500, 2560 - size]) {
        for (const ay of [0, 100, 1380, 1420, 1440 - size]) {
          await emit('overlay://areas', {
            areas: [
              area({
                kind: 'watch',
                held: true,
                name: 'A name long enough to fill a whole paused label and more',
                rect: [ax, ay, size, size],
              }),
            ],
          });
          const label = container.querySelector<HTMLElement>('.paused-label');
          const x = ax + 1.5 + Number.parseFloat(label?.style.left ?? '');
          const y = ay + 1.5 + Number.parseFloat(label?.style.top ?? '');
          const width = Number.parseFloat(label?.style.maxWidth ?? '');
          const where = `${ax},${ay} size ${size}`;
          expect(x, where).toBeGreaterThanOrEqual(0);
          expect(y, where).toBeGreaterThanOrEqual(0);
          expect(x + width, where).toBeLessThanOrEqual(2560);
          expect(y + 15, where).toBeLessThanOrEqual(1440);
          const ring = { x: ax + 2.5, y: ay + 2.5 };
          const apart =
            x >= ring.x + 6 ||
            x + width <= ring.x ||
            y >= ring.y + 6 ||
            y + 15 <= ring.y;
          expect(apart, where).toBe(true);
        }
      }
    }

    // Where it fits, it sits 12 in and 1 down.
    Object.defineProperty(window, 'devicePixelRatio', {
      value: 1,
      configurable: true,
    });
    await emit('overlay://state', state());
    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', held: true, rect: [100, 100, 10, 10] })],
    });
    const label = container.querySelector<HTMLElement>('.paused-label');
    expect(label?.style.left).toBe('12px');
    expect(label?.style.top).toBe('1px');
  });

  // Review of #200, round 3: on a small area the name badge (bottom left)
  // lands on the paused label (top left). The label already carries the
  // name, so a paused area draws only the label.
  test('a paused named area draws its name once, in the label', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());

    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', held: true, name: 'Build bar' })],
    });
    expect(container.querySelectorAll('.name-badge')).toHaveLength(0);
    expect(container.querySelectorAll('.paused-label')).toHaveLength(1);

    await emit('overlay://areas', {
      areas: [area({ kind: 'watch', watching: true, name: 'Build bar' })],
    });
    expect(container.querySelector('.name-badge')?.textContent).toBe(
      'Build bar',
    );
  });

  /**
   * Roadmap 1.58: the page tells Rust which watching marks it can see, by id
   * and the bounds it drew them at, and Rust reads only those (watch.rs
   * `confirm`). jsdom lays nothing out, so the dot's and the badge's boxes are
   * given here; the rule itself is #lib/mark-check's and tested there.
   */
  test('the page confirms a watching mark only while its dot can be seen', async () => {
    const box = (x: number, y: number, width: number, height: number) =>
      ({ x, y, width, height }) as DOMRect;
    const boxes = new Map<string, DOMRect>([
      ['watch-dot', box(490, 102, 8, 11)],
      ['watch-badge', box(490, 102, 60, 11)],
    ]);
    const measured = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockImplementation(function (this: Element) {
        for (const [name, rect] of boxes) {
          // A watch area's own div never covers its own dot.
          if (name === 'area' && this.querySelector('.watch-badge')) continue;
          if (this.classList.contains(name)) return rect;
        }
        return box(0, 0, 0, 0);
      });
    try {
      const { container } = await mount();
      await emit('overlay://state', state());
      // The generation Rust last sent; every confirmation echoes it.
      await emit('overlay://drawn', { generation: 5 });
      vi.mocked(invoke).mockClear();
      await emit('overlay://areas', {
        areas: [area({ kind: 'watch', watch: 'changes', watching: true })],
      });
      await tick();
      expect(container.querySelector('.watch-badge .watch-dot')).not.toBeNull();
      expect(vi.mocked(invoke)).toHaveBeenLastCalledWith(
        'overlay_confirm_marks',
        {
          state: 'placement',
          marks: [{ id: 1, rect: [100, 100, 400, 300] }],
          generation: 5,
        },
      );

      // The badge clipped smaller than the dot: not seen, and said so.
      boxes.set('watch-badge', box(490, 102, 4, 11));
      await emit('overlay://areas', {
        areas: [
          area({
            kind: 'watch',
            watch: 'changes',
            watching: true,
            rect: [100, 100, 401, 300],
          }),
        ],
      });
      await tick();
      expect(vi.mocked(invoke)).toHaveBeenLastCalledWith(
        'overlay_confirm_marks',
        {
          state: 'placement',
          marks: [],
          generation: 5,
        },
      );

      // Round 20: the badge whole again, and another area drawn after this
      // one over the dot. Anything drawn later covers it.
      boxes.set('watch-badge', box(490, 102, 60, 11));
      boxes.set('area', box(480, 95, 40, 40));
      await emit('overlay://areas', {
        areas: [
          area({ kind: 'watch', watch: 'changes', watching: true }),
          area({ id: 2, rect: [600, 600, 100, 100] }),
        ],
      });
      await tick();
      expect(vi.mocked(invoke)).toHaveBeenLastCalledWith(
        'overlay_confirm_marks',
        { state: 'placement', marks: [], generation: 5 },
      );

      // Round 20: no other area now, so the mark is seen again; then a
      // freeze hides its monitor, and it is not.
      boxes.delete('area');
      await emit('overlay://areas', {
        areas: [area({ kind: 'watch', watch: 'changes', watching: true })],
      });
      await tick();
      expect(vi.mocked(invoke)).toHaveBeenLastCalledWith(
        'overlay_confirm_marks',
        {
          state: 'placement',
          marks: [{ id: 1, rect: [100, 100, 400, 300] }],
          generation: 5,
        },
      );
      await emit('overlay://freeze-hide', { token: 3, rects: [PRIMARY] });
      await tick();
      // The page answers a hide on its own animation frames; let them run
      // here rather than inside the next test.
      await new Promise((resolve) => setTimeout(resolve, 100));
      const confirmations = vi
        .mocked(invoke)
        .mock.calls.filter(([command]) => command === 'overlay_confirm_marks');
      expect(confirmations.at(-1)).toEqual([
        'overlay_confirm_marks',
        { state: 'placement', marks: [], generation: 5 },
      ]);
    } finally {
      measured.mockRestore();
    }
  });

  /**
   * Roadmap 1.47. Three states, three renderings, and the word is the part
   * that matters: a paused area sits where its window used to be, and
   * "Paused" is the only thing on screen that says why. Asserted per state so
   * that showing the word on a following area, or dropping it from a paused
   * one, both fail here. The first review of this feature swapped the two in
   * the template and the whole suite stayed green.
   */
  test('a sticky area shows its mark, and says Paused only while paused', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());

    await emit('overlay://areas', { areas: [area({ sticky: 'free' })] });
    expect(container.querySelectorAll('.sticky-badge')).toHaveLength(0);

    await emit('overlay://areas', { areas: [area({ sticky: 'following' })] });
    const following = container.querySelector('.sticky-badge');
    expect(following?.textContent?.trim()).toBe('◈');
    expect(following?.classList.contains('paused')).toBe(false);

    await emit('overlay://areas', { areas: [area({ sticky: 'paused' })] });
    const paused = container.querySelector('.sticky-badge');
    expect(paused?.textContent?.trim()).toBe('◈ Paused');
    expect(paused?.classList.contains('paused')).toBe(true);
  });

  /**
   * Decided at the rig on 2026-10-12: a paused area is out of sight while the
   * user works. In placement it is drawn, dimmed, so it can be freed, moved or
   * removed. A following area is drawn in both states and is never dimmed.
   */
  test('a paused area is drawn dimmed in placement and not at all in living', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ sticky: 'paused' })] });
    const waiting = container.querySelectorAll('.area');
    expect(waiting).toHaveLength(1);
    expect(waiting[0]?.classList.contains('waiting')).toBe(true);

    await emit('overlay://state', state({ state: 'living' }));
    expect(container.querySelectorAll('.area')).toHaveLength(0);
    expect(container.querySelectorAll('.sticky-badge')).toHaveLength(0);

    await emit('overlay://areas', { areas: [area({ sticky: 'following' })] });
    const following = container.querySelectorAll('.area');
    expect(following).toHaveLength(1);
    expect(following[0]?.classList.contains('waiting')).toBe(false);

    await emit('overlay://state', state());
    expect(
      container.querySelector('.area')?.classList.contains('waiting'),
    ).toBe(false);
  });

  /**
   * Review round 11 read `area.source` as "has captured pixels" and concluded
   * that a paused Screenshot or Upscale area kept showing its still. `source`
   * is the dragged-area flag. The still is an `<img>` inside the area's own
   * element, so it goes with it. Asserted, so that this is a fact and not a
   * reading: a paused area holding a still draws nothing of it in living.
   */
  test('a paused area that holds a still draws no still in living', async () => {
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', {
      areas: [area({ kind: 'screenshot', sticky: 'following' })],
    });
    await emit('overlay://pin', { id: 1, url: 'uptake-area://1-7.png' });
    expect(container.querySelectorAll('.pin')).toHaveLength(1);

    await emit('overlay://areas', {
      areas: [area({ kind: 'screenshot', sticky: 'paused' })],
    });
    expect(container.querySelectorAll('.pin')).toHaveLength(0);
    expect(container.querySelectorAll('.area')).toHaveLength(0);

    // Back in placement it is drawn again, still and all.
    await emit('overlay://state', state());
    expect(container.querySelectorAll('.pin')).toHaveLength(1);
  });

  test('the sticky mark moves over when the area also shows a tier arrow', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', {
      areas: [area({ sticky: 'following', layer: 'front' })],
    });
    expect(container.querySelectorAll('.layer-badge')).toHaveLength(1);
    expect(
      container
        .querySelector('.sticky-badge')
        ?.classList.contains('beside-layer'),
    ).toBe(true);

    await emit('overlay://areas', {
      areas: [area({ sticky: 'following', layer: 'auto' })],
    });
    expect(
      container
        .querySelector('.sticky-badge')
        ?.classList.contains('beside-layer'),
    ).toBe(false);
  });

  /**
   * `F-38`'s class: the pin element renders only when there are pixels to put
   * in it. An `<img>` with an empty `src` is the broken-image icon, which is
   * what that finding put on screen.
   */
  test('an area with no pinned capture renders no image', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ kind: 'screenshot' })] });
    expect(container.querySelectorAll('img.pin')).toHaveLength(0);
  });

  test('a pinned capture renders at the url Rust announced', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ kind: 'screenshot' })] });
    await emit('overlay://pin', { id: 1, url: 'uptake-area://1-7.png' });
    const pin = container.querySelector('img.pin');
    expect(pin?.getAttribute('src')).toBe('uptake-area://1-7.png');
  });

  test('an unpin removes the image rather than blanking its src', async () => {
    // The distinction is the defect: an `<img>` left in the DOM with a cleared
    // `src` is a broken-image icon over the user's screen, which is `F-38`.
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://areas', { areas: [area({ kind: 'screenshot' })] });
    await emit('overlay://pin', { id: 1, url: 'uptake-area://1-7.png' });
    expect(container.querySelectorAll('img.pin')).toHaveLength(1);

    await emit('overlay://pin', { id: 1, url: null });
    expect(container.querySelectorAll('img.pin')).toHaveLength(0);
  });
});

/**
 * Roadmap 1.17(b2)'s frontend half, which is the half
 * [ADR-0028](../../Projects/UP-TAKE/DECISIONS/ADR-0028-grabbable-chrome-for-a-pass-through-area.md)
 * names as the risk in as many words: *"the bar is a **frontend** surface ...
 * either `I-23` gets a harness first, or this build's frontend half is verified
 * on the rig by hand"*. `I-23` landed, so these are that harness being used for
 * the thing it was asked for.
 *
 * `UT-F-55` is the worked example the ADR cites -- a change whose Rust half was
 * correct with seven unit tests and four confirmed mutations, and whose Svelte
 * half printed *frozen* over three live screens. Every test below was drilled by
 * mutating the template and confirmed to go red.
 */
describe('an area outside chrome appears with its hover and not otherwise', () => {
  /**
   * This block's own area fixture. `zoom` is derived from `kind` for the same
   * reason the fixture above derives it (`I-309`), and it is spelled out here
   * rather than left at a literal because a **second** fixture in the same file
   * quietly hardcoding the one field `I-309` removed is `UT-F-76`'s shape: five
   * enumerations of one class, each written by its author, each coming back
   * short.
   *
   * It changes nothing today, because every area this block builds is
   * `default` or `filter` and both are born natural. That is exactly why it
   * would have survived unnoticed until the first test here passed
   * `kind: 'upscale'`.
   */
  function area(overrides: Record<string, unknown> = {}) {
    const kind = (overrides.kind as AreaKind) ?? 'default';
    return {
      id: 1,
      rect: [100, 100, 400, 300],
      close: [492, 92, 18, 18],
      layer: 'auto',
      kind,
      zoom: bornMagnified(kind) ? 2 : 1,
      bar: [100, 82, 400, 18],
      handles: [],
      ...overrides,
    };
  }

  /** A 20x20 area: below `CHROME_INSIDE_SPAN`, so Rust sends four handles. */
  function smallArea(overrides: Record<string, unknown> = {}) {
    return area({
      rect: [300, 300, 20, 20],
      close: [319, 283, 18, 18],
      // Clearing the north handle, which is what stops the two overlapping.
      bar: [300, 264, 20, 18],
      handles: [
        [301, 282, 18, 18],
        [301, 320, 18, 18],
        [282, 301, 18, 18],
        [320, 301, 18, 18],
      ],
      ...overrides,
    });
  }

  /** Tells the component the pointer is on this area. */
  async function hover(id: number | null, chromeOnly = false) {
    await emit('overlay://hover', { id, chromeOnly });
  }

  test('no bar is drawn until the pointer is on the area', async () => {
    // The whole of D2: hidden until hovered. A bar that drew unconditionally
    // would be a permanent 18 px strip above every area on the user's screen,
    // which is the objection D1 records against putting it inside.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area()] });
    expect(container.querySelectorAll('.grab-bar')).toHaveLength(0);

    await hover(1);
    expect(container.querySelectorAll('.grab-bar')).toHaveLength(1);
  });

  test('the bar is placed at the rectangle Rust sent, not at one computed here', async () => {
    // The silent failure `AreaView.bar` warns about. A bar laid out on this side
    // would still be *visible*, so nothing looks broken; the area would simply
    // refuse to move, because the hook hit-tests Rust's rectangle and the user
    // is aiming at this one.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area()] });
    await hover(1);

    const bar = container.querySelector('.grab-bar') as HTMLElement;
    // dpr is 1 and the origin is [0, 0] in `state()`, so CSS px equal physical.
    expect(asWritten(bar.style.transform)).toBe('translate3d(100px, 82px, 0)');
    expect(bar.style.width).toBe('400px');
    expect(bar.style.height).toBe('18px');
  });

  test('the bar follows Rust when it has flipped below the area', async () => {
    // 🔴 **THE TEST ABOVE COULD NOT FAIL WITHOUT THIS ONE, and the drill is what
    // said so.** Rewriting the template to lay the bar out here --
    // `translate3d(area.rect.x, area.rect.y - 18)` -- left it GREEN, because
    // that fixture's area sits well inside the monitor, so Rust's answer and the
    // naive recomputation are the same rectangle. A test whose fixture cannot
    // distinguish the two hypotheses is not testing between them.
    //
    // D1's flip is what separates them: an area at the top of a monitor has no
    // room above, so its bar goes BELOW. A frontend that assumed *above* would
    // draw the bar over the area's own content and 18 px away from the rectangle
    // the hook tests -- visible, wrong, and silent.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', {
      areas: [area({ rect: [100, 0, 400, 300], bar: [100, 300, 400, 18] })],
    });
    await hover(1);

    const bar = container.querySelector('.grab-bar') as HTMLElement;
    expect(asWritten(bar.style.transform)).toBe('translate3d(100px, 300px, 0)');
  });

  test('the armed badge names the type the way the rest of the product does, not by its wire name', async () => {
    // Roadmap 1.38, round 2 of up-take PR #102's review: the badge printed Rust's
    // wire name (`screenshot`), which no translation reaches. It is uppercased by
    // CSS, so in English the two looked identical on screen; the text node is
    // where they differ, and where a German label would have been missing.
    const { container } = await mount();
    await emit('overlay://state', state({ armed: 'screenshot' }));
    await emit('overlay://active-monitor', { index: 0 });

    expect(container.querySelector('.armed-badge')?.textContent).toBe(
      'Screenshot',
    );
  });

  test('the armed badge draws after a hand launch, where the active monitor was emitted before this page existed', async () => {
    // 🔴 **`I-405`, open since 2026-09-15 and wrongly fixed once.** A hand launch
    // enters Placement during startup (`ADR-0044`), and the placement poll emits
    // `overlay://active-monitor` only when the monitor CHANGES. So the first
    // emission lands before the webview has registered its listener, and the
    // next one needs the cursor to cross a monitor edge -- which a still cursor
    // never does. `activeMonitor` therefore stayed `null` and the badge, drawn
    // under `armed && i === activeMonitor`, never appeared. Pressing the hotkey
    // twice worked because leaving Placement clears the poll's memory of the
    // monitor and re-entering re-emits it.
    //
    // **The first fix was aimed at the keyboard and changed nothing** (`up-take`
    // PR #104, approved twice, disproved on the rig): `F` armed all along, so
    // focus was never the fault. What the state event carries -- `armed` -- came
    // back on mount through `overlay_request_state`; the monitor it belongs on
    // did not, because that command re-emits the state, the coach and the areas
    // and this fact was left out of the set.
    //
    // ⚠️ **NO `overlay://active-monitor` EMIT IN THIS TEST, deliberately.** That
    // event is the one that never arrives on a hand launch, and emitting it
    // would assert the path that already worked -- which is what the test above
    // does, and why it stayed green through the whole of this defect.
    invokeReplies.set('overlay_active_monitor', { index: 1 });

    const { container } = await mount();
    await emit('overlay://state', state({ armed: 'filter' }));

    const monitors = container.querySelectorAll('.monitor-frame');
    expect(monitors[1]?.querySelector('.armed-badge')?.textContent).toBe(
      'Filter',
    );
    // On the cursor's monitor ONLY (F-13). Asserted here as well as above,
    // because "draw it on every screen" is the other way this can be wrong and
    // an assertion that only looks at monitor 1 cannot tell the two apart.
    expect(container.querySelectorAll('.armed-badge')).toHaveLength(1);
  });

  test('the mount read does not overwrite a monitor the poll reported while it was in flight', async () => {
    // The race the fix above would otherwise introduce. `overlay_active_monitor`
    // is an IPC round trip, and a cursor that crosses a monitor edge inside that
    // window would leave the badge on the screen it just left -- a smaller copy
    // of `I-405` caused by its own fix.
    //
    // The reply is held open so the event can arrive first, which is the only
    // ordering that distinguishes a seed from an authority. Resolving it late
    // with a DIFFERENT monitor is what makes the assertion able to fail: a reply
    // carrying the same index as the event would pass either way, which is
    // `UT-F-83`'s fixture that cannot tell two hypotheses apart.
    const reply = deferred<{ index: number | null }>();
    invokeReplies.set('overlay_active_monitor', reply.promise);

    const { container } = await mount();
    await emit('overlay://state', state({ armed: 'filter' }));
    await emit('overlay://active-monitor', { index: 2 });

    reply.settle({ index: 1 });
    await tick();
    await Promise.resolve();
    await tick();

    const monitors = container.querySelectorAll('.monitor-frame');
    expect(monitors[2]?.querySelector('.armed-badge')?.textContent).toBe(
      'Filter',
    );
    expect(container.querySelectorAll('.armed-badge')).toHaveLength(1);
  });

  test('the bar says what type the area is', async () => {
    // D3: a label and nothing clickable. The words are 1.18's to settle; that
    // the bar carries the AREA'S type rather than a fixed string is not.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area({ id: 1, kind: 'filter' })] });
    await hover(1);

    expect(container.querySelector('.grab-bar-label')?.textContent).toBe(
      'Filter',
    );
  });

  test('an area whose bar fits nowhere draws no bar and is otherwise unharmed', async () => {
    // `bar: null` is a real state -- neither placement lands on a screen -- and
    // it must degrade to the pre-1.17(b2) behaviour rather than to a blank
    // rectangle at NaN, which would be chrome that hides what is under it while
    // being ungrabbable.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area({ bar: null })] });
    await hover(1);

    expect(container.querySelectorAll('.grab-bar')).toHaveLength(0);
    expect(container.querySelectorAll('.area')).toHaveLength(1);
    expect(container.querySelectorAll('.close')).toHaveLength(1);
  });

  test('a large area draws no outside handles, a small one draws four', async () => {
    // D4's threshold, from the frontend's side. An empty `handles` list means
    // *this area resizes from the bands on its own border*, not *this area
    // cannot be resized*, so drawing four blocks around every large area would
    // be chrome asserting something false.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area()] });
    await hover(1);
    expect(container.querySelectorAll('.outside-handle')).toHaveLength(0);

    await emit('overlay://areas', { areas: [smallArea()] });
    await hover(1);
    expect(container.querySelectorAll('.outside-handle')).toHaveLength(4);
  });

  test('an area that pauses under the pointer loses its chrome with its body', async () => {
    // Review round 9 of roadmap 1.47. A hovered area whose window is
    // minimised becomes paused while the page still holds it as hovered. In
    // living nothing of it may stay: not the close control, not the bar, not
    // the four handles. In placement all of it is drawn again.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', {
      areas: [smallArea({ sticky: 'following' })],
    });
    await hover(1);
    const chrome = () => [
      container.querySelectorAll('.area').length,
      container.querySelectorAll('.close').length,
      container.querySelectorAll('.grab-bar').length,
      container.querySelectorAll('.outside-handle').length,
    ];
    expect(chrome()).toEqual([1, 1, 1, 4]);

    // The window is minimised. No hover report follows: the pointer has not
    // moved.
    await emit('overlay://areas', { areas: [smallArea({ sticky: 'paused' })] });
    expect(chrome()).toEqual([0, 0, 0, 0]);

    await emit('overlay://state', state());
    expect(chrome()).toEqual([1, 1, 1, 4]);
  });

  test('the outside handles are placed where Rust put them', async () => {
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [smallArea()] });
    await hover(1);

    const placed = [...container.querySelectorAll('.outside-handle')].map(
      (node) => asWritten((node as HTMLElement).style.transform),
    );
    expect(placed).toEqual([
      'translate3d(301px, 282px, 0)',
      'translate3d(301px, 320px, 0)',
      'translate3d(282px, 301px, 0)',
      'translate3d(320px, 301px, 0)',
    ]);
  });

  test('the whole outside surface leaves together when the hover does', async () => {
    // One surface as far as the user is concerned. A hover-out that removed the
    // bar and left four handles floating beside an area would read as chrome
    // failing to draw, which is why `showBar` is deliberately the same condition
    // as `showClose` rather than a second rule.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [smallArea()] });
    await hover(1);
    expect(container.querySelectorAll('.grab-bar')).toHaveLength(1);
    expect(container.querySelectorAll('.outside-handle')).toHaveLength(4);

    await hover(null);
    expect(container.querySelectorAll('.grab-bar')).toHaveLength(0);
    expect(container.querySelectorAll('.outside-handle')).toHaveLength(0);
    expect(container.querySelectorAll('.close')).toHaveLength(0);
  });

  test('a pass-through area the cursor is merely inside still gets its bar', async () => {
    // `chromeOnly` withholds the grab HIGHLIGHT, because a press on a
    // pass-through body goes to the app underneath. It must not withhold the
    // bar: the bar is the one surface on such an area that a press DOES act on,
    // so hiding it there would hide the feature exactly where it is needed.
    const { container } = await mount();
    await emit('overlay://state', state({ state: 'living' }));
    await emit('overlay://areas', { areas: [area({ kind: 'filter' })] });
    await hover(1, true);

    expect(container.querySelectorAll('.grab-bar')).toHaveLength(1);
    expect(container.querySelectorAll('.area.hovered')).toHaveLength(0);
  });
});

/**
 * Roadmap 1.18's frontend half. Rust decides whether the coach shows and at
 * which step; the page's job is to draw it when told and to report where it
 * drew it, because Rust hit-tests the buttons against that report. A coach that
 * rendered and never reported would look right and ignore every click, so the
 * report is asserted as well as the panel.
 */
describe('the first-run coach draws what Rust sends and reports where it drew it', () => {
  function coach(overrides: Record<string, unknown> = {}) {
    return {
      step: 1,
      living: false,
      monitor: PRIMARY,
      generation: 7,
      ...overrides,
    };
  }

  async function reports() {
    const { invoke } = await import('@tauri-apps/api/core');
    return vi
      .mocked(invoke)
      .mock.calls.filter(([command]) => command === 'overlay_report_coach')
      .map(([, args]) => args as Record<string, unknown>);
  }

  test('no coach payload, no coach', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    expect(container.querySelectorAll('.coach')).toHaveLength(0);
  });

  test('a coach is drawn at the step Rust names, and reported under its generation', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    vi.mocked(invoke).mockClear();
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://coach', {
      coach: coach({ step: 2, generation: 11 }),
    });

    expect(container.querySelector('.coach .count')?.textContent).toBe(
      'Step 2 of 4',
    );
    const sent = await reports();
    expect(sent.at(-1)?.generation).toBe(11);
    // Steps before the last carry Skip, so the report carries its rectangle.
    expect(sent.at(-1)?.skip).not.toBeNull();
  });

  test('the last step has no Skip, and says so in its report', async () => {
    const { invoke } = await import('@tauri-apps/api/core');
    vi.mocked(invoke).mockClear();
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://coach', {
      coach: coach({ step: 4, generation: 12 }),
    });

    expect(container.querySelectorAll('.coach .skip')).toHaveLength(0);
    expect(container.querySelector('.coach .finish')?.textContent).toBe(
      'Start using UP-TAKE',
    );
    expect((await reports()).at(-1)?.skip).toBeNull();
  });

  test('step three closes differently in Living, which is where its lesson happens', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://coach', { coach: coach({ step: 3 }) });
    const placing = container.querySelector('.coach .footer-note')?.textContent;

    await emit('overlay://coach', {
      coach: coach({ step: 3, living: true, generation: 8 }),
    });
    const living = container.querySelector('.coach .footer-note')?.textContent;

    expect(living).not.toBe(placing);
    expect(living).toContain('Living');
  });

  test('a null payload takes the coach away', async () => {
    const { container } = await mount();
    await emit('overlay://state', state());
    await emit('overlay://coach', { coach: coach() });
    expect(container.querySelectorAll('.coach')).toHaveLength(1);

    await emit('overlay://coach', { coach: null });
    expect(container.querySelectorAll('.coach')).toHaveLength(0);
  });
});

/**
 * ADR-0019 decision 6 as narrowed by `I-426`: while a freeze captures, the page
 * hides its drawing on the covered monitors, and ONLY THEN confirms.
 *
 * These exist because the independent review of `up-take` `#110` showed the
 * page side could be broken with the whole suite green: confirming without
 * applying the mask, renaming the event, and disabling each of the three
 * guards all passed. Every test below asserts the mask as it stood **at the
 * moment the page confirmed**, because that is the moment Rust starts the
 * capture, and a mask applied afterwards is a still with the areas in it.
 */
describe('a freeze hides the covered monitors before the page confirms', () => {
  const confirmed: { token: unknown; style: string | null }[] = [];

  /**
   * Mounts, and records every `overlay_freeze_hidden` with the root's style at
   * that instant. Everything else keeps the harness's default reply.
   */
  async function mountRecording() {
    confirmed.length = 0;
    const rendered = await mount();
    const main = rendered.container.querySelector('main');
    vi.mocked(invoke).mockImplementation((command: string, args?: unknown) => {
      if (command === 'overlay_freeze_hidden') {
        confirmed.push({
          token: (args as { token: unknown }).token,
          style: asWritten(main?.getAttribute('style')),
        });
      }
      return Promise.resolve(invokeReplies.get(command));
    });
    return { ...rendered, main };
  }

  beforeEach(() => {
    // jsdom has no painting, so a frame is a macrotask here. What is under test
    // is the ORDER (mask, then confirm), not the timing.
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
      setTimeout(() => callback(0), 0),
    );
    return () => {
      vi.unstubAllGlobals();
      vi.mocked(invoke).mockImplementation((command: string) =>
        Promise.resolve(invokeReplies.get(command)),
      );
    };
  });

  test('the covered monitor is masked when the page confirms, and the others are not', async () => {
    await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 7, rects: [SECOND] });
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    expect(confirmed[0].token).toBe(7);
    const style = confirmed[0].style ?? '';
    expect(style).toContain('clip-path');
    expect(style).toContain('M2560 0h1920v1080h-1920Z');
    expect(style).not.toContain('M0 0h2560');
    expect(style).not.toContain('M-1080 0');
  });

  test('every monitor is masked when the freeze covers every monitor', async () => {
    await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', {
      token: 8,
      rects: [PRIMARY, SECOND, THIRD],
    });
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    const style = confirmed[0].style ?? '';
    expect(style).toContain('M0 0h2560v1440h-2560Z');
    expect(style).toContain('M2560 0h1920v1080h-1920Z');
    expect(style).toContain('M-1080 0h1080v1920h-1080Z');
  });

  test('a monitor the page cannot place gets no confirmation, so Rust refuses the freeze', async () => {
    await mountRecording();
    Object.defineProperty(window, 'devicePixelRatio', {
      value: 0,
      configurable: true,
    });
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 9, rects: [SECOND] });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(confirmed).toHaveLength(0);
  });

  test('a hide superseded while painting is not confirmed; the later one is', async () => {
    await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 10, rects: [SECOND] });
    await emit('overlay://freeze-hide', { token: 11, rects: [PRIMARY] });
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(confirmed.map((entry) => entry.token)).toEqual([11]);
  });

  test('a late reveal for an earlier freeze does not show what the current one hid', async () => {
    const { main } = await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 12, rects: [SECOND] });
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    await emit('overlay://freeze-reveal', { token: 11 });
    expect(main?.getAttribute('style')).toContain('clip-path');
    await emit('overlay://freeze-reveal', { token: 12 });
    expect(main?.getAttribute('style')).not.toContain('clip-path');
  });

  /**
   * One animation-frame callback runs BEFORE its frame is painted, so a page
   * that confirmed after one could confirm a mask that is not on screen yet.
   * The final review of `#110` cut the wait to one and the suite stayed green,
   * because the stub above fires callbacks on a timer. Here the frames are
   * stepped by hand: no confirmation after the first, one after the second.
   */
  test('the page confirms only after the second animation frame', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      frames.push(callback);
      return frames.length;
    });
    const settle = async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
      await tick();
    };
    await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 13, rects: [SECOND] });
    await settle();
    expect(confirmed).toHaveLength(0);
    expect(frames).toHaveLength(1);
    frames.shift()?.(0);
    await settle();
    expect(confirmed, 'one frame is not enough').toHaveLength(0);
    expect(frames).toHaveLength(1);
    frames.shift()?.(0);
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    expect(confirmed[0].style ?? '').toContain('M2560 0h1920v1080h-1920Z');
  });

  /**
   * The final review of `#110` (Astra, F1): the mask was converted to CSS px
   * once, at the hide, while the drawing follows every state event. A scale
   * change between the two frames moved SECOND's drawing to `1280 0 960 540`
   * and left the hole at `2560 0 1920 1080`, and the page confirmed anyway.
   * Now the mask follows the geometry, and a move restarts the two-frame wait.
   */
  test('a scale change while waiting moves the mask and restarts the wait', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      frames.push(callback);
      return frames.length;
    });
    const settle = async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
      await tick();
    };
    const { main } = await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 14, rects: [SECOND] });
    await settle();
    frames.shift()?.(0);
    await settle();
    Object.defineProperty(window, 'devicePixelRatio', {
      value: 2,
      configurable: true,
    });
    await emit('overlay://state', state());
    expect(asWritten(main?.getAttribute('style'))).toContain(
      'M1280 0h960v540h-960Z',
    );
    frames.shift()?.(0);
    await settle();
    expect(confirmed, 'the moved mask has not had its two frames').toHaveLength(
      0,
    );
    frames.shift()?.(0);
    await settle();
    expect(confirmed).toHaveLength(0);
    frames.shift()?.(0);
    await vi.waitFor(() => expect(confirmed).toHaveLength(1));
    const style = confirmed[0].style ?? '';
    expect(style).toContain('M1280 0h960v540h-960Z');
    expect(style).not.toContain('M2560 0h1920v1080h-1920Z');
  });

  test('geometry that never holds still gets no confirmation', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
      frames.push(callback);
      return frames.length;
    });
    const settle = async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
      await tick();
    };
    await mountRecording();
    await emit('overlay://state', state());
    await emit('overlay://freeze-hide', { token: 15, rects: [SECOND] });
    for (let wait = 0; wait < 4; wait += 1) {
      await settle();
      frames.shift()?.(0);
      await settle();
      await emit('overlay://state', state({ origin: [wait + 1, 0] }));
      frames.shift()?.(0);
    }
    await settle();
    expect(frames).toHaveLength(0);
    expect(confirmed).toHaveLength(0);
  });

  /**
   * The names this file emits are only worth something if they are the ones
   * Rust sends: a renamed event leaves every test above throwing *nothing
   * listened*, but a rename on BOTH sides of the page would not. So the names
   * are read out of `overlay.rs` rather than trusted.
   */
  test('the event and command names are the ones Rust uses', () => {
    expect(overlayRs).toContain(
      'const FREEZE_HIDE_EVENT: &str = "overlay://freeze-hide";',
    );
    expect(overlayRs).toContain(
      'const FREEZE_REVEAL_EVENT: &str = "overlay://freeze-reveal";',
    );
    expect(overlayRs).toContain(
      'pub async fn overlay_freeze_hidden(token: u64)',
    );
  });
});

import { describe, expect, it } from 'vitest';
import rust from '../../src-tauri/src/notice.rs?raw';
import {
  type Card,
  cardText,
  dismiss,
  EXIT_FADE_END,
  exitFrame,
  expire,
  hold,
  holdFor,
  isNotice,
  LINGER_MS,
  lookOf,
  MAX_CARDS,
  type NoticePayload,
  nextExpiry,
  RELEASE_FLOOR_MS,
  receive,
  receiveAll,
  release,
  SAMPLE_KIND,
  stackLook,
  takeAll,
} from './notice';

const card = (kind: string): NoticePayload => ({
  kind,
  name: null,
  area_type: 'Watch area',
  event: 'changed',
  tone: 'watch',
  theme: 'system',
  size_percent: 100,
  linger_ms: LINGER_MS,
  withdraws: false,
});
const kinds = (stack: readonly Card[]) => stack.map((c) => c.kind);

describe('the notification stack (ADR-0054, the founder 2026-11-03)', () => {
  it('lingers six seconds, as decided', () => {
    expect(LINGER_MS).toBe(6000);
  });

  it('puts a new kind on top and pushes the others down', () => {
    let stack: Card[] = [];
    stack = receive(stack, card('a'), 0, 1);
    stack = receive(stack, card('b'), 100, 2);
    stack = receive(stack, card('c'), 200, 3);
    expect(kinds(stack)).toEqual(['c', 'b', 'a']);
  });

  it('counts a repeat on its own card, where it is, and restarts its lifetime', () => {
    let stack: Card[] = [];
    stack = receive(stack, card('a'), 0, 1);
    stack = receive(stack, card('b'), 100, 2);
    stack = receive(stack, card('a'), 3000, 3);
    stack = receive(stack, card('a'), 4000, 4);
    expect(kinds(stack)).toEqual(['b', 'a']);
    const a = stack[1];
    expect(a?.count).toBe(3);
    expect(a?.id).toBe(1);
    expect(a?.expiresAt).toBe(4000 + LINGER_MS);
    // b was never repeated: one, and its own lifetime.
    expect(stack[0]?.count).toBe(1);
    expect(stack[0]?.expiresAt).toBe(100 + LINGER_MS);
  });

  it('lets each card go after its own lifetime, and the ones below move up', () => {
    let stack: Card[] = [];
    stack = receive(stack, card('a'), 0, 1);
    stack = receive(stack, card('b'), 1000, 2);
    stack = receive(stack, card('a'), 2000, 3); // a retriggered, below b
    expect(kinds(stack)).toEqual(['b', 'a']);
    // b's time is up first; a, below it, is now the top one.
    stack = expire(stack, 1000 + LINGER_MS);
    expect(kinds(stack)).toEqual(['a']);
    stack = expire(stack, 2000 + LINGER_MS);
    expect(stack).toEqual([]);
  });

  it('keeps what is not yet due, and returns the same array when nothing goes', () => {
    const stack = receive([], card('a'), 0, 1);
    expect(expire(stack, LINGER_MS - 1)).toBe(stack);
  });

  it('shows at most five, dropping the bottom one', () => {
    let stack: Card[] = [];
    for (let i = 0; i < MAX_CARDS + 2; i += 1) {
      stack = receive(stack, card(`k${i}`), i, i);
    }
    expect(stack).toHaveLength(MAX_CARDS);
    expect(stack[0]?.kind).toBe(`k${MAX_CARDS + 1}`);
    expect(kinds(stack)).not.toContain('k0');
  });

  it('holds every card while the pointer is over the stack, then gives the time back', () => {
    let stack: Card[] = [];
    stack = receive(stack, card('a'), 0, 1);
    stack = receive(stack, card('b'), 2000, 2);
    stack = hold(stack, 5000); // a had 1000 left, b 3000
    expect(expire(stack, 60_000)).toHaveLength(2);
    expect(nextExpiry(stack)).toBeNull();
    stack = release(stack, 60_000);
    expect(stack.find((c) => c.kind === 'a')?.expiresAt).toBe(
      60_000 + Math.max(1000, RELEASE_FLOOR_MS),
    );
    expect(stack.find((c) => c.kind === 'b')?.expiresAt).toBe(60_000 + 3000);
    expect(stack.find((c) => c.kind === 'b')?.lifetime).toBe(3000);
    expect(nextExpiry(stack)).toBe(60_000 + RELEASE_FLOOR_MS);
  });

  it('holds a repeat at a full lifetime when it arrives during a hold', () => {
    let stack = hold(receive([], card('a'), 0, 1), 5000);
    stack = receive(stack, card('a'), 5500, 2, true);
    expect(stack[0]?.count).toBe(2);
    expect(stack[0]?.remaining).toBe(LINGER_MS);
  });

  it('closes a clicked card at once', () => {
    let stack: Card[] = [];
    stack = receive(stack, card('a'), 0, 1);
    stack = receive(stack, card('b'), 0, 2);
    expect(kinds(dismiss(stack, 1))).toEqual(['b']);
  });

  it('draws only a well-formed card', () => {
    expect(isNotice(card('a'))).toBe(true);
    expect(isNotice({ ...card('a'), name: 'Download watcher' })).toBe(true);
    expect(isNotice({ ...card('a'), name: 3 })).toBe(false);
    expect(isNotice({ kind: 'a', title: 'x', body: 'x' })).toBe(false);
    expect(isNotice(null)).toBe(false);
  });

  it("reads as the founder's format, with or without a name", () => {
    expect(
      cardText({
        name: 'Download Watcher',
        areaType: 'Watch area',
        event: 'changed',
      }),
    ).toBe('Download Watcher // Watch area · changed');
    expect(
      cardText({ name: null, areaType: 'Watch area', event: 'changed' }),
    ).toBe('Watch area · changed');
  });

  it('draws a card in its type colour, and an unknown one in the default', () => {
    expect(receive([], card('a'), 0, 1)[0]?.tone).toBe('watch');
    expect(receive([], { ...card('a'), tone: 'nope' }, 0, 1)[0]?.tone).toBe(
      'accent',
    );
  });

  it('takes the latest name on a repeat (renamed while its card shows)', () => {
    let stack = receive([], card('a'), 0, 1);
    stack = receive(stack, { ...card('a'), name: 'Renamed' }, 10, 2);
    expect(stack[0]?.name).toBe('Renamed');
    expect(stack[0]?.count).toBe(2);
  });
});

// Roadmap 1.72: each card stays as long as the setting said when it arrived,
// and the page draws the stack in the newest card's theme and size.
describe('the card settings (roadmap 1.72)', () => {
  it('keeps each card for its own lifetime', () => {
    const long = { ...card('a'), linger_ms: 20_000 };
    const [first] = receive([], long, 1_000, 1);
    expect(first?.expiresAt).toBe(21_000);
    expect(first?.linger).toBe(20_000);
    expect(expire(receive([], long, 1_000, 1), 15_000)).toHaveLength(1);
    expect(expire(receive([], long, 1_000, 1), 21_001)).toHaveLength(0);
  });
  it('reads the look, and anything unknown as the default', () => {
    expect(lookOf({ ...card('a'), theme: 'light', size_percent: 150 })).toEqual(
      { theme: 'light', size: 150 },
    );
    expect(
      lookOf({ ...card('a'), theme: 'pink', size_percent: Number.NaN }),
    ).toEqual({ theme: 'system', size: 100 });
    // Kept inside the slider's range.
    expect(lookOf({ ...card('a'), size_percent: 5 }).size).toBe(75);
    expect(lookOf({ ...card('a'), size_percent: 900 }).size).toBe(200);
  });
  it('draws no card whose lifetime is missing or not positive', () => {
    expect(isNotice({ ...card('a'), linger_ms: 0 })).toBe(false);
    expect(isNotice({ ...card('a'), linger_ms: undefined })).toBe(false);
    expect(isNotice({ ...card('a'), theme: undefined })).toBe(false);
  });
});

// Roadmap 1.81: an area's notifications switched off take its cards away.
describe('an area that withdraws its cards', () => {
  it('leaves the other areas their cards, held or not', () => {
    let stack = receive([], card('7:changed'), 0, 1);
    stack = receive(stack, card('17:changed'), 0, 2);
    stack = receive(stack, card('7:snapshot-taken'), 0, 3);
    const off = { ...card('7:'), withdraws: true };
    expect(kinds(receive(stack, off, 1, 4))).toEqual(['17:changed']);
    expect(kinds(receive(hold(stack, 1), off, 1, 4, true))).toEqual([
      '17:changed',
    ]);
  });
  it('never draws a card that was on its way when it was withdrawn', async () => {
    // Five other cards are up; area 7's is on its way when it is withdrawn.
    let stack: Card[] = [];
    for (const [id, kind] of ['1:a', '2:a', '3:a', '4:a', '5:a'].entries())
      stack = receive(stack, card(kind), 0, id);
    const off = { ...card('7:'), withdraws: true };
    // The withdrawal is queued while the first answer is on its way, and
    // another area goes on raising cards: asked twice and no more.
    const answers = [[card('7:changed')], [off], [card('5:a')], [card('5:a')]];
    const cards = await takeAll(async () => answers.shift());
    expect(cards).toHaveLength(2);
    expect(answers).toHaveLength(2);
    const after = receiveAll(stack, cards, 1, 9, false).stack;
    expect(kinds(after)).toEqual(kinds(stack));
    // One queued after the withdrawal, switched back on, is drawn.
    const again = receiveAll([], [off, card('7:changed')], 1, 9, false).stack;
    expect(kinds(again)).toEqual(['7:changed']);
  });
  it('says which read is the second, so Rust can tell a skipped card', async () => {
    const seen: boolean[] = [];
    const answers = [[card('7:changed')], [{ ...card('7:'), withdraws: true }]];
    await takeAll(async (second) => {
      seen.push(second);
      return answers.shift();
    });
    expect(seen).toEqual([false, true]);
    // Nothing queued: one read, never marked second.
    const lone: boolean[] = [];
    await takeAll(async (second) => {
      lone.push(second);
      return [];
    });
    expect(lone).toEqual([false]);
  });
  it('ends a hold on its last card before the next one arrives', () => {
    const stack = hold(receive([], card('7:changed'), 0, 1), 0);
    const off = { ...card('7:'), withdraws: true };
    const after = receiveAll(stack, [off, card('8:changed')], 1, 2, true);
    expect(kinds(after.stack)).toEqual(['8:changed']);
    expect(after.stack[0]?.remaining).toBeNull();
    expect(after.held).toBe(false);
    // With a card left under the pointer, the hold stays.
    const both = hold(receive(stack, card('9:changed'), 0, 2), 0);
    const still = receiveAll(both, [off, card('8:changed')], 1, 3, true);
    expect(still.held).toBe(true);
    expect(still.stack[0]?.remaining).not.toBeNull();
  });
});

// Review of #198, round 3: the stack is drawn in the look of the card
// triggered last that is still on it, so a card that goes takes its look
// with it.
describe('the stack look (roadmap 1.72)', () => {
  it('follows the card triggered last, and falls back when it goes', () => {
    const dark = { ...card('a'), theme: 'dark', size_percent: 120 };
    const light = { ...card('b'), theme: 'light', size_percent: 85 };
    let stack = receive([], dark, 0, 1);
    stack = receive(stack, light, 1_000, 2);
    expect(stackLook(stack)).toEqual({ theme: 'light', size: 85 });
    stack = dismiss(stack, 2);
    expect(stackLook(stack)).toEqual({ theme: 'dark', size: 120 });
    // A repeat of the older card makes its look the stack's again.
    stack = receive(receive(stack, light, 2_000, 3), dark, 3_000, 4);
    expect(stackLook(stack)).toEqual({ theme: 'dark', size: 120 });
    expect(stackLook([])).toEqual({ theme: 'system', size: 100 });
  });
  it('orders triggers by arrival, even in the same millisecond', () => {
    const dark = { ...card('a'), theme: 'dark' };
    const light = { ...card('b'), theme: 'light' };
    const stack = receive(receive([], dark, 5_000, 1), light, 5_000, 2);
    expect(stackLook(stack).theme).toBe('light');
    const again = receive(stack, dark, 5_000, 3);
    expect(stackLook(again).theme).toBe('dark');
  });
});

// The sample card the settings window shows while a card setting changes.
describe('the sample card', () => {
  const sample = (over: Partial<NoticePayload> = {}): NoticePayload => ({
    ...card(SAMPLE_KIND),
    name: 'Sample card',
    area_type: 'This is how your cards will look.',
    event: '',
    tone: 'accent',
    ...over,
  });
  it('is replaced in place by the next one, never counted up', () => {
    const real = receive([], card('1:changed'), 0, 1);
    const first = receive(real, sample(), 10, 2);
    expect(kinds(first)).toEqual([SAMPLE_KIND, '1:changed']);
    const second = receive(
      first,
      sample({ theme: 'dark', size_percent: 120, linger_ms: 15_000 }),
      20,
      3,
    );
    expect(kinds(second)).toEqual([SAMPLE_KIND, '1:changed']);
    expect(second[0]?.count).toBe(1);
    expect(second[0]?.look).toEqual({ theme: 'dark', size: 120 });
    expect(second[0]?.expiresAt).toBe(15_020);
  });
  it('can be sent away at once by a sample of one millisecond', () => {
    const shown = receive([], sample(), 0, 1);
    const gone = receive(shown, sample({ linger_ms: 1 }), 100, 2);
    expect(expire(gone, 102)).toHaveLength(0);
  });
  it('reads without a separator when it has no event', () => {
    expect(
      cardText({
        name: 'Sample card',
        areaType: 'This is how your cards will look.',
        event: '',
      }),
    ).toBe('Sample card // This is how your cards will look.');
  });
});

describe('exitFrame', () => {
  const drift = { x: 8, y: 0 };
  it('never crops a card that is still visible', () => {
    for (let i = 0; i <= 400; i += 1) {
      const f = exitFrame(i / 400, 46, 8, drift);
      if (f.opacity > 0) {
        expect(f.clip).toBe(false);
        expect(f.height).toBe(46);
        expect(f.gap).toBe(8);
      }
    }
  });
  it('fades whole, then folds its slot shut', () => {
    const start = exitFrame(0, 46, 8, drift);
    expect(start).toMatchObject({ opacity: 1, height: 46, scale: 1 });
    const mid = exitFrame(EXIT_FADE_END, 46, 8, drift);
    expect(mid.opacity).toBe(0);
    expect(mid.height).toBe(46);
    const end = exitFrame(1, 46, 8, drift);
    expect(end).toMatchObject({ opacity: 0, height: 0, gap: 0 });
  });
  it('fades steadily, not in its first frames', () => {
    expect(exitFrame(0.1, 46, 8, drift).opacity).toBeGreaterThan(0.8);
  });
});

describe('holdFor', () => {
  it('does not outlive the cards the pointer was over', () => {
    expect(holdFor([], true)).toBe(false);
    const stack = receive([], card('a'), 0, 1, false);
    expect(holdFor(stack, true)).toBe(true);
    expect(holdFor(stack, false)).toBe(false);
  });
  it('a card after a dismissed one is not held by the old hold', () => {
    let stack = receive([], card('a'), 0, 1, false);
    stack = hold(stack, 100);
    stack = dismiss(stack, 1);
    // The page never saw a pointer leave; the next card must still expire.
    const next = receive(stack, card('a'), 200, 2, holdFor(stack, true));
    expect(next[0]?.remaining).toBeNull();
  });
});

describe('the sample card kind', () => {
  it('is the kind Rust makes from its own two constants', () => {
    const area = /const SAMPLE_AREA: u64 = (\d+);/.exec(rust)?.[1];
    const moment = /const SAMPLE_MOMENT: &str = "([^"]*)";/.exec(rust)?.[1];
    expect(area).toBeDefined();
    expect(moment).toBeDefined();
    expect(SAMPLE_KIND).toBe(`${area}:${moment}`);
  });
});

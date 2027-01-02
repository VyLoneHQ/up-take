/**
 * UP-TAKE's own notification cards (ADR-0054), the page side of
 * `src-tauri/src/notice.rs`.
 *
 * Rust shows one never-focused window per monitor at the anchor the settings
 * name (top centre by default; roadmap 1.72) and queues
 * cards for it; the page takes them (`notice_take`) when told there are some,
 * keeps them as a stack by the rules below, and sizes its window to the stack
 * (`notice_resize`).
 *
 * # The stack (the founder's design, 2026-11-03)
 *
 * - A card of a kind already on show (the same area and moment) counts up on
 *   that card and restarts its lifetime. It stays where it is.
 * - A card of a new kind goes on top and pushes the others down.
 * - Each card lives its own lifetime from its last trigger (the setting's,
 *   sent as {@link NoticePayload.linger_ms}; {@link LINGER_MS} by default), then goes; the
 *   cards below move up into its place.
 * - While the pointer is over the stack nothing goes; each card gets back the
 *   time it had left when the pointer leaves.
 * - A click closes a card at once.
 * - At most {@link MAX_CARDS} are shown; past that the oldest-placed, at the
 *   bottom, goes.
 *
 * These are pure functions over an array, so the rules are tested without a
 * window or a clock (`notice.test.ts`).
 */

import { isTone, type Tone } from './tones';

/**
 * One card, as Rust's `NoticePayload` sends it. Written as
 * `<name> // <area type> · <event>`, or `<area type> · <event>` for an area
 * with no name: the founder's format of 2026-11-03, the default for every
 * card an area raises ({@link cardLine}).
 */
export interface NoticePayload {
  /** The area and the moment: two cards of one kind are "the same". */
  kind: string;
  /** The name the user gave the area, or `null`. */
  name: string | null;
  /** The area's type, as the card says it ("Watch area"). */
  area_type: string;
  /** What happened, as the card says it ("changed"). Never what was read. */
  event: string;
  /** The type's colour in the legend (#lib/tones). */
  tone: string;
  /** The cards' theme by the setting (roadmap 1.72): `system`, `light`,
   * `dark`. */
  theme: string;
  /** The cards' size by the setting, in percent of the normal card. */
  size_percent: number;
  /** How long the card stays after its last event, in ms, by the setting. */
  linger_ms: number;
  /** Not a card: every card whose kind starts with `kind` goes, its area's
   * notifications having been switched off (roadmap 1.81). */
  withdraws: boolean;
}

/** A card's line, in its three parts, for the page to set in type. */
export interface CardLine {
  /** The area's name, or `null` when it has none (then no `//` either). */
  name: string | null;
  /** `<area type> · <event>`. */
  what: string;
}

/** The founder's format: `<name> // <area type> · <event>`. */
export function cardLine(card: {
  name: string | null;
  areaType: string;
  event: string;
}): CardLine {
  // The sample card has no event, so it has no separator either.
  return {
    name: card.name,
    what: card.event ? `${card.areaType} · ${card.event}` : card.areaType,
  };
}

/** The same line as plain text, as it reads. */
export function cardText(card: {
  name: string | null;
  areaType: string;
  event: string;
}): string {
  const line = cardLine(card);
  return line.name ? `${line.name} // ${line.what}` : line.what;
}

/** A card on the stack. */
export interface Card {
  /** Unique on this page, for keyed rendering and animation. */
  id: number;
  kind: string;
  name: string | null;
  areaType: string;
  event: string;
  /** The legend colour it is drawn in. */
  tone: Tone;
  /** How many times this kind fired while its card was shown. */
  count: number;
  /** When it goes, in the clock {@link receive} was given. */
  expiresAt: number;
  /**
   * How long this run of its life is, from its last trigger or release to
   * {@link Card.expiresAt}. Fixed for the run, so the page's lifetime bar does
   * not jump when the stack is held.
   */
  lifetime: number;
  /** While the stack is held, the time it had left; otherwise `null`. */
  remaining: number | null;
  /** Its full lifetime by the setting it arrived under (roadmap 1.72), in
   * ms: what the lifetime bar is drawn against. */
  linger: number;
  /** The look it arrived with (roadmap 1.72). */
  look: Look;
  /** The arrival number of its last trigger: the `id` {@link receive} was
   * given for that payload, which the page counts up for every payload it
   * takes, so two triggers in the same millisecond still have an order
   * (review of #198, round 4). The stack is drawn in the look of the card
   * triggered last ({@link stackLook}). */
  triggeredAt: number;
}

/** How long a card stays after its last trigger by default (ADR-0054
 * decision 5); the setting (roadmap 1.72) sends each card's own. */
export const LINGER_MS = 6000;

/** The card size, in percent, the settings' slider runs between (Rust's
 * `NOTICE_SIZE_PERCENT`) and the normal card's. */
export const SIZE_MIN = 75;
export const SIZE_MAX = 200;
export const SIZE_NORMAL = 100;

/** A size kept inside the slider's range; anything that is not a number is
 * the normal card. */
export function clampSize(percent: unknown): number {
  if (typeof percent !== 'number' || !Number.isFinite(percent))
    return SIZE_NORMAL;
  return Math.min(SIZE_MAX, Math.max(SIZE_MIN, Math.round(percent)));
}

/** The look the newest card asks for (roadmap 1.72): the whole stack is drawn
 * in it, since one window holds the stack. */
export interface Look {
  theme: 'system' | 'light' | 'dark';
  /** The cards' size in percent of the normal card ({@link clampSize}). */
  size: number;
}

/** The look the stack is drawn in: the look of the card triggered last that
 * is still on it, so a card that goes takes its look with it (review of #198,
 * round 3); the default for an empty stack. */
export function stackLook(stack: readonly Card[]): Look {
  let latest: Card | undefined;
  for (const card of stack) {
    if (!latest || card.triggeredAt > latest.triggeredAt) latest = card;
  }
  return latest ? latest.look : { theme: 'system', size: SIZE_NORMAL };
}

/** The look a card's payload names, with anything unknown read as the
 * default. */
export function lookOf(payload: NoticePayload): Look {
  const theme =
    payload.theme === 'light' || payload.theme === 'dark'
      ? payload.theme
      : 'system';
  return { theme, size: clampSize(payload.size_percent) };
}

/** The kind of the sample card the settings window shows while a card
 * setting changes (`SAMPLE_AREA` and `SAMPLE_MOMENT` in `notice.rs`): no real
 * area has id 0. A sample replaces the one on show, in place, rather than
 * counting up. */
export const SAMPLE_KIND = '0:sample';

/** How many cards show at once. */
export const MAX_CARDS = 5;

/** The event that tells the page it has cards to take. */
export const NOTICE_EVENT = 'notice://ready';

/**
 * Whether a value from Rust is a card. A malformed one is dropped rather than
 * drawn, so a payload drift shows as no card instead of a broken one.
 */
export function isNotice(value: unknown): value is NoticePayload {
  if (typeof value !== 'object' || value === null) return false;
  const card = value as Record<string, unknown>;
  return (
    typeof card.kind === 'string' &&
    (card.name === null || typeof card.name === 'string') &&
    typeof card.area_type === 'string' &&
    typeof card.event === 'string' &&
    typeof card.tone === 'string' &&
    typeof card.theme === 'string' &&
    typeof card.size_percent === 'number' &&
    typeof card.linger_ms === 'number' &&
    typeof card.withdraws === 'boolean' &&
    Number.isFinite(card.linger_ms) &&
    card.linger_ms > 0
  );
}

/**
 * The stack after `payload` arrives at `now`. `id` is the new card's id, used
 * only if it is of a new kind. `held` says whether the pointer is over the
 * stack, in which case a retriggered card is held at a full lifetime.
 */
export function receive(
  stack: readonly Card[],
  payload: NoticePayload,
  now: number,
  id: number,
  held = false,
): Card[] {
  if (payload.withdraws)
    return stack.filter((card) => !card.kind.startsWith(payload.kind));
  const existing = stack.findIndex((card) => card.kind === payload.kind);
  if (existing !== -1) {
    return stack.map((card, index) =>
      index === existing
        ? {
            ...card,
            ...fields(payload),
            // The sample card is replaced in place, never counted up.
            count: payload.kind === SAMPLE_KIND ? card.count : card.count + 1,
            expiresAt: now + payload.linger_ms,
            lifetime: payload.linger_ms,
            remaining: held ? payload.linger_ms : null,
            linger: payload.linger_ms,
            look: lookOf(payload),
            triggeredAt: id,
          }
        : card,
    );
  }
  const card: Card = {
    id,
    kind: payload.kind,
    ...fields(payload),
    count: 1,
    expiresAt: now + payload.linger_ms,
    lifetime: payload.linger_ms,
    remaining: held ? payload.linger_ms : null,
    linger: payload.linger_ms,
    look: lookOf(payload),
    triggeredAt: id,
  };
  return [card, ...stack].slice(0, MAX_CARDS);
}

/**
 * The stack after everything Rust had queued arrives at `now`, in order, and
 * whether the pointer still holds it. A hold ends the moment the stack is
 * empty, before the next card of the same batch arrives: a withdrawal can
 * take the last card from under the pointer, and the card after it would
 * otherwise be held with no pointer leave to let it go (review of #224,
 * round 3). A card withdrawn later in the same batch is never drawn, nor
 * does it push another area's off the stack (round 5). The cards' ids count up from `firstId`.
 */
export function receiveAll(
  stack: readonly Card[],
  cards: readonly unknown[],
  now: number,
  firstId: number,
  held: boolean,
): { stack: Card[]; held: boolean } {
  let next = [...stack];
  let holds = holdFor(next, held);
  cards.forEach((card, index) => {
    if (!isNotice(card)) return;
    if (!card.withdraws && withdrawnAfter(cards, index, card.kind)) return;
    next = receive(next, card, now, firstId + index, holds);
    holds = holdFor(next, holds);
  });
  return { stack: next, held: holds };
}

/** Whether a withdrawal after `index` in `cards` takes cards of `kind`. */
function withdrawnAfter(
  cards: readonly unknown[],
  index: number,
  kind: string,
): boolean {
  return cards
    .slice(index + 1)
    .some(
      (later) =>
        isNotice(later) && later.withdraws && kind.startsWith(later.kind),
    );
}

/**
 * Everything queued, asked for twice: a withdrawal queued while the first
 * answer was on its way is met together with the cards it takes, not after
 * they are drawn (review of #224, round 5). Asked whatever the page has been
 * told by then, since word of the withdrawal can arrive after the answer; and
 * only once more, so areas that keep raising cards cannot hold it up (round
 * 6). Nothing queued, nothing asked again.
 *
 * An area switched off after the second answer was read has its card drawn
 * and then faded, taking a place in the stack meanwhile, as one drawn just
 * before the switch does: its withdrawal comes with the next batch (round 7).
 */
export async function takeAll(
  take: (second: boolean) => Promise<unknown>,
): Promise<unknown[]> {
  const first = await take(false);
  if (!Array.isArray(first) || first.length === 0) return [];
  // Told it is the second read, so Rust knows a card of the first that this
  // one withdraws is one the page skips (review of #224, round 18).
  const second = await take(true);
  return Array.isArray(second) ? [...first, ...second] : first;
}

/** What a card shows, from what arrived; the latest name wins on a repeat. */
function fields(
  payload: NoticePayload,
): Pick<Card, 'name' | 'areaType' | 'event' | 'tone'> {
  return {
    name: payload.name,
    areaType: payload.area_type,
    event: payload.event,
    tone: isTone(payload.tone) ? payload.tone : 'accent',
  };
}

/** The stack with every card whose time is up at `now` gone. Held cards stay. */
export function expire(stack: readonly Card[], now: number): Card[] {
  const kept = stack.filter(
    (card) => card.remaining !== null || card.expiresAt > now,
  );
  return kept.length === stack.length ? (stack as Card[]) : kept;
}

/** The stack held (pointer over it): each card keeps the time it had left. */
export function hold(stack: readonly Card[], now: number): Card[] {
  return stack.map((card) =>
    card.remaining === null
      ? { ...card, remaining: Math.max(0, card.expiresAt - now) }
      : card,
  );
}

/**
 * The stack released at `now` (pointer gone): each card gets back the time it
 * had left, with a short floor so a card is not gone the instant the pointer
 * leaves it.
 */
export function release(stack: readonly Card[], now: number): Card[] {
  return stack.map((card) =>
    card.remaining === null
      ? card
      : {
          ...card,
          expiresAt: now + Math.max(card.remaining, RELEASE_FLOOR_MS),
          lifetime: Math.max(card.remaining, RELEASE_FLOOR_MS),
          remaining: null,
        },
  );
}

/** The least a card stays once the pointer leaves the stack. */
export const RELEASE_FLOOR_MS = 1500;

/** The stack without the card `id` (a click closed it). */
export function dismiss(stack: readonly Card[], id: number): Card[] {
  return stack.filter((card) => card.id !== id);
}

/** When the next card goes, or `null` if none will while the stack is held. */
export function nextExpiry(stack: readonly Card[]): number | null {
  let next: number | null = null;
  for (const card of stack) {
    if (card.remaining !== null) continue;
    if (next === null || card.expiresAt < next) next = card.expiresAt;
  }
  return next;
}

/** Where in a leaving card's progress its fade ends and its slot starts to fold. */
export const EXIT_FADE_END = 0.5;

/**
 * How a leaving card looks at `progress` (0 at the start of its exit, 1 at
 * the end), in two parts that never overlap: it fades and drifts, whole and
 * unclipped, and only once it is fully invisible does its slot (the card's
 * `height` and bottom `gap`) fold shut so the cards below glide up. Folding
 * while the card was still visible cropped its bottom and left a strip of its
 * top fading (the founder's rig, 2026-12-02).
 */
export function exitFrame(
  progress: number,
  height: number,
  gap: number,
  drift: { x: number; y: number },
): {
  opacity: number;
  dx: number;
  dy: number;
  scale: number;
  height: number;
  gap: number;
  clip: boolean;
} {
  const ease = (x: number) =>
    x < 0.5 ? 4 * x * x * x : 1 - (-2 * x + 2) ** 3 / 2;
  const fade = ease(Math.min(1, Math.max(0, progress / EXIT_FADE_END)));
  const fold = ease(
    Math.min(1, Math.max(0, (progress - EXIT_FADE_END) / (1 - EXIT_FADE_END))),
  );
  return {
    opacity: 1 - fade,
    dx: drift.x * fade,
    dy: drift.y * fade,
    scale: 1 - 0.03 * fade,
    height: (1 - fold) * height,
    gap: (1 - fold) * gap,
    clip: progress > EXIT_FADE_END,
  };
}

/**
 * Whether the pointer's hold still stands. It is set when the pointer enters
 * the stack and cleared when it leaves, but a window that hides or empties
 * under a still pointer gets no leave, so a card that arrived later was held
 * for as long as the pointer stayed where the old card was, and never went
 * (the founder's rig, 2026-12-02). A hold only means something while a card is
 * there for the pointer to be over, so an empty stack has none.
 */
export function holdFor(stack: readonly Card[], held: boolean): boolean {
  return held && stack.length > 0;
}

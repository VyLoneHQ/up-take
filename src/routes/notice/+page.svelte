<script lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { onMount } from 'svelte';
import { flip } from 'svelte/animate';
import { cubicOut, linear } from 'svelte/easing';
import { scale } from 'svelte/transition';
import {
  type Card,
  cardText,
  dismiss,
  exitFrame,
  expire,
  hold,
  holdFor,
  isNotice,
  NOTICE_EVENT,
  nextExpiry,
  receive,
  release,
  stackLook,
} from '#lib/notice';
import { TONES } from '#lib/tones';

// UP-TAKE's notification stack (ADR-0054; the rules and their tests are in
// #lib/notice). Rust shows this window without focus at the anchor the
// settings name on its monitor (top centre by default; roadmap 1.72); this
// page draws the cards and sizes the window to them.

/** How long cards take to move and enter. */
const MOVE_MS = 260;
/** How long a card takes to leave: it fades and drifts for the first half,
 * and its slot folds shut in the second. */
const EXIT_MS = 400;

/** Whether the user asked for no motion. Read per use, so a change in
 * Windows' setting applies to the next card. */
function reducedMotion(): boolean {
  return (
    typeof matchMedia === 'function' &&
    matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

/**
 * Which way a leaving card drifts: toward the nearest side edge of the
 * screen it is on, or a little upward when the stack sits in the middle.
 */
function exitDrift(): { x: number; y: number } {
  const left = (screen as Screen & { availLeft?: number }).availLeft ?? 0;
  const across =
    (window.screenX + window.outerWidth / 2 - left) / (screen.availWidth || 1);
  if (Math.abs(across - 0.5) < 0.15) return { x: 0, y: -6 };
  return { x: across < 0.5 ? -8 : 8, y: 0 };
}

let stack = $state<Card[]>([]);
// The look of the card triggered last that is still on the stack (roadmap
// 1.72; review of #198, round 3): the whole stack is drawn in it.
const look = $derived(stackLook(stack));
let held = $state(false);
let nextId = 1;
let timer: ReturnType<typeof setTimeout> | undefined;
let list: HTMLDivElement | undefined = $state();

// One take at a time, so cards and withdrawals are met in the order Rust
// queued them (roadmap 1.81).
let taking: Promise<void> = Promise.resolve();
function take(): Promise<void> {
  taking = taking.then(takeOnce);
  return taking;
}

async function takeOnce(): Promise<void> {
  let cards: unknown;
  try {
    cards = await invoke('notice_take');
  } catch {
    return;
  }
  if (!Array.isArray(cards)) return;
  // A hold from a pointer that was over cards now gone does not carry over to
  // these (the window hid under a still pointer, so no leave arrived).
  if (!holdFor(stack, held)) held = false;
  let next = stack;
  for (const card of cards) {
    if (!isNotice(card)) continue;
    next = receive(next, card, Date.now(), nextId, held);
    nextId += 1;
  }
  stack = next;
}

// The window hides or empties under a pointer that has not moved, and then
// no leave comes: drop the hold with the last card.
$effect(() => {
  if (!holdFor(stack, held)) held = false;
});

// Lets each card go at its time: one timer, for the next card due.
$effect(() => {
  clearTimeout(timer);
  const due = nextExpiry(stack);
  if (due === null) return;
  timer = setTimeout(
    () => {
      stack = expire(stack, Date.now());
    },
    Math.max(0, due - Date.now()),
  );
  return () => clearTimeout(timer);
});

function enter(): void {
  // Rust remembers who has the keyboard, so a click can give it back.
  void invoke('notice_hover').catch(() => {});
  held = true;
  stack = hold(stack, Date.now());
}

function leave(): void {
  held = false;
  stack = release(stack, Date.now());
}

/**
 * A card that goes, in two parts that do not overlap ({@link exitFrame}).
 * First it fades and drifts a few pixels toward its edge, whole and unclipped,
 * so its shadow goes with it rather than being cut. Only once it is invisible
 * does its slot give its height back, so the cards below glide into the place
 * as one motion. Nothing moves for a user who asked for less motion.
 */
function collapse(node: HTMLElement) {
  if (reducedMotion()) return { duration: 0 };
  const height = node.offsetHeight;
  const gap = Number.parseFloat(getComputedStyle(node).marginBottom) || 0;
  const drift = exitDrift();
  return {
    duration: EXIT_MS,
    easing: linear,
    css: (t: number) => {
      const f = exitFrame(1 - t, height, gap, drift);
      return `
        ${f.clip ? 'overflow: hidden;' : ''}
        opacity: ${f.opacity};
        transform: translate(${f.dx}px, ${f.dy}px) scale(${f.scale});
        height: ${f.height}px;
        margin-bottom: ${f.gap}px;
      `;
    },
  };
}

/** A new card: drops into the top place and fades in. */
function arrive(_node: HTMLElement) {
  if (reducedMotion()) return { duration: 0 };
  return {
    duration: MOVE_MS,
    easing: cubicOut,
    css: (t: number) => `
      opacity: ${t};
      transform: translateY(${(1 - t) * -14}px) scale(${0.97 + 0.03 * t});
    `,
  };
}

// Size the window to the stack: zero (hidden) when nothing is drawn, the
// list's height otherwise. It GROWS at once, so a new card is never clipped,
// and SHRINKS only once the stack has stopped moving: resizing a window lands
// a frame or two late, so shrinking along with a leaving card made the edge
// chase the animation and cut into it (the founder's rig, 2026-11-03).
let sent = -1;
let frame = 0;
let shrink: ReturnType<typeof setTimeout> | undefined;
function measure(): number {
  return list && list.childElementCount > 0 ? Math.ceil(list.offsetHeight) : 0;
}
// The window is sized for the size the cards are drawn in, so the page says
// which with every height (roadmap 1.72; review of #198, round 2).
let sentSize = 0;
function send(height: number): void {
  if (height === sent && look.size === sentSize) return;
  sent = height;
  sentSize = look.size;
  void invoke('notice_resize', { height, sizePercent: look.size }).catch(
    () => {},
  );
}
function report(): void {
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(() => {
    const height = measure();
    if (height > sent) {
      clearTimeout(shrink);
      send(height);
    } else if (height < sent) {
      clearTimeout(shrink);
      shrink = setTimeout(
        () => send(measure()),
        Math.max(MOVE_MS, EXIT_MS) + 80,
      );
    }
  });
}

onMount(() => {
  const ready = listen(NOTICE_EVENT, () => {
    void take();
  });
  // Cards queued before this page had loaded.
  void take();
  const observer = new ResizeObserver(report);
  if (list) observer.observe(list);
  return () => {
    observer.disconnect();
    cancelAnimationFrame(frame);
    clearTimeout(timer);
    clearTimeout(shrink);
    void ready.then((unlisten) => unlisten());
  };
});

// The list's own size does not change when its last card is removed with no
// animation left (its padding stays), so report after every change as well.
$effect(() => {
  void stack.length;
  report();
});

// A new size resizes the window even when the height comes out the same.
$effect(() => {
  if (look.size !== sentSize && sent > 0) send(measure());
});
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="stack"
  data-theme={look.theme}
  style="--k: {look.size / 100}"
  class:held
  bind:this={list}
  onpointerenter={enter}
  onpointerleave={leave}
>
  {#each stack as card (card.id)}
    <div
      class="slot"
      animate:flip={{ duration: reducedMotion() ? 0 : MOVE_MS, easing: cubicOut }}
      in:arrive
      out:collapse
    >
      <button
        type="button"
        class="card"
        style="--tone: {TONES[card.tone]}"
        title={cardText(card)}
        onclick={() => {
          stack = dismiss(stack, card.id);
        }}
      >
        <span class="dot" aria-hidden="true">●</span>
        <span class="line">
          {#if card.name}<span class="name">{card.name}</span><span
              class="sep"
              aria-hidden="true">//</span
            >{/if}<span class="what">{card.areaType}{#if card.event}<span
                class="dot-sep">·</span
              >{card.event}{/if}</span>
        </span>
        {#if card.count > 1}
          {#key card.count}
            <span
              class="count"
              in:scale={{ start: 1.35, duration: 220, easing: cubicOut, opacity: 1 }}
              >×{card.count}</span
            >
          {/key}
        {/if}
        {#key card.expiresAt}
          <span
            class="life"
            style="--from: {Math.min(1, card.lifetime / card.linger)}; animation-duration: {card.lifetime}ms"
          ></span>
        {/key}
      </button>
    </div>
  {/each}
</div>

<style>
:global(html),
:global(body) {
  margin: 0;
  background: transparent;
  overflow: hidden;
}

.stack {
  box-sizing: border-box;
  /* Room for the cards' shadow, inside the window. */
  padding: 6px 10px 6px;
}

.slot {
  margin-bottom: calc(8px * var(--k, 1));
  border-radius: 10px;
}

.card {
  box-sizing: border-box;
  position: relative;
  display: flex;
  align-items: center;
  gap: calc(10px * var(--k, 1));
  width: 100%;
  min-height: calc(46px * var(--k, 1));
  padding: calc(11px * var(--k, 1)) calc(12px * var(--k, 1))
    calc(13px * var(--k, 1)) calc(14px * var(--k, 1));
  border: 1px solid rgba(var(--tone), 0.45);
  border-radius: 10px;
  background: rgba(22, 24, 28, 0.94);
  box-shadow:
    0 4px 14px rgba(0, 0, 0, 0.4),
    inset 3px 0 0 rgba(var(--tone), 0.85);
  color: rgba(235, 238, 240, 0.98);
  font: calc(13px * var(--k, 1)) / 1.3 system-ui, sans-serif;
  text-align: left;
  cursor: pointer;
  overflow: hidden;
  transition:
    border-color 160ms ease-out,
    background-color 160ms ease-out;
}

.card:hover {
  border-color: rgba(var(--tone), 0.8);
  background: rgba(28, 31, 36, 0.96);
}

.dot {
  flex: none;
  color: rgba(var(--tone), 1);
  font-size: calc(12px * var(--k, 1));
}

/* "<name> // <area type> · <event>", on one line: the name is what the eye
   looks for, so it carries the colour and the weight. */
.line {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.name {
  font-weight: 600;
  color: rgba(var(--tone), 1);
}

.sep {
  margin: 0 7px;
  color: rgba(235, 238, 240, 0.35);
}

.what {
  color: rgba(235, 238, 240, 0.86);
}

.dot-sep {
  margin: 0 6px;
  color: rgba(235, 238, 240, 0.45);
}

/* How many times this kind fired while its card showed. */
.count {
  flex: none;
  min-width: calc(22px * var(--k, 1));
  padding: 2px calc(8px * var(--k, 1));
  border-radius: 999px;
  background: rgba(var(--tone), 0.16);
  border: 1px solid rgba(var(--tone), 0.5);
  color: rgba(var(--tone), 1);
  font: 600 calc(12px * var(--k, 1)) / 1.2 system-ui, sans-serif;
  font-variant-numeric: tabular-nums;
  text-align: center;
}

/* The time a card has left: a thin line along its bottom that runs out, and
   fills again when the card is triggered again. Paused while the pointer
   holds the stack. */
.life {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 2px;
  background: rgba(var(--tone), 0.6);
  transform-origin: left center;
  animation-name: run-out;
  animation-timing-function: linear;
  animation-fill-mode: both;
}

.held .life {
  animation-play-state: paused;
}

@keyframes run-out {
  from {
    transform: scaleX(var(--from));
  }
  to {
    transform: scaleX(0);
  }
}

/* Roadmap 1.72: the size the settings name is the --k above, the percent of
   the normal card as a factor; 100 % is the look above. */

/* Roadmap 1.72: the light theme, chosen outright or followed from Windows'
   app mode (`system`, the default). Dark is the look above. */
.stack[data-theme='light'] .card {
  background: rgba(250, 250, 251, 0.97);
  color: rgba(24, 26, 30, 0.96);
  box-shadow:
    0 4px 14px rgba(0, 0, 0, 0.18),
    inset 3px 0 0 rgba(var(--tone), 0.85);
}
.stack[data-theme='light'] .card:hover {
  background: rgba(255, 255, 255, 1);
}
.stack[data-theme='light'] .sep,
.stack[data-theme='light'] .dot-sep {
  color: rgba(24, 26, 30, 0.4);
}
.stack[data-theme='light'] .what {
  color: rgba(24, 26, 30, 0.86);
}
@media (prefers-color-scheme: light) {
  .stack[data-theme='system'] .card {
    background: rgba(250, 250, 251, 0.97);
    color: rgba(24, 26, 30, 0.96);
    box-shadow:
      0 4px 14px rgba(0, 0, 0, 0.18),
      inset 3px 0 0 rgba(var(--tone), 0.85);
  }
  .stack[data-theme='system'] .card:hover {
    background: rgba(255, 255, 255, 1);
  }
  .stack[data-theme='system'] .sep,
  .stack[data-theme='system'] .dot-sep {
    color: rgba(24, 26, 30, 0.4);
  }
  .stack[data-theme='system'] .what {
    color: rgba(24, 26, 30, 0.86);
  }
}
</style>

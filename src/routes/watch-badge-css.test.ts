import { describe, expect, it } from 'vitest';
import page from './+page.svelte?raw';

/**
 * The host reads a watch area only while the area's own top left corner is
 * on a monitor (`src-tauri/src/watch.rs`, `mark`). That says the *watching*
 * mark is on screen only if the page keeps the mark inside the area, which
 * the badge's CSS does by clipping it. Rounds 15 and 16 of the review of #154
 * found the mark running past a narrow area's edge, and then the host
 * refusing small areas whose mark showed. jsdom does no layout, so the rule
 * is pinned in the source.
 */
describe('the watching mark stays inside its area', () => {
  const block =
    page.match(/\.watch-badge,\s*\.held-badge \{([^}]*)\}/)?.[1] ?? '';

  it('is clipped to the area', () => {
    expect(block).toContain('overflow: hidden;');
    expect(block).toContain('max-width: calc(100% - 2px);');
    expect(block).toContain('max-height: calc(100% - 2px);');
  });

  it('starts from the top left corner (the maintainer, 2026-11-10)', () => {
    expect(block).toContain('left: 1px;');
    expect(block).toContain('top: 1px;');
  });
});

/**
 * The page confirms a mark only when its dot lies wholly inside the badge
 * (#lib/mark-check, `markSeen`). Since 2026-11-10 the dot is a drawn box of
 * a fixed size, so its box is what is drawn; a glyph dot's box was the
 * font's whole glyph, taller than its badge, and no mark was ever confirmed
 * on a real screen until 2026-11-03. jsdom does no layout, so the size is
 * pinned here.
 */
describe('the watching dot fits inside its badge', () => {
  const block = page.match(/\.watch-dot,\s*\.held-dot \{([^}]*)\}/)?.[1] ?? '';

  it('is a drawn box of a fixed size, not a glyph', () => {
    expect(block).toContain('display: block;');
    expect(block).toContain('width: 6px;');
    expect(block).toContain('height: 6px;');
  });

  // The maintainer's rig pass of 2026-11-10: an area as small as two
  // letters never read, because the word "watching" did not fit and a mark
  // not seen is a mark not read. With a 6 px dot 1 px in from the corner, an
  // area 8 CSS pixels on a side shows it whole.
  it('fits an area 8 pixels on a side', () => {
    const badge =
      page.match(/\.watch-badge,\s*\.held-badge \{([^}]*)\}/)?.[1] ?? '';
    const inset = Number(badge.match(/top: (\d+)px;/)?.[1]);
    const side = Number(block.match(/width: (\d+)px;/)?.[1]);
    expect(inset + side + inset).toBeLessThanOrEqual(8);
  });
});

/**
 * The maintainer, 2026-11-10: the dot animates while it watches, subtly,
 * and the two states stay easy to tell apart. Pinned in the source, since
 * jsdom runs no animation: the watching dot breathes by its fill's alpha only (its
 * box, which markSeen measures, never moves), the paused ring has no
 * animation, and reduced motion stops the breathing.
 */
describe('the status dot', () => {
  const watching = page.match(/\n\.watch-dot \{([^}]*)\}/)?.[1] ?? '';
  // Its own rule, the last `.held-dot {`: the first is shared with the
  // watching dot's size.
  const paused =
    [...page.matchAll(/\n\.held-dot \{([^}]*)\}/g)].at(-1)?.[1] ?? '';
  const breathe =
    page.match(/@keyframes watch-breathe \{([\s\S]*?)\n\}/)?.[1] ?? '';

  it('pulses once per redraw while it watches, by its alpha alone', () => {
    expect(watching).toContain('animation: watch-breathe');
    // One-shot: an infinite animation woke its own watch area about 12
    // times a second on a still screen (measured 2026-11-10).
    expect(watching).not.toContain('infinite');
    expect(watching).toMatch(/watch-breathe [\d.]+s ease-in-out 1;/);
    // The dot's own alpha, repainted in place: an opacity animation lifts the
    // dot onto a layer rasterised at its own fractional offset, and the dot
    // then looked different breathing than resting (2026-11-19).
    expect(breathe).toContain('--dot-alpha');
    expect(breathe).not.toMatch(
      /opacity|width|height|transform|top|left|margin/,
    );
  });

  it('is a gradient in its box, not a rounded box with a shadow', () => {
    // A rounded clip and an inset shadow rasterise differently at each
    // fractional scale, which left stray light pixels at the dot's top and
    // left (2026-11-19, tools/bar-harness/dot-check.mjs).
    const shared =
      page.match(/\.watch-dot,\s*\.held-dot \{([^}]*)\}/)?.[1] ?? '';
    for (const rule of [shared, watching, paused]) {
      expect(rule).not.toMatch(/border-radius|box-shadow|will-change/);
    }
    expect(watching).toContain('radial-gradient');
    expect(paused).toContain('radial-gradient');
  });

  it('holds still while paused, and looks different without colour', () => {
    expect(paused).not.toContain('animation');
    expect(paused).toContain('radial-gradient');
    // Not the watching dot without its breath (review of #178, round 4): the
    // paused ring has none of the watching green, and its light grey band sits
    // around a dark centre, so it is hollow where the watching dot is filled.
    expect(paused).not.toMatch(/110 230 160/);
    expect(paused).toMatch(/rgb\(190, 190, 190\)/);
    const stops = [...paused.matchAll(/(rgba?\([^)]*\))\s+([\d.]+)px/g)];
    const firstGrey = stops.findIndex(([, colour]) =>
      colour.includes('190, 190, 190'),
    );
    expect(firstGrey).toBeGreaterThan(0);
    expect(
      stops.slice(0, firstGrey).every(([, colour]) => !colour.includes('190')),
    ).toBe(true);
  });

  it('stops breathing when Windows asks for less motion', () => {
    expect(page).toMatch(
      /@media \(prefers-reduced-motion: reduce\) \{\s*\.watch-dot \{\s*animation: none;/,
    );
  });
});

describe('the pulse timer', () => {
  it('draws each watching dot anew every five seconds, and stops with the page', () => {
    expect(page).toContain('const PULSE_EVERY_MS = 5_000;');
    expect(page).toContain('{#key pulse}<span class="watch-dot"></span>{/key}');
    expect(page).toContain('clearInterval(pulsing);');
  });
});

/**
 * The founder's rig pass of 2026-12-02: a paused area's border and outer glow
 * are grey, in every state it can be in, hover included. The rule has to come
 * after the type's and the hover's own, which have the same specificity, so
 * it is pinned in the source (jsdom draws no cascade).
 */
describe('a paused area is grey', () => {
  const rest = page.match(/\.area\.watch\.held \{([^}]*)\}/)?.[1] ?? '';
  const hover =
    page.match(/\.area\.watch\.held\.hovered \{([^}]*)\}/)?.[1] ?? '';
  const grey = /rgba\((\d+), \1, \1,/;

  it('greys the border and the glow', () => {
    for (const block of [rest, hover]) {
      expect(block.match(/border-color: ([^;]*);/)?.[1]).toMatch(grey);
      expect(block.match(/box-shadow: ([^;]*);/)?.[1]).toMatch(grey);
    }
  });

  it('is written after the watch type and its hover, which it must win against', () => {
    const at = (needle: string) => page.indexOf(needle);
    expect(at('.area.watch.held {')).toBeGreaterThan(
      at('.area.watch.hovered {'),
    );
  });
});

/**
 * Review of #200, round 2: a paused area as small as 10 px still says which
 * area it is. The label sits 12 px from the left, so a width capped to the
 * area (`100% - 14px`) leaves it no room at all on a small area. It is capped
 * by a fixed width instead and runs past the area's edge, which nothing clips.
 * jsdom does no layout, so the rule is pinned in the source.
 */
describe('the paused label does not depend on the area being wide', () => {
  const block = page.match(/\.paused-label \{([^}]*)\}/)?.[1] ?? '';

  it('drops below the close control when that is inside the area', () => {
    const lowered =
      page.match(/\.paused-label\.below-close \{([^}]*)\}/)?.[1] ?? '';
    // The control is 18 px tall at the top edge.
    expect(Number(lowered.match(/top: (\d+)px;/)?.[1])).toBeGreaterThanOrEqual(
      19,
    );
  });

  it('leaves the marks at the top when it is above the area', () => {
    const above =
      page.match(
        /\.area\.held\.label-above \.layer-badge,\s*\.area\.held\.label-above \.sticky-badge \{([^}]*)\}/,
      )?.[1] ?? '';
    expect(above).toMatch(/top: 2px;/);
    // Later than the rules that move them down, which it overrides.
    expect(page.indexOf('.area.held.label-above .layer-badge')).toBeGreaterThan(
      page.indexOf('.area.held.label-low .layer-badge'),
    );
  });

  it('is placed from the same box the CSS draws', () => {
    // pausedLabelPlace keeps the label on its monitor from these numbers.
    expect(block).toMatch(/left: 12px;/);
    expect(block).toMatch(/max-width: 240px;/);
    expect(block).toMatch(/top: 1px;/);
    expect(block).toMatch(/font: 600 10px\/1\.3/);
    expect(block).toMatch(/padding: 1px 5px;/);
    expect(page).toMatch(
      /const PAUSED_LABEL = \{\s*left: 12,\s*maxWidth: 240,\s*height: 15,\s*top: 1,\s*topBelowClose: 20,?\s*\}/,
    );
  });

  it('is not capped to the area', () => {
    expect(block).not.toContain('%');
    expect(block).toMatch(/max-width: \d+px;/);
  });
});

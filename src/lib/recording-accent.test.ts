import { expect, test } from 'vitest';
import overlay from '../routes/+page.svelte?raw';
import settings from '../routes/settings/+page.svelte?raw';

/** What `property` is set to for `selector`: the last rule for it that sets
 * the property, which is the one the cascade applies. */
function value(source: string, selector: string, property: string): string {
  let found: string | undefined;
  let known = false;
  for (
    let start = source.indexOf(`\n${selector} {`);
    start >= 0;
    start = source.indexOf(`\n${selector} {`, start + 1)
  ) {
    known = true;
    const rule = source.slice(start, source.indexOf('\n}', start));
    found =
      rule.match(new RegExp(`\\n\\s*${property}: ([^;]+);`))?.[1] ?? found;
  }
  if (!known) throw new Error(`no rule for ${selector}`);
  if (!found) throw new Error(`${selector} does not set ${property}`);
  return found;
}

// Roadmap 1.78: the settings window and the frame around each monitor turn the
// same red together, from the same blue.
test.each([
  ['.monitor-frame', '.window'],
  ['.monitor-frame.recording', '.window.recording'],
])('%s and %s have one colour', (frame, window) => {
  expect(value(overlay, frame, '--frame')).toBe(
    value(settings, window, '--accent-rgb'),
  );
});

// The colours themselves, and that the frame is drawn with its variable and
// the settings window with its own: two reds that agree but are not red, or a
// border that ignores the variable, would pass the comparison above.
test('the blue and the red are the founder-approved ones, and are used', () => {
  expect(value(overlay, '.monitor-frame', '--frame')).toBe('120, 180, 255');
  expect(value(overlay, '.monitor-frame.recording', '--frame')).toBe(
    '255, 108, 104',
  );
  expect(value(settings, '.window', '--accent-rgb')).toBe('120, 180, 255');
  expect(value(settings, '.window.recording', '--accent-rgb')).toBe(
    '255, 108, 104',
  );
  expect(value(overlay, '.monitor-frame', 'border')).toContain('var(--frame)');
  expect(value(settings, '.window', '--accent')).toContain('var(--accent-rgb)');
  // The lighter shade active tabs and segments use, in both states.
  expect(value(settings, '.window', '--accent-bright')).toBe(
    'rgb(160, 210, 255)',
  );
  expect(value(settings, '.window.recording', '--accent-bright')).toBe(
    'rgb(255, 160, 154)',
  );
});

test('the red is not the blue', () => {
  expect(value(overlay, '.monitor-frame.recording', '--frame')).not.toBe(
    value(overlay, '.monitor-frame', '--frame'),
  );
});

// The founder, 2026-12-25: "do not adjust the color of the actual areas". The
// legend in Help shows those colours, so it does not follow either.
test('no area and no legend swatch follows the setting', () => {
  expect(overlay.match(/\.recording\b/g)).toEqual(['.recording']);
  const swatches = [...settings.matchAll(/\.swatch[^{]*\{[^}]*\}/g)].map(
    (rule) => rule[0],
  );
  // The five tones exist and keep their own colours, which no variable moves
  // (review of `#229`, round 2: with no rule found the loop below passed).
  const tones = [
    ['accent', 'rgba(120, 180, 255, 0.9)'],
    ['filter', 'rgba(255, 186, 110, 0.85)'],
    ['upscale', 'rgba(160, 210, 255, 0.55)'],
    ['text', 'rgba(243, 201, 105, 0.75)'],
    ['watch', 'rgba(120, 225, 170, 0.85)'],
  ];
  for (const [tone, colour] of tones) {
    // The last rule for the tone is the one that applies.
    const rule = swatches
      .filter((text) => text.includes(`data-tone='${tone}'`))
      .at(-1);
    expect(rule, tone).toContain(`background: ${colour};`);
  }
  for (const rule of swatches) expect(rule).not.toContain('var(--accent');
  expect(settings).not.toMatch(/\.recording\s+\.swatch/);
});

test('the settings window writes its blue once', () => {
  const css = settings.slice(settings.indexOf('<style>'));
  const outsideLegend = css.replace(/\.swatch[^{]*\{[^}]*\}/g, '');
  expect(outsideLegend.match(/120, 180, 255|#78b4ff/g)).toHaveLength(1);
});

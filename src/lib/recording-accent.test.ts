import { expect, test } from 'vitest';
import overlay from '../routes/+page.svelte?raw';
import settings from '../routes/settings/+page.svelte?raw';

/** What `property` is set to in the rule for `selector`. */
function value(source: string, selector: string, property: string): string {
  const start = source.indexOf(`\n${selector} {`);
  if (start < 0) throw new Error(`no rule for ${selector}`);
  const rule = source.slice(start, source.indexOf('\n}', start));
  const found = rule.match(new RegExp(`\\n\\s*${property}: ([^;]+);`))?.[1];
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
  for (const rule of settings.matchAll(/\.swatch[^{]*\{[^}]*\}/g))
    expect(rule[0]).not.toContain('var(--accent');
});

test('the settings window writes its blue once', () => {
  const css = settings.slice(settings.indexOf('<style>'));
  const outsideLegend = css.replace(/\.swatch[^{]*\{[^}]*\}/g, '');
  expect(outsideLegend.match(/120, 180, 255|#78b4ff/g)).toHaveLength(1);
});

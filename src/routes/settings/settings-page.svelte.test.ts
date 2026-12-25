// @vitest-environment jsdom

/** The settings window's page, rendered: what it does with a changed setting
 * that no model test can see.
 *
 * # Workflow check
 *
 * 1. Cost of one run: about 2.5 s (2.34 to 2.73 s, three runs of this file
 *    alone), most of it starting the DOM, not the test. No money.
 * 2. Whether it can finish: it renders one page against mocked Tauri calls,
 *    with no process, network or window, so it ends in seconds. Three of three
 *    runs finished.
 * 3. The total: it runs with the web job's one `vitest run` on each push to a
 *    pull request, on main and in the merge queue; say 300 runs a month, so
 *    about 750 s, 12 minutes of runner time a month.
 * 4. Nothing done twice: it adds a file to the existing run, not a run. The
 *    source-level check (`src/lib/recording-accent.test.ts`) reads the style
 *    rules and this one proves the page puts the class on; neither sees the
 *    other's half.
 * 5. Cheapest version: `pnpm vitest run src/routes/settings`, the one file.
 *    A lighter test would not render the page.
 * 6. It stops when it fails, or at Vitest's own limit of 5 s per test (its
 *    default; `vite.config.js` sets none). The web job has no
 *    `timeout-minutes` (GitHub's own 6 hours), so the 5 s per test is the
 *    limit that applies. No retry. */

import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, test, vi } from 'vitest';

const replies = new Map<string, unknown>();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((command: string) => Promise.resolve(replies.get(command))),
}));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ show: () => Promise.resolve() }),
}));

const Page = (await import('./+page.svelte')).default;

const FACTS = {
  summon_hotkey: 'Win+Shift+U',
  grab_hotkey: 'Win+Shift+G',
  default_save_directory: 'C:\\Users\\someone\\Pictures\\UP-TAKE',
  autostart_registered: false,
  opacity_range: [10, 100],
  filter_range: [5, 60],
  notice_size_range: [75, 200],
  system_language: 'en',
  acrylic: true,
};

async function open(show_in_screen_recordings: boolean) {
  replies.set('overlay_language', 'en');
  replies.set('settings_facts', FACTS);
  replies.set('settings_read', {
    language: 'en',
    area_opacity_percent: 40,
    filter_strength_percent: 16,
    save_directory: null,
    show_in_screen_recordings,
  });
  const { container } = render(Page);
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    await tick();
  }
  const window = container.querySelector('.window');
  if (!window) throw new Error('the page did not draw its window');
  return { container, window };
}

afterEach(cleanup);

// Roadmap 1.78: red while UP-TAKE is shown in screen recordings.
test.each([true, false])('opened with recordings %s', async (on) => {
  const { window } = await open(on);
  expect(window.classList.contains('recording')).toBe(on);
});

test('the window follows the switch at once', async () => {
  const { container, window } = await open(false);
  const labelled = () =>
    container.querySelector<HTMLElement>(
      '[role="switch"][aria-label="Show UP-TAKE in screen recordings"]',
    );
  for (const tab of container.querySelectorAll<HTMLElement>('.tab')) {
    if (labelled()) break;
    tab.click();
    await tick();
  }
  const toggle = labelled();
  if (!toggle) throw new Error('no switch for screen recordings');
  toggle.click();
  await tick();
  expect(window.classList.contains('recording')).toBe(true);
  labelled()?.click();
  await tick();
  expect(window.classList.contains('recording')).toBe(false);
});

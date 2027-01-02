// @vitest-environment jsdom

/** The settings window's page, rendered: what it does with a changed setting
 * that no model test can see.
 *
 * # Workflow check
 *
 * 1. Cost of one run: about 2.7 s (2.56 to 2.96 s, three runs of this file
 *    alone, with the recording-accent cases and the two Reset tests), most
 *    of it starting the DOM, not the tests. No money.
 * 2. Whether it can finish: it renders one page against mocked Tauri calls,
 *    with no process, network or window, so it ends in seconds. Three of three
 *    runs finished (a completion rate of 100 %).
 * 3. The total: it runs with the web job's one `vitest run` on each push to a
 *    pull request, on main and in the merge queue; say 300 runs a month, so
 *    300 x 2.7 s, about 810 s, 13.5 minutes of runner time a month.
 * 4. Nothing done twice: it adds a file to the existing run, not a run. The
 *    source-level check (`src/lib/recording-accent.test.ts`) reads the style
 *    rules and this one proves the page puts the class on; neither sees the
 *    other's half. The Reset cases share this run and cover the confirmation,
 *    the keyboard focus and the calls to Rust, which the settings-model test
 *    (a table of rows) does not see.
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

const { invoke } = await import('@tauri-apps/api/core');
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

// The founder, 2026-12-25: Reset asks first.
test('reset changes nothing until it is confirmed', async () => {
  vi.mocked(invoke).mockClear();
  const defaults = { language: 'en', show_in_screen_recordings: false };
  replies.set('settings_defaults', defaults);
  const { container } = await open(true);
  const settle = async () => {
    for (let i = 0; i < 5; i++) {
      await Promise.resolve();
      await tick();
    }
  };
  const button = (label: string) =>
    [...container.querySelectorAll<HTMLElement>('button')].find(
      (each) => each.textContent?.trim() === label,
    );
  const press = async (label: string) => {
    const found = button(label);
    if (!found) throw new Error(`no button "${label}"`);
    found.click();
    await settle();
  };
  const sent = (command: string) =>
    vi.mocked(invoke).mock.calls.filter(([name]) => name === command);

  await press('Help');
  await press('Reset');
  // Asked, with the keyboard on Cancel, and nothing read or written yet.
  expect(button('Reset everything')).toBeDefined();
  expect(document.activeElement).toBe(button('Cancel'));
  await press('Cancel');
  expect(button('Reset everything')).toBeUndefined();
  expect(document.activeElement).toBe(button('Reset'));
  // Leaving the pane takes the question back too.
  await press('Reset');
  await press('General');
  await press('Help');
  expect(button('Reset everything')).toBeUndefined();
  expect(sent('settings_defaults')).toHaveLength(0);
  expect(sent('settings_write')).toHaveLength(0);

  await press('Reset');
  await press('Reset everything');
  await vi.waitFor(() => expect(sent('settings_write')).toHaveLength(1));
  expect(sent('settings_write')[0]?.[1]).toEqual({ settings: defaults });
  expect(button('Done. Everything is back to the defaults.')).toBeDefined();
});

// Review of `#231`, round 1: a second press while the first is under way.
test('a second press on Reset everything while the first is pending resets once', async () => {
  vi.mocked(invoke).mockClear();
  let release: (value: unknown) => void = () => {};
  vi.mocked(invoke).mockImplementation((command: string) =>
    command === 'settings_defaults'
      ? new Promise((resolve) => {
          release = resolve;
        })
      : Promise.resolve(replies.get(command)),
  );
  const { container } = await open(true);
  const settle = async () => {
    for (let i = 0; i < 5; i++) {
      await Promise.resolve();
      await tick();
    }
  };
  const button = (label: string) =>
    [...container.querySelectorAll<HTMLButtonElement>('button')].find(
      (each) => each.textContent?.trim() === label,
    );
  button('Help')?.click();
  await settle();
  button('Reset')?.click();
  await settle();
  button('Reset everything')?.click();
  await settle();
  // Under way: the question is still up and its button is off.
  expect(button('Reset everything')?.disabled).toBe(true);
  // Cancel is off too: the reset can no longer be taken back (round 2).
  expect(button('Cancel')?.disabled).toBe(true);
  button('Cancel')?.click();
  await settle();
  expect(button('Reset everything')).toBeDefined();
  button('Reset everything')?.click();
  await settle();
  release({ language: 'en', show_in_screen_recordings: false });
  await settle();
  const asked = vi
    .mocked(invoke)
    .mock.calls.filter(([name]) => name === 'settings_defaults');
  expect(asked).toHaveLength(1);
  expect(button('Reset everything')).toBeUndefined();
  vi.mocked(invoke).mockImplementation((command: string) =>
    Promise.resolve(replies.get(command)),
  );
});

// @vitest-environment jsdom

/**
 * The screen colour picker's page (roadmap 1.61), rendered.
 *
 * The founder's rig pass, 2026-12-02: *"there is still a short moment where
 * every monitor goes black"*. The page told Rust to show its window when the
 * image had LOADED, which is before the picture is decoded and drawn, so the
 * window's first frame was WebView2's empty (black) surface. It must say so
 * only after the still is decoded and two frames have been painted.
 */

import { invoke } from '@tauri-apps/api/core';
import { cleanup, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((command: string) => {
    if (command === 'picker_still')
      return Promise.resolve(new Uint8Array([1, 2, 3]).buffer);
    return Promise.resolve(undefined);
  }),
}));

const Page = (await import('./+page.svelte')).default;

let finishDecode: () => void = () => {};
let frames: Array<() => void> = [];

beforeEach(() => {
  vi.mocked(invoke).mockClear();
  frames = [];
  URL.createObjectURL = () => 'blob:still';
  URL.revokeObjectURL = () => {};
  HTMLImageElement.prototype.decode = () =>
    new Promise<void>((resolve) => {
      finishDecode = resolve;
    });
  vi.stubGlobal('requestAnimationFrame', (run: () => void) => {
    frames.push(run);
    return frames.length;
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const told = (): boolean =>
  vi.mocked(invoke).mock.calls.some(([name]) => name === 'picker_ready');

/** Lets the promises the page is waiting on run. */
const settle = async (): Promise<void> => {
  for (let i = 0; i < 6; i += 1) {
    await Promise.resolve();
    await tick();
  }
};

test('the window is shown only after the still is decoded and two frames are painted', async () => {
  const { container } = render(Page);
  await settle();
  // The still has arrived and the image has loaded: not yet drawn.
  container.querySelector('img')?.dispatchEvent(new Event('load'));
  await settle();
  expect(told()).toBe(false);
  // Decoded, but nothing painted yet.
  finishDecode();
  await settle();
  expect(told()).toBe(false);
  // One frame is not enough, two are.
  frames.shift()?.();
  await settle();
  expect(told()).toBe(false);
  frames.shift()?.();
  await settle();
  expect(told()).toBe(true);
});

test('a window that is given no frames is shown anyway', async () => {
  vi.useFakeTimers();
  try {
    render(Page);
    await settle();
    finishDecode();
    await settle();
    expect(told()).toBe(false);
    await vi.advanceTimersByTimeAsync(200);
    await settle();
    expect(told()).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

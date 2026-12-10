<script lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { onMount } from 'svelte';
import { isLanguage, type Language, text } from '#lib/strings';

// Picking a colour from the screen (roadmap 1.61). Rust captured the monitor
// this window covers and shows that still here; the pointer is a crosshair
// with a magnifier beside it. A left click takes the pixel, Esc or a right
// click cancels. Rust reads the colour from its own lossless copy, so this
// page only says which pixel.

const index = Number(new URLSearchParams(location.search).get('i') ?? 0);

/** Pixels the magnifier shows across, and how large each is drawn. */
const SPAN = 11;
const ZOOM = 12;
const SIDE = SPAN * ZOOM;
/** Gap between the pointer and the magnifier. */
const GAP = 22;

let language = $state<Language>('en');
let image: HTMLImageElement | undefined = $state();
let canvas: HTMLCanvasElement | undefined = $state();
let pointer = $state<{ x: number; y: number } | null>(null);

/** The still's pixel under a point of the window. The window and the still
 * cover the same monitor, so this is a ratio: it holds at any scale. */
function pixelAt(x: number, y: number): { x: number; y: number } {
  const width = image?.naturalWidth || 1;
  const height = image?.naturalHeight || 1;
  return {
    x: Math.min(width - 1, Math.max(0, Math.floor((x / innerWidth) * width))),
    y: Math.min(
      height - 1,
      Math.max(0, Math.floor((y / innerHeight) * height)),
    ),
  };
}

/** How long to wait for the two frames before showing the window anyway: a
 * page in a window that is still hidden may be given none. */
const PAINT_WAIT_MS = 150;

const frame = (): Promise<void> =>
  new Promise((resolve) => requestAnimationFrame(() => resolve()));

let announced = false;

/** Tells Rust the window may be shown, once the still is on the page's own
 * surface: decoded (a loaded image is not yet a drawn one) and two frames
 * painted. Shown on the image's load event, as before, every monitor went
 * dark for a moment on the founder's rig (2026-12-02); waiting for the
 * decode and two frames is the remedy, which his rig pass is to confirm. */
async function announce(): Promise<void> {
  if (announced || !image) return;
  announced = true;
  try {
    await image.decode();
  } catch {
    cancel();
    return;
  }
  await Promise.race([
    frame().then(frame),
    new Promise((resolve) => setTimeout(resolve, PAINT_WAIT_MS)),
  ]);
  void invoke('picker_ready', { index }).catch(() => {});
}

function cancel(): void {
  void invoke('picker_cancel').catch(() => {});
}

function onMove(event: PointerEvent): void {
  pointer = { x: event.clientX, y: event.clientY };
  // The keyboard follows the pointer between monitors, so Esc works where
  // the user is looking.
  if (!document.hasFocus()) void invoke('picker_focus', { index });
  draw();
}

function onClick(event: MouseEvent): void {
  if (event.button !== 0) return;
  const at = pixelAt(event.clientX, event.clientY);
  void invoke('picker_pick', { index, x: at.x, y: at.y }).catch(() => {});
}

function draw(): void {
  const context = canvas?.getContext('2d');
  if (!context || !image || !pointer) return;
  const at = pixelAt(pointer.x, pointer.y);
  const half = Math.floor(SPAN / 2);
  context.imageSmoothingEnabled = false;
  context.fillStyle = '#000';
  context.fillRect(0, 0, SIDE, SIDE);
  context.drawImage(
    image,
    at.x - half,
    at.y - half,
    SPAN,
    SPAN,
    0,
    0,
    SIDE,
    SIDE,
  );
  // The pixel that will be taken, outlined twice so it shows on any colour.
  context.lineWidth = 2;
  context.strokeStyle = '#000';
  context.strokeRect(half * ZOOM, half * ZOOM, ZOOM, ZOOM);
  context.lineWidth = 1;
  context.strokeStyle = '#fff';
  context.strokeRect(half * ZOOM + 1, half * ZOOM + 1, ZOOM - 2, ZOOM - 2);
}

/** Where the magnifier sits: beside the pointer, flipped at the edges. */
const place = $derived.by(() => {
  if (!pointer) return { left: 0, top: 0 };
  const height = SIDE + 30;
  const left =
    pointer.x + GAP + SIDE > innerWidth
      ? pointer.x - GAP - SIDE
      : pointer.x + GAP;
  const top =
    pointer.y + GAP + height > innerHeight
      ? pointer.y - GAP - height
      : pointer.y + GAP;
  return { left, top };
});

onMount(() => {
  void invoke('overlay_language')
    .then((chosen) => {
      if (isLanguage(chosen)) language = chosen;
    })
    .catch(() => {});
  let url = '';
  let stopped = false;
  // The window is built before Rust has taken its picture, so ask until the
  // picture exists (an empty answer means "not yet").
  const fetchStill = (): void => {
    void invoke<ArrayBuffer>('picker_still', { index })
      .then((bytes) => {
        if (stopped) return;
        if (bytes.byteLength === 0) {
          setTimeout(fetchStill, 25);
          return;
        }
        url = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }));
        if (image) {
          image.src = url;
          void announce();
        }
      })
      .catch(() => cancel());
  };
  fetchStill();
  return () => {
    stopped = true;
    if (url) URL.revokeObjectURL(url);
  };
});
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      cancel();
    }
  }}
  oncontextmenu={(event) => {
    event.preventDefault();
    cancel();
  }}
/>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="stage" onpointermove={onMove} onclick={onClick}>
  <img bind:this={image} alt="" draggable="false" />
  {#if pointer}
    <div class="glass" style="left: {place.left}px; top: {place.top}px">
      <canvas bind:this={canvas} width={SIDE} height={SIDE}></canvas>
      <span class="hint">{text(language, 'picker.hint')}</span>
    </div>
  {/if}
</div>

<style>
:global(html),
:global(body) {
  margin: 0;
  overflow: hidden;
  /* Clear, not black: until the still is painted the window shows the screen
   * behind it, which is what the still is a picture of. */
  background: transparent;
}

.stage {
  position: fixed;
  inset: 0;
  cursor: crosshair;
  user-select: none;
}

img {
  display: block;
  width: 100vw;
  height: 100vh;
  image-rendering: pixelated;
}

.glass {
  position: fixed;
  width: 132px;
  pointer-events: none;
  border: 2px solid #fff;
  border-radius: 4px;
  background: #000;
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.6);
  overflow: hidden;
}

canvas {
  display: block;
}

.hint {
  display: block;
  padding: 4px 6px;
  background: rgba(20, 22, 24, 0.95);
  color: #fff;
  font:
    11px/1.3 'Segoe UI',
    system-ui,
    sans-serif;
  text-align: center;
}
</style>

<script lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { onMount, tick } from 'svelte';
import { SvelteMap } from 'svelte/reactivity';
import { appearanceStyle } from '#lib/appearance';
import Coach from '#lib/Coach.svelte';
import {
  type FreezeHidePayload,
  type FreezeRevealPayload,
  hiddenClipPath,
  nextAnimationFrame,
} from '#lib/freeze-mask';
import { COVERS, markSeen } from '#lib/mark-check';
import { overflowFade } from '#lib/overflow-fade';
import {
  type ActiveMonitorPayload,
  type AreaFrame,
  type AreasPayload,
  type AreaView,
  type ArmableType,
  areaFramesCss,
  areaInSight,
  armAreaType,
  armedTypeForKey,
  type CoachPayload,
  type CoachView,
  copyFocusedOcr,
  type DrawnPayload,
  dismissFocusedArea,
  escapeOverlay,
  type FlashPayload,
  type FrozenStill,
  finishRename,
  formatZoom,
  frameKey,
  frozenFrameKeys,
  type HoverPayload,
  isCopyKey,
  isFreezeKey,
  isHoldKey,
  isRemoveKey,
  isSelectAllKey,
  kindLabels,
  type MenuFrame,
  type MenuPayload,
  type MenuView,
  menuFrameCss,
  monitorFramesCss,
  type OcrPayload,
  type OcrSelectionPayload,
  type Origin,
  type OverlayStateName,
  ocrLine,
  ocrSelectionBands,
  ocrSelectionHandles,
  ocrWordBoxes,
  type PhysRect,
  type PinPayload,
  physRectsToCss,
  physRectToCss,
  type RenamePayload,
  reportCoachLayout,
  reportFreezeLatency,
  reportLatency,
  type SelectionPayload,
  type StatePayload,
  selectAllFocusedOcr,
  showsMenu,
  showsTint,
  stillsFromWire,
  toggleFreeze,
  toggleHeldFocusedArea,
} from '#lib/overlay-state';
import { type CssRect, isDismissKey } from '#lib/regions';
import type { Settings } from '#lib/settings-model';
import { fill, isLanguage, type Language, text } from '#lib/strings';

// The two appearance settings (roadmap 1.14). Held as percentages, exactly as
// they are stored and as the settings window shows them; `appearance.ts` turns
// them into the alphas the stylesheet wants. Seeded with the shipped defaults
// so the first frame is the approved look even if the read below is slow, and
// so a build with no settings file draws correctly.
let areaOpacityPercent = $state(40);
let filterStrengthPercent = $state(16);
const appearance = $derived(
  appearanceStyle(areaOpacityPercent, filterStrengthPercent),
);

// What a freeze has asked the page to hide while it captures (ADR-0019
// decision 6, backlog I-426): the monitors the freeze covers. Empty except for
// the few frames of a freeze with *Show UP-TAKE in screen recordings* on. The
// token names which freeze asked, so a reveal for an earlier freeze cannot
// show what a later one hid.
//
// Held as the PHYSICAL rects Rust sent and converted whenever `origin` or
// `dpr` changes, like everything else the page draws. The final review of
// `#110` found the mask converted once, at the hide: a state event moving the
// geometry mid-handshake moved the drawing and left the mask where it was.
// The CSS rects are `freezeHidden`, derived below `dpr`.
let freezeHiddenPhys: PhysRect[] = $state([]);
let freezeHideToken: number | null = null;
const overlayStyle = $derived.by(() => {
  const clip = hiddenClipPath(freezeHidden);
  return clip === null ? appearance : `${appearance}; clip-path: ${clip}`;
});

// Presentation only (architecture §1): the Rust side owns the state machine
// (ADR-0012), the placement input (ADR-0014) and the area store; this component
// renders the focus indicator, the persistent area borders and the live
// selection box from the physical geometry Rust emits, and emits the Esc intent.
// No decision is made here.
//
// Everything is stored as the physical rects Rust sends, plus the current origin
// and `devicePixelRatio`, and converted to CSS reactively — so a display change
// (which re-emits the state with a new origin) re-lays-out the areas and frames
// without them each needing their own re-report.
let overlayState = $state<OverlayStateName>('hidden');
let monitors: PhysRect[] = $state([]);
let origin: Origin = $state([0, 0]);
let areas: AreaView[] = $state([]);
let selection: PhysRect | null = $state(null);
let draggedArea: number | null = $state(null);
let hoveredArea: number | null = $state(null);
// Whether that hover is chrome-only: the close control without the grab
// highlight. Rust's call, not this side's. See `HoverPayload.chromeOnly`.
let hoverChromeOnly = $state(false);
let menu: MenuView | null = $state(null);
// The first-run coach (roadmap 1.18), or null when Rust is not showing it.
// Whether it shows in the current state is Rust's call, like the menu's.
let coach: CoachView | null = $state(null);
// What the next drag will make, or null for Default (ADR-0018 §3). Rust owns
// this — arming is placement state living beside the mouse hook — and re-emits
// the state whenever it changes.
let armed: ArmableType | null = $state(null);
/**
 * The frozen stills to render, or empty when the screen is live (task 1.9d).
 * Rust is the only authority on this; nothing here infers it from a keypress.
 */
let stills: FrozenStill[] = $state([]);
// Which monitor holds the cursor — an index into `monitors`, both from Rust's
// one cached list. Null in a dead zone between mismatched monitors, in which
// case no badge is drawn at all rather than one guessed onto a screen.
let activeMonitor: number | null = $state(null);
// Whether Rust has TOLD us, as opposed to having been asked on mount (`I-405`).
//
// Deliberately not `$state`: nothing renders it, and the one thing it does is
// stop a reply that was in flight from overwriting an event that arrived while
// it was. The read happens last in the mount sequence, so its answer is already
// the freshest thing that sequence has, but an IPC round trip is not free, and
// a cursor that crosses a monitor edge inside that window would otherwise leave
// the badge on the monitor it just left, until the next crossing. That is a
// smaller version of the defect being fixed, introduced by the fix, so it is
// closed here rather than noted.
let activeMonitorReported = false;
// Each area's pinned capture URL, keyed by area id. Versioned URLs (see the
// Rust `captures` module), so a re-capture replaces the entry with a distinct
// address rather than relying on the WebView to bust its own cache.
let pins = $state(new SvelteMap<number, string>());
// Areas that just completed a Copy or Save, mapped to the nonce of that
// completion. Keyed rendering on the nonce is what restarts the animation when
// the same action runs twice on the same area.
let flashes = $state(new SvelteMap<number, number>());
// Each OCR area's recognition state, keyed by area id (roadmap 1.26). Holds the
// payload rather than the rendered line so the template can style by status.
// A failure and a page of recognised text want different treatment, and both
// are `detail`.
let recognitions = $state(new SvelteMap<number, OcrPayload>());
// Roadmap 1.41 (ADR-0046): which characters of each OCR area are selected
// (1.44). The selection is made by the hook in Rust and announced here only so
// the band can be drawn. How each area shows what it read is the area's own
// since roadmap 1.45 (`area.ocrBehaviour`), not a setting read here.
let ocrSelections = $state(new SvelteMap<number, [number, number]>());
// The area's border width, which an absolutely positioned child is measured
// from inside of. Kept beside `.area`'s own `border` in the stylesheet.
const AREA_BORDER_CSS = 1.5;
// A selection handle's size in physical pixels: Rust's
// `SELECTION_HANDLE_REACH`. The hook grabs a slightly larger target around it.
const SELECTION_HANDLE_REACH = 14;
// The WebView owns its scale (ADR-0011); refreshed on every state event in case
// the overlay moved to a monitor at a different DPI.
let dpr = $state(1);
const freezeHidden: CssRect[] = $derived(
  physRectsToCss(freezeHiddenPhys, origin, dpr),
);
// The language Rust chose (roadmap 1.38), asked for once before the first state
// request so the coach is never drawn in English first. English until then, and
// English if the answer is anything this build does not ship.
let language = $state<Language>('en');
const labels = $derived(kindLabels(language));

const frames: CssRect[] = $derived(monitorFramesCss(monitors, origin, dpr));
/**
 * The `Ctrl+Space` → painted probe awaiting its echo, or null.
 *
 * Debug builds only — Rust stamps none in release. Cleared as it is echoed, so
 * a later state event cannot resend a keypress against a paint it did not
 * cause.
 */
let freezeProbe: number | null = $state(null);

/**
 * Echoes the freeze probe once the stills have decoded and painted.
 *
 * An effect rather than part of the event handler because the `<img>` elements
 * do not exist until Svelte has rendered the stills the same event delivered —
 * an effect runs after that, which is the earliest point the images can be
 * found at all.
 */
$effect(() => {
  const probe = freezeProbe;
  if (probe === null || stillFrames.length === 0) return;
  // Cleared before awaiting, not after: the decode is asynchronous, and a
  // second freeze arriving mid-await must start its own measurement rather
  // than find this one still pending.
  freezeProbe = null;
  const images = [
    ...document.querySelectorAll<HTMLImageElement>('img.frozen-still'),
  ];
  void reportFreezeLatency(invoke, probe, images);
});
/**
 * The stills with their rects converted to CSS, through the same helper every
 * other overlay rectangle uses (ADR-0011: the WebView owns its scale factor).
 */
const stillFrames: { url: string; frame: CssRect }[] = $derived(
  stills.flatMap((still) => {
    const frame = physRectToCss(still.rect, origin, dpr);
    // A rect that will not convert is dropped rather than rendered at a
    // fallback position: a still pinned to 0,0 would cover the wrong monitor
    // with the wrong pixels, which is worse than that monitor staying live —
    // and staying live is at least visibly not frozen, since the badge is
    // derived from the same list.
    return frame === null ? [] : [{ url: still.url, frame }];
  }),
);
/**
 * Which monitors are showing a still — derived from the stills rather than
 * tracked beside them, so the badge cannot appear over a monitor showing live
 * content.
 *
 * **A count was wrong here and shipped as far as a review.** See
 * {@link frozenFrameKeys}: since ADR-0026's third amendment a freeze covers the
 * cursor's monitor, so `stills.length > 0` would have labelled three live
 * screens frozen on a four-monitor desktop.
 */
const frozenFrames: Set<string> = $derived(frozenFrameKeys(stillFrames));
// Hover chrome — the close control, the brighter border — shows in every
// visible state as of task 1.17(a).
//
// It was Placement-only, for a reason that had already stopped being true:
// "in Living the overlay does not own the pointer, so a control that appeared
// to follow the cursor would be one no click could reach." ADR-0016 gave Living
// per-area input via the global hook, and 1.17(a) lets a press there begin a
// real move or resize — so the pointer *is* owned over an interactive area, and
// a handle the user cannot see is a handle they will not reach for.
//
// Rust decides what counts as hovered in each state, so this no longer gates on
// the state at all: gating in both places is how the two would drift apart.
//
// Living hover is NOT interactive areas only, and said so here until 2026-08-14.
// A pass-through area the cursor is inside is hovered for the purpose of drawing
// its close control, and not for the purpose of the highlight, which is why the
// payload carries `chromeOnly` beside the id.
const areaFrames: AreaFrame[] = $derived(
  areaFramesCss(
    areas,
    origin,
    dpr,
    hoveredArea,
    draggedArea,
    hoverChromeOnly,
    labels,
  ),
);
// The drag preview renders in every visible state as of task 1.17(a), because
// Living now has move and resize gestures of its own.
//
// It was gated on `placement`, which had been harmless while Living had no
// gestures — and became a bug the moment it did: `areaFrames` marks the dragged
// area as the *source* and stops drawing it (the preview IS the area for the
// duration), so a Living drag hid the area with nothing put in its place. The
// area appeared to vanish until the gesture ended. Two gates on one fact, and
// only one of them moved.
const selectionFrame: CssRect | null = $derived(
  overlayState === 'hidden' ? null : physRectToCss(selection, origin, dpr),
);
// The menu renders in every visible state, not just Placement: in Living it is
// opened by a right-click on an interactive area (ADR-0016).
const menuFrame: MenuFrame | null = $derived(
  showsMenu(overlayState) ? menuFrameCss(menu, origin, dpr) : null,
);

// Naming an area (the founder, 2026-11-03): Rust asks for the field, the
// page sends back only the text. While the field is open it has every key, so
// the letters, `Delete` and `Esc` reach it rather than placing.
const NAME_LIMIT = 40;
let renaming = $state<{ id: number } | null>(null);
let renameText = $state('');
let renameField: HTMLInputElement | undefined = $state();

/**
 * Whether an area's close control is drawn inside it (an area of 50 physical
 * px or more, top right) and not beside it. Read from the rectangles Rust sent,
 * the ones that are drawn and hit-tested, so it cannot disagree with them.
 */
function closeIsInside(area: { rect: CssRect; close: CssRect }): boolean {
  const { rect, close } = area;
  // Within half a CSS pixel: each edge is converted from physical pixels on
  // its own, so at a fractional ratio an edge Rust placed on the area's edge
  // can land a rounding error past it (review of #210, round 1).
  const slack = 0.5;
  return (
    close.x >= rect.x - slack &&
    close.y >= rect.y - slack &&
    close.x + close.width <= rect.x + rect.width + slack &&
    close.y + close.height <= rect.y + rect.height + slack
  );
}

/**
 * The paused label's box, in CSS pixels (`.paused-label`): at most 240 wide,
 * 12 in from the area's left; 15 tall (10 px text at 1.3, 1 px padding top
 * and bottom), 1 down from the area's top, or 20 down below an inside close
 * control.
 */
const PAUSED_LABEL = {
  left: 12,
  maxWidth: 240,
  height: 15,
  top: 1,
  topBelowClose: 20,
};

/**
 * Where a paused area's label goes so it stays on the monitor holding the
 * area's top left corner (review of #210, rounds 1 and 2: a small area at a
 * monitor's right or bottom edge lost its label). `left`: drawn to the
 * area's left, right-aligned, when it would run off the right edge at its
 * widest. `above`: drawn above the area when it would run off the bottom.
 * The area itself is on the monitor, so the other two edges are not passed.
 */
function pausedLabelPlace(area: { rect: CssRect; close: CssRect }): {
  left: boolean;
  above: boolean;
} {
  const { rect } = area;
  const frame = frames.find(
    (frame) =>
      rect.x >= frame.x &&
      rect.x < frame.x + frame.width &&
      rect.y >= frame.y &&
      rect.y < frame.y + frame.height,
  );
  if (!frame) return { left: false, above: false };
  const top = closeIsInside(area)
    ? PAUSED_LABEL.topBelowClose
    : PAUSED_LABEL.top;
  return {
    left:
      rect.x + PAUSED_LABEL.left + PAUSED_LABEL.maxWidth >
      frame.x + frame.width,
    above: rect.y + top + PAUSED_LABEL.height > frame.y + frame.height,
  };
}

function finishRenaming(cancel: boolean): void {
  if (!renaming) return;
  renaming = null;
  void finishRename(invoke, renameText, cancel);
}

function onRenameKey(event: KeyboardEvent): void {
  // The field's keys are its own: none of them reaches placing.
  event.stopPropagation();
  if (event.key === 'Enter') {
    event.preventDefault();
    finishRenaming(false);
  } else if (event.key === 'Escape') {
    event.preventDefault();
    finishRenaming(true);
  }
}

function onKeydown(event: KeyboardEvent) {
  // The name field handles its own keys (above); placing takes none of them.
  if (renaming) return;
  if (isDismissKey(event.key)) {
    void escapeOverlay(invoke);
    return;
  }
  if (isFreezeKey(event)) {
    // `preventDefault` for the same reason the remove key does: the overlay
    // renders no editable content today, and this keeps that true if it ever
    // does. Rust decides whether the toggle applies — it is Placement-only.
    event.preventDefault();
    void toggleFreeze(invoke);
    return;
  }
  if (isRemoveKey(event.key)) {
    // `preventDefault` so the key cannot also reach anything else the WebView
    // might do with it; the overlay renders no editable content today, and this
    // keeps that true if it ever does.
    event.preventDefault();
    void dismissFocusedArea(invoke);
    return;
  }
  // ADR-0053: pause or resume the area under the cursor. Placement only, like
  // copy below: outside it the overlay may still hold focus, and a bare `P`
  // there belongs to whatever the user is typing into.
  if (overlayState === 'placement' && isHoldKey(event)) {
    event.preventDefault();
    void toggleHeldFocusedArea(invoke);
    return;
  }
  // Roadmap 1.41: copy the OCR area under the cursor, or select all of it.
  // Rust decides which area and whether it has words; over anything else the
  // keys do nothing. Claimed in Placement only: outside it the overlay may
  // still hold focus, and cancelling them there would take copy and select-all
  // away from the user (review of `#115`, round 6).
  if (overlayState === 'placement' && isCopyKey(event)) {
    event.preventDefault();
    void copyFocusedOcr(invoke);
    return;
  }
  if (overlayState === 'placement' && isSelectAllKey(event)) {
    event.preventDefault();
    void selectAllFocusedOcr(invoke);
    return;
  }
  // A direct key arms the type of the next drag (ADR-0018 §1). Rust owns
  // whether that is legal in the current state, so this fires the intent and
  // lets it decide — the same division as every other key here.
  const arming = armedTypeForKey(event);
  if (arming) {
    event.preventDefault();
    void armAreaType(invoke, arming);
  }
}

onMount(() => {
  // Report the scale we actually laid out in, once, so `dev_harness::log_scale`
  // can print it beside every monitor's Rust-side factor. `I-299`: the area
  // menu is sized from a PER-MONITOR scale while every rect here is converted
  // with this ONE value, and nobody has ever seen the two together.
  //
  // Failure is swallowed: the endpoint is registered in debug builds only, so
  // in release this rejects and that is the expected outcome rather than an
  // error worth logging. `debug_assertions` is a Rust concept and does not
  // reach TypeScript, which is the same stated limit `reportFreezeLatency`
  // carries.
  void invoke('overlay_report_scale', { dpr: window.devicePixelRatio }).catch(
    () => {},
  );

  const unlistenState = listen<StatePayload>('overlay://state', (event) => {
    overlayState = event.payload.state;
    monitors = event.payload.monitors;
    origin = event.payload.origin;
    armed = event.payload.armed;
    stills = stillsFromWire(
      event.payload.stills as unknown as [
        number,
        number,
        number,
        number,
        string,
      ][],
    );
    dpr = window.devicePixelRatio;
    // Held rather than echoed here: the images do not exist until Svelte has
    // rendered the stills just assigned above, and the probe has to outlive
    // their decode. The effect below owns the rest of it.
    freezeProbe = event.payload.freeze_probe;
    // A hidden overlay is drawing nothing; drop any half-finished selection so
    // it cannot reappear on the next show before the poll clears it.
    if (overlayState === 'hidden') {
      selection = null;
      draggedArea = null;
    }
  });
  const unlistenAreas = listen<AreasPayload>('overlay://areas', (event) => {
    areas = event.payload.areas;
    // Drop pins whose area is gone. Rust frees the bytes on dismiss; this is
    // the view's side of the same lifetime, and without it the map would keep
    // growing across a long session with URLs that now 404.
    const live = new Set(event.payload.areas.map((area) => area.id));
    for (const id of pins.keys()) {
      if (!live.has(id)) pins.delete(id);
    }
    for (const id of flashes.keys()) {
      if (!live.has(id)) flashes.delete(id);
    }
    // Same lifetime, same reason. Rust drops its own bookkeeping for a
    // dismissed area (`ocr::forget`) and refuses to announce a result for one
    // that is gone; this is the view's half, and without it a long session
    // accumulates text for rectangles nobody can see.
    for (const id of recognitions.keys()) {
      if (!live.has(id)) recognitions.delete(id);
    }
    for (const id of ocrSelections.keys()) {
      if (!live.has(id)) ocrSelections.delete(id);
    }
  });
  const unlistenActiveMonitor = listen<ActiveMonitorPayload>(
    'overlay://active-monitor',
    (event) => {
      activeMonitor = event.payload.index;
      activeMonitorReported = true;
    },
  );
  const unlistenFlash = listen<FlashPayload>('overlay://flash', (event) => {
    flashes.set(event.payload.id, event.payload.nonce);
  });
  const unlistenPin = listen<PinPayload>('overlay://pin', (event) => {
    // Arrives ~200 ms after the area itself: the area appears the instant the
    // drag ends and fills in when its capture lands, rather than leaving a hole
    // where the user just dragged.
    //
    // A null URL is the *other* direction: the area has no pixels any more and
    // must go back to showing the live screen. That is §3.4's floor: scrolling
    // all the way out is the way back to normal, and an area that kept its last
    // still would be showing a photograph of normal instead.
    const { id, url } = event.payload;
    if (url === null) pins.delete(id);
    else pins.set(id, url);
  });
  const unlistenOcr = listen<OcrPayload>('overlay://ocr', (event) => {
    // Several per area rather than one: `working` lands with the area itself so
    // it never sits blank, and the result replaces it when the engine answers.
    // Keyed by id, so a re-recognition of the same area overwrites rather than
    // accumulating.
    recognitions.set(event.payload.id, event.payload);
    // A new reading replaces the words, so a selection over the old ones means
    // nothing any more. Rust drops its own the same way.
    ocrSelections.delete(event.payload.id);
  });
  const unlistenOcrSelection = listen<OcrSelectionPayload>(
    'overlay://ocr-selection',
    (event) => {
      const { id, range } = event.payload;
      if (range === null) ocrSelections.delete(id);
      else ocrSelections.set(id, range);
    },
  );
  const unlistenSelection = listen<SelectionPayload>(
    'placement://selection',
    (event) => {
      selection = event.payload.rect;
      draggedArea = event.payload.source;
      // Close the latency loop on sampled frames. Scheduled after this
      // assignment so the measurement covers the render it caused.
      if (event.payload.probe !== null) {
        reportLatency(invoke, event.payload.probe);
      }
    },
  );
  const unlistenHover = listen<HoverPayload>('overlay://hover', (event) => {
    hoveredArea = event.payload.id;
    hoverChromeOnly = event.payload.chromeOnly;
  });
  const unlistenMenu = listen<MenuPayload>('overlay://menu', (event) => {
    menu = event.payload.menu;
  });
  const unlistenCoach = listen<CoachPayload>('overlay://coach', (event) => {
    coach = event.payload.coach;
  });

  // Request the current state only *after* the listeners are registered.
  // `listen` resolves once the backend has recorded the subscription; requesting
  // before that races the reply and drops it — which is exactly the startup
  // case, where the overlay is already in Placement (with areas possibly already
  // present) when the webview mounts. Chaining on the promise closes the gap.
  // The generation of what Rust last sent that changes the drawing. Events
  // arrive in order, so by now the change has been applied; confirm at once,
  // echoing it (roadmap 1.58, watch.rs `emit_redraw`).
  const unlistenRename = listen<RenamePayload>('overlay://rename', (event) => {
    renameText = event.payload.name;
    renaming = { id: event.payload.id };
    void tick().then(() => {
      renameField?.focus();
      renameField?.select();
    });
  });
  const unlistenDrawn = listen<DrawnPayload>('overlay://drawn', (event) => {
    // Rust sends them rising; an older one is never a step back.
    drawnGeneration = Math.max(drawnGeneration, event.payload.generation);
    void tick().then(confirmMarks);
  });
  const ready = Promise.all([
    unlistenDrawn,
    unlistenRename,
    unlistenState,
    unlistenAreas,
    unlistenActiveMonitor,
    unlistenFlash,
    unlistenPin,
    unlistenOcr,
    unlistenOcrSelection,
    unlistenSelection,
    unlistenHover,
    unlistenMenu,
    unlistenCoach,
    // Saved settings, so an appearance change is visible while the user is
    // still looking at the slider (roadmap 1.14). The payload is the whole
    // settings object; only the two appearance fields are read here, because
    // the rest are Rust's to act on and it already has.
    listen<Settings>('settings://changed', (event) => {
      areaOpacityPercent = event.payload.area_opacity_percent;
      filterStrengthPercent = event.payload.filter_strength_percent;
    }),
    // A freeze asking the page to take its drawing on the covered monitors out
    // of the shot (ADR-0019 decision 6, I-426). Rust waits for the answer and
    // refuses the freeze if it does not come, so every path that cannot hide
    // simply does not answer.
    listen<FreezeHidePayload>('overlay://freeze-hide', async (event) => {
      const { token, rects } = event.payload;
      // A rectangle that will not convert cannot be hidden, and a freeze that
      // hid three monitors of four would put the fourth's areas in the still.
      if (physRectsToCss(rects, origin, dpr).length !== rects.length) return;
      freezeHideToken = token;
      freezeHiddenPhys = rects;
      // Svelte applies the style, then TWO animation-frame callbacks. A callback
      // runs before its frame is painted, so after the first the mask may not
      // be on screen yet; the second runs a frame later, after the frame that
      // painted it. Rust's own compositor wait comes after this answer, not
      // instead of it. Pinned by a test that steps the frames by hand.
      //
      // If `origin` or `dpr` moved during the wait, the mask moved with the
      // drawing and that move has not had its two frames, so the wait starts
      // again. Three tries: geometry that will not hold still gets no answer,
      // and no answer is Rust's refusal.
      for (let attempt = 0; ; attempt += 1) {
        if (attempt === 3) return;
        const before = `${origin[0]},${origin[1]},${dpr}`;
        await tick();
        await nextAnimationFrame();
        await nextAnimationFrame();
        // Superseded while painting: a later freeze owns the page now.
        if (freezeHideToken !== token) return;
        if (`${origin[0]},${origin[1]},${dpr}` === before) break;
      }
      // The geometry that held still may be one the rects no longer convert in.
      if (freezeHidden.length !== rects.length) return;
      try {
        await invoke('overlay_freeze_hidden', { token });
      } catch {
        // No answer is the refusal: Rust times out and does not capture.
      }
    }),
    listen<FreezeRevealPayload>('overlay://freeze-reveal', (event) => {
      // Only this freeze's own reveal. One for an earlier freeze arriving late
      // must not show what a later freeze has hidden.
      if (freezeHideToken !== null && event.payload.token !== freezeHideToken) {
        return;
      }
      freezeHideToken = null;
      freezeHiddenPhys = [];
    }),
  ]);
  void ready.then(async () => {
    try {
      const chosen = await invoke('overlay_language');
      if (isLanguage(chosen)) language = chosen;
    } catch {
      // English stays: a missing language is never a reason not to draw.
    }
    try {
      const stored = await invoke<Settings>('settings_read');
      areaOpacityPercent = stored.area_opacity_percent;
      filterStrengthPercent = stored.filter_strength_percent;
    } catch {
      // The shipped defaults stay. An unreadable setting is never a reason
      // not to draw, which is the same rule the language above follows.
    }
    await invoke('overlay_request_state');
    // Which monitor the placement chrome belongs on (`I-405`).
    //
    // `overlay://active-monitor` fires only when the answer CHANGES, and on a
    // hand launch the overlay is already in Placement before this page exists
    // (`ADR-0044`) -- so the first emission has no listener to reach and the
    // next one waits for the cursor to cross a monitor edge, which a cursor
    // sitting still never does. The armed badge draws on `activeMonitor` alone,
    // so it stayed absent until the hotkey was pressed twice.
    //
    // **A seed, not an authority.** Rust's own event wins whenever there is
    // one. See `activeMonitorReported`, which is why this is a conditional
    // assignment and not a plain one. Placed last in the mount sequence so its
    // answer is the most recent this sequence can produce.
    try {
      const active = await invoke<ActiveMonitorPayload>(
        'overlay_active_monitor',
      );
      if (!activeMonitorReported) activeMonitor = active.index;
    } catch {
      // No badge until the cursor moves, which is the behaviour this fixes and
      // is still better than a badge on a guessed monitor. Same rule as the
      // language and the settings above: a value that cannot be read is never a
      // reason not to draw.
    }
  });
  // The marks are confirmed again every second as well as after each change
  // (below): an area drawn over another, or a display change, does not always
  // come with an event this page hears.
  const confirming = setInterval(confirmMarks, 1000);
  // The watching dot's pulse: one short breath every PULSE_EVERY_MS, and
  // nothing animating in between (see `.watch-dot`).
  const pulsing = setInterval(() => {
    pulse += 1;
  }, PULSE_EVERY_MS);
  return () => {
    clearInterval(confirming);
    clearInterval(pulsing);
    void ready.then((unlisteners) => {
      for (const unlisten of unlisteners) unlisten();
    });
  };
});

/**
 * Tells the host which watching areas' marks can be seen now (roadmap 1.58,
 * `ADR-0048`'s amendment of 2026-10-31: the page measures, the reader waits
 * for its word). The host reads
 * a watch area only while its latest confirmation names it at the bounds and
 * in the overlay state it is reading in (`src-tauri/src/watch.rs`).
 *
 * The page measures because only it knows where the mark is laid out, at what
 * size in this scale and language, and what is drawn over it (#lib/mark-check).
 * Anything drawn after a mark is drawn over it (COVERS), and a freeze's mask
 * hides whole monitors.
 */
let confirmedNone = false;
/** See `overlay://drawn`. 0 until the first one: Rust's count starts at 1. */
let drawnGeneration = 0;
/** How often the watching dot pulses, in ms (2026-11-10). Measured that day
 * with the watcher's own harness on a still screen (UP-TAKE
 * `evidence/1.61-watch-dot-cost/`): a dot breathing all the time woke its
 * area about 12 times a second even with UP-TAKE kept out of captures, and
 * took an idle area from 0.25 % of a core to 1.7 % (3.1 % with UP-TAKE in
 * captures); one 0.6 s pulse every 5 s cost 0.35 %. */
const PULSE_EVERY_MS = 5_000;
/** Bumped every PULSE_EVERY_MS; each watching dot is drawn anew on it, which
 * plays its one-shot pulse once. */
let pulse = $state(0);

function confirmMarks(): void {
  const shown =
    overlayState === 'hidden'
      ? []
      : areaFrames.filter(
          (frame) => !frame.source && areaInSight(frame.sticky, overlayState),
        );
  const monitorsCss = physRectsToCss(monitors, origin, dpr);
  const marks: { id: number; rect: PhysRect }[] = [];
  for (const frame of shown) {
    if (!frame.watching) continue;
    const badge = document.querySelector(
      `.watch-badge[data-area="${frame.id}"]`,
    );
    const dot = badge?.querySelector('.watch-dot');
    if (!badge || !dot) continue;
    // Whatever is drawn after the badge is drawn over it: later areas, every
    // area's outside controls, the menu, the coach (review of #154, round 20,
    // found menus and controls missing when only areas were counted). And a
    // freeze's mask hides whole monitors.
    const above = [
      ...[
        ...document.querySelectorAll(
          COVERS.map((name) => `.${name}`).join(', '),
        ),
      ]
        .filter(
          (element) =>
            !badge.contains(element) &&
            (badge.compareDocumentPosition(element) &
              Node.DOCUMENT_POSITION_FOLLOWING) !==
              0,
        )
        .map((element) => element.getBoundingClientRect()),
      ...freezeHidden,
    ];
    if (
      markSeen(
        dot.getBoundingClientRect(),
        badge.getBoundingClientRect(),
        monitorsCss,
        above,
      )
    ) {
      const view = areas.find((area) => area.id === frame.id);
      if (view) marks.push({ id: frame.id, rect: view.rect });
    }
  }
  // Nothing to say twice: an empty answer once is enough until one changes.
  if (marks.length === 0 && confirmedNone) return;
  confirmedNone = marks.length === 0;
  void invoke('overlay_confirm_marks', {
    state: overlayState,
    marks,
    generation: drawnGeneration,
  }).catch(() => {});
}

// After every change to what is drawn, once it has been laid out.
$effect(() => {
  void [
    areaFrames,
    overlayState,
    monitors,
    origin,
    dpr,
    language,
    freezeHidden,
  ];
  // After Svelte has updated the DOM: reading the boxes lays them out, so no
  // animation frame is needed (and the freeze tests count those).
  void tick().then(confirmMarks);
});
</script>

<svelte:window onkeydown={onKeydown} />

<!-- No `cursor` style here, deliberately. This element carried one until
     ADR-0025: a click-through window receives no `WM_SETCURSOR`, so a CSS cursor
     on the overlay never applied at any position. Cursor feedback is a narrow
     `SetSystemCursor` override on the Rust side instead. -->
<main
  class="overlay"
  class:active={showsTint(overlayState)}
  style={overlayStyle}
>
  <!-- The frozen stills, first in the DOM so every piece of chrome below draws
       over them. Each one covers exactly its own monitor: a single desktop-wide
       image would be wrong on any mixed-DPI rig, and F-13's rule is that overlay
       content is positioned per-monitor and never against the virtual desktop.

       `draggable={false}` because a native image drag inside the overlay would
       hand the WebView a gesture the placement hook has already claimed. -->
  {#each stillFrames as still (still.url)}
    <img
      class="frozen-still"
      src={still.url}
      alt=""
      draggable={false}
      style="left: {still.frame.x}px; top: {still.frame.y}px; width: {still
        .frame.width}px; height: {still.frame.height}px"
    />
  {/each}

  {#if showsTint(overlayState)}
    {#each frames as frame, i (`${frame.x},${frame.y},${frame.width},${frame.height}`)}
      <div
        class="monitor-frame"
        style="left: {frame.x}px; top: {frame.y}px; width: {frame.width}px; height: {frame.height}px"
      >
        <!-- What the next drag will make (ADR-0018 §3). Nothing is shown when
             nothing is armed: absence means Default, and a permanent label
             naming the resting state is the "which mode am I in?" noise the
             design avoids. This indicator is the thing that buys down the cost
             of having transient mode state at all, so it is deliberately loud.

             On the cursor's monitor ONLY (F-13). Shown on all of them at once —
             as the first cut did — it reads as "every screen is armed" and
             buries the single fact it exists to convey. -->
        {#if armed && i === activeMonitor}
          <span class="armed-badge">{labels[armed]}</span>
        {/if}
        <!-- FROZEN goes on every monitor THAT IS SHOWING A STILL, and the
             qualifier is the whole of it. The armed badge above is one fact
             about the next gesture, so repeating it reads as "every screen is
             armed" (F-13). Frozen is a fact about *each screen*: a screen whose
             still is indistinguishable from live content — a static desktop —
             has no other cue that it is frozen, so omitting it on a frozen
             monitor is as wrong as showing it on a live one.

             **This asked `stills.length > 0` until 2026-08-05**, which was
             correct for exactly as long as a freeze covered the whole desktop.
             ADR-0026's third amendment narrows it to the cursor's monitor, and
             a count would then have printed "frozen" over three live screens —
             inverting the amendment's own *Honesty at the boundary* argument,
             which is that the others visibly stay live. -->
        {#if frozenFrames.has(frameKey(frame))}
          <span class="frozen-badge">{text(language, 'overlay.frozen')}</span>
        {/if}
      </div>
    {/each}
  {/if}

  {#if overlayState !== 'hidden'}
    {#each areaFrames as area (area.id)}
      <!-- One answer for the whole of an area: its body and all of its
           outside chrome. The ninth review of roadmap 1.47 found the close
           control, the bar and the handles outside this rule: an area that
           paused while the pointer was on it lost its body and kept its
           chrome until the next hover report. -->
      {@const inSight = areaInSight(area.sticky, overlayState)}
      {#if !area.source && inSight}
        <div
          class="area"
          class:waiting={area.sticky === 'paused'}
          class:hovered={area.hovered}
          class:pinned={area.layer !== 'auto'}
          class:filter={area.kind === 'filter'}
          class:watch={area.kind === 'watch'}
          class:held={area.held}
          class:label-low={area.held && closeIsInside(area)}
          class:label-above={area.held && pausedLabelPlace(area).above}
          class:with-status={area.watching || area.held}
          style="transform: translate3d({area.rect.x}px, {area.rect.y}px, 0); width: {area
            .rect.width}px; height: {area.rect.height}px"
        >
          {#if pins.get(area.id)}
            <!-- The Snipaste pin (ADR-0014 §6). The bytes arrive over the
                 uptake-area:// scheme, not the IPC bridge — see `captures`.
                 `draggable={false}` because the overlay owns the mouse in
                 placement and a native image drag would fight the hook. -->
            <img
              class="pin"
              src={pins.get(area.id)}
              alt=""
              draggable={false}
            />
          {/if}
          <!-- The magnification (§3.4). Shown only above natural size, where
               there is something to report: at 1× the area is the live screen
               and a "1×" badge would be chrome asserting a fact the user can
               already see. It is what makes scrolling back discoverable, which
               matters more here than for the frozen badge, because a magnified still
               of a static desktop is indistinguishable from the desktop.

               ✅ **`I-289` is DISSOLVED here rather than fixed, and the
               difference is why this condition is unchanged.** That row is open
               because this test is on `zoom` with none on `kind`, so an
               `Upscale` area, born at 2× under roadmap 1.24, showed a
               permanent `2x` badge advertising a scroll gesture `zoom_by`
               refuses in both directions. Roadmap 1.29 makes `Upscale` natural
               (ADR-0031), so `area.zoom > 1` is false for it, the badge never
               renders, and the `kind` guard the row asked for is not needed.
               The row said so itself: *"do not fix this directly"*.

               ⚠️ **The latent shape survives**: this still reports a factor and
               says nothing about whether the gesture that changes it is
               offered. A future type born magnified and refusing the scroll
               brings `I-289` straight back. It is not guarded here because the
               guard would have no case to cover today, and a control that
               cannot go red is this repository's `UT-F-75`. -->
          <!-- Roadmap 1.26: an OCR area renders what the engine read, in
               place. Not a badge and not an overlay on a pinned image -- an
               OCR area holds no pixels of its own (`recognises_on_create` is
               deliberately not `captures_on_create`), so this text sits over
               the live screen the area is drawn on.

               Guarded on the entry existing rather than on `area.kind`, and
               that is the narrower of the two on purpose: converting an area
               away from `Ocr` leaves its recognition in this map until Rust
               says otherwise, and keying on the kind would blank the text a
               frame before the store agrees. The entry is dropped when the
               area goes (see the areas listener) and replaced when a new
               recognition lands. -->
          {#if recognitions.get(area.id)}
            {@const recognition = recognitions.get(area.id)}
            {#if recognition}
              <!-- `use:overflowFade` sets `data-overflowing`, which the
                   stylesheet turns into a fade at the bottom edge. The panel
                   cannot be scrolled -- it is `pointer-events: none` like every
                   other piece of chrome (ADR-0016) -- so a message longer than
                   its area used to be silently cut off and looked identical to
                   a complete one. The founder hit that at the rig on
                   2026-09-03 and could only report the first line of an error
                   (BACKLOG.md I-353). The fade does not make the rest
                   reachable; resizing the area does. It says there is a rest. -->
              {#if area.ocrBehaviour === 'in_place'}
                <!-- Roadmap 1.41, ADR-0046: the screen under the area stays
                     visible. Each word gets a faint mark where it sits, and a
                     selection is one connected band per line (Samsung's text
                     selection is the founder's reference). Every element is
                     `pointer-events: none`: the hook selects, in Rust, and the
                     page only draws what it is told. -->
                {#if recognition.status === 'text'}
                  {#each ocrWordBoxes(recognition.words, dpr, AREA_BORDER_CSS) as box, index (index)}
                    <span
                      class="ocr-word"
                      style="transform: translate({box.x}px, {box.y}px); width: {box.width}px; height: {box.height}px"
                    ></span>
                  {/each}
                  {#each ocrSelectionBands(recognition.words, ocrSelections.get(area.id) ?? null, dpr, AREA_BORDER_CSS) as band, index (index)}
                    <span
                      class="ocr-band"
                      style="transform: translate({band.x}px, {band.y}px); width: {band.width}px; height: {band.height}px"
                    ></span>
                  {/each}
                  {#each ocrSelectionHandles(recognition.words, ocrSelections.get(area.id) ?? null, dpr, AREA_BORDER_CSS, SELECTION_HANDLE_REACH) as handle (handle.end)}
                    <span
                      class="ocr-handle {handle.end}"
                      style="transform: translate({handle.x}px, {handle.y}px); width: {handle.size}px; height: {handle.size}px"
                    ></span>
                  {/each}
                {:else}
                  <!-- Reading, nothing found, or a problem: a small label in
                       the corner rather than a panel over the screen, which
                       in-place reading exists not to cover. -->
                  <span
                    class="ocr-status"
                    class:problem={recognition.status === 'unavailable' ||
                      recognition.status === 'failed'}
                  >
                    {ocrLine(language, recognition)}
                  </span>
                {/if}
              {:else}
                <div
                  class="ocr"
                  class:working={recognition.status === 'working'}
                  class:problem={recognition.status === 'unavailable' ||
                    recognition.status === 'failed'}
                  use:overflowFade
                >
                  {ocrLine(language, recognition)}
                </div>
              {/if}
            {/if}
          {/if}
          {#if area.zoom > 1}
            <span class="zoom-badge">{formatZoom(area.zoom)}</span>
          {/if}
          {#if flashes.has(area.id)}
            <!-- Acknowledges a completed Copy or Save. `{#key}` on the nonce
                 recreates the element, which is what restarts the animation
                 when the same action runs twice — otherwise the second Copy
                 would be as silent as no Copy at all.

                 `onanimationend` drops the entry, and that is a fix rather than
                 tidiness. A flash is a one-shot *event*, but `flashes` stored it
                 as durable state that nothing ever removed — so the entry
                 outlived its meaning and any remount of this div replayed the
                 animation. The div remounts on every drag, because `{#if
                 !area.source}` above stops rendering an area while it is being
                 dragged (the preview is the area for the duration). Net effect,
                 reported from the rig 2026-07-27: once an area had been copied,
                 finishing *any* later move or resize of it fired the Copy flash
                 again, claiming an export that never happened.

                 Deleting on animation end means the entry exists for exactly as
                 long as the animation it drives, so there is nothing left to
                 replay. A remount *during* those 420 ms legitimately continues
                 the acknowledgement. -->
            {#key flashes.get(area.id)}
              <span
                class="flash"
                onanimationend={() => flashes.delete(area.id)}
              ></span>
            {/key}
          {/if}
          {#if area.layer !== 'auto'}
            <span class="layer-badge">{area.layer === 'front' ? '▲' : '▼'}</span>
          {/if}
          <!-- A sticky area (roadmap 1.47) carries a small mark, so an area
               that will move with its window can be told from one that will
               not. Paused is said in words: the area has stopped following,
               and a mark alone would not say why it sits where it does. A
               paused area is drawn in placement only (`areaInSight`). -->
          {#if area.sticky === 'following' || area.sticky === 'paused'}
            <span
              class="sticky-badge"
              class:beside-layer={area.layer !== 'auto'}
              class:paused={area.sticky === 'paused'}
            >◈{area.sticky === 'paused' ? ` ${text(language, 'area.sticky.paused')}` : ''}</span>
          {/if}
          <!-- A watch area that is reading its region shows a green dot for
               as long as it reads (roadmap 1.58, ADR-0048: "visibly marked
               while it watches"), and a paused one a grey dot (ADR-0053).
               A dot, not the word, since the maintainer's rig pass of
               2026-11-10: an area as small as two letters could not fit the
               word, so its mark was never seen and it never read. The word
               stays as the dot's name for a screen reader and a tooltip.
               Top left, the maintainer's choice of 2026-11-10, with the
               depth and sticky marks moved right of it. -->
          {#if area.watching}
            <span
              class="watch-badge"
              data-area={area.id}
              role="img"
              aria-label={text(language, 'area.watching')}
              title={text(language, 'area.watching')}
              >{#key pulse}<span class="watch-dot"></span>{/key}</span
            >
          {:else if area.held}
            <span
              class="held-badge"
              role="img"
              aria-label={text(language, 'area.held')}
              title={text(language, 'area.held')}
              ><span class="held-dot"></span></span
            >
            <!-- A paused area says which area it is (the founder, 2026-12-02):
                 its name, or its type when it has none, then the state, so
                 paused areas can be told apart. The border and glow go grey
                 with it (`.area.watch.held`). Drawn after the mark, so it is
                 on the cover list for a later area's mark. Not while a small
                 area's hover chrome is out: its resize handles and close
                 control sit where the label's row runs, and are drawn over it
                 (review of #200, round 5); it is back once the pointer
                 leaves. -->
            {#if renaming?.id !== area.id && !(!closeIsInside(area) && (area.showBar || area.showClose))}
            <span
              class="paused-label"
              class:below-close={closeIsInside(area)}
              class:flipped={pausedLabelPlace(area).left}
              class:raised={pausedLabelPlace(area).above}
              >{fill(language, 'area.paused.label', {
                name: area.name || area.label,
                state: text(language, 'area.held'),
              })}</span
            >
            {/if}
          {/if}
          <!-- The name the user gave the area (the founder, 2026-11-03), at
               its bottom left, clear of every mark along its top. Not while
               paused: the paused label carries the name, and on a small area
               the two would overlap. -->
          {#if area.name && !area.held && renaming?.id !== area.id}
            <span class="name-badge">{area.name}</span>
          {/if}
          {#if renaming?.id === area.id}
            <input
              class="rename"
              type="text"
              maxlength={NAME_LIMIT}
              spellcheck="false"
              placeholder={text(language, 'rename.placeholder')}
              bind:value={renameText}
              bind:this={renameField}
              onkeydown={onRenameKey}
              onblur={() => finishRenaming(false)}
            />
          {/if}
        </div>
      {/if}
      {#if area.showClose && inSight}
        <div
          class="close"
          style="transform: translate3d({area.close.x}px, {area.close.y}px, 0); width: {area
            .close.width}px; height: {area.close.height}px"
        >
          ×
        </div>
      {/if}
      <!-- The grab bar and the outside resize handles (roadmap 1.17(b2),
           ADR-0028). Both are positioned from rectangles Rust hit-tests, never
           from a layout computed here, for the reason `.close` gives, except
           that getting the bar wrong fails *silently*: a bar drawn where it
           cannot be grabbed is an area that just refuses to move.

           `area.bar` is null when neither placement fits on a screen, which is
           a real state rather than an error, so the guard is on the rectangle
           and not only on `showBar`. `area.handles` is empty for any area at or
           above `CHROME_INSIDE_SPAN`, because a large area resizes from the
           bands on its own border, so this loop draws nothing in the common
           case. -->
      {#if area.showBar && area.bar && inSight}
        <div
          class="grab-bar"
          style="transform: translate3d({area.bar.x}px, {area.bar.y}px, 0); width: {area
            .bar.width}px; height: {area.bar.height}px"
        >
          <span class="grab-bar-label">{area.label}</span>
        </div>
      {/if}
      {#if area.showBar && inSight}
        {#each area.handles as handle, index (index)}
          <div
            class="outside-handle"
            style="transform: translate3d({handle.x}px, {handle.y}px, 0); width: {handle.width}px; height: {handle.height}px"
          ></div>
        {/each}
      {/if}
    {/each}
  {/if}

  {#if selectionFrame}
    <div
      class="selection"
      style="transform: translate3d({selectionFrame.x}px, {selectionFrame.y}px, 0); width: {selectionFrame.width}px; height: {selectionFrame.height}px"
    ></div>
  {/if}

  <!-- The first-run coach, drawn before the menu so an open menu paints over
       it, which matches the precedence the hook gives the two presses. -->
  {#if coach}
    <Coach
      {language}
      {coach}
      {origin}
      {dpr}
      report={(generation, panel, next, skip) =>
        void reportCoachLayout(invoke, generation, panel, next, skip)}
    />
  {/if}

  {#if menuFrame}
    <div
      class="menu"
      style="left: {menuFrame.rect.x}px; top: {menuFrame.rect.y}px; width: {menuFrame
        .rect.width}px; height: {menuFrame.rect.height}px"
    ></div>
    {#each menuFrame.items as item (item.label)}
      <div
        class="menu-item"
        class:hovered={item.hovered}
        class:disabled={item.disabled}
        class:open={item.open}
        style="left: {item.rect.x}px; top: {item.rect.y}px; width: {item.rect
          .width}px; height: {item.rect.height}px"
      >
        <span class="tick">{item.checked ? '✓' : ''}</span>
        <span class="label">{item.label}</span>
        <span class="arrow">{item.parent ? '▸' : ''}</span>
      </div>
    {/each}
    <!-- The child list is drawn after the parent's rows so it paints over
         them, and the order matches `menu_hit`, which tests the child list
         first for the same reason.

         This said "it opens flush beside the panel rather than inside it, so
         today nothing overlaps". Measured false: below about 2x the menu width
         of monitor space the left-flip clamps the child list into the parent's
         rectangle. Unreachable on real hardware, but the paint order is what
         decides the result there, not a tidiness preference. See `menu_hit`. -->
    {#if menuFrame.child}
      <div
        class="menu"
        style="left: {menuFrame.child.rect.x}px; top: {menuFrame.child.rect
          .y}px; width: {menuFrame.child.rect.width}px; height: {menuFrame.child
          .rect.height}px"
      ></div>
      {#each menuFrame.child.items as item (item.label)}
        <div
          class="menu-item"
          class:hovered={item.hovered}
          class:disabled={item.disabled}
          style="left: {item.rect.x}px; top: {item.rect.y}px; width: {item.rect
            .width}px; height: {item.rect.height}px"
        >
          <span class="tick">{item.checked ? '✓' : ''}</span>
          <span class="label">{item.label}</span>
          <!-- Empty, and present on purpose: `.label` is `flex: 1`, so a list
               whose rows omit this span lays its labels out over a different
               width from the list beside it. -->
          <span class="arrow"></span>
        </div>
      {/each}
    {/if}
  {/if}
</main>

<style>
:global(html),
:global(body) {
  margin: 0;
  padding: 0;
  background: transparent;
  overflow: hidden;
}

.overlay {
  position: fixed;
  inset: 0;
  user-select: none;
  cursor: default;
}

/* PLACEMENT: UP-TAKE has input focus (ADR-0012), delivered by the global mouse
   hook (ADR-0014) rather than by an interactive window — the overlay stays
   click-through so live content underneath is never degraded. No full-surface
   fill: a flat tint over a hardware video plane punches it to solid grey, and
   placing an area over live content is the core use case. The dim comes from a
   per-monitor edge vignette below, which leaves the centre fully transparent.
   The crosshair is a global system cursor (placement.rs), not a CSS cursor —
   a click-through window receives no WM_SETCURSOR. */
.overlay.active {
  cursor: crosshair;
}

/* The per-monitor "UP-TAKE has control" signal: a thin accent frame with a very
   subtle glow (§2.1 design language), plus a dark edge vignette that fades to a
   clear centre — the "framed and focused" feel of the old tint without covering
   the content being placed over. Drawn per monitor rather than around the whole
   desktop so it never lands in a dead zone between monitors (F-13). Purely an
   indicator — never intercepts input. */
.monitor-frame {
  position: absolute;
  box-sizing: border-box;
  border: 1.5px solid rgba(120, 180, 255, 0.55);
  border-radius: 6px;
  box-shadow:
    0 0 8px rgba(120, 180, 255, 0.35),
    inset 0 0 2px rgba(120, 180, 255, 0.35),
    inset 0 0 110px rgba(0, 0, 0, 0.32);
  pointer-events: none;
}

/* A persistent area (ADR-0009): a solid accent border over live content, with a
   faint fill so an empty region is still discernible against a busy desktop.
   Task 1.6 ships the Default type only (R-17); per-area chrome and the input
   routing that makes it interactive land in 1.6c. Never intercepts input — the
   overlay is click-through and stays that way. */
/* The alphas are the shipped ones multiplied by `--area-solidity`, which is
   `1` at the setting's default -- so the approved look is what an untouched
   install draws, and `appearance.test.ts` is what holds that. The fallback in
   each `var()` is the same `1`, so a frame drawn before the setting has been
   read is the approved look too rather than a transparent one. Alpha above 1
   clamps, which is what lets the top of the slider be fully solid. */
.area {
  left: 0;
  top: 0;
  position: absolute;
  box-sizing: border-box;
  border: 1.5px solid rgba(120, 180, 255, calc(0.9 * var(--area-solidity, 1)));
  border-radius: 4px;
  background: rgba(120, 180, 255, calc(0.06 * var(--area-solidity, 1)));
  box-shadow: 0 0 6px rgba(120, 180, 255, calc(0.3 * var(--area-solidity, 1)));
  pointer-events: none;
}

/* An area being moved or resized is not drawn at its old position at all — the
   dashed preview *is* the area for the duration of the gesture, so there is
   exactly one rectangle on screen per area at every moment. A leftover outline
   was tried first and still read as a second thing to look at. Nothing is
   stored to undo: the source is derived from the live gesture, so cancelling or
   interrupting a drag brings the area straight back where it was. */

/* The hovered area: brighter, so which area a press will grab is visible before
   the button goes down. The cursor shape says *what* the press will do (move,
   resize, dismiss); that half is a system cursor set by placement.rs, because a
   click-through window receives no WM_SETCURSOR.

   This said "in Placement" until 2026-08-14 and had been false since task
   1.17(a) gave Living its own move and resize. It is the fourth member of a
   class three of whose members were corrected one commit earlier, found by the
   independent review of #56 enumerating the class rather than trusting the
   count. The rule now: this class is applied whenever an area is hovered AND a
   press on it would be honoured, which is what `chromeOnly` withholds. */
.area.hovered {
  border-color: rgba(160, 210, 255, 1);
  background: rgba(120, 180, 255, calc(0.12 * var(--area-solidity, 1)));
  box-shadow: 0 0 10px rgba(120, 180, 255, calc(0.5 * var(--area-solidity, 1)));
}

/* A Filter area (PRODUCT-VISION §3.1, key `F`): a warm translucent wash that
   takes the glare off whatever sits underneath it. Passive and pass-through by
   model default, so the user goes on working under it and nothing here is a
   click target.

   The border stays, and stays visible, for one reason. A pass-through area the
   user cannot see is one they cannot aim at, and the border and the close
   control are the whole of its handle: task 1.17(b) already made chrome
   grabbable for a pass-through area (`interactive_area_handle_at`), so a Filter
   area resizes and dismisses in LIVING today. What it cannot do is MOVE, since
   `Handle::Body` is the move grab and the body is what passes through, and
   1.17(b2)'s control bar is the row that fixes that. Amber rather than the
   accent blue so the two built types
   are told apart at a glance, which is §2.1's per-type theming in its smallest
   form.

   ✅ **The strength is the user's since roadmap 1.14**, which is what this
   paragraph said was owed: `--filter-alpha` is the *How strong a Filter area
   is* row, and its default is the `0.16` that was written here. The border and
   the glow are deliberately NOT scaled with it -- the wash is what the setting
   is about, and an area whose border faded with its fill would lose the handle
   `ADR-0028` makes load-bearing. */
.area.filter {
  border-color: rgba(255, 186, 110, 0.85);
  background: rgba(255, 170, 80, var(--filter-alpha, 0.16));
  box-shadow: 0 0 6px rgba(255, 170, 80, 0.25);
}

/* Hover feedback has to survive the type, so this rule carries both. Written as
   a third rule rather than by reordering the two above it: `.area.hovered` and
   `.area.filter` have equal specificity, so whichever came second would win
   silently and the loser would become dead CSS that no test covers. */
.area.filter.hovered {
  border-color: rgba(255, 205, 145, 1);
  /* 1.5x the resting wash, which is what `0.24` was to `0.16`. */
  background: rgba(255, 170, 80, calc(1.5 * var(--filter-alpha, 0.16)));
  box-shadow: 0 0 10px rgba(255, 170, 80, 0.45);
}

/* A Watch area (roadmap 1.58, key `W`): green, so it reads as its own type at a
   glance. Pass-through like a Filter, with no wash: it watches what is under
   it and must not change how that looks. */
.area.watch {
  border-color: rgba(120, 225, 170, 0.85);
  background: none;
  box-shadow: 0 0 6px rgba(100, 210, 150, 0.25);
}

/* Hover survives the type, as for `.area.filter.hovered` above. */
.area.watch.hovered {
  border-color: rgba(160, 240, 195, 1);
  box-shadow: 0 0 10px rgba(100, 210, 150, 0.45);
}

/* The watching mark: present exactly while the area reads its region. */
/* Kept inside the area, clipped at its end so the dot shows first. The page
   tells the host which marks it can see (confirmMarks, #lib/mark-check): a
   dot cut off by a small area, off the desktop, or under anything the page
   draws above it (COVERS) or a freeze's mask is not seen, and the host does
   not read that area (watch.rs `confirm`, review of
   #154 rounds 14 to 19). Pinned by watch-badge-css.test.ts. */
.watch-badge,
.held-badge {
  position: absolute;
  left: 1px;
  top: 1px;
  max-width: calc(100% - 2px);
  max-height: calc(100% - 2px);
  overflow: hidden;
  line-height: 0;
}

/* The dot is a drawn 6px box, not a glyph: its box is exactly what is drawn,
   so markSeen's "wholly inside the badge" holds whatever the fonts. (A glyph
   dot's box was the fallback font's whole glyph, taller than its badge, and
   no watch area read on a real screen until that was fixed on 2026-11-03.)
   Pinned by watch-badge-css.test.ts. */
.watch-dot,
.held-dot {
  display: block;
  width: 6px;
  height: 6px;
  /* No rounded corners and no shadow: both draw through a rounded clip
     whose edge falls on a different part of a physical pixel at each fractional
     scale (the badge sits 1 CSS px in, 1.5 device pixels at 150 %), and idle
     and pulsing dots rasterised differently, leaving stray light pixels at the
     dot's top and left (the maintainer's rig, 2026-11-19, which measured it:
     tools/bar-harness/dot-check.mjs). The circle is a radial gradient in the
     box instead, centred in the box as it is snapped to the screen's pixels,
     so it is round at every scale and the same in both states. */
}

/* Two states that must not be confused (the maintainer, 2026-11-10: "keep
   it subtle and make sure the UX stays great"). Watching: a filled green dot
   that takes one soft breath every five seconds (PULSE_EVERY_MS), alive but
   quiet. Paused: a hollow grey ring that holds still. Fill, colour and
   motion all differ, so neither colour nor motion alone has to carry the
   meaning. Only the fill's alpha moves (a registered --dot-alpha, not the
   element's opacity), so the dot's box, which markSeen measures, never
   changes. ONE-SHOT, not infinite, and that is measured, not taste: an
   animation that runs all the time makes the screen under the dot change
   every frame, which woke its watch area about 12 times a second on a still
   screen (evidence/1.61-watch-dot-cost/). Between pulses nothing animates. */
.watch-dot {
  /* A filled green dot inside a dark ring 1 px wide, so it shows on any
     background and its box is exactly what is drawn (markSeen measures the
     box). */
  background: radial-gradient(
    circle closest-side,
    rgb(110 230 160 / var(--dot-alpha)) 0,
    rgb(110 230 160 / var(--dot-alpha)) 1.9px,
    rgb(49 104 72 / var(--dot-alpha)) 2.2px,
    rgb(49 104 72 / var(--dot-alpha)) 2.7px,
    rgb(49 104 72 / 0) 3px
  );
  animation: watch-breathe 0.6s ease-in-out 1;
}

.held-dot {
  /* A hollow ring: light grey outside, dark inside, dark centre. */
  background: radial-gradient(
    circle closest-side,
    rgba(0, 0, 0, 0.35) 0,
    rgba(0, 0, 0, 0.35) 0.5px,
    rgba(40, 40, 40, 0.75) 0.8px,
    rgba(40, 40, 40, 0.75) 1.2px,
    rgb(190, 190, 190) 1.5px,
    rgb(190, 190, 190) 2.7px,
    rgba(190, 190, 190, 0) 3px
  );
}

/* The breath animates the dot's own alpha, a registered number the gradient
   reads, and NOT the element's opacity. An opacity animation lifts the dot onto
   a compositing layer for as long as it runs, and a layer is rasterised at its
   own fractional offset, so the dot looked different while it breathed than
   while it rested (the maintainer's rig, 2026-11-19; measured by
   tools/bar-harness/dot-check.mjs). The alpha is repainted in place, in the
   same pixels the resting dot is, and the box never changes. */
@property --dot-alpha {
  syntax: '<number>';
  inherits: false;
  initial-value: 1;
}

@keyframes watch-breathe {
  0%,
  100% {
    --dot-alpha: 1;
  }
  50% {
    --dot-alpha: 0.45;
  }
}

/* Windows' "show animations" switched off: the dot holds still and stays
   green and filled, which still tells it apart from the hollow grey ring. */
@media (prefers-reduced-motion: reduce) {
  .watch-dot {
    animation: none;
  }
}

/* A paused area (ADR-0053; the founder, 2026-12-02): the border and the outer
   glow go a neutral grey that reads on a light and on a dark background, in
   place of the type's colour, and a hovered one a lighter grey. After the
   type's and the hover's own rules, which have the same specificity. */
.area.watch.held {
  border-color: rgba(150, 150, 150, 0.9);
  box-shadow: 0 0 6px rgba(150, 150, 150, 0.35);
}

.area.watch.held.hovered {
  border-color: rgba(190, 190, 190, 1);
  box-shadow: 0 0 10px rgba(170, 170, 170, 0.5);
}

/* Its label, at the top left beside the grey ring. A dark pill under light
   text, so it is legible over any background. */
.paused-label {
  position: absolute;
  left: 12px;
  top: 1px;
  max-width: 240px;
  box-sizing: border-box;
  overflow: hidden;
  text-overflow: ellipsis;
  padding: 1px 5px;
  border-radius: 3px;
  background: rgba(28, 30, 34, 0.78);
  font: 600 10px/1.3 system-ui, sans-serif;
  color: rgba(225, 228, 232, 0.96);
  white-space: nowrap;
  pointer-events: none;
}

/* The hover draws the close control in the area's top right corner, 18 px
   tall, over the label's row on an area large enough to carry it inside, so
   the label drops to the row below it (review of #200, round 4). */
.paused-label.below-close {
  left: 4px;
  top: 20px;
}

/* Near its monitor's right edge, outside the area on its left, right-aligned,
   so it stays on screen (pausedLabelFlips). */
.paused-label.flipped {
  left: auto;
  right: calc(100% + 4px);
}

/* Near its monitor's bottom edge, above the area (pausedLabelPlace). */
.paused-label.raised {
  top: auto;
  bottom: calc(100% + 4px);
}

/* The depth and sticky marks go below it, so they do not overlap. */
.area.held .layer-badge,
.area.held .sticky-badge {
  top: 17px;
}

.area.held.label-low .layer-badge,
.area.held.label-low .sticky-badge {
  top: 38px;
}

/* With the label above the area (near its monitor's bottom edge) the marks
   keep their own place at the top, which the label no longer uses, rather
   than moving down past the screen (review of #210, round 3). After the two
   rules above, which have the same specificity. */
.area.held.label-above .layer-badge,
.area.held.label-above .sticky-badge {
  top: 2px;
}

/* The depth and sticky marks sit right of the status dot when the area has
   one, so the three never overlap. */
.area.with-status .layer-badge,
.area.with-status .sticky-badge {
  left: 12px;
}

.area.with-status .sticky-badge.beside-layer {
  left: 26px;
}

/* The area's name (the founder, 2026-11-03), at its bottom left: clear of the
   depth, sticky and watching marks along the top. */
.name-badge {
  position: absolute;
  left: 4px;
  bottom: 3px;
  max-width: calc(100% - 8px);
  overflow: hidden;
  text-overflow: ellipsis;
  font: 600 11px/1.2 system-ui, sans-serif;
  color: rgba(235, 238, 240, 0.92);
  text-shadow: 0 0 3px rgba(0, 0, 0, 0.85);
  white-space: nowrap;
  pointer-events: none;
}

/* The name field, over the area's top left while the user names it. Right
   of the status dot, which it would otherwise cover: a watch area whose mark
   is covered is not read (2026-11-10). */
.rename {
  position: absolute;
  left: 10px;
  top: 4px;
  width: min(220px, calc(100% - 8px));
  box-sizing: border-box;
  padding: 4px 7px;
  border: 1px solid rgba(120, 180, 255, 0.85);
  border-radius: 5px;
  background: rgba(18, 20, 24, 0.95);
  color: rgba(240, 242, 244, 1);
  font: 12px/1.2 system-ui, sans-serif;
  outline: none;
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.45);
}

/* A pinned tier (ADR-0013) is a state the user set and must be able to see; an
   `Auto` area shows nothing, since that is the default and marking it would be
   noise on every area. */
.layer-badge {
  position: absolute;
  left: 4px;
  top: 2px;
  font: 11px/1 system-ui, sans-serif;
  color: rgba(160, 210, 255, 0.95);
  text-shadow: 0 0 3px rgba(0, 0, 0, 0.8);
}

/* A paused area, which is drawn in placement only: its window is away, so it
   is dimmed to say it is waiting and not showing anything live. */
.area.waiting {
  opacity: 0.45;
}

/* The sticky mark sits where the depth mark does, and one place to the right
   when the area has both. Paused is amber: the one state here that means the
   area is not doing what it was asked to. */
.sticky-badge {
  position: absolute;
  left: 4px;
  top: 2px;
  font: 11px/1 system-ui, sans-serif;
  color: rgba(160, 210, 255, 0.95);
  text-shadow: 0 0 3px rgba(0, 0, 0, 0.8);
  white-space: nowrap;
}

.sticky-badge.beside-layer {
  left: 18px;
}

.sticky-badge.paused {
  color: rgba(255, 196, 96, 0.98);
}

/* One-shot acknowledgement that a Copy or Save landed (F-35's success half).
   A single impulse that eases out rather than a pulse or a persistent badge:
   the point is "that worked", which is over the moment it is understood, and
   anything that lingers becomes chrome on a workspace meant to stay quiet.
   `forwards` leaves it at zero opacity; it costs one invisible span. */
.flash {
  position: absolute;
  inset: 0;
  border-radius: 3px;
  background: rgba(190, 225, 255, 0.85);
  pointer-events: none;
  animation: uptake-flash 420ms cubic-bezier(0.16, 1, 0.3, 1) forwards;
}

@keyframes uptake-flash {
  from {
    opacity: 0.9;
  }
  to {
    opacity: 0;
  }
}

/* Respect the OS setting: an unexpected flash is exactly the kind of motion
   `prefers-reduced-motion` exists for. Reduced to a brief static tint that
   still answers "did it work?" without the transition. */
@media (prefers-reduced-motion: reduce) {
  .flash {
    animation-duration: 900ms;
    animation-timing-function: steps(2, end);
  }
}

/* The armed-type cue (ADR-0018 §3), per monitor like the rest of the placement
   chrome (F-13). Sized and contrasted to be noticed rather than discovered: the
   ADR's own "makes hard" section says a weak indicator turns this design back
   into the "which mode am I in?" problem at one-drag scale, so understating it
   here would be undoing the decision. */
.armed-badge {
  position: absolute;
  left: 50%;
  top: 12px;
  transform: translateX(-50%);
  padding: 4px 12px;
  border-radius: 999px;
  background: rgba(120, 180, 255, 0.92);
  color: rgba(10, 20, 35, 0.95);
  font: 600 13px/1 system-ui, sans-serif;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.45);
}

/* The FROZEN badge sits opposite the armed one — top-left against top-centre —
   so that a screen which is both armed and frozen shows two legible labels
   rather than one on top of the other. Amber rather than the armed badge's
   blue: they say different kinds of thing, and colour is the fastest way to
   tell "what the next drag makes" from "what you are looking at". */
.frozen-badge {
  position: absolute;
  left: 12px;
  top: 12px;
  padding: 4px 12px;
  border-radius: 999px;
  background: rgba(255, 190, 90, 0.94);
  color: rgba(35, 22, 5, 0.95);
  font: 600 13px/1 system-ui, sans-serif;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.45);
}

/* A frozen monitor's still, covering exactly that monitor. Behind every piece
   of chrome by DOM order rather than by z-index, so nothing has to be kept in
   sync with it as chrome is added.

   `object-fit: fill`, for the same reason the pin below uses it: the still was
   captured *at* this monitor's rectangle, so any difference from the element's
   size is a rounding artefact, and letterboxing would show it as a black band
   instead of a sub-pixel stretch. */
.frozen-still {
  position: absolute;
  object-fit: fill;
  pointer-events: none;
}

/* An OCR area's recognised text, drawn over the region it was read from
   (roadmap 1.26).

   Scrolls rather than clips or grows: the text is whatever was on screen inside
   the rectangle, and a paragraph in a small area would otherwise either spill
   over the neighbouring desktop or be silently truncated. Scrolling is the only
   one of the three that neither lies about the content nor draws outside the
   area the user claimed.

   The backdrop is the reason this is legible at all -- an OCR area holds no
   pixels of its own, so this text sits directly over whatever is underneath it,
   which is by definition a region dense with text. `pre-wrap` because the
   engine's line breaks are part of what it read: it returns blocks in
   reading order, and reflowing them would merge two columns into one sentence.

   `pointer-events: none` like every other piece of area chrome. The overlay is
   click-through (ADR-0016) and the hook hit-tests Rust-side rectangles; a DOM
   element that took the pointer would be one the hook does not know about. */
/* Roadmap 1.41, ADR-0046: an OCR area that reads in place. A word's mark is a
   faint underline so the text above it stays exactly as the app drew it; the
   selection is a translucent band over whole runs of words, one per line,
   in the areas' own blue. Both are positioned by `transform` from the area's
   inside edge, which is what `ocrWordBoxes` and `ocrSelectionBands` return. */
.ocr-word,
.ocr-band {
  position: absolute;
  left: 0;
  top: 0;
  pointer-events: none;
}
.ocr-word {
  box-shadow: inset 0 -2px 0 rgba(120, 180, 255, 0.45);
  background: rgba(120, 180, 255, 0.06);
  border-radius: 2px;
}
.ocr-band {
  background: rgba(90, 150, 255, 0.4);
  border-radius: 3px;
}
/* The selection's two handles, teardrops pointing at the corner they hang
   from, as on a phone (the founder's approved mock). */
.ocr-handle {
  position: absolute;
  left: 0;
  top: 0;
  background: rgb(90, 150, 255);
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.35);
  pointer-events: none;
}
.ocr-handle.start {
  border-radius: 50% 0 50% 50%;
}
.ocr-handle.end {
  border-radius: 0 50% 50% 50%;
}
.ocr-status {
  position: absolute;
  left: 4px;
  top: 4px;
  max-width: calc(100% - 8px);
  padding: 2px 6px;
  border-radius: 3px;
  background: rgba(12, 14, 18, 0.82);
  color: rgba(244, 246, 250, 0.96);
  font-size: 11px;
  line-height: 1.35;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  pointer-events: none;
}
.ocr-status.problem {
  color: #f3c969;
}

.ocr {
  position: absolute;
  inset: 0;
  /* `hidden`, not `auto`. `auto` rendered a scrollbar over content the user
     could not reach, because this panel is `pointer-events: none` (see the
     note above) -- an affordance that promised something the overlay's own
     interaction model forbids. `overflowFade` marks the element instead and
     the rule below fades its bottom edge, so a truncated message is visibly
     truncated. BACKLOG.md I-353. */
  overflow: hidden;
  /* The backdrop's channels, once. The fade below has to be the SAME surface
     continuing rather than a second one, so it needs this colour at a
     different alpha -- and two literals that must agree is how a later tweak
     to one of them leaves a visible seam nobody is looking for. */
  --ocr-backdrop-rgb: 12, 14, 18;
  margin: 0;
  padding: 6px 8px;
  border-radius: 3px;
  background: rgba(var(--ocr-backdrop-rgb), 0.82);
  color: rgba(244, 246, 250, 0.96);
  font-size: 12px;
  line-height: 1.35;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  pointer-events: none;
}

/* There is more text than fits. A fade rather than an ellipsis or a badge: the
   panel already sits over a region dense with text, and one more glyph in the
   corner is a thing to decode, whereas text dissolving into the bottom edge
   reads as "continues" without being read at all.

   `::after` rather than a `mask-image` on the panel: a mask would fade the
   backdrop with the text, and the backdrop is the only reason any of this is
   legible over the live screen. The gradient matches that backdrop's colour
   deliberately -- it is the same surface continuing, not a new one.

   `pointer-events: none` is inherited from `.ocr` and restated for the same
   reason it is there: ADR-0016. Nothing in this element may take the pointer.

   ⚠️ **`:global(...)` around the attribute is load-bearing, not tidiness.**
   `overflowFade` sets `data-overflowing` at run time, so the compiler cannot
   see the attribute in the markup and prunes the whole rule as unreachable --
   `vite-plugin-svelte` says so as a warning and the build still succeeds, so
   the first version of this shipped a fade that could never render. The class
   stays scoped; only the attribute test is global. */
.ocr:global([data-overflowing='true'])::after {
  content: '';
  position: absolute;
  inset: auto 0 0 0;
  height: 18px;
  border-radius: 0 0 3px 3px;
  background: linear-gradient(
    to bottom,
    rgba(var(--ocr-backdrop-rgb), 0),
    rgba(var(--ocr-backdrop-rgb), 0.94)
  );
  pointer-events: none;
}

/* Waiting for the engine. Dimmed rather than animated: the area has just been
   drawn and something is already moving on screen, and a spinner over a live
   desktop competes with the thing the user is looking at. */
.ocr.working {
  color: rgba(244, 246, 250, 0.62);
  font-style: italic;
}

/* A missing install or a failed recognition. Amber rather than red: nothing is
   broken and no data is lost, and a red panel over the desktop reads as an
   error the user has to act on immediately. */
.ocr.problem {
  color: #f3c969;
}

/* An area's captured pixels, filling the area exactly.

   Three callers, and as of roadmap 1.29 they fall into two groups rather than
   three. Captured *at* the area's rectangle, so `fill` is a 1:1 draw and does
   no scaling: a Screenshot area's pin (ADR-0014 §6), and an Upscale area's
   sharpened still (ADR-0031). Captured at a SMALLER rectangle inside it, so
   `fill` performs the magnification on the GPU rather than by resampling any
   pixels on the Rust side: a zoomed Default area (§3.4).

   This said "Three callers now" with Upscale in the magnified group until
   roadmap 1.29, which is what the founder reversed: an Upscale area covers the
   same region of screen at the same size and what changes is fidelity. **The
   element and this rule are unchanged by that** -- the enhancement happens in
   Rust before the bytes are encoded, so the frontend draws a sharpened pin
   exactly as it draws any other one and knows nothing about it. That is the
   whole reason 1.29 touched almost no frontend code.

   `fill` rather than `contain` for all three. The two rectangles always share
   an aspect ratio (the source is each extent divided by the same factor, and by
   1 in the unscaled cases), so `contain` would never letterbox on purpose, only
   on a rounding difference, which it would hide instead of showing. */
.pin {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: fill;
  border-radius: 3px;
  pointer-events: none;
  user-select: none;
}

/* The magnification (§3.4). Deliberately quieter than `.frozen-badge`: that one
   reports a state of the whole screen and has to be found, this one sits inside
   an area the user is looking at directly. Bottom-right, because the close
   control owns the top-right and the resize bands own the edges. */
.zoom-badge {
  position: absolute;
  right: 6px;
  bottom: 6px;
  padding: 2px 8px;
  border-radius: 999px;
  background: rgba(20, 20, 24, 0.72);
  color: rgba(255, 255, 255, 0.92);
  font: 600 12px/1 system-ui, sans-serif;
  pointer-events: none;
  user-select: none;
}

/* The grab bar (ADR-0028 D1/D3): the move target for an area whose body is not
   one. Positioned from Rust's rectangle for the same reason `.close` is.

   `overflow: hidden` on a bar that is exactly as wide as its area is doing real
   work rather than tidying: the bar inherits the area's width, an area may be
   10 px across, and a label wider than its bar would otherwise paint over the
   user's screen beside an area it does not belong to.

   Deliberately NOT a click target in CSS. `pointer-events: none` is on every
   piece of chrome in this file because the overlay is click-through in every
   visible state (ADR-0016) and the global hook owns input; a `pointer-events`
   value here would change nothing and would suggest the DOM was consulted. */
.grab-bar {
  left: 0;
  top: 0;
  position: absolute;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  justify-content: center;
  overflow: hidden;
  border-radius: 3px;
  background: rgba(120, 180, 255, 0.85);
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.45);
  pointer-events: none;
  user-select: none;
}

/* The type label. `1` line-height with the flex centring above rather than a
   line-height that has to match the bar's height: `UT-F-77`'s menu defect was a
   `font: 13px/1` against a fixed-height row cropping every descender, and this
   is the same shape of element. The bar's height arrives from Rust in PHYSICAL
   pixels divided by one `devicePixelRatio` (ADR-0011), so it is not a constant
   this file may reason about. */
.grab-bar-label {
  font: 600 11px/1 system-ui, sans-serif;
  color: rgba(12, 24, 40, 0.95);
  white-space: nowrap;
  padding: 0 4px;
}

/* The outside resize handles (ADR-0028 D4), on the four edge midpoints of an
   area below `CHROME_INSIDE_SPAN`. Drawn rather than left invisible: an inside
   resize band coincides with the area's own border, so it needs no mark of its
   own, while these float in the space beside the area and would otherwise be
   rectangles that resize it for reasons nothing on screen explains.

   Smaller than the rectangle Rust hit-tests, and that is the one place in this
   file where drawn and grabbable differ on purpose. The hit target is the full
   18 px square; four solid 18 px blocks around a 20 px area would be more
   chrome than area. The inset is inward on every side, so the drawn mark is
   always strictly inside its own target, so a cursor on the mark is always on the
   handle, which is the direction that must not fail. */
.outside-handle {
  left: 0;
  top: 0;
  position: absolute;
  box-sizing: border-box;
  border-radius: 2px;
  background: rgba(120, 180, 255, 0.9);
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.45);
  pointer-events: none;
  transform-origin: center;
  border: 5px solid transparent;
  background-clip: content-box;
}

/* The close control. Positioned from the rectangle Rust hit-tests — never from
   a layout computed here — so what is drawn and what is clickable are the same
   rectangle by construction. Revealed on hover only: a persistent ✕ on every
   area would be permanent clutter over the user's screen. */
.close {
  left: 0;
  top: 0;
  position: absolute;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  justify-content: center;
  font: 14px/1 system-ui, sans-serif;
  color: rgba(255, 255, 255, 0.95);
  background: rgba(190, 70, 80, 0.9);
  /* Uniformly rounded rather than tucked into a corner: on a small area this
     control sits *outside* the area, and at whichever of the four corners is
     actually on a monitor, so it has no fixed corner to be shaped for. */
  border-radius: 3px;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.5);
  pointer-events: none;
}

/* The live selection box while dragging out a new area: a dashed rubber-band so
   it reads as in-progress rather than committed. Fed from the mouse hook via the
   poll at ~60 Hz. */
.selection {
  left: 0;
  top: 0;
  /* The one element that moves every frame during a drag, so it is the one that
     gets promoted: will-change keeps it on its own compositor layer, and a move
     then costs a composite instead of a layout of the whole overlay. Applied
     here and nowhere else — promoting every area would trade that layout cost
     for GPU memory proportional to how many areas exist. */
  will-change: transform;
  position: absolute;
  box-sizing: border-box;
  border: 1.5px dashed rgba(150, 200, 255, 0.95);
  border-radius: 4px;
  background: rgba(120, 180, 255, 0.12);
  pointer-events: none;
}

/* The per-area menu (ADR-0013). Drawn here, hit-tested in placement.rs against
   the same rectangles — the overlay is click-through, so this is a picture of a
   menu that Rust makes behave like one. Rows are absolutely positioned from the
   rects Rust sent rather than flowed inside the panel, so a row can never be
   drawn anywhere other than where a click on it is detected. */
.menu {
  position: absolute;
  box-sizing: border-box;
  background: rgba(24, 28, 36, 0.96);
  border: 1px solid rgba(120, 180, 255, 0.45);
  border-radius: 6px;
  box-shadow: 0 6px 18px rgba(0, 0, 0, 0.5);
  pointer-events: none;
}

.menu-item {
  position: absolute;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 10px;
  /* `line-height: 1.4`, not the `1` this carried until 2026-08-25. At `1` the
     line box is exactly the font size, so a 13px glyph's ascender and descender
     both overflow it -- and `.label` below sets `overflow: hidden` to get its
     ellipsis, which then clips the overflow it can see. The visible result is
     the tail of every `p`, `y` and `g` shaved off: "Copy", "Always on top" and
     "Type: Screenshot" all lose their descenders. Found on the rig 2026-08-25.

     The row's own height is unaffected -- it is absolutely positioned from the
     rect Rust sent, and the flex box centres this line inside it -- so raising
     the line box costs no layout and moves no hit target. */
  font: 13px/1.4 system-ui, sans-serif;
  color: rgba(235, 240, 250, 0.95);
  pointer-events: none;
}

.menu-item.hovered {
  background: rgba(120, 180, 255, 0.22);
}

/* A row that does nothing right now, such as "Stick to window" with no window
   under the area. Only the text dims. Rust never reports such a row hovered,
   so this rule sets no background and has nothing to win against `.hovered`. */
.menu-item.disabled {
  color: rgba(235, 240, 250, 0.38);
}

/* The row whose child list is open, drawn as the list's source. Dimmer than a
   hover on purpose: the pointer is somewhere else, and this says "the list
   beside you came from here" rather than "a click lands here". Without it the
   parent goes dark the moment the pointer crosses another row, and the open
   list sits there with nothing pointing at it.

   `:not(.hovered)` is load-bearing, not decoration. A parent row carries BOTH
   classes for the whole time the pointer rests on it -- which is the ordinary
   state, since resting there is what opens the list -- and these two rules have
   equal specificity, so without the guard the later declaration wins and the row
   DIMS from 0.22 to 0.12 at the exact moment it is pointed at. Found by round 2
   of the `1.28` review. Guarding the selector rather than reordering the file is
   deliberate: order is invisible at the point of edit, and a later tidy that
   sorts these rules alphabetically would put the defect straight back. */
.menu-item.open:not(.hovered) {
  background: rgba(120, 180, 255, 0.12);
}

.menu-item .tick {
  width: 12px;
  color: rgba(160, 210, 255, 1);
}

/* The marker on a row that opens a child list (roadmap 1.28). It sits hard
   right, where the list itself opens, and `.label` takes the slack so the two
   cannot collide on a long label. */
.menu-item .label {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.menu-item .arrow {
  width: 8px;
  text-align: right;
  color: rgba(160, 210, 255, 0.8);
}
</style>

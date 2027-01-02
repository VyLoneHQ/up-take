<script lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { onMount, tick } from 'svelte';
import { createSaveQueue } from '#lib/save-queue';
import {
  coarseValue,
  type Facts,
  languageFor,
  nudgedValue,
  type Pane,
  type PaneId,
  panes,
  type Row,
  type Settings,
} from '#lib/settings-model';
import { isLanguage, type Language, text } from '#lib/strings';

// Presentation only, the same rule the overlay page follows (architecture §1):
// `settings-model.ts` decides which rows exist and what each one does to the
// settings object, `settings.rs` decides what a setting means, and this file
// draws. The one judgement made here is when to send -- see `commit` below.

let language = $state<Language>('en');
let settings = $state<Settings | null>(null);
let facts = $state<Facts | null>(null);
let pane = $state<PaneId>('general');
let problem = $state('');
let tourArmed = $state(false);
let wasReset = $state(false);
// Reset was pressed and waits for its second press: one press must never
// undo every setting (the founder, 2026-12-25).
let resetAsks = $state(false);
/** A reset is under way: its confirmation is waiting for the defaults. */
let resetting = $state(false);
let resetButton = $state<HTMLButtonElement | null>(null);
let cancelButton = $state<HTMLButtonElement | null>(null);
// The licence files a development build does not have (I-443), and the ones
// whose licence window could not be opened: each button says which in words. Not `problem`, which
// is rendered as a settings save that failed, and opening a file saves nothing
// (review of #130, round 1).
let missingLicence = $state<string[]>([]);
let failedLicence = $state<string[]>([]);

const view = $derived(
  settings && facts ? panes(language, settings, facts) : [],
);
const showing = $derived(view.find((each) => each.id === pane) ?? view[0]);

/**
 * The one thing that writes. At most one save in flight, newest value wins.
 *
 * ⚠️ **`commit` used to `await invoke` directly**, and a slider's `input`
 * event fires on every pixel of a drag -- so a drag started dozens of
 * independent saves with nothing sequencing them, an older value could land
 * after a newer one, and `config.toml` was rewritten once per pixel. Found by
 * round 2 of `PR #105`'s independent review. `save-queue.ts` carries the
 * argument and the tests that would fail against the old shape.
 */
const save = createSaveQueue<Settings>(
  (next) => invoke('settings_write', { settings: next }),
  (reason) => {
    problem = reason;
  },
  async () => {
    // The registration may have been written or removed by that save, so the
    // fact the General pane shows about this machine is re-read rather than
    // assumed to have followed.
    facts = await invoke<Facts>('settings_facts');
  },
);

/**
 * Shows a change at once and queues it to be saved.
 *
 * **Optimistic, deliberately.** The control shows the new value immediately and
 * Rust is told after, because every one of these settings is in force the
 * moment the store is written and a control that waited for a disk write would
 * lag behind a drag. A save that could not reach the disk still takes effect
 * for this run, which is why the message is *not saved* rather than
 * *not changed*.
 */
function commit(next: Settings): void {
  // The window re-renders in the chosen language at once. The overlay and the
  // native menus cannot: Rust decides its language once per process and hands
  // out `&'static str`, so a live switch there would half-translate the tray
  // until the next restart. The row's own sentence says which is which.
  if (facts) {
    const wanted = languageFor(next.language, facts);
    if (isLanguage(wanted)) language = wanted;
  }
  settings = next;
  problem = '';
  save(next);
}

/**
 * The card position picker (3x3, laid out like a monitor): a radiogroup with
 * one tab stop. Arrow keys move the focus between cells and Enter or Space
 * chooses the focused one, as a click does; choosing writes the two stored
 * settings and so shows a sample card (`notice::preview`), which is why moving
 * the focus alone does not choose.
 */
let gridFocus = $state<number | null>(null);
function gridKey(event: KeyboardEvent, at: number): void {
  const step: Record<string, [number, number]> = {
    ArrowLeft: [0, -1],
    ArrowRight: [0, 1],
    ArrowUp: [-1, 0],
    ArrowDown: [1, 0],
  };
  const move = step[event.key];
  if (!move) return;
  event.preventDefault();
  const row = Math.min(2, Math.max(0, Math.floor(at / 3) + move[0]));
  const column = Math.min(2, Math.max(0, (at % 3) + move[1]));
  const next = row * 3 + column;
  gridFocus = next;
  const group =
    event.currentTarget instanceof HTMLElement
      ? event.currentTarget.parentElement
      : null;
  group?.querySelectorAll<HTMLElement>('[role="radio"]')[next]?.focus();
}

/**
 * A slider moves a percent a step, and ten with Ctrl held (the founder's
 * slider rule; the panel's sliders do the same). Ctrl is read from every
 * pointer and key event the slider gets, key release included, so it follows
 * Ctrl pressed or let go in the middle of a drag.
 */
let coarse = $state(false);
function followCtrl(event: PointerEvent | KeyboardEvent): void {
  coarse = event.ctrlKey;
}
function sliderKey(
  event: KeyboardEvent,
  row: Extract<Row, { shape: 'slider' }>,
): void {
  followCtrl(event);
  const direction =
    event.key === 'ArrowRight' || event.key === 'ArrowUp'
      ? 1
      : event.key === 'ArrowLeft' || event.key === 'ArrowDown'
        ? -1
        : 0;
  if (direction === 0 || !event.ctrlKey) return;
  // The browser would move it one step; Ctrl moves it to the next ten.
  event.preventDefault();
  commit(row.set(nudgedValue(row.value, direction, true, row.min, row.max)));
}

async function chooseFolder(row: Extract<Row, { shape: 'folder' }>) {
  // The picker is opened Rust-side. `lib.rs` notes that no frontend capability
  // grants the dialog plugin, so the WebView cannot open dialogs -- keeping it
  // that way is worth one command.
  const chosen = await invoke<string | null>('settings_choose_folder');
  if (chosen) commit(row.set(chosen));
}

async function replayTour() {
  await invoke('settings_replay_tour');
  tourArmed = true;
}

/** Opens UP-TAKE's licence or the third-party notices, from Help (I-443). */
async function openLicence(action: 'open-licence' | 'open-notices') {
  failedLicence = failedLicence.filter((each) => each !== action);
  try {
    await invoke('settings_open_licence', {
      which: action === 'open-licence' ? 'licence' : 'notices',
    });
  } catch (error) {
    // Rust answers this in words when the file is not beside the executable,
    // which is every development build. Anything else is the licence window
    // failing to open, said on the button, which stays enabled for another try.
    if (String(error).includes('not in this build')) {
      missingLicence = [...missingLicence, action];
    } else {
      failedLicence = [...failedLicence, action];
    }
  }
}

async function openSaveFolder() {
  try {
    await invoke('settings_open_save_folder');
  } catch (error) {
    problem = String(error);
  }
}

/**
 * Puts every setting back to what UP-TAKE ships.
 *
 * The defaults are RUST'S, fetched rather than written here: a second copy on
 * this side would be a list that silently stops matching `Settings::default`
 * the first time a default changes, and the user would be reset to something
 * that was never shipped.
 */
async function resetDefaults() {
  // One reset at a time: the question stays up, its button off, until the
  // defaults are in, so a second press cannot be answered by a stale question
  // (review of `#231`, round 1).
  if (resetting) return;
  resetting = true;
  try {
    const defaults = await invoke<Settings>('settings_defaults');
    commit(defaults);
    wasReset = true;
  } finally {
    resetting = false;
    resetAsks = false;
  }
}

/** Asks before resetting. The keyboard goes to Cancel, so a second Enter by
 * reflex changes nothing. */
async function askReset() {
  resetAsks = true;
  await tick();
  cancelButton?.focus();
}

async function cancelReset() {
  resetAsks = false;
  await tick();
  resetButton?.focus();
}

onMount(() => {
  void (async () => {
    const chosen = await invoke('overlay_language');
    if (isLanguage(chosen)) language = chosen;
    settings = await invoke<Settings>('settings_read');
    facts = await invoke<Facts>('settings_facts');
    // Shown only now. The window is created hidden so nobody sees an unpainted
    // frame; on a dark panel that flash is bright enough to be the first thing
    // anyone reports.
    await getCurrentWindow().show();
  })();
});
</script>

<svelte:head>
  <title>{text(language, 'settings.title')}</title>
</svelte:head>

<!-- `opaque` when the acrylic backdrop did NOT apply. The panel is
     translucent on purpose, because the blur behind it is what keeps it
     readable; without the blur that same translucency is the founder's
     complaint from the rig, so the window makes itself solid instead of
     betting on an effect it cannot see. `facts` is null for the first frame,
     and the safe reading of "not known yet" is opaque. -->
<div
  class="window"
  class:opaque={!facts?.acrylic}
  class:recording={settings?.show_in_screen_recordings}
>
  <!-- A slim title bar of our own (UI-UX.md §3.2), so the window belongs to the
       same product as the overlay rather than to Windows. `data-tauri-drag-region`
       is what makes an undecorated window movable. -->
  <header class="titlebar" data-tauri-drag-region>
    <span class="product" data-tauri-drag-region
      >{text(language, 'settings.title')}</span
    >
    <button
      type="button"
      class="close"
      aria-label={text(language, 'settings.close')}
      onclick={() => invoke('settings_close')}>&times;</button
    >
  </header>

  <div class="body">
    <nav class="sidebar" aria-label={text(language, 'settings.title')}>
      {#each view as each (each.id)}
        <button
          type="button"
          class="tab"
          class:current={each.id === pane}
          aria-current={each.id === pane ? 'page' : undefined}
          onclick={() => {
            pane = each.id;
            // Not while the defaults are on their way: that reset is under
            // way and the question closes itself when it is done.
            if (!resetting) resetAsks = false;
          }}>{each.name}</button
        >
      {/each}
    </nav>

    <main class="pane">
      {#if showing}
        {#each showing.sections as section, index (section.label + index)}
          {#if section.label}
            <h2 class="section">{section.label}</h2>
          {/if}
          <div class="rows">
            {#each section.rows as row (row.id)}
              <div
                class="row"
                class:stacked={row.shape === 'keys' || row.shape === 'types'}
              >
                <div class="what">
                  {#if row.name}<span class="name">{row.name}</span>{/if}
                  {#if row.about}<span class="about">{row.about}</span>{/if}
                  {#if row.shape === 'toggle' && row.warning}
                    <span class="warning">{row.warning}</span>
                  {/if}
                </div>

                <div class="control">
                  {#if row.shape === 'toggle'}
                    <button
                      type="button"
                      role="switch"
                      aria-checked={row.value}
                      aria-label={row.name}
                      class="toggle"
                      class:on={row.value}
                      onclick={() => commit(row.set(!row.value))}
                    >
                      <span class="knob"></span>
                    </button>
                  {:else if row.shape === 'segmented'}
                    <div class="segmented" role="group" aria-label={row.name}>
                      {#each row.segments as segment (segment.value)}
                        <button
                          type="button"
                          class="segment"
                          class:on={segment.value === row.value}
                          aria-pressed={segment.value === row.value}
                          onclick={() => commit(row.set(segment.value))}
                          >{segment.label}</button
                        >
                      {/each}
                    </div>
                  {:else if row.shape === 'grid'}
                    <div
                      class="position"
                      role="radiogroup"
                      aria-label={row.name}
                    >
                      {#each row.cells as cell, at (at)}
                        {@const chosen = row.cells.findIndex((each) => each.on)}
                        <button
                          type="button"
                          role="radio"
                          class="cell"
                          class:on={cell.on}
                          aria-checked={cell.on}
                          aria-label={cell.label}
                          title={cell.label}
                          tabindex={at === (gridFocus ?? chosen) ? 0 : -1}
                          onfocus={() => {
                            gridFocus = at;
                          }}
                          onkeydown={(event) => gridKey(event, at)}
                          onclick={() =>
                            commit(row.set(cell.up_down, cell.across))}
                        ></button>
                      {/each}
                    </div>
                  {:else if row.shape === 'slider'}
                    <label class="slider">
                      <input
                        type="range"
                        min={row.min}
                        max={row.max}
                        value={row.value}
                        aria-label={row.name}
                        onkeydown={(event) => sliderKey(event, row)}
                        oninput={(event) =>
                          commit(
                            row.set(
                              coarse
                                ? coarseValue(
                                    event.currentTarget.valueAsNumber,
                                    row.min,
                                    row.max,
                                  )
                                : event.currentTarget.valueAsNumber,
                            ),
                          )}
                        onpointerdown={followCtrl}
                        onpointermove={followCtrl}
                        onkeyup={followCtrl}
                      />
                      <span class="reading">{row.value}%</span>
                    </label>
                  {:else if row.shape === 'folder'}
                    <div class="folder">
                      <span class="path" class:default={!row.value}
                        >{row.value || row.placeholder}</span
                      >
                      <button
                        type="button"
                        class="quiet"
                        onclick={openSaveFolder}>{row.open}</button
                      >
                      <button
                        type="button"
                        class="quiet"
                        onclick={() => chooseFolder(row)}>{row.choose}</button
                      >
                      {#if row.value}
                        <button
                          type="button"
                          class="quiet"
                          onclick={() => commit(row.set(null))}
                          >{row.reset}</button
                        >
                      {/if}
                    </div>
                  {:else if row.shape === 'fact'}
                    <kbd class="fact">{row.value}</kbd>
                  {:else if row.shape === 'action' && row.action === 'replay-tour'}
                    <button
                      type="button"
                      class="quiet"
                      disabled={tourArmed}
                      onclick={replayTour}
                      >{tourArmed
                        ? text(language, 'settings.help.replay.armed')
                        : row.label}</button
                    >
                  {:else if row.shape === 'action' && (row.action === 'open-licence' || row.action === 'open-notices')}
                    {@const action = row.action}
                    <button
                      type="button"
                      class="quiet"
                      disabled={missingLicence.includes(action)}
                      onclick={() => openLicence(action)}
                      >{missingLicence.includes(action)
                        ? text(language, 'settings.licence.missing')
                        : failedLicence.includes(action)
                          ? text(language, 'settings.licence.failed')
                          : row.label}</button
                    >
                  {:else if row.shape === 'action' && resetAsks}
                    <button
                      type="button"
                      class="quiet"
                      disabled={resetting}
                      onclick={resetDefaults}
                      >{text(language, 'settings.reset.confirm')}</button
                    >
                    <button
                      type="button"
                      class="quiet"
                      bind:this={cancelButton}
                      disabled={resetting}
                      onclick={cancelReset}
                      >{text(language, 'settings.reset.cancel')}</button
                    >
                  {:else if row.shape === 'action'}
                    <button
                      type="button"
                      class="quiet"
                      bind:this={resetButton}
                      disabled={wasReset}
                      onclick={askReset}
                      >{wasReset
                        ? text(language, 'settings.reset.done')
                        : row.label}</button
                    >
                  {:else if row.shape === 'keys' || row.shape === 'types'}
                    <!-- Drawn by the stacked branches below. -->
                  {/if}
                </div>

                {#if row.shape === 'keys'}
                  <h3 class="keys-heading">{row.heading}</h3>
                  <dl class="keys">
                    {#each row.keys as key (key.does)}
                      <dt><kbd>{key.keys}</kbd></dt>
                      <dd>{key.does}</dd>
                    {/each}
                  </dl>
                {:else if row.shape === 'types'}
                  <h3 class="keys-heading">{row.heading}</h3>
                  <ul class="types">
                    {#each row.types as type (type.name)}
                      <li>
                        <span class="swatch" data-tone={type.tone}></span>
                        <kbd>{type.key}</kbd>
                        <span class="type-name">{type.name}</span>
                        <span class="type-does">{type.does}</span>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </div>
            {/each}
          </div>
        {/each}
      {/if}

      {#if problem}
        <p class="problem" role="status">
          {text(language, 'settings.saved_but_not_stored').replace(
            '{reason}',
            problem,
          )}
        </p>
      {/if}
    </main>
  </div>
</div>

<style>
/* The overlay's palette (UI-UX.md §2), which is `+page.svelte`'s `<style>`
   block. Those values are the source of truth; these are the same ones, named
   here as custom properties because this window uses each of them in several
   places and the overlay uses them once each. */
:global(html),
:global(body) {
  margin: 0;
  height: 100%;
  /* Transparent, so the panel's own rounded corners are what shows rather
     than a dark rectangle behind them. */
  background: transparent;
}

.window {
  --accent-rgb: 120, 180, 255;
  --accent: rgba(var(--accent-rgb), 0.9);
  --accent-bright: rgb(160, 210, 255);
  --panel: rgba(24, 28, 36, 0.76);
  --deep: rgb(12, 14, 18);
  --text: rgba(235, 240, 250, 0.95);
  --muted: rgba(235, 240, 250, 0.55);
  --hairline: rgba(235, 240, 250, 0.08);

  box-sizing: border-box;
  display: flex;
  flex-direction: column;
  height: 100vh;
  overflow: hidden;
  border-radius: 6px;
  background: var(--panel);
  color: var(--text);
  /* 13px/1.4, not /1: at `1` the descenders are clipped, found on the rig
     2026-08-25 and recorded in UI-UX.md §2. */
  font: 13px/1.4 system-ui, sans-serif;
  box-shadow: 0 6px 18px rgba(0, 0, 0, 0.5);
}

/* While UP-TAKE is shown in screen recordings the accent is red, here and on
   the overlay's frame around each monitor (roadmap 1.78). The type legend in
   Help keeps its colours, as the areas do. */
.window.recording {
  --accent-rgb: 255, 108, 104;
  --accent-bright: rgb(255, 160, 154);
}

/* Acrylic blurs what is behind the window, so the panel can be translucent
   and still be read over a browser. When it did not apply, this is what stops
   that translucency being the defect it was meant to fix. */
.window.opaque {
  --panel: rgb(24, 28, 36);
  background: var(--panel);
}
.window.opaque .titlebar {
  background: var(--deep);
}

.titlebar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex: none;
  height: 34px;
  padding: 0 6px 0 12px;
  border-bottom: 1px solid var(--hairline);
  /* Translucent with the rest of the panel, so the frost is one surface
     rather than a solid bar sitting on a blurred body. `.opaque` puts it
     back to solid along with everything else. */
  background: rgba(12, 14, 18, 0.55);
}

.product {
  font-size: 12px;
  letter-spacing: 0.02em;
  color: var(--muted);
  /* The bar is the drag region, so the label must not swallow a drag. */
  pointer-events: none;
}

.close {
  width: 28px;
  height: 22px;
  border: 0;
  border-radius: 3px;
  background: transparent;
  color: var(--muted);
  font-size: 16px;
  line-height: 1;
  cursor: pointer;
}
.close:hover {
  background: rgba(235, 240, 250, 0.1);
  color: var(--text);
}

.body {
  display: flex;
  flex: 1;
  min-height: 0;
}

.sidebar {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: none;
  /* 196px (UI-UX.md §3.2). */
  width: 196px;
  padding: 12px 8px;
  border-right: 1px solid var(--hairline);
}

.tab {
  padding: 7px 10px;
  border: 0;
  border-radius: 4px;
  background: transparent;
  color: var(--muted);
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.tab:hover {
  color: var(--text);
  background: rgba(235, 240, 250, 0.05);
}
.tab.current {
  color: var(--accent-bright);
  background: rgba(var(--accent-rgb), 0.12);
}

.pane {
  flex: 1;
  min-width: 0;
  padding: 16px 22px 24px;
  overflow-y: auto;
}

.section {
  margin: 18px 0 2px;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--muted);
}
.section:first-child {
  margin-top: 2px;
}

.row {
  display: flex;
  align-items: flex-start;
  gap: 24px;
  padding: 13px 0;
  border-bottom: 1px solid var(--hairline);
}
.row:last-child {
  border-bottom: 0;
}
.row.stacked {
  flex-wrap: wrap;
  gap: 6px;
}

.what {
  display: flex;
  flex-direction: column;
  gap: 3px;
  flex: 1;
  min-width: 0;
}

.name {
  color: var(--text);
}

.about {
  color: var(--muted);
  font-size: 12px;
}

.warning {
  /* Amber, never red: nothing is broken and no data is lost (UI-UX.md §2). */
  color: #f3c969;
  font-size: 12px;
}

.control {
  display: flex;
  gap: 8px;
  align-items: center;
  flex: none;
}

/* --- the three shapes ---------------------------------------------------- */

.toggle {
  width: 38px;
  height: 22px;
  padding: 2px;
  border: 1px solid var(--hairline);
  border-radius: 11px;
  background: rgba(235, 240, 250, 0.08);
  cursor: pointer;
  transition: background 120ms ease;
}
.toggle.on {
  background: var(--accent);
  border-color: var(--accent);
}
.knob {
  display: block;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--text);
  transition: transform 120ms ease;
}
.toggle.on .knob {
  transform: translateX(16px);
  background: var(--deep);
}

.segmented {
  display: flex;
  border: 1px solid var(--hairline);
  border-radius: 4px;
  overflow: hidden;
}
.segment {
  padding: 5px 11px;
  border: 0;
  background: transparent;
  color: var(--muted);
  font: inherit;
  white-space: nowrap;
  cursor: pointer;
}
.segment + .segment {
  border-left: 1px solid var(--hairline);
}
.segment:hover {
  color: var(--text);
}
.segment.on {
  background: rgba(var(--accent-rgb), 0.18);
  color: var(--accent-bright);
}

/* The card position picker: a small monitor of nine cells. */
.position {
  display: grid;
  grid-template-columns: repeat(3, 26px);
  grid-template-rows: repeat(3, 18px);
  gap: 4px;
  padding: 5px;
  border: 1px solid var(--hairline);
  border-radius: 4px;
}
.cell {
  padding: 0;
  border: 1px solid var(--hairline);
  border-radius: 3px;
  background: transparent;
  cursor: pointer;
}
.cell:hover {
  border-color: var(--muted);
}
.cell.on {
  background: rgba(var(--accent-rgb), 0.45);
  border-color: var(--accent-bright);
}

.slider {
  display: flex;
  align-items: center;
  gap: 10px;
}
.slider input {
  width: 160px;
  accent-color: rgb(var(--accent-rgb));
}
.reading {
  width: 34px;
  color: var(--muted);
  font-variant-numeric: tabular-nums;
  text-align: right;
}

/* --- the rows that are not settings -------------------------------------- */

.folder {
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 420px;
}
.path {
  max-width: 230px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  direction: rtl;
  text-align: left;
  color: var(--text);
  font-size: 12px;
}
.path.default {
  color: var(--muted);
}

.quiet {
  padding: 5px 10px;
  border: 1px solid var(--hairline);
  border-radius: 4px;
  background: transparent;
  color: var(--text);
  font: inherit;
  white-space: nowrap;
  cursor: pointer;
}
.quiet:hover:not(:disabled) {
  border-color: var(--accent);
  color: var(--accent-bright);
}
.quiet:disabled {
  color: var(--muted);
  cursor: default;
}

kbd {
  padding: 2px 6px;
  border: 1px solid var(--hairline);
  border-radius: 3px;
  background: rgba(235, 240, 250, 0.05);
  font: inherit;
  font-size: 12px;
  white-space: nowrap;
}

.keys-heading {
  width: 100%;
  margin: 8px 0 0;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--muted);
}
.keys {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 6px 14px;
  width: 100%;
  margin: 4px 0 0;
}
.keys dt {
  margin: 0;
}
.keys dd {
  margin: 0;
  color: var(--muted);
}

/* The legend (UI-UX.md section 2: per-type colour carries information, and the
   colour tells you what an area IS). The swatches are the overlay's own values,
   and the two types that have no colour of their own yet show the placeholder
   the mockups use. */
.types {
  width: 100%;
  margin: 4px 0 0;
  padding: 0;
  list-style: none;
}
.types li {
  display: grid;
  grid-template-columns: 10px max-content max-content 1fr;
  align-items: center;
  gap: 10px;
  padding: 5px 0;
}
.swatch {
  width: 10px;
  height: 10px;
  border-radius: 2px;
}
.swatch[data-tone='accent'] {
  background: rgba(120, 180, 255, 0.9);
}
.swatch[data-tone='filter'] {
  background: rgba(255, 186, 110, 0.85);
}
.swatch[data-tone='upscale'] {
  background: rgba(160, 210, 255, 0.55);
}
.swatch[data-tone='text'] {
  background: rgba(243, 201, 105, 0.75);
}
.swatch[data-tone='watch'] {
  background: rgba(120, 225, 170, 0.85);
}
.type-name {
  color: var(--text);
}
.type-does {
  color: var(--muted);
  font-size: 12px;
}

/* The scrollbar. WebView2 is Chromium, so the `::-webkit-scrollbar`
   pseudo-elements are the ones that work here; `scrollbar-color` alone cannot
   remove the stepper arrows, and those arrows are most of why the stock bar
   reads as a Windows control sitting inside a dark panel.

   Scoped to `.pane`, not global: this window has exactly one scrolling region,
   and a global rule would be a claim about surfaces that do not exist yet. */
.pane::-webkit-scrollbar {
  width: 10px;
}
.pane::-webkit-scrollbar-track {
  background: transparent;
}
.pane::-webkit-scrollbar-thumb {
  border-radius: 5px;
  /* Drawn inside a transparent border so the thumb is 6px of colour with
     2px of air either side, rather than a bar hard against the window edge. */
  border: 2px solid transparent;
  background-clip: content-box;
  background-color: rgba(235, 240, 250, 0.16);
}
.pane::-webkit-scrollbar-thumb:hover {
  background-color: rgba(235, 240, 250, 0.3);
}
.pane::-webkit-scrollbar-thumb:active {
  background-color: var(--accent);
}
/* The stepper arrows at each end, and the square where two bars would meet. */
.pane::-webkit-scrollbar-button,
.pane::-webkit-scrollbar-corner {
  display: none;
}

/* Keyboard focus, in the product's own accent rather than the platform's.
   `:focus-visible` and not `:focus`, so a mouse click leaves no ring and a Tab
   still does -- a focus indicator that is merely deleted is an accessibility
   defect, and the stock one appearing after a click is what made it look like
   one. */
.tab:focus-visible,
.quiet:focus-visible,
.segment:focus-visible,
.cell:focus-visible,
.toggle:focus-visible,
.close:focus-visible,
.slider input:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 4px;
}

.problem {
  margin: 18px 0 0;
  padding: 10px 12px;
  border: 1px solid rgba(243, 201, 105, 0.35);
  border-radius: 4px;
  background: rgba(243, 201, 105, 0.08);
  color: #f3c969;
  font-size: 12px;
}
</style>

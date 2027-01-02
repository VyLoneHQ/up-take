<script lang="ts">
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { onMount, tick, untrack } from 'svelte';
import {
  CALM_RANGE,
  CLOSENESS_RANGE,
  DEPTHS,
  DIRECTIONS,
  FRAME_MS,
  fraction,
  fromHex,
  fromPosition,
  GAPS_MS,
  isPanelView,
  MARK_RANGE,
  NOTIFY,
  nextSnapshot,
  ON_RESIZE,
  PANEL_EVENT,
  type PanelDepth,
  type PanelDirection,
  type PanelNotify,
  type PanelOnResize,
  type PanelTuning,
  type PanelView,
  type PanelWatch,
  SAMPLE_RANGE,
  SETTLE_RANGE,
  SHARE_RANGE,
  SIMILARITY_RANGE,
  type SliderRange,
  shownMarks,
  stepOf,
  toHex,
  toPosition,
  track,
  WATCHES,
} from '#lib/panel';
import {
  fill,
  isLanguage,
  type Language,
  type TextKey,
  text,
} from '#lib/strings';
import { TONES, toneOf } from '#lib/tones';

// The area settings panel (roadmap 1.60). Rust shows this window beside its
// area; this page draws the area's settings and sets them. Esc closes it.

const NAME_LIMIT = 40;

let language = $state<Language>('en');
let view = $state<PanelView | null>(null);
let name = $state('');
let editing = false;
let shell: HTMLDivElement | undefined = $state();

let loads = 0;
async function load(): Promise<void> {
  loads += 1;
  const mine = loads;
  let next: unknown;
  try {
    next = await invoke('panel_view');
  } catch {
    return;
  }
  // An answer that arrives after a later question was asked is of an area the
  // panel may have left, or of a panel since closed (review of #221, round 2).
  if (mine !== loads) return;
  if (!isPanelView(next)) {
    // No panel is open: nothing of the last one is kept.
    view = null;
    editing = false;
    return;
  }
  // Rust starts every panel it opens at a first guess, and this page outlives
  // the panel (its window is hidden, not closed), so an unchanged height still
  // has to be said once after every read: reporting only changes left the
  // second panel at the guess, cut off below its watch buttons (I-479).
  sent = 0;
  // A name being typed is not overwritten by a refresh of the same area.
  if (!editing || view?.id !== next.id) name = next.name ?? '';
  view = next;
  await tick();
  report();
}

function close(): void {
  void invoke('panel_close').catch(() => {});
}

// Saved as it is typed, with the area's own id: a click outside closes the
// panel before the field loses focus, and a save sent only then was dropped,
// or could name another area whose panel opened meanwhile (review of #161,
// round 1).
function saveName(): void {
  if (view)
    void invoke('panel_set_name', { id: view.id, name }).catch(() => {});
}

function endEditing(): void {
  editing = false;
  saveName();
}

/** After a control was used: placing gets the keyboard back (review of
 * #161, round 1). The name field alone keeps it. */
function done(): void {
  void invoke('panel_return_keyboard').catch(() => {});
}

function setWatch(watch: PanelWatch): void {
  void invoke('panel_set_watch', { watch }).catch(() => {});
  done();
}

// A watch area's tuning (roadmap 1.65): only what changed is sent, and Rust
// changes that alone, so a view read before another change cannot undo it
// (review of #224, round 9); with the area it is shown for, which need not be
// the open one any more (round 10). Rust keeps each value in its range.
function setTuning(change: Partial<PanelTuning>): void {
  if (!view?.tuning) return;
  // A read under way is older than this change, and would put the control
  // back (review of #224, round 11). Rust has it read again after the change.
  loads += 1;
  view.tuning = { ...view.tuning, ...change };
  void invoke('panel_set_tuning', { id: view.id, change }).catch(() => {});
}

const number = (value: number): string =>
  value.toLocaleString(language, { maximumFractionDigits: 1 });

// Whether Ctrl is held on a slider, for its ten-times step (the maintainer,
// 2026-11-10): read from every pointer and key event the slider gets, key
// release included, so it follows Ctrl pressed or let go in the middle of a
// drag or between two arrow keys (review of #168, round 6).
let coarse = $state(false);
function followCtrl(event: PointerEvent | KeyboardEvent): void {
  coarse = event.ctrlKey;
}

// One slider's input attributes for `range` at `value`.
function slider(range: SliderRange, value: number) {
  return {
    ...track(range),
    step: stepOf(range, coarse),
    value: toPosition(range, value),
    at: String(fraction(range, value)),
  };
}

/** A duration as the panel says it: ms under a second, s, or min. */
function duration(ms: number): string {
  if (ms >= 60_000)
    return fill(language, 'panel.watch.minutes', { n: number(ms / 60_000) });
  if (ms >= 1_000)
    return fill(language, 'panel.watch.seconds', { n: number(ms / 1_000) });
  return fill(language, 'panel.watch.ms', { n: number(ms) });
}

/** A tolerance step as the panel says it: any change (any amount of the
 * colour, for "colour"), or a share. */
function share(permille: number): string {
  if (permille === 0)
    return text(
      language,
      view?.watch === 'colour'
        ? 'panel.watch.share.colour.any'
        : 'panel.watch.share.any',
    );
  return fill(language, 'panel.watch.share.percent', {
    n: number(permille / 10),
  });
}

/** A sampling step as the panel says it. */
function rate(ms: number): string {
  if (ms < FRAME_MS) return text(language, 'panel.watch.sample.realtime');
  if (ms >= 1_000)
    return fill(language, 'panel.watch.every_seconds', {
      n: number(ms / 1_000),
    });
  return fill(language, 'panel.watch.per_second', { n: number(1_000 / ms) });
}

function setHeld(held: boolean): void {
  void invoke('panel_set_held', { held }).catch(() => {});
  done();
}

// The menu's other rows (roadmap 1.60, second slice): each calls the command
// that runs what the matching menu row runs.
function set(command: string, args: Record<string, unknown>): void {
  void invoke(command, args).catch(() => {});
  done();
}

// The buttons under the row's "Notify when" label: only what follows it. The
// right-click menu keeps the full sentences (`menu.watch.*`).
const watchLabel: Record<PanelWatch, TextKey> = {
  changes: 'panel.watch.mode.changes',
  settles: 'panel.watch.mode.settles',
  fills: 'panel.watch.mode.fills',
  colour: 'panel.watch.mode.colour',
  snapshot: 'panel.watch.mode.snapshot',
};

const directionLabel: Record<PanelDirection, TextKey> = {
  auto: 'panel.watch.direction.auto',
  left_to_right: 'panel.watch.direction.left_to_right',
  right_to_left: 'panel.watch.direction.right_to_left',
  top_to_bottom: 'panel.watch.direction.top_to_bottom',
  bottom_to_top: 'panel.watch.direction.bottom_to_top',
};

/** A bar's extra percentage as the panel says it: off, or the percentage. */
function markLabel(value: number): string {
  if (value === 0) return text(language, 'panel.watch.mark.off');
  return fill(language, 'panel.watch.mark.percent', { n: number(value) });
}

/** `marks` with slot `index` set to `value`. */
function withMark(
  marks: readonly number[],
  index: number,
  value: number,
): number[] {
  return marks.map((old, at) => (at === index ? value : old));
}

const notifyLabel: Record<PanelNotify, TextKey> = {
  once: 'panel.watch.notify.once',
  each: 'panel.watch.notify.each',
};

const depthLabel: Record<PanelDepth, string> = {
  front: 'menu.depth.front',
  auto: 'menu.depth.auto',
  back: 'menu.depth.back',
};

const onResizeLabel: Record<PanelOnResize, string> = {
  scale: 'menu.on_resize.scale',
  scale_position: 'menu.on_resize.scale_position',
  corner: 'menu.on_resize.corner',
  top_left: 'menu.on_resize.top_left',
};

/** A switch toggled from the keyboard as well as by a click. */
function onSwitchKey(event: KeyboardEvent, flip: () => void): void {
  if (event.key === ' ' || event.key === 'Enter') {
    event.preventDefault();
    flip();
  }
}

function onNameKey(event: KeyboardEvent): void {
  if (event.key === 'Enter') {
    event.preventDefault();
    endEditing();
    (event.currentTarget as HTMLInputElement).blur();
    done();
  }
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape') {
    event.preventDefault();
    if (editing) endEditing();
    close();
  }
}

/** The margin around the panel inside its window, for its shadow (CSS). */
const MARGIN = 12;

let sent = 0;
function report(): void {
  const height = shell ? Math.ceil(shell.offsetHeight) + 2 * MARGIN : 0;
  if (height <= 2 * MARGIN || height === sent) return;
  sent = height;
  void invoke('panel_resize', { height }).catch(() => {});
}

// The panel exists only once its area has been read, so it is measured from
// then on: watching it from mount watched nothing, and the window kept its
// first guess and cut the panel off (the founder's rig, 2026-11-03).
$effect(() => {
  if (!shell) return;
  const observer = new ResizeObserver(report);
  observer.observe(shell);
  report();
  return () => observer.disconnect();
});

// Roadmap 1.77, the founder's choice of 2026-12-17, *Stored picture*: a
// snapshot area shows its snapshot as it is stored, and nothing while it has
// none. Each capture has a number of its own, so a picture asked for by it is
// never another area's or an earlier one (review of #221, round 1).
let snapshotUrl = $state<string | null>(null);
let snapshotShown: number | null = null;
let snapshotAsks = 0;
function dropSnapshot(): void {
  untrack(() => {
    if (snapshotUrl) URL.revokeObjectURL(snapshotUrl);
  });
  snapshotUrl = null;
}
$effect(() => {
  const wanted = view?.watch === 'snapshot' ? view.snapshot : null;
  if (wanted === snapshotShown) return;
  dropSnapshot();
  snapshotShown = wanted;
  // Counted, not told by the capture alone: back at an area whose picture was
  // still on its way, both answers are of the same capture, and one of them
  // would never be let go of (round 2).
  snapshotAsks += 1;
  const mine = snapshotAsks;
  if (wanted === null) return;
  void invoke<ArrayBuffer>('panel_snapshot', { snapshot: wanted })
    .then((bytes) => {
      if (mine !== snapshotAsks) return;
      if (bytes.byteLength === 0) {
        // Rust had another area or capture when it was asked: what it has
        // now is read again, and asked for by that (review of #221, rounds
        // 4 and 5: waiting for the next refresh, none might come).
        snapshotShown = null;
        void load();
        return;
      }
      snapshotUrl = URL.createObjectURL(
        new Blob([bytes], { type: 'image/png' }),
      );
    })
    .catch(() => {
      // Not at once, which could fail for ever: at the next refresh.
      if (mine === snapshotAsks) snapshotShown = null;
    });
});

onMount(() => {
  void invoke('overlay_language')
    .then((chosen) => {
      if (isLanguage(chosen)) language = chosen;
    })
    .catch(() => {});
  const ready = listen(PANEL_EVENT, () => {
    void load();
  });
  void load();
  return () => {
    void ready.then((unlisten) => unlisten());
  };
});
</script>

<!-- Any press in the panel's window but in the name field hands the keyboard
     back to placing: a label, the header, the padding, the shadow margin or a
     greyed-out switch activate the window as a control does (review of #161,
     round 2). -->
<svelte:window
  onkeydown={onKeydown}
  onpointerup={(event) => {
    if (!(event.target instanceof HTMLInputElement)) done();
  }}
/>

{#if view}
  {@const tone = TONES[toneOf(view.kind)]}
  <div
    class="panel"
    style="--tone: {tone}"
    bind:this={shell}
  >
    <header>
      <span class="swatch" aria-hidden="true"></span>
      <span class="kind">{text(language, `kind.${view.kind}` as never)}</span>
      <button
        type="button"
        class="close"
        title={text(language, 'panel.close')}
        aria-label={text(language, 'panel.close')}
        onclick={close}>×</button
      >
    </header>

    <label class="field">
      <span class="label">{text(language, 'panel.name')}</span>
      <input
        type="text"
        maxlength={NAME_LIMIT}
        spellcheck="false"
        placeholder={text(language, 'rename.placeholder')}
        bind:value={name}
        onfocus={() => {
          editing = true;
        }}
        oninput={saveName}
        onblur={endEditing}
        onkeydown={onNameKey}
      />
    </label>

    <div class="field">
      <span class="label">{text(language, 'menu.area_type')}</span>
      <div class="choice wrap" role="radiogroup">
        {#each view.kinds as kind (kind)}
          <button
            type="button"
            role="radio"
            aria-checked={view.kind === kind}
            class:on={view.kind === kind}
            onclick={() => set('panel_set_type', { kind })}
            >{text(language, `kind.${kind}` as never)}</button
          >
        {/each}
      </div>
    </div>

    {#if view.ocr}
      <div class="field">
        <span class="label"
          >{text(language, 'settings.ocr_behaviour.name')}</span
        >
        <div class="choice" role="radiogroup">
          {#each ['in_place', 'rendered'] as const as behaviour (behaviour)}
            <button
              type="button"
              role="radio"
              aria-checked={view.ocr === behaviour}
              class:on={view.ocr === behaviour}
              onclick={() => set('panel_set_ocr', { behaviour })}
              >{text(language, `settings.ocr_behaviour.${behaviour}`)}</button
            >
          {/each}
        </div>
      </div>
    {/if}

    {#if view.watch}
      <div class="field">
        <span class="label">{text(language, 'panel.watch.mode')}</span>
        <div class="choice wrap" role="radiogroup">
          {#each WATCHES as watch}
            <button
              type="button"
              role="radio"
              aria-checked={view.watch === watch}
              class:on={view.watch === watch}
              onclick={() => setWatch(watch)}
              >{text(language, watchLabel[watch])}</button
            >
          {/each}
        </div>
      </div>
    {/if}

    {#if view.tuning}
      {@const tuning = view.tuning}
      {@const s = slider(SHARE_RANGE, tuning.share_permille)}
      {@const c = slider(CALM_RANGE, tuning.calm_ms)}
      {@const r = slider(SAMPLE_RANGE, tuning.sample_ms)}
      {@const q = slider(SETTLE_RANGE, tuning.settle_ms)}
      {#if view.watch === 'settles'}
        <label class="field">
          <span class="label"
            >{text(language, 'panel.watch.settle')}
            <span class="value">{duration(tuning.settle_ms)}</span></span
          >
          <input
            type="range"
            min={q.min}
            max={q.max}
            step={q.step}
            value={q.value}
            style:--at={q.at}
            onpointerdown={followCtrl}
            onpointermove={followCtrl}
            onkeydown={followCtrl}
            onkeyup={followCtrl}
            oninput={(event) =>
              setTuning({
                settle_ms: fromPosition(
                  SETTLE_RANGE,
                  Number(event.currentTarget.value),
                ),
              })}
            onchange={done}
          />
        </label>
      {/if}
      {#if view.watch === 'fills'}
        <div class="field">
          <span class="label">{text(language, 'panel.watch.direction')}</span>
          <div class="choice row" role="radiogroup">
            {#each DIRECTIONS as direction}
              <button
                type="button"
                role="radio"
                aria-checked={tuning.direction === direction}
                class:on={tuning.direction === direction}
                onclick={() => {
                  setTuning({ direction });
                  done();
                }}>{text(language, directionLabel[direction])}</button
              >
            {/each}
          </div>
        </div>
        {#each shownMarks(tuning.marks) as index (index)}
          {@const m = slider(MARK_RANGE, tuning.marks[index] ?? 0)}
          <label class="field">
            <span class="label"
              >{text(language, 'panel.watch.mark')}
              <span class="value">{markLabel(tuning.marks[index] ?? 0)}</span
              ></span
            >
            <input
              type="range"
              min={m.min}
              max={m.max}
              step={m.step}
              value={m.value}
              style:--at={m.at}
              onpointerdown={followCtrl}
              onpointermove={followCtrl}
              onkeydown={followCtrl}
              onkeyup={followCtrl}
              oninput={(event) =>
                setTuning({
                  marks: withMark(
                    tuning.marks,
                    index,
                    fromPosition(MARK_RANGE, Number(event.currentTarget.value)),
                  ),
                })}
              onchange={done}
            />
          </label>
        {/each}
      {/if}
      {#if view.watch === 'colour'}
        {@const k = slider(CLOSENESS_RANGE, tuning.closeness_permille)}
        <label class="field">
          <span class="label">{text(language, 'panel.watch.colour')}</span>
          <input
            type="color"
            class="colour"
            value={toHex(tuning.colour)}
            oninput={(event) => {
              const colour = fromHex(event.currentTarget.value);
              if (colour) setTuning({ colour, colour_from_area: false });
            }}
            onchange={done}
          />
        </label>
        <div class="choice wrap">
          <button
            type="button"
            onclick={() => set('panel_pick_colour', {})}
            >{text(language, 'panel.watch.colour.pick')}</button
          >
          <button
            type="button"
            onclick={() => set('panel_area_main_colour', {})}
            >{text(language, 'panel.watch.colour.average')}</button
          >
        </div>
        <label class="field">
          <span class="label"
            >{text(language, 'panel.watch.closeness')}
            <span class="value"
              >{fill(language, 'panel.watch.closeness.percent', {
                n: number(tuning.closeness_permille / 10),
              })}</span
            ></span
          >
          <input
            type="range"
            min={k.min}
            max={k.max}
            step={k.step}
            value={k.value}
            style:--at={k.at}
            onpointerdown={followCtrl}
            onpointermove={followCtrl}
            onkeydown={followCtrl}
            onkeyup={followCtrl}
            oninput={(event) =>
              setTuning({
                closeness_permille: fromPosition(
                  CLOSENESS_RANGE,
                  Number(event.currentTarget.value),
                ),
              })}
            onchange={done}
          />
        </label>
      {/if}
      {#if view.watch === 'snapshot'}
        {@const a = slider(SIMILARITY_RANGE, tuning.similarity_permille)}
        <label class="field">
          <span class="label"
            >{text(language, 'panel.watch.similarity')}
            <span class="value"
              >{fill(
                language,
                tuning.ignore_background
                  ? 'panel.watch.similarity.without_background'
                  : 'panel.watch.share.percent',
                { n: number(tuning.similarity_permille / 10) },
              )}</span
            ></span
          >
          <input
            type="range"
            min={a.min}
            max={a.max}
            step={a.step}
            value={a.value}
            style:--at={a.at}
            onpointerdown={followCtrl}
            onpointermove={followCtrl}
            onkeydown={followCtrl}
            onkeyup={followCtrl}
            oninput={(event) =>
              setTuning({
                similarity_permille: fromPosition(
                  SIMILARITY_RANGE,
                  Number(event.currentTarget.value),
                ),
              })}
            onchange={done}
          />
        </label>
        <div class="field">
          <button
            type="button"
            class="hold"
            onclick={() => {
              setTuning({ snapshot: nextSnapshot(tuning.snapshot) });
              done();
            }}>{text(language, 'panel.watch.snapshot.take')}</button
          >
          <button
            type="button"
            class="hold"
            onclick={() => {
              void invoke('panel_choose_snapshot')
                .catch(() => {})
                .finally(done);
            }}>{text(language, 'panel.watch.snapshot.choose')}</button
          >
          <span class="label"
            >{text(language, 'panel.watch.snapshot.choose.note')}</span
          >
        </div>
        {#if snapshotUrl}
          <img
            class="snapshot"
            src={snapshotUrl}
            alt={text(language, 'panel.watch.snapshot.stored')}
          />
          {#if view.snapshot_small}
            <span class="label"
              >{text(language, 'panel.watch.snapshot.small')}</span
            >
          {/if}
        {/if}
        <!-- Roadmap 1.77, the founder's choice of 2026-12-17: a switch per
             area; on, only the mark must look as it did. -->
        <div
          class="toggle"
          class:on={tuning.ignore_background}
          role="switch"
          tabindex="0"
          aria-checked={tuning.ignore_background}
          onclick={() => {
            setTuning({ ignore_background: !tuning.ignore_background });
            done();
          }}
          onkeydown={(event) =>
            onSwitchKey(event, () => {
              setTuning({ ignore_background: !tuning.ignore_background });
              done();
            })}
        >
          <span>{text(language, 'panel.watch.snapshot.ignore_background')}</span>
          <span class="switch" aria-hidden="true"></span>
        </div>
        <!-- Roadmap 1.77, chosen 2026-12-25: a switch per area; Rust turns it
             on when the chosen image is a JPEG. -->
        <div
          class="toggle"
          class:on={tuning.small_differences}
          role="switch"
          tabindex="0"
          aria-checked={tuning.small_differences}
          onclick={() => {
            setTuning({ small_differences: !tuning.small_differences });
            done();
          }}
          onkeydown={(event) =>
            onSwitchKey(event, () => {
              setTuning({ small_differences: !tuning.small_differences });
              done();
            })}
        >
          <span>{text(language, 'panel.watch.snapshot.small_differences')}</span>
          <span class="switch" aria-hidden="true"></span>
        </div>
      {/if}
      {#if view.watch !== 'fills' && view.watch !== 'snapshot'}
      <label class="field">
        <span class="label"
          >{text(
            language,
            view.watch === 'colour'
              ? 'panel.watch.share.colour'
              : 'panel.watch.share',
          )}
          <span class="value">{share(tuning.share_permille)}</span></span
        >
        <input
          type="range"
          min={s.min}
          max={s.max}
          step={s.step}
          value={s.value}
          style:--at={s.at}
          onpointerdown={followCtrl}
          onpointermove={followCtrl}
          onkeydown={followCtrl}
          onkeyup={followCtrl}
          oninput={(event) =>
            setTuning({
              share_permille: fromPosition(
                SHARE_RANGE,
                Number(event.currentTarget.value),
              ),
            })}
          onchange={done}
        />
      </label>
      {/if}
      <div class="field">
        <span class="label">{text(language, 'panel.watch.notify')}</span>
        <div class="choice" role="radiogroup">
          {#each NOTIFY as notify}
            <button
              type="button"
              role="radio"
              aria-checked={tuning.notify === notify}
              class:on={tuning.notify === notify}
              onclick={() => {
                setTuning({ notify });
                done();
              }}>{text(language, notifyLabel[notify])}</button
            >
          {/each}
        </div>
      </div>
      {#if tuning.notify === 'once'}
        <label class="field">
          <span class="label"
            >{text(language, 'panel.watch.calm')}
            <span class="value">{duration(tuning.calm_ms)}</span></span
          >
          <input
            type="range"
            min={c.min}
            max={c.max}
            step={c.step}
            value={c.value}
            style:--at={c.at}
            onpointerdown={followCtrl}
            onpointermove={followCtrl}
            onkeydown={followCtrl}
            onkeyup={followCtrl}
            oninput={(event) =>
              setTuning({
                calm_ms: fromPosition(
                  CALM_RANGE,
                  Number(event.currentTarget.value),
                ),
              })}
            onchange={done}
          />
        </label>
      {/if}
      <div class="field">
        <span class="label">{text(language, 'panel.watch.gap')}</span>
        <div class="choice row" role="radiogroup">
          {#each GAPS_MS as gap}
            <button
              type="button"
              role="radio"
              aria-checked={tuning.gap_ms === gap}
              class:on={tuning.gap_ms === gap}
              onclick={() => {
                setTuning({ gap_ms: gap });
                done();
              }}
              >{gap === 0
                ? text(language, 'panel.watch.gap.none')
                : duration(gap)}</button
            >
          {/each}
        </div>
      </div>
      <label class="field">
        <span class="label"
          >{text(language, 'panel.watch.sample')}
          <span class="value">{rate(tuning.sample_ms)}</span></span
        >
        <input
          type="range"
          min={r.min}
          max={r.max}
          step={r.step}
          value={r.value}
          style:--at={r.at}
          onpointerdown={followCtrl}
          onpointermove={followCtrl}
          onkeydown={followCtrl}
          onkeyup={followCtrl}
          oninput={(event) =>
            setTuning({
              sample_ms: fromPosition(
                SAMPLE_RANGE,
                Number(event.currentTarget.value),
              ),
            })}
          onchange={done}
        />
      </label>
    {/if}

    {#if view.held !== null}
      <button
        type="button"
        class="hold"
        class:held={view.held}
        onclick={() => setHeld(!view?.held)}
      >
        <span aria-hidden="true">{view.held ? '▶' : '❚❚'}</span>
        {text(language, view.held ? 'menu.resume' : 'menu.pause')}
      </button>
    {/if}

    <div class="rule" aria-hidden="true"></div>

    <div class="field">
      <span class="label">{text(language, 'menu.depth')}</span>
      <div class="choice depth" role="radiogroup">
        {#each DEPTHS as depth (depth)}
          <button
            type="button"
            role="radio"
            aria-checked={view.depth === depth}
            class:on={view.depth === depth}
            onclick={() => set('panel_set_depth', { depth })}
            >{text(language, depthLabel[depth] as never)}</button
          >
        {/each}
      </div>
    </div>

    <div
      class="toggle"
      class:on={view.sticky}
      class:disabled={!view.can_stick}
      role="switch"
      tabindex={view.can_stick ? 0 : -1}
      aria-checked={view.sticky}
      aria-disabled={!view.can_stick}
      onclick={() => {
        if (view?.can_stick) set('panel_set_sticky', { sticky: !view.sticky });
      }}
      onkeydown={(event) =>
        onSwitchKey(event, () => {
          if (view?.can_stick)
            set('panel_set_sticky', { sticky: !view.sticky });
        })}
    >
      <span>{text(language, 'menu.sticky')}</span>
      <span class="switch" aria-hidden="true"></span>
    </div>

    {#if view.on_resize}
      <div class="field sub">
        <span class="label">{text(language, 'menu.on_resize')}</span>
        <div class="choice wrap" role="radiogroup">
          {#each ON_RESIZE as onResize (onResize)}
            <button
              type="button"
              role="radio"
              aria-checked={view.on_resize === onResize}
              class:on={view.on_resize === onResize}
              onclick={() =>
                set('panel_set_on_resize', { onResize })}
              >{text(language, onResizeLabel[onResize] as never)}</button
            >
          {/each}
        </div>
      </div>
    {/if}

    <div
      class="toggle"
      class:on={view.click_through}
      role="switch"
      tabindex="0"
      aria-checked={view.click_through}
      onclick={() =>
        set('panel_set_click_through', { on: !view?.click_through })}
      onkeydown={(event) =>
        onSwitchKey(event, () =>
          set('panel_set_click_through', { on: !view?.click_through }),
        )}
    >
      <span>{text(language, 'menu.click_through')}</span>
      <span class="switch" aria-hidden="true"></span>
    </div>

    {#if view.tuning}
    <div
      class="toggle"
      class:on={view.tuning.notifications}
      role="switch"
      tabindex="0"
      aria-checked={view.tuning.notifications}
      onclick={() => {
        setTuning({ notifications: !view?.tuning?.notifications });
        done();
      }}
      onkeydown={(event) =>
        onSwitchKey(event, () => {
          setTuning({ notifications: !view?.tuning?.notifications });
          done();
        })}
    >
      <span>{text(language, 'panel.notifications')}</span>
      <span class="switch" aria-hidden="true"></span>
    </div>
    {/if}

    {#if view.capture}
      <div class="rule" aria-hidden="true"></div>
      <div class="actions">
        <button
          type="button"
          class="act"
          onclick={() => set('panel_export', { save: false })}
          >{text(language, 'menu.copy')}</button
        >
        <button
          type="button"
          class="act"
          onclick={() => set('panel_export', { save: true })}
          >{text(language, 'menu.save_image')}</button
        >
      </div>
    {/if}
  </div>
{/if}

<style>
:global(html),
:global(body) {
  margin: 0;
  background: transparent;
  overflow: hidden;
  font: 12px/1.3 system-ui, sans-serif;
  color: rgba(235, 238, 240, 0.96);
}

.panel {
  box-sizing: border-box;
  /* MARGIN in the script: room for the shadow inside the window. */
  margin: 12px;
  padding: 10px 12px 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  border: 1px solid rgba(var(--tone), 0.4);
  border-radius: 10px;
  background: rgba(22, 24, 28, 0.97);
  /* Fits inside the 12px margin: blur 10 at offset 3 reaches 13 below. */
  box-shadow:
    0 3px 9px rgba(0, 0, 0, 0.5),
    inset 3px 0 0 rgba(var(--tone), 0.85);
  animation: appear 160ms ease-out both;
}

@keyframes appear {
  from {
    opacity: 0;
    transform: translateY(-4px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}

header {
  display: flex;
  align-items: center;
  gap: 8px;
}

.swatch {
  width: 10px;
  height: 10px;
  border-radius: 2px;
  border: 1.5px solid rgba(var(--tone), 0.9);
  background: rgba(var(--tone), 0.15);
}

.kind {
  flex: 1;
  font-weight: 600;
  color: rgba(var(--tone), 1);
}

.close {
  border: none;
  background: none;
  color: rgba(235, 238, 240, 0.6);
  font-size: 16px;
  line-height: 1;
  padding: 0 2px;
  cursor: pointer;
}

.close:hover {
  color: rgba(235, 238, 240, 1);
}

/* No focus ring on a click; a thin one in the type's colour from the
   keyboard. */
button:focus,
input:focus {
  outline: none;
}

button:focus-visible {
  outline: 1px solid rgba(var(--tone), 0.8);
  outline-offset: 1px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.label {
  font-size: 11px;
  color: rgba(235, 238, 240, 0.6);
}

input {
  box-sizing: border-box;
  width: 100%;
  padding: 5px 8px;
  border: 1px solid rgba(235, 238, 240, 0.18);
  border-radius: 6px;
  background: rgba(10, 11, 13, 0.6);
  color: inherit;
  font: inherit;
  outline: none;
}

input:focus {
  border-color: rgba(var(--tone), 0.8);
}

.choice {
  display: flex;
  gap: 4px;
}

.choice button,
.hold {
  flex: 1;
  padding: 5px 8px;
  border: 1px solid rgba(235, 238, 240, 0.16);
  border-radius: 6px;
  background: rgba(255, 255, 255, 0.04);
  color: rgba(235, 238, 240, 0.85);
  font: inherit;
  cursor: pointer;
  transition:
    background-color 120ms ease-out,
    border-color 120ms ease-out;
}

.choice button:hover,
.hold:hover {
  background: rgba(255, 255, 255, 0.08);
}

.choice button.on {
  border-color: rgba(var(--tone), 0.8);
  background: rgba(var(--tone), 0.16);
  color: rgba(var(--tone), 1);
}

.snapshot {
  display: block;
  max-width: 100%;
  max-height: 160px;
  margin: 0 auto;
  border: 1px solid rgba(235, 238, 240, 0.16);
  background: rgba(255, 255, 255, 0.04);
  object-fit: contain;
}

.hold {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
}

.hold.held {
  border-color: rgba(var(--tone), 0.6);
  color: rgba(var(--tone), 1);
}

/* The colour a "colour" watch looks for (roadmap 1.61): the system's own
   picker, framed as the panel's buttons are. */
input.colour {
  width: 100%;
  height: 28px;
  padding: 2px;
  border: 1px solid rgba(235, 238, 240, 0.16);
  border-radius: 6px;
  background: rgba(255, 255, 255, 0.04);
  cursor: pointer;
}

/* The menu's other rows (second slice), as in the mock he approved on
   2026-11-05. */
/* Drawn here rather than left to the system control, whose thumb stops
   short of both ends: at the lowest step the thumb sits flush with the
   start, at the highest flush with the end (his rig pass, 2026-11-07).
   --at is the step as a share of the way, 0 to 1; the fill ends under
   the thumb's centre. */
input[type='range'] {
  appearance: none;
  -webkit-appearance: none;
  display: block;
  width: 100%;
  height: 16px;
  margin: 2px 0 0;
  padding: 0;
  border: 0;
  border-radius: 0;
  background: transparent;
  cursor: pointer;
}

input[type='range']::-webkit-slider-runnable-track {
  height: 6px;
  border-radius: 3px;
  background: linear-gradient(
    to right,
    rgba(var(--tone), 0.9) calc(8px + (100% - 16px) * var(--at, 0)),
    rgba(235, 238, 240, 0.16) calc(8px + (100% - 16px) * var(--at, 0))
  );
}

input[type='range']::-webkit-slider-thumb {
  -webkit-appearance: none;
  appearance: none;
  width: 16px;
  height: 16px;
  margin-top: -5px;
  border: 0;
  border-radius: 50%;
  background: rgb(var(--tone));
}

input[type='range']:focus-visible::-webkit-slider-thumb {
  box-shadow: 0 0 0 3px rgba(var(--tone), 0.35);
}

.label .value {
  float: right;
  color: rgba(var(--tone), 1);
  font-variant-numeric: tabular-nums;
}

.choice.wrap {
  flex-wrap: wrap;
}

/* The whole text always shows: a long one wraps inside its button, and is
   never clipped or cut short with an ellipsis. */
.choice.wrap button {
  flex: 0 1 auto;
  max-width: 100%;
  overflow: visible;
  text-overflow: clip;
  white-space: normal;
  overflow-wrap: anywhere;
  text-align: center;
}

/* One row however long the words: each button as wide as its text. */
.choice.row button {
  flex: 1 1 auto;
  padding: 5px 4px;
  white-space: nowrap;
}

/* Three long German words beside each other: at the usual padding they reach
   past the edge of the panel (I-522). */
.choice.depth button {
  padding: 5px 4px;
}

.rule {
  height: 1px;
  margin: 0 -12px;
  background: rgba(235, 238, 240, 0.08);
}

.toggle {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  cursor: pointer;
}

.toggle.disabled {
  cursor: default;
  opacity: 0.45;
}

.toggle:focus {
  outline: none;
}

.toggle:focus-visible {
  outline: 1px solid rgba(var(--tone), 0.8);
  outline-offset: 2px;
}

.switch {
  position: relative;
  width: 26px;
  height: 14px;
  border-radius: 7px;
  background: rgba(235, 238, 240, 0.16);
  transition: background-color 120ms ease-out;
}

.switch::after {
  content: '';
  position: absolute;
  top: 2px;
  left: 2px;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: rgba(235, 238, 240, 0.85);
  transition: transform 120ms ease-out;
}

.toggle.on .switch {
  background: rgba(var(--tone), 0.6);
}

.toggle.on .switch::after {
  transform: translateX(12px);
  background: rgba(235, 238, 240, 0.96);
}

.sub {
  padding-left: 10px;
  border-left: 1px solid rgba(235, 238, 240, 0.08);
}

.actions {
  display: flex;
  gap: 4px;
}

.act {
  flex: 1;
  padding: 5px 8px;
  border: 1px solid rgba(235, 238, 240, 0.16);
  border-radius: 6px;
  background: rgba(255, 255, 255, 0.04);
  color: rgba(235, 238, 240, 0.85);
  font: inherit;
  cursor: pointer;
}

.act:hover {
  background: rgba(255, 255, 255, 0.08);
}

@media (prefers-reduced-motion: reduce) {
  .switch,
  .switch::after {
    transition: none;
  }
}
</style>

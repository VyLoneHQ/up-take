import { describe, expect, it } from 'vitest';

/**
 * Every Rust module in the crate, read eagerly.
 *
 * `I-96` `F5`: this file imported `overlay.rs` and `placement.rs` by literal
 * path, so a payload declared in a THIRD module needed somebody to remember a
 * third `import` line. That is the per-file closure the Rust half had already
 * removed by reading its source directory, reintroduced on this side in the same
 * change -- and an obligation on an author is the class `A6` calls weak by
 * construction. The glob is resolved by Vite at build time, so a new `.rs` file
 * arrives here without an edit.
 */
const RUST_SOURCES = import.meta.glob('../../src-tauri/src/*.rs', {
  eager: true,
  query: '?raw',
  import: 'default',
}) as Record<string, string>;

/**
 * Every TypeScript module that may declare a wire type, read the same way.
 *
 * ⚠️ **This was `import overlayStateTs from './overlay-state.ts?raw'`**, a
 * single literal path -- which is the exact per-file closure the paragraph
 * above says `I-96` `F5` removed from the Rust half, left standing on this one
 * in the same change. Roadmap 1.14 is the third module that comment predicted:
 * `settings-model.ts` declares `Settings` and `Facts`, Rust pins keys for both,
 * and the pairing found neither until this glob replaced the import.
 *
 * It was not a silent failure -- `leaves no Rust payload unpaired` went red, as
 * designed. The defect was that it could only ever go red for whoever happened
 * to add the payload, and the fix was an edit here that nothing would have
 * asked for.
 */
const TS_SOURCES = import.meta.glob(['./*.ts', '!./*.test.ts'], {
  eager: true,
  query: '?raw',
  import: 'default',
}) as Record<string, string>;

/**
 * UP-TAKE `I-67`, round 2 finding `F7`: `overlay-state.ts` is a second
 * hand-written copy of all twelve payload shapes and nothing compared it to
 * Rust.
 *
 * `src-tauri/src/payload_keys.rs` closed one half of this. It pins what each
 * payload actually serializes to, by serializing it -- which is the only thing
 * that can see a `#[serde(rename_all)]`, and the reason `UT-F-72` existed. But
 * it pins the RUST side alone. The frontend indexes these payloads through
 * interfaces typed out by hand on this side, and a field renamed in Rust with
 * its key table updated in the same commit leaves this file describing a wire
 * that no longer exists: `svelte-check` is green, because a TypeScript
 * interface is a claim about incoming JSON that nothing verifies, and the read
 * is `undefined` at runtime.
 *
 * The backlog row's own words are that "the repo already pays this cost twice",
 * and the `ts-rs`/`specta` rejection never engaged with that. This is the third
 * copy noticing the second.
 *
 * ## Why the key literals in the Rust tests are a trustworthy source
 *
 * They would not be, on their own -- they are string literals somebody typed.
 * What makes them usable is that `assert_keys` compares each one against
 * `serde_json` output for a real value of that type, in a test that runs in CI.
 * So the literal list is not a claim ABOUT the wire, it is a value already
 * checked against the wire, and reading it here needs no build step, no
 * generated artefact and no CI check that the artefact is current -- the three
 * moving parts `payload_keys.rs` gives as its reason for not generating.
 *
 * ## What this CANNOT see
 *
 * Types, entirely: `hovered: number | null` against a Rust `Option<usize>` is
 * not checked here and is not checkable from text. Only the set of keys. A
 * payload that reaches the frontend without an `assert_keys` call is invisible
 * to this file, which is what `payload_keys.rs`'s own coverage control exists
 * to make impossible. And an interface this file does not name is unchecked --
 * so the pairing is asserted to be complete, below, rather than left to whoever
 * adds the next payload.
 */

/** Rust payload type name -> the interface name this file gives it. */
const RENAMED: Record<string, string> = {
  // The one pair whose names differ. Rust emits one area as `AreaPayload`;
  // this side calls the same object an `AreaView`, because on the frontend it
  // is what gets drawn rather than what arrived. Documented rather than
  // renamed: renaming either side is a change to a public-ish surface for
  // tidiness, and the point of this file is that the two are checked, not that
  // they are spelled alike.
  AreaPayload: 'AreaView',
  // A watch area's tuning (roadmap 1.65) crosses inside `PanelView`; the
  // page names it for the panel that shows it, as it does `PanelView`.
  Tuning: 'PanelTuning',
};

/**
 * TypeScript interfaces that deliberately have no Rust sender.
 *
 * The reason is READ, not decorative: a blank one is refused below, for the same
 * argument `assert_payload_coverage`'s exempt list makes on the Rust side. An
 * exemption nobody had to justify is one nobody notices has stopped applying.
 *
 * These four are the reason the reverse pairing needs an escape hatch at all:
 * `overlay-state.ts` is not purely a mirror of the wire, and a reader told it is
 * "a second hand-written copy of all twelve payload shapes" will misread the
 * first entry below. That misreading was raised as unease by the round-2
 * independent review; writing the distinction down here is the answer to it.
 */
const PAIRS_EXEMPT: Record<string, string> = {
  // --- not payloads, from the modules the glob above now reaches ----------
  Look:
    'notice.ts. The look a card page draws its stack in (roadmap 1.72), read ' +
    'on this side from the theme and size of the NoticePayload that arrived; ' +
    'nothing sends it.',
  Section:
    'settings-model.ts. A group of settings rows with a label, built on this ' +
    'side from the settings and facts that DID arrive; nothing sends it.',
  Pane: 'settings-model.ts. Built on this side, like Section.',
  GridCell:
    'settings-model.ts. One cell of the card position picker, built on this ' +
    'side from the two position settings that DID arrive; nothing sends it.',
  AppearanceVars:
    'appearance.ts. The CSS custom properties computed from two settings ' +
    'that arrived as percentages; a style attribute, not a wire shape.',
  KeyRow:
    'coach-copy.ts. One line of the keybind reference, composed on this side ' +
    'from a key name written in that file and a translated sentence.',
  TypeRow: 'coach-copy.ts. One area type on the tour step 2, like KeyRow.',
  SliderRange:
    'panel.ts. The bounds and step of one of the sliders in the panel, written in ' +
    'that file; nothing sends it.',
  CardLine:
    'notice.ts. A card line split for typesetting, from a Card; nothing sends it.',
  Card:
    'notice.ts. One card on the notification stack (ADR-0054), built on this ' +
    'side from the NoticePayload that DID arrive, with its count and lifetime.',
  OcrHandle:
    'overlay-state.ts. One selection handle of an in-place OCR area, computed ' +
    'on this side from the words and selection that DID arrive (roadmap 1.41).',
  CssRect:
    'regions.ts. CSS pixels, converted on this side from the physical ' +
    'geometry Rust sends (ADR-0011 makes the WebView the authority on scale, ' +
    'so Rust deliberately does not pre-convert).',

  FrozenStill:
    'wire-derived but not a Rust payload TYPE: serde sends a bare tuple ' +
    '(x, y, w, h, url) and `stillsFromWire` builds this shape on arrival, so ' +
    'there is no named Serialize struct on the other side to pair with.',
  AreaFrame:
    'computed on this side. CSS geometry plus styling state, derived from an ' +
    'AreaView after it arrives; nothing sends it.',
  MenuItemFrame:
    'computed on this side, like AreaFrame. Laid out from MenuView.',
  MenuFrame: 'computed on this side, like AreaFrame. Laid out from MenuView.',
};

/** The arguments of a call, split at top level, given the text inside its parens. */
function argumentsOf(inside: string): string[] {
  const args: string[] = [];
  let depth = 0;
  let quoted = false;
  let start = 0;
  for (let at = 0; at < inside.length; at += 1) {
    const ch = inside[at];
    if (quoted) {
      if (ch === '"' && inside[at - 1] !== String.fromCharCode(92))
        quoted = false;
      continue;
    }
    if (ch === '"') quoted = true;
    else if (ch === '(' || ch === '[' || ch === '{') depth += 1;
    else if (ch === ')' || ch === ']' || ch === '}') depth -= 1;
    else if (ch === ',' && depth === 0) {
      args.push(inside.slice(start, at).trim());
      start = at + 1;
    }
  }
  const last = inside.slice(start).trim();
  if (last) args.push(last);
  return args;
}

/** The string literals in a `&["a", "b"]` slice literal. */
function literals(slice: string): string[] {
  return [...slice.matchAll(/"([^"]*)"/g)].map((m) => m[1]);
}

/**
 * The keys named by the last argument of an `assert_keys` call.
 *
 * That argument is a slice literal at most call sites and a named `const` at
 * one -- `StatePayload`'s list is long enough to have been lifted out. Reading
 * only the literal form silently produced no keys for that payload, and a
 * payload with no keys is a payload this file does not compare, which is this
 * test passing for the reason it exists. So an unresolvable argument throws.
 */
function keysOf(argument: string, source: string, what: string): string[] {
  if (argument.startsWith('&[')) {
    return literals(argument);
  }
  const named = argument.match(/^[A-Z][A-Z0-9_]*$/);
  if (named) {
    const declaration = source.match(
      new RegExp(`const ${argument}: &\\[&str\\] = &\\[([^\\]]*)\\]`),
    );
    if (declaration) {
      return literals(declaration[1]);
    }
  }
  throw new Error(
    `${what}: cannot read the key list from \`${argument}\` -- a slice literal or a \`const NAME: &[&str]\` in the same file are the two forms this understands.`,
  );
}

/** The `assert_keys` calls in one Rust source: type name -> sorted keys. */
function rustPayloadKeys(source: string, what: string): Map<string, string[]> {
  const found = new Map<string, string[]>();
  let at = source.indexOf('assert_keys(');
  while (at >= 0) {
    // Walk to the matching close paren so a multi-line call reads the same
    // as a single-line one.
    let depth = 0;
    let end = at + 'assert_keys'.length;
    for (; end < source.length; end += 1) {
      const ch = source[end];
      if (ch === '(') depth += 1;
      if (ch === ')') {
        depth -= 1;
        if (depth === 0) break;
      }
    }
    const args = argumentsOf(source.slice(at + 'assert_keys('.length, end));
    const name = args[0]?.match(/^"([A-Za-z_][A-Za-z0-9_]*)"$/);
    if (name && args.length >= 2) {
      const keys = keysOf(args[args.length - 1], source, what);
      if (keys.length === 0) {
        throw new Error(
          `${what}: \`${name[1]}\` resolved to an empty key list.`,
        );
      }
      found.set(name[1], keys.slice().sort());
    }
    at = source.indexOf('assert_keys(', end);
  }
  // A module with no `assert_keys` calls is ORDINARY, not a failure: since the
  // glob replaced two literal imports, most of the fifteen crate sources have no
  // payloads at all. This threw per file until 2026-08-22, which was right when
  // only `overlay.rs` and `placement.rs` were read and wrong the moment the file
  // list stopped being hand-picked.
  //
  // The silent-empty case the throw existed for is not lost, only moved to the
  // granularity where it is true: `finds a payload table on both sides` asserts
  // the COMBINED map has at least twelve entries, so a renamed or reshaped
  // `assert_keys` still turns this file red rather than agreeing with anything.
  return found;
}

/** The property names of every `export interface` in a TypeScript source. */
function tsInterfaceKeys(source: string): Map<string, string[]> {
  // Block comments first: JSDoc here contains `{@link ...}`, whose braces
  // would otherwise be counted as structure.
  const stripped = source
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/.*$/gm, '');
  const found = new Map<string, string[]>();
  const lines = stripped.split('\n');
  for (let i = 0; i < lines.length; i += 1) {
    const opens = lines[i].match(/^export interface ([A-Za-z0-9_]+)\s*\{/);
    if (!opens) continue;
    const keys: string[] = [];
    let depth = 1;
    for (let j = i + 1; j < lines.length && depth > 0; j += 1) {
      const line = lines[j];
      const before = depth;
      depth +=
        (line.match(/\{/g) ?? []).length - (line.match(/\}/g) ?? []).length;
      if (before !== 1) continue;
      const property = line.match(/^\s{2}([A-Za-z0-9_]+)\??\s*:/);
      if (property) keys.push(property[1]);
    }
    found.set(opens[1], keys.slice().sort());
  }
  return found;
}

const rust = new Map(
  Object.entries(RUST_SOURCES).flatMap(([path, source]) => {
    const file = path.slice(path.lastIndexOf('/') + 1);
    return [...rustPayloadKeys(source, file)];
  }),
);
const ts = new Map(
  Object.values(TS_SOURCES).flatMap((source) => [...tsInterfaceKeys(source)]),
);
if (ts.size === 0) {
  // The silent-empty case the old per-file throw guarded, kept at the
  // granularity where it is now true: a reshaped `export interface` that this
  // extractor stops recognising would otherwise make every pairing below
  // agree with nothing.
  throw new Error('no exported interfaces found in any TypeScript module');
}

describe('every payload arrives under the keys this side reads', () => {
  it('finds a payload table on both sides', () => {
    // The silent failure this whole file is exposed to: two extractions that
    // find nothing agree perfectly.
    expect(rust.size).toBeGreaterThanOrEqual(12);
    expect(ts.size).toBeGreaterThanOrEqual(12);
  });

  it.each([...rust.keys()])('%s has the same keys in TypeScript', (name) => {
    const tsName = RENAMED[name] ?? name;
    const declared = ts.get(tsName);
    expect(
      declared,
      `Rust pins keys for \`${name}\` and no TypeScript module declares \`${tsName}\`. Add the interface, or map the name in RENAMED with a reason.`,
    ).toBeDefined();
    expect(declared).toEqual(rust.get(name));
  });

  it('leaves no Rust payload unpaired', () => {
    // `it.each` over an empty list passes, so the count is asserted apart
    // from the comparison it drives.
    const unpaired = [...rust.keys()].filter(
      (name) => !ts.has(RENAMED[name] ?? name),
    );
    expect(unpaired).toEqual([]);
  });

  it('refuses a PAIRS_EXEMPT entry with a blank reason', () => {
    const blank = Object.entries(PAIRS_EXEMPT)
      .filter(([, reason]) => reason.trim() === '')
      .map(([name]) => name);
    expect(
      blank,
      'an exemption nobody had to justify is one nobody notices has stopped applying',
    ).toEqual([]);
  });

  it('leaves no TypeScript payload interface unpaired', () => {
    // `I-96` `F7`: the pairing ran Rust -> TypeScript only, while this file's
    // own doc called it complete. A ghost interface with no Rust counterpart
    // passed, and the modules read here carry more exported interfaces than
    // there are payloads, so the `ts.size >= 12` floor had slack to hide it in.
    //
    // The other direction is not symmetric and must not be written as though it
    // were: these modules legitimately declare interfaces that are not
    // payloads at all, and since the glob replaced the single import there are
    // more of them, from more files. PAIRS_EXEMPT names each with its module. So this compares against the set the extractor already
    // decided are payload-shaped, and PAIRS_EXEMPT names the ones that are
    // deliberately TypeScript-only, with a reason each.
    const rustNames = new Set(
      [...rust.keys()].map((name) => RENAMED[name] ?? name),
    );
    const unpaired = [...ts.keys()].filter(
      (name) => !rustNames.has(name) && !(name in PAIRS_EXEMPT),
    );
    expect(
      unpaired,
      'a TypeScript interface describes a payload no Rust module sends. Either ' +
        'Rust stopped sending it and this side still claims it, or it never ' +
        'existed. Add it to PAIRS_EXEMPT with a reason if it is deliberate.',
    ).toEqual([]);
  });
});

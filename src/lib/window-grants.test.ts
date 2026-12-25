import { describe, expect, it } from 'vitest';
import announcerSource from '../../node_modules/@sveltejs/kit/src/runtime/components/root.svelte?raw';
import shellCss from '../../static/shell.css?raw';
import appHtml from '../app.html?raw';
import {
  DRAG_PERMISSION,
  type FileScan,
  makeResolver,
  type Problem,
  type ScanOptions,
  type Sources,
  scanFrom,
} from './page-scan';

/**
 * Two promises about what a page can do, read from the files that make them:
 * each window may call exactly the commands its own page calls, and the content
 * policy allows only what the pages load.
 *
 * Both fail quietly when they are wrong. A command missing from a capability is
 * a button that does nothing, and a picture missing from the policy is an area
 * that stays blank. A grant too many shows nowhere at all.
 *
 * # How it reads the pages (PRD-0002)
 *
 * With a parser, not with text patterns: the TypeScript compiler reads `.ts`
 * and `.js` files and the script and every template expression of a `.svelte`
 * file, and Svelte's own parser reads the markup (`page-scan.ts`; its own
 * drills are in `page-scan.test.ts`). A comment is not a node and a string is
 * only a string, so neither counts as a call. Each window's files are found by
 * following the imports from its route, whatever the folder or extension.
 * The test fails, naming the file and line, on anything it cannot account for:
 * a use of `invoke` that is not a direct call with a plain string (but for the
 * two hand-ons written in `OPTIONS`), an import from `@tauri-apps/*` that is
 * not in the table in `page-scan.ts`, `window.__TAURI__`, or an import the
 * resolver cannot follow.
 *
 * # What it cannot see
 *
 * - Code built at run time: `eval`, `new Function`, a script written into the
 *   page, a command name put together from pieces (that one is refused, but
 *   only where it is written as a call to `invoke`).
 * - Any package other than `svelte`, `$app` and `@sveltejs/kit` that a page
 *   imports and that itself reaches the Tauri interface: bare imports other than
 *   those are refused, but what is inside the three is not read.
 * - A drag region added by a spread (`{...props}`) or by script other than the
 *   attribute and the string `data-tauri-drag-region`.
 * - A command only a Rust file sends a window (events a page emits are refused
 *   in pages; the Rust side is not read here).
 * - Every way to load something the policy refuses. It knows the shapes the
 *   pages use today, not, for example, a `<style>` in `<svelte:head>`, a
 *   handler written as a plain attribute (`onclick="..."`), or an `<img>`
 *   whose address a variable holds. Such a thing stays blank or does nothing.
 * - Whether the windows really work: no window is started. That is checked by
 *   hand before a release.
 *
 * So this notices drift between the pages and their grants; it does not prove
 * there is none. What enforces both is the running app: Tauri refuses a call a
 * window has not been granted and the webview refuses what the policy does not
 * allow, so a miss here is a broken feature, not an open door. The test keeps the grants exact so that a
 * button never silently does nothing and no window keeps a grant it does not
 * use.
 *
 * # Workflow check
 *
 * 1. Cost of one run: about 4 s of wall time (median 4.1 s of five warm runs of
 *    this file alone, 2.9 to 4.4 s), almost all of it loading the sources and
 *    the two parsers. The checks themselves take 25 ms. No money, none of
 *    anyone's time.
 * 2. Whether it can finish: it reads files and compares lists, with no
 *    process, network or window, so it ends in a few seconds.
 * 3. The total: about 4 s a run. The web job runs on pushes to main, on each
 *    push to a pull request, in the merge queue and by hand (`ci.yml`); say 300
 *    runs a month, so 1200 s, about 20 minutes of runner time a month.
 * 4. Nothing done twice: it is part of the web job's one `vitest run`, not a
 *    second run. No automated test starts the packaged app's windows: that is
 *    checked by hand before a release, and says nothing about whether grants
 *    match pages. The web job's `vitest run` is the only automated run of this
 *    check.
 * 5. Cheapest version: this one, a test in the run that already exists, with
 *    the two parsers the project already has. Text patterns were cheaper and
 *    three review rounds each found a shape that fooled them. A script outside
 *    vitest would be a second step to start for the same files.
 * 6. It stops when it fails, and runs once per web job, no retry.
 */
const read = <T>(files: Record<string, unknown>) => files as Record<string, T>;

const CAPABILITIES = read<{
  identifier: string;
  windows: string[];
  permissions: (string | { identifier: string })[];
  remote?: unknown;
  local?: boolean;
  platforms?: unknown;
}>(
  import.meta.glob('../../src-tauri/capabilities/*.json', {
    eager: true,
    import: 'default',
  }),
);

/** Every file Tauri would read as a capability: it reads the whole folder,
 * whatever the extension and however deep (`tauri-build` globs
 * `capabilities/**`), so the test names them all. */
const CAPABILITY_FILES = Object.keys(
  import.meta.glob('../../src-tauri/capabilities/**/*', {
    eager: true,
    query: '?url',
    import: 'default',
  }),
);

const TAURI_CONFIGS = read<{
  app?: { security?: { csp?: Record<string, string> | string | null } };
}>(
  import.meta.glob('../../src-tauri/tauri*.conf.json', {
    eager: true,
    import: 'default',
  }),
);

const RUST = read<string>(
  import.meta.glob(['../../src-tauri/src/*.rs', '../../src-tauri/build.rs'], {
    eager: true,
    query: '?raw',
    import: 'default',
  }),
);

/** Every source file a page can come from: the whole of `src`, whatever the
 * folder or extension. Tests are not pages; `page-scan.ts` is this test's own
 * parser and no page imports it (if one did, the import would not resolve). */
const norm = (key: string) =>
  new URL(key, 'file:///src/lib/window-grants.test.ts').pathname;

const SOURCES: Sources = Object.fromEntries(
  Object.entries(
    import.meta.glob(
      ['../**/*.{svelte,ts,js}', '!../**/*.test.*', '!../**/page-scan.ts'],
      { eager: true, query: '?raw', import: 'default' },
    ),
  ).map(([key, source]) => [norm(key), source as string]),
);

/** Data and style files a page may import; read as leaves, never followed. */
const DATA_FILES = Object.keys(
  import.meta.glob(['../**/*.{json,css}', '../../locales/**/*.json'], {
    eager: true,
    query: '?url',
    import: 'default',
  }),
).map(norm);

/** The two ways `invoke` may travel that are not a call with a literal name,
 * both written out here so nothing else is allowed:
 * - the overlay page hands it to helpers it imports from `overlay-state.ts`,
 *   whose own parameter is declared `invoke: Invoke`;
 * - the panel page's `set` helper passes its `command` parameter on, and every
 *   call to `set` names its command as a literal. */
const OPTIONS: ScanOptions = {
  resolve: makeResolver([...Object.keys(SOURCES), ...DATA_FILES]),
  handOn: { '/src/routes/+page.svelte': ['/src/lib/overlay-state.ts'] },
  dynamic: {
    '/src/routes/panel/+page.svelte': { helper: 'set', param: 'command' },
  },
};

/** Every source file, read with the parser. */
const SCANS = scanFrom(Object.keys(SOURCES), SOURCES, OPTIONS);

/** The commands a window can call: those of the files that import `invoke`
 * themselves, and those of the helper files they hand it to. A file that only
 * receives `invoke` as a parameter (`overlay-state.ts`, reached by the settings
 * page for its labels) calls nothing for a window that does not hand it one. */
function commandsOf(scans: FileScan[]): string[] {
  const own = scans.filter((s) => s.importsInvoke).flatMap((s) => s.commands);
  const handed = scans
    .flatMap((s) => s.handsOn)
    .flatMap((path) => SCANS.get(path)?.commands ?? []);
  return [...own, ...handed].map((c) => c.name);
}

/** A window's files: its route's own files and the layout, and everything their
 * value imports reach, by following the imports. */
function reach(roots: string[]): FileScan[] {
  const seen = new Map<string, FileScan>();
  const queue = roots.filter((r) => SCANS.has(r));
  while (queue.length > 0) {
    const path = queue.pop() as string;
    const scan = SCANS.get(path);
    if (!scan || seen.has(path)) continue;
    seen.set(path, scan);
    queue.push(...scan.follows.filter((f) => SCANS.has(f)));
  }
  return [...seen.values()];
}

/** The capability of each window, the label its Rust module gives it, and the
 * route its page is served at. */
const WINDOWS = [
  {
    capability: 'default',
    label: ['overlay.rs', 'WINDOW_LABEL'],
    route: '',
  },
  {
    capability: 'settings',
    label: ['settings_window.rs', 'WINDOW_LABEL'],
    route: 'settings',
  },
  { capability: 'panel', label: ['panel.rs', 'LABEL'], route: 'panel' },
  {
    capability: 'notice',
    label: ['notice.rs', 'LABEL_PREFIX'],
    route: 'notice',
  },
  {
    capability: 'picker',
    label: ['picker.rs', 'LABEL_PREFIX'],
    route: 'picker',
  },
  // Its label is built from the file's name; `licence_window.rs` has its own
  // test that the capability covers it.
  { capability: 'licence', label: null, route: 'licence' },
] as const;

const rootsOf = (route: string) =>
  [
    `/src/routes/${route ? `${route}/` : ''}+page.svelte`,
    `/src/routes/${route ? `${route}/` : ''}+page.ts`,
    '/src/routes/+layout.ts',
    '/src/routes/+layout.svelte',
  ].filter((path) => path in SOURCES);

const problemsOf = (scans: Iterable<FileScan>, kind: Problem['kind']) =>
  [...scans].flatMap((s) =>
    s.problems
      .filter((p) => p.kind === kind)
      .map((p) => `${p.file}:${p.line}: ${p.message}`),
  );

/** The Rust file that makes each window, and the route its page is served at
 * (the overlay's is the configuration's own: the root). */
const ROUTES = [
  ['default', null, ''],
  ['settings', 'settings_window.rs', 'settings'],
  ['panel', 'panel.rs', 'panel'],
  ['notice', 'notice.rs', 'notice'],
  ['picker', 'picker.rs', 'picker'],
  ['licence', 'licence_window.rs', 'licence'],
] as const;

const rust = (file: string) => {
  const source = RUST[`../../src-tauri/${file}`];
  if (!source) throw new Error(`${file} was not read`);
  return source;
};

/** The names in `build.rs`'s list. */
function manifestCommands(): string[] {
  const list = rust('build.rs').match(/const COMMANDS[^=]*= &\[([^\]]*)\]/);
  return [...(list?.[1] ?? '').matchAll(/"(\w+)"/g)].map((m) => m[1]);
}

/** The names in each of `lib.rs`'s `generate_handler!` lists. */
function handlerLists(): string[][] {
  return [
    ...rust('src/lib.rs').matchAll(/generate_handler!\[([\s\S]*?)\n\s*\]/g),
  ].map((list) =>
    [...list[1].matchAll(/^\s*\w+::(\w+),?\s*$/gm)].map((m) => m[1]),
  );
}

const sorted = (names: Iterable<string>) => [...new Set(names)].sort();

/** What a file strips of comments. */
function withoutComments(source: string): string {
  // Until nothing changes: one pass can join the halves of a new comment.
  let text = source;
  for (let before = ''; before !== text; ) {
    before = text;
    text = text.replace(/<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '');
  }
  return text.replace(/^\s*\/\/.*$/gm, '');
}

/** The shell's stylesheet as the browser reads it: its comments left out. */
const shell = withoutComments(shellCss);

/** The two commands only a debug build registers (`lib.rs` says why). */
const DEBUG_ONLY = ['overlay_report_freeze_latency', 'overlay_report_scale'];

const permissionsOf = (capability: string) => {
  const file = CAPABILITIES[`../../src-tauri/capabilities/${capability}.json`];
  if (!file) throw new Error(`no capability file ${capability}.json`);
  return file.permissions.map((p) =>
    typeof p === 'string' ? p : p.identifier,
  );
};

describe('the commands each window may call', () => {
  const manifest = manifestCommands();
  const known = new Set(manifest);

  it('names every registered command in build.rs, and no other', () => {
    const lists = handlerLists();
    expect(lists).toHaveLength(2);
    // The debug list comes first, under its own `cfg`; the release list holds
    // every command but the two that only a debug build has.
    expect(rust('src/lib.rs')).toMatch(
      /#\[cfg\(debug_assertions\)\]\s*\{\s*tauri::generate_handler!\[/,
    );
    const [debug, release] = lists;
    expect(sorted(debug)).toEqual(sorted(manifest));
    expect(sorted(release)).toEqual(
      sorted(manifest.filter((name) => !DEBUG_ONLY.includes(name))),
    );
    for (const name of DEBUG_ONLY) expect(known.has(name), name).toBe(true);
    expect(debug).toHaveLength(new Set(debug).size);
    expect(release).toHaveLength(new Set(release).size);
    expect(manifest).toHaveLength(known.size);
  });

  it('has the build use that list', () => {
    expect(rust('build.rs')).toMatch(
      /\.app_manifest\(\s*tauri_build::AppManifest::new\(\)\.commands\(COMMANDS\)/,
    );
  });

  it.each(ROUTES)(
    'serves the page that $0 is granted for, to the window that has it',
    (capability, file, route) => {
      const window = WINDOWS.find((w) => w.capability === capability);
      expect(window?.route).toBe(route);
      if (file) {
        const served = [
          ...withoutComments(rust(`src/${file}`)).matchAll(
            /WebviewUrl::App\(\s*(?:format!\()?"(\w+)\//g,
          ),
        ].map((m) => m[1]);
        expect(served).toEqual([route]);
      } else {
        // The overlay is the window the configuration lists, at its default
        // address, which is the root route.
        const config = TAURI_CONFIGS['../../src-tauri/tauri.conf.json'] as {
          app?: { windows?: { label?: string; url?: string }[] };
        };
        const [first, ...others] = config.app?.windows ?? [];
        expect(first?.label ?? 'main').toBe('overlay');
        expect(first?.url).toBeUndefined();
        expect(others).toEqual([]);
      }
    },
  );

  it('has every capability file in force, each under its own name', () => {
    // With no `capabilities` list in a configuration, Tauri enables every file
    // in `capabilities/`; a list would leave out whatever it does not name.
    for (const [path, config] of Object.entries(TAURI_CONFIGS))
      expect(
        (config.app?.security as { capabilities?: unknown } | undefined)
          ?.capabilities,
        path,
      ).toBeUndefined();
    for (const [path, file] of Object.entries(CAPABILITIES))
      expect(file.identifier, path).toBe(path.match(/\/(\w+)\.json$/)?.[1]);
  });

  it('has one capability per window, and no other', () => {
    expect(sorted(Object.keys(CAPABILITIES))).toEqual(
      sorted(
        WINDOWS.map((w) => `../../src-tauri/capabilities/${w.capability}.json`),
      ),
    );
  });

  it.each(WINDOWS)(
    'grants $capability exactly the commands its page calls',
    ({ capability, route }) => {
      // From the calls in the syntax tree: a name in a comment or a string, or
      // a name in a file the page does not reach, justifies no grant. The one
      // call that takes its name from a variable is the panel's `set` helper,
      // whose callers are among the calls found.
      const called = commandsOf(reach(rootsOf(route)));
      expect(called.length).toBeGreaterThan(0);
      const granted = permissionsOf(capability).filter((p) => !p.includes(':'));
      expect(sorted(granted)).toEqual(
        sorted(called.map((name) => `allow-${name.replaceAll('_', '-')}`)),
      );
    },
  );

  it('has every call to invoke name a registered command', () => {
    const calls = [...SCANS.values()].flatMap((s) =>
      s.commands.map((c) => ({ ...c, path: s.path })),
    );
    expect(calls.length).toBeGreaterThan(20);
    expect(calls.filter(({ name }) => !known.has(name))).toEqual([]);
  });

  it('reads every file a page reaches, and understands every use of the Tauri interface', () => {
    // Fail closed: a use of `invoke` that is not a direct call with a literal
    // name (or one of the two hand-ons in `OPTIONS`), an import from
    // `@tauri-apps/*` that is not in the table of `page-scan.ts`, a window
    // handle used any other way than `getCurrentWindow().show()`, an import the
    // resolver cannot follow, or `window.__TAURI__`: each is listed here with
    // its file and line.
    expect(
      problemsOf(SCANS.values(), 'tauri').concat(
        problemsOf(SCANS.values(), 'import'),
      ),
    ).toEqual([]);
    for (const w of WINDOWS)
      expect(reach(rootsOf(w.route)).length).toBeGreaterThan(1);
  });

  it.each(WINDOWS)(
    'grants $capability the core permissions its page asks for, and no more',
    ({ capability, route }) => {
      const needed = reach(rootsOf(route)).flatMap((s) => [...s.core]);
      const granted = permissionsOf(capability).filter((p) =>
        p.startsWith('core:'),
      );
      expect(sorted(granted)).toEqual(sorted(needed));
    },
  );

  it('finds every file that uses the Tauri interface in a window that reaches it', () => {
    const reached = new Set(
      WINDOWS.flatMap((w) => reach(rootsOf(w.route)).map((s) => s.path)),
    );
    const users = [...SCANS.values()]
      .filter((s) => s.usesTauri)
      .map((s) => s.path);
    expect(users.filter((path) => !reached.has(path))).toEqual([]);
    // And no file calls a command that no window's own `invoke` runs for it.
    const handed = new Set([...SCANS.values()].flatMap((s) => s.handsOn));
    expect(
      [...SCANS.values()]
        .filter(
          (s) =>
            s.commands.length > 0 && !s.importsInvoke && !handed.has(s.path),
        )
        .map((s) => s.path),
    ).toEqual([]);
    expect(DRAG_PERMISSION).toContain('start-dragging');
  });

  it.each(WINDOWS.filter((w) => w.label !== null))(
    'names the window $capability is for as Rust does',
    ({ capability, label }) => {
      const [file, constant] = label as readonly [string, string];
      const value = rust(`src/${file}`).match(
        new RegExp(`const ${constant}: &str = "([^"]+)"`),
      )?.[1];
      expect(value).toBeTruthy();
      const { windows } =
        CAPABILITIES[`../../src-tauri/capabilities/${capability}.json`];
      expect(windows).toEqual([
        constant === 'LABEL_PREFIX' ? `${value}*` : value,
      ]);
    },
  );

  it('gives the licence capability exactly the licence windows', () => {
    // Its label is built from the file's name, so the pattern is the one
    // `licence_window.rs` builds every label with, and nothing else.
    expect(rust('src/licence_window.rs')).toContain(
      'format!("licence-{which}")',
    );
    expect(
      CAPABILITIES['../../src-tauri/capabilities/licence.json'].windows,
    ).toEqual(['licence-*']);
  });

  it('has no capability file the test does not read', () => {
    // A TOML file or one in a subfolder is in force too.
    for (const file of CAPABILITY_FILES)
      expect(file).toMatch(/\/capabilities\/[\w-]+\.json$/);
    expect(CAPABILITY_FILES.length).toBe(Object.keys(CAPABILITIES).length);
  });

  it('applies every capability to local pages on every platform', () => {
    for (const [path, file] of Object.entries(CAPABILITIES)) {
      expect(file.local, path).not.toBe(false);
      expect(file.platforms, path).toBeUndefined();
    }
  });

  it('grants no default set, and nothing to a remote page', () => {
    for (const [path, file] of Object.entries(CAPABILITIES)) {
      expect(file.remote, path).toBeUndefined();
      for (const p of file.permissions) {
        const id = typeof p === 'string' ? p : p.identifier;
        expect(id, path).toMatch(/^(core:\w+:)?allow-[a-z-]+$/);
      }
    }
  });
});

describe('the content policy', () => {
  const policy =
    TAURI_CONFIGS['../../src-tauri/tauri.conf.json']?.app?.security?.csp;
  const sources = (directive: string) => {
    if (!policy || typeof policy === 'string') throw new Error('no policy map');
    return policy[directive]?.split(' ') ?? [];
  };

  it('is set once, in the configuration every build starts from', () => {
    expect(policy).toBeTypeOf('object');
    const others = Object.entries(TAURI_CONFIGS).filter(
      ([path, config]) =>
        !path.endsWith('/tauri.conf.json') && config.app?.security,
    );
    expect(others).toEqual([]);
  });

  it('names exactly the directives it was checked for', () => {
    // A directive nobody asserted (`style-src-elem` for one) can override one
    // that was, so the set is closed.
    expect(Object.keys(policy as object).sort()).toEqual(
      [
        'base-uri',
        'connect-src',
        'default-src',
        'form-action',
        'frame-src',
        'img-src',
        'object-src',
        'script-src',
        'style-src',
      ].sort(),
    );
  });

  it("runs only the app's own scripts and styles", () => {
    expect(sources('default-src')).toEqual(["'self'"]);
    expect(sources('script-src')).toEqual(["'self'"]);
    expect(sources('style-src')).toEqual(["'self'"]);
  });

  it("reaches no address but the app's own", () => {
    expect(sources('connect-src')).toEqual([
      "'self'",
      'ipc:',
      'http://ipc.localhost',
    ]);
    for (const directive of [
      'object-src',
      'frame-src',
      'base-uri',
      'form-action',
    ])
      expect(sources(directive), directive).toEqual(["'none'"]);
  });

  it("shows the app's own pictures", () => {
    const scheme = rust('src/captures.rs').match(
      /pub const SCHEME: &str = "([^"]+)"/,
    )?.[1];
    expect(scheme).toBeTruthy();
    expect(sources('img-src')).toEqual([
      "'self'",
      'blob:',
      `${scheme}:`,
      `http://${scheme}.localhost`,
    ]);
    // And the policy covers the addresses the app really makes: the forms
    // `pin_url` and the picker's `still_url` put in a page, read from the code
    // that builds them.
    for (const file of ['src/captures.rs', 'src/freeze.rs']) {
      const forms = [
        ...withoutComments(rust(file).split('#[cfg(test)]')[0]).matchAll(
          /format!\("([^"]*localhost[^"]*)"/g,
        ),
      ].map((m) =>
        m[1]
          .replaceAll('{SCHEME}', scheme ?? '')
          .replaceAll('{}', scheme ?? ''),
      );
      expect(forms, file).toHaveLength(2);
      for (const form of forms) {
        const origin = form.match(/^([\w-]+):\/\/([^/]+)/);
        expect(origin, form).not.toBeNull();
        const [, kind, host] = origin ?? [];
        // `http://<scheme>.localhost` is the Windows form, a plain origin;
        // `<scheme>://localhost` the form of other systems, a whole scheme.
        const allowed = kind === 'http' ? `http://${host}` : `${kind}:`;
        expect(sources('img-src'), form).toContain(allowed);
      }
    }
  });

  it("gives SvelteKit's announcer the style it carries, which the policy refuses", () => {
    const attribute = announcerSource.match(
      /id="svelte-announcer"[\s\S]*?style="([^"]+)"/,
    )?.[1];
    expect(attribute).toBeTruthy();
    const rule = shell.match(/#svelte-announcer\s*\{([^}]*)\}/)?.[1] ?? '';
    const normal = (text: string) => text.replace(/\s+/g, ' ').trim();
    const declared = normal(rule)
      .split(';')
      .map((d) => normal(d).replace(/\s*:\s*/, ': '))
      .filter(Boolean);
    const wanted = (attribute ?? '')
      .split(';')
      .map((d) => normal(d).replace(/\s*:\s*/, ': '))
      .filter(Boolean);
    expect(wanted.length).toBeGreaterThan(5);
    for (const declaration of wanted)
      expect(declared, declaration).toContain(declaration);
  });

  it('keeps the rules the shell moved out of its markup', () => {
    // `app.html` once carried these as inline styles, which the policy refuses.
    const rule = (selector: string) =>
      shell.match(new RegExp(`${selector}\\s*\\{([^}]*)\\}`))?.[1] ?? '';
    expect(rule('body')).toMatch(/background:\s*transparent;/);
    expect(rule('\\.app-root')).toMatch(/display:\s*contents;/);
    // And the element that wraps the page carries the class (review round 6).
    expect(appHtml).toMatch(
      /<div class="app-root">\s*%sveltekit\.body%\s*<\/div>/,
    );
  });

  it('has the pages load only the kinds of resource the policy allows', () => {
    // Pictures come from addresses the app makes (pins and stills, by
    // `captures.rs` and `freeze.rs`) or from a blob the page makes: never from
    // an address written in a page, a fixed `<img src>`, a `url()` that is not
    // a blob or a fragment, or a style set from script as an attribute. Read
    // from the syntax tree, so a comment cannot hide one.
    expect(problemsOf(SCANS.values(), 'resource')).toEqual([]);
    expect(SOURCES['/src/routes/picker/+page.svelte']).toContain(
      'createObjectURL',
    );
  });

  it('meets no inline style, which it would refuse', () => {
    // A style with `{` in it is set by script after the element exists, which
    // the policy allows. A fixed one is parsed from markup, which it does not;
    // the pages are checked above, from their syntax tree, in every quoting.
    expect(appHtml).not.toMatch(/\sstyle=/);
    // And the file the rules above live in is the one the shell loads.
    expect(appHtml).toMatch(
      /<link\s[^>]*rel="stylesheet"[^>]*href="%sveltekit\.assets%\/shell\.css"/,
    );
  });
});

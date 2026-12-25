import { describe, expect, it } from 'vitest';
import announcerSource from '../../node_modules/@sveltejs/kit/src/runtime/components/root.svelte?raw';
import shellCss from '../../static/shell.css?raw';
import appHtml from '../app.html?raw';

/**
 * Two promises about what a page can do, read from the files that make them:
 * each window may call exactly the commands its own page calls, and the content
 * policy allows only what the pages load.
 *
 * Both fail quietly when they are wrong. A command missing from a capability is
 * a button that does nothing, and a picture missing from the policy is an area
 * that stays blank. A grant too many shows nowhere at all.
 *
 * # Workflow check
 *
 * 1. Cost of one run: about 1.0 s (median 0.99 s of five warm runs of this
 *    file alone, 0.93 to 1.22 s), almost all of it loading the sources it reads.
 *    No money, none of anyone's time.
 * 2. Whether it can finish: it reads files and compares lists, with no
 *    process, network or window, so it ends in about a second.
 * 3. The total: about 1 s a run. The web job runs on pushes to main, on each
 *    push to a pull request, in the merge queue and by hand (`ci.yml`); say 300
 *    runs a month, so 300 s, about 5 minutes of runner time a month.
 * 4. Nothing done twice: it is part of the web job's one `vitest run`, not a
 *    second run. No automated test starts the packaged app's windows: that is
 *    checked by hand before a release, and says nothing about whether grants
 *    match pages. The web job's `vitest run` is the only automated run of this
 *    check.
 * 5. Cheapest version: this one, a test in the run that already exists. A
 *    script outside vitest would be a second step to start for the same files.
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

const PAGES = read<string>(
  import.meta.glob(
    ['../routes/**/*.svelte', '../routes/**/*.ts', './*.svelte', './*.ts'],
    { eager: true, query: '?raw', import: 'default' },
  ),
);

/** The capability of each window, the label its Rust module gives it, and the
 * files that make up its page. */
const WINDOWS = [
  {
    capability: 'default',
    label: ['overlay.rs', 'WINDOW_LABEL'],
    pages: ['../routes/+page.svelte', './overlay-state.ts'],
  },
  {
    capability: 'settings',
    label: ['settings_window.rs', 'WINDOW_LABEL'],
    pages: ['../routes/settings/+page.svelte'],
  },
  {
    capability: 'panel',
    label: ['panel.rs', 'LABEL'],
    pages: ['../routes/panel/+page.svelte'],
  },
  {
    capability: 'notice',
    label: ['notice.rs', 'LABEL_PREFIX'],
    pages: ['../routes/notice/+page.svelte'],
  },
  {
    capability: 'picker',
    label: ['picker.rs', 'LABEL_PREFIX'],
    pages: ['../routes/picker/+page.svelte'],
  },
  // Its label is built from the file's name; `licence_window.rs` has its own
  // test that the capability covers it.
  {
    capability: 'licence',
    label: null,
    pages: ['../routes/licence/+page.svelte'],
  },
] as const;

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

/** The UP-TAKE commands a file names in a string, its comments left out. */
function commandsNamedIn(source: string, known: Set<string>): string[] {
  const code = withoutComments(source);
  return [...code.matchAll(/['"`](\w+)['"`]/g)]
    .map((m) => m[1])
    .filter((name) => known.has(name));
}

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

/** The names a file hands to `invoke`, or to the panel's `set` helper that
 * passes them on, as a plain string. A call whose name is a variable is not
 * seen here, and the names that reach it are still found by
 * [`commandsNamedIn`]. */
function invokedNames(source: string): string[] {
  return [
    ...withoutComments(source).matchAll(
      /(?<![.\w])(?:invoke|set)\s*(?:<[^()]*?>)?\s*\(\s*(['"`])((?:(?!\1).)+?)\1/g,
    ),
  ].map((m) => m[2]);
}

/** Mentions of `invoke` that are not a direct call, an import, a parameter
 * declaration, or (when `handOn`) an argument handed to a helper. */
function bareMentions(source: string, handOn: boolean): string[] {
  const code = withoutComments(source)
    .replace(/import[^;]*;/g, '')
    .replace(/\binvoke\s*(?:<[^()]*?>)?\s*\(/g, '')
    .replace(/\binvoke\s*:\s*Invoke\b/g, '');
  const rest = handOn
    ? code.replace(/([(,]\s*)invoke(\s*[,)])/g, '$1$2')
    : code;
  return [...rest.matchAll(/(?<![.\w$-])invoke\b[^'"`]{0,20}/g)].map(
    (m) => m[0],
  );
}

/** The core permissions a page's own code asks for: events it listens to,
 * its window shown, its title bar dragged. */
function corePermissionsNeededBy(source: string): string[] {
  const code = withoutComments(source);
  const needs: string[] = [];
  if (/\blisten\s*(?:<[^()]*?>)?\s*\(/.test(code))
    needs.push('core:event:allow-listen', 'core:event:allow-unlisten');
  if (/getCurrentWindow\s*\(\s*\)\s*\.show\s*\(/.test(code))
    needs.push('core:window:allow-show');
  if (/data-tauri-drag-region/.test(code))
    needs.push('core:window:allow-start-dragging');
  return needs;
}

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
      const page = route
        ? `../routes/${route}/+page.svelte`
        : '../routes/+page.svelte';
      expect(window?.pages[0]).toBe(page);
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
    ({ capability, pages }) => {
      // From the calls themselves: a name left in a page as data justifies no
      // grant. The one call that takes its name from a variable is the
      // panel's helper, whose callers are among the calls found.
      const called = pages.flatMap((page) => invokedNames(PAGES[page] ?? ''));
      expect(called.length).toBeGreaterThan(0);
      const granted = permissionsOf(capability).filter((p) => !p.includes(':'));
      expect(sorted(granted)).toEqual(
        sorted(called.map((name) => `allow-${name.replaceAll('_', '-')}`)),
      );
    },
  );

  it('has every call to invoke name a registered command', () => {
    const calls = Object.entries(PAGES)
      .filter(([path]) => !path.includes('.test.'))
      .flatMap(([path, source]) =>
        invokedNames(source).map((name) => ({ path, name })),
      );
    expect(calls.length).toBeGreaterThan(20);
    expect(calls.filter(({ name }) => !known.has(name))).toEqual([]);
  });

  it('leaves no call to invoke whose name is not written out, but one', () => {
    const unresolved = Object.entries(PAGES)
      .filter(([path]) => !path.includes('.test.'))
      .flatMap(([path, source]) =>
        [
          ...withoutComments(source).matchAll(
            /(?<![.\w])invoke\s*(?:<[^()]*?>)?\s*\(\s*([^'"`\s)][^,)]*)/g,
          ),
        ].map((m) => `${path}: ${m[1]}`),
      );
    expect(unresolved).toEqual(['../routes/panel/+page.svelte: command']);
  });

  it('sees a misspelt name in a call to invoke', () => {
    expect(invokedNames("invoke<Facts>('settings_facst')")).toEqual([
      'settings_facst',
    ]);
    expect(invokedNames('await invoke(\n  `panel_view`,\n)')).toEqual([
      'panel_view',
    ]);
    expect(invokedNames("// invoke('settings_read')")).toEqual([]);
    // Review round 8: space before the bracket is still a call.
    expect(invokedNames("await invoke ('notice_take')")).toEqual([
      'notice_take',
    ]);
    expect(invokedNames("invoke <Facts> ( 'settings_facts' )")).toEqual([
      'settings_facts',
    ]);
    // The panel's helper, one button of two misspelt.
    expect(
      invokedNames("set('panel_export', a);\nset('panel_exprot', b)"),
    ).toEqual(['panel_export', 'panel_exprot']);
    expect(invokedNames("cache.set('key', 1)")).toEqual([]);
    // A name with a hyphen is a misspelling to report, not a call to skip.
    expect(
      invokedNames("invoke('settings-facts');\ninvoke('settings_facts')"),
    ).toEqual(['settings-facts', 'settings_facts']);
  });

  it.each(WINDOWS)(
    'grants $capability the core permissions its page asks for, and no more',
    ({ capability, pages }) => {
      const needed = pages.flatMap((page) =>
        corePermissionsNeededBy(PAGES[page] ?? ''),
      );
      const granted = permissionsOf(capability).filter((p) =>
        p.startsWith('core:'),
      );
      expect(sorted(granted)).toEqual(sorted(needed));
    },
  );

  it('uses no part of the window or event interface that it does not know', () => {
    for (const [path, source] of Object.entries(PAGES)) {
      if (path.includes('.test.')) continue;
      const code = withoutComments(source);
      for (const [, module] of code.matchAll(/from '@tauri-apps\/api\/(\w+)'/g))
        expect(['core', 'event', 'window'], path).toContain(module);
      for (const [, method] of code.matchAll(/getCurrentWindow\(\)\.(\w+)\(/g))
        expect(method, path).toBe('show');
      // Every use of the window handle is the one the grants know: shown.
      // (A spaced call, an alias or a stored handle is not read, so it fails.)
      const unknownUse = code
        .replace(/import[^;]*@tauri-apps\/api\/window[^;]*;/g, '')
        .replace(/getCurrentWindow\s*\(\s*\)\s*\.show\s*\(/g, '');
      expect(unknownUse, path).not.toMatch(/getCurrentWindow/);
      // And of the event module only `listen`.
      for (const [, names] of code.matchAll(
        /import\s*\{([^}]*)\}\s*from\s*'@tauri-apps\/api\/event'/g,
      ))
        for (const name of names.split(',').map((n) => n.trim()))
          expect(
            ['listen', 'type UnlistenFn', 'UnlistenFn', 'type Event', ''],
            `${path}: ${name}`,
          ).toContain(name);
    }
  });

  it('lets invoke be called directly, or handed on by the overlay page, and nothing else', () => {
    // The grants are read from calls written as `invoke(...)`. A page that
    // keeps `invoke` under another name (`const call = invoke`) would call
    // commands the comparison never sees, so no bare mention is followed: it
    // is refused. The one allowed way to hand it on is as an argument in the
    // overlay page, to helpers in `overlay-state.ts`, whose own parameter is
    // declared `invoke: Invoke` and whose calls are read like any other.
    const handOn = '../routes/+page.svelte';
    for (const [path, source] of Object.entries(PAGES)) {
      if (path.includes('.test.')) continue;
      const rest = bareMentions(source, path === handOn);
      expect(rest, path).toEqual([]);
    }
    // The finder itself, on the shapes it must refuse and accept.
    expect(bareMentions('const call = invoke;', false)).toHaveLength(1);
    expect(bareMentions('const { invoke: call } = api;', false)).toHaveLength(
      1,
    );
    expect(bareMentions('run(invoke, 1);', false)).toHaveLength(1);
    expect(bareMentions('run(invoke, 1);', true)).toEqual([]);
    expect(bareMentions('await invoke ("a");', false)).toEqual([]);
    expect(bareMentions('async function f(invoke: Invoke) {}', false)).toEqual(
      [],
    );
  });

  it('imports invoke by its own name, and from the one module', () => {
    // The call finder reads `invoke(` as written, so the import must give it
    // no other name; a file that imports the module any other way fails here
    // with its path.
    for (const [path, source] of Object.entries(PAGES)) {
      if (path.includes('.test.')) continue;
      const code = withoutComments(source);
      for (const [line] of code.matchAll(
        /import[^;]*@tauri-apps\/api\/core[^;]*;/g,
      ))
        expect(line, path).toMatch(/^import \{ invoke \} from /);
      expect(code, path).not.toMatch(/\bcore\.invoke\b|\binvoke\s+as\b/);
    }
  });

  it('finds every file that calls a command', () => {
    const owned = new Set<string>(WINDOWS.flatMap((w) => [...w.pages]));
    const callers = Object.entries(PAGES)
      .filter(([path]) => !path.includes('.test.'))
      .filter(([, source]) => commandsNamedIn(source, known).length > 0)
      .map(([path]) => path);
    expect(callers.filter((path) => !owned.has(path))).toEqual([]);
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
    for (const [path, source] of Object.entries(PAGES)) {
      if (path.includes('.test.')) continue;
      const code = withoutComments(source);
      // Pictures come from addresses the app makes (pins and stills, by
      // `captures.rs` and `freeze.rs`) or from a blob the page makes: never
      // from an address written in a page.
      for (const tag of code.matchAll(/<img\b[^>]*>/g))
        expect(tag[0], path).not.toMatch(/\ssrc=["']/);
      expect(code, path).not.toMatch(/https?:\/\/(?!www\.w3\.org)/);
      expect(code, path).not.toMatch(/url\(\s*['"]?(?!blob:|#)/);
    }
    expect(PAGES['../routes/picker/+page.svelte']).toContain('createObjectURL');
  });

  it('meets no inline style, which it would refuse', () => {
    // A style with `{` in it is set by script after the element exists, which
    // the policy allows. A fixed one is parsed from markup, which it does not.
    const fixed = /\sstyle=(?:"[^"{]*"|'[^'{]*'|[^\s"'{>][^\s>{]*)/;
    expect(appHtml).not.toMatch(/\sstyle=/);
    // And the file the rules above live in is the one the shell loads.
    expect(appHtml).toMatch(
      /<link\s[^>]*rel="stylesheet"[^>]*href="%sveltekit\.assets%\/shell\.css"/,
    );
    for (const [path, source] of Object.entries(PAGES))
      if (path.endsWith('.svelte')) expect(source, path).not.toMatch(fixed);
  });
});

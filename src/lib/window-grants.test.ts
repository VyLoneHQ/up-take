import { describe, expect, it } from 'vitest';
import appHtml from '../app.html?raw';

/**
 * Two promises about what a page can do, read from the files that make them:
 * each window may call exactly the commands its own page calls, and the content
 * policy allows only what the pages load.
 *
 * Both fail quietly when they are wrong. A command missing from a capability is
 * a button that does nothing, and a picture missing from the policy is an area
 * that stays blank. A grant too many shows nowhere at all.
 */
const read = <T>(files: Record<string, unknown>) => files as Record<string, T>;

const CAPABILITIES = read<{
  windows: string[];
  permissions: (string | { identifier: string })[];
  remote?: unknown;
}>(
  import.meta.glob('../../src-tauri/capabilities/*.json', {
    eager: true,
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
  const code = source
    .replace(/<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '')
    .replace(/^\s*\/\/.*$/gm, '');
  return [...code.matchAll(/['"`](\w+)['"`]/g)]
    .map((m) => m[1])
    .filter((name) => known.has(name));
}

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
    for (const list of lists) expect(list.length).toBeGreaterThan(40);
    expect(sorted(manifest)).toEqual(sorted(lists.flat()));
    expect(manifest).toHaveLength(known.size);
  });

  it('has the build use that list', () => {
    expect(rust('build.rs')).toMatch(
      /\.app_manifest\(\s*tauri_build::AppManifest::new\(\)\.commands\(COMMANDS\)/,
    );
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
      const called = pages.flatMap((page) =>
        commandsNamedIn(PAGES[page] ?? '', known),
      );
      expect(called.length).toBeGreaterThan(0);
      const granted = permissionsOf(capability).filter((p) => !p.includes(':'));
      expect(sorted(granted)).toEqual(
        sorted(called.map((name) => `allow-${name.replaceAll('_', '-')}`)),
      );
    },
  );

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
    // `pin_url`'s two forms, and the still the picker's page makes a URL of.
    expect(sources('img-src')).toEqual([
      "'self'",
      'blob:',
      `${scheme}:`,
      `http://${scheme}.localhost`,
    ]);
  });

  it('meets no inline style, which it would refuse', () => {
    // A style with `{` in it is set by script after the element exists, which
    // the policy allows. A fixed one is parsed from markup, which it does not.
    const fixed = /\sstyle="[^"{]*"/;
    expect(appHtml).not.toMatch(/\sstyle=/);
    for (const [path, source] of Object.entries(PAGES))
      if (path.endsWith('.svelte')) expect(source, path).not.toMatch(fixed);
  });
});

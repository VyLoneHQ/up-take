import { describe, expect, it } from 'vitest';
import {
  type FileScan,
  makeResolver,
  type ScanOptions,
  type Sources,
  scanFile,
  scanFrom,
} from './page-scan';

/**
 * The scanner on small inline sources: each shape a review round found to fool
 * the grants test (PRD-0002, rounds `c1` to `c3`) must be refused or read, and
 * the shapes the pages really use must be read right. A drill is a test here so
 * that it stays.
 */
const files: Sources = {
  '/src/routes/p/+page.svelte': '',
  '/src/lib/a.ts': '',
  '/src/lib/zzsub/go.ts': '',
  '/src/lib/zz-go.js': '',
  '/src/lib/overlay-state.ts': '',
};
const OPTIONS: ScanOptions = {
  resolve: makeResolver(Object.keys(files)),
  handOn: { '/src/routes/p/+page.svelte': ['/src/lib/overlay-state.ts'] },
  dynamic: {},
};
const scan = (source: string, path = '/src/lib/a.ts', options = OPTIONS) =>
  scanFile(path, source, options);
const page = (script: string, markup = '') =>
  scan(
    `<script lang="ts">\n${script}\n</script>\n${markup}`,
    '/src/routes/p/+page.svelte',
  );
const names = (s: FileScan) => s.commands.map((c) => c.name);
const messages = (s: FileScan) => s.problems.map((p) => p.message);
const IMPORT = "import { invoke } from '@tauri-apps/api/core';\n";

describe('what counts as a call', () => {
  it('reads a direct call with a literal name, typed, spaced or split', () => {
    expect(names(scan(`${IMPORT}invoke<Facts>('settings_facts');`))).toEqual([
      'settings_facts',
    ]);
    expect(names(scan(`${IMPORT}await invoke ('notice_take');`))).toEqual([
      'notice_take',
    ]);
    expect(
      names(scan(`${IMPORT}await invoke(\n  \`panel_view\`,\n);`)),
    ).toEqual(['panel_view']);
    // A misspelling is reported as written, for the registry check to refuse.
    expect(names(scan(`${IMPORT}invoke('settings-facts');`))).toEqual([
      'settings-facts',
    ]);
  });

  it('reads a call in a page template', () => {
    const s = page(
      IMPORT,
      '<button onclick={() => invoke("picker_cancel")}>x</button>',
    );
    expect(names(s)).toEqual(['picker_cancel']);
    expect(s.problems).toEqual([]);
  });

  // G1
  it('does not count a name in a trailing comment', () => {
    const s = scan(
      `${IMPORT}void invoke('picker_cancel') // was invoke('settings_write')`,
    );
    expect(names(s)).toEqual(['picker_cancel']);
    expect(
      names(scan('// invoke("settings_read")\n/* invoke("x") */')),
    ).toEqual([]);
  });

  // G2
  it('does not count a name inside a string', () => {
    const s = scan(
      `${IMPORT}const note = "set('settings_write', x)"; void note;\ninvoke('picker_cancel');`,
    );
    expect(names(s)).toEqual(['picker_cancel']);
    expect(names(scan('const t = "invoke(\'settings_write\')";'))).toEqual([]);
  });

  it('refuses a call whose name is not a plain string', () => {
    expect(messages(scan(`${IMPORT}invoke(name);`))).toHaveLength(1);
    expect(messages(scan(`${IMPORT}invoke('a' + b);`))).toHaveLength(1);
    expect(messages(scan(`${IMPORT}invoke(\`a_\${b}\`);`))).toHaveLength(1);
  });

  // c2 Finding 2
  it('refuses invoke stored under another name', () => {
    expect(
      scan(`${IMPORT}const call = invoke; void call('settings_read');`)
        .problems,
    ).not.toEqual([]);
    expect(scan(`${IMPORT}const { invoke: call } = api;`).problems).not.toEqual(
      [],
    );
    expect(scan(`${IMPORT}const o = { invoke };`).problems).not.toEqual([]);
    expect(scan(`${IMPORT}export { invoke };`).problems).not.toEqual([]);
    expect(scan(`${IMPORT}run(invoke, 1);`).problems).not.toEqual([]);
    expect(scan(`${IMPORT}core.invoke('a');`).problems).not.toEqual([]);
    expect(
      scan("import { invoke as call } from '@tauri-apps/api/core';").problems,
    ).not.toEqual([]);
  });

  it('lets the overlay page hand invoke on to its own helpers, and no one else', () => {
    const imports = "import { toggleFreeze } from '#lib/overlay-state';\n";
    expect(
      page(`${IMPORT}${imports}void toggleFreeze(invoke);`).problems,
    ).toEqual([]);
    expect(page(`${IMPORT}void other(invoke);`).problems).not.toEqual([]);
    expect(scan(`${IMPORT}toggleFreeze(invoke);`).problems).not.toEqual([]);
    expect(
      scan('async function f(invoke: Invoke) { await invoke("a_b"); }')
        .problems,
    ).toEqual([]);
    expect(scan('async function f(invoke: Other) {}').problems).not.toEqual([]);
    expect(scan('function f(call: Invoke) {}').problems).not.toEqual([]);
  });

  it('reads the panel helper that passes a command on, and refuses a stray one', () => {
    const options = {
      ...OPTIONS,
      dynamic: { '/src/lib/a.ts': { helper: 'set', param: 'command' } },
    };
    const s = scan(
      `${IMPORT}function set(command: string, args: object) { void invoke(command, args); }\nset('panel_export', {});`,
      '/src/lib/a.ts',
      options,
    );
    expect(names(s)).toEqual(['panel_export']);
    expect(s.problems).toEqual([]);
    expect(
      scan(
        `${IMPORT}function set(command: string) { invoke(command); }\nset(x);`,
        '/src/lib/a.ts',
        options,
      ).problems,
    ).not.toEqual([]);
    expect(
      scan(
        `${IMPORT}function other(command: string) { invoke(command); }`,
        '/src/lib/a.ts',
        options,
      ).problems,
    ).not.toEqual([]);
  });
});

describe('what counts as the Tauri interface', () => {
  const problem = (source: string) =>
    scan(source).problems.filter((p) => p.kind === 'tauri');

  // c1 D1, D2
  it('reads only getCurrentWindow().show() of the window interface', () => {
    const imp = "import { getCurrentWindow } from '@tauri-apps/api/window';\n";
    const ok = scan(`${imp}await getCurrentWindow().show();`);
    expect([...ok.core]).toEqual(['core:window:allow-show']);
    expect(ok.problems).toEqual([]);
    expect([
      ...scan(`${imp}await getCurrentWindow ( ) . show ( );`).core,
    ]).toEqual(['core:window:allow-show']);
    expect(problem(`${imp}await getCurrentWindow ().hide();`)).not.toEqual([]);
    expect(
      problem(`${imp}const w = getCurrentWindow(); await w.hide();`),
    ).not.toEqual([]);
    expect(problem(`${imp}getCurrentWindow().show(1);`)).toEqual([]);
    expect(problem(`${imp}void getCurrentWindow;`)).not.toEqual([]);
  });

  // G6
  it('refuses the Window class and every member not in the table', () => {
    expect(
      problem(
        "import { Window } from '@tauri-apps/api/window';\nvoid Window.getByLabel('o');",
      ),
    ).not.toEqual([]);
    expect(
      problem(
        "import { getCurrentWindow, Window } from '@tauri-apps/api/window';",
      ),
    ).not.toEqual([]);
    expect(
      problem("import { convertFileSrc } from '@tauri-apps/api/core';"),
    ).not.toEqual([]);
    expect(
      problem("import { Channel } from '@tauri-apps/api/core';"),
    ).not.toEqual([]);
  });

  // c1 D4, D5
  it('refuses emit and once, and reads listen as listen plus unlisten', () => {
    expect(
      problem("import { emit } from '@tauri-apps/api/event';\nvoid emit('x');"),
    ).not.toEqual([]);
    expect(
      problem(
        "import { once } from '@tauri-apps/api/event';\nvoid once('x', () => {});",
      ),
    ).not.toEqual([]);
    const ok = scan(
      "import { listen, type UnlistenFn } from '@tauri-apps/api/event';\nvoid listen<number>('a://b', () => {});",
    );
    expect([...ok.core].sort()).toEqual([
      'core:event:allow-listen',
      'core:event:allow-unlisten',
    ]);
    expect(ok.problems).toEqual([]);
    expect(
      problem("import { listen } from '@tauri-apps/api/event';\nrun(listen);"),
    ).not.toEqual([]);
  });

  // G4
  it('refuses a namespace, default, bare, dynamic or re-exported import', () => {
    expect(
      problem("import * as ev from '@tauri-apps/api/event';\nev.emit('x');"),
    ).not.toEqual([]);
    expect(problem("import ev from '@tauri-apps/api/event';")).not.toEqual([]);
    expect(problem("import '@tauri-apps/api/event';")).not.toEqual([]);
    expect(
      problem("const m = await import('@tauri-apps/api/event');"),
    ).not.toEqual([]);
    expect(problem("export * from '@tauri-apps/api/event';")).not.toEqual([]);
    expect(
      problem("export { emit } from '@tauri-apps/api/event';"),
    ).not.toEqual([]);
    expect(
      problem("import * as core from '@tauri-apps/api/core';"),
    ).not.toEqual([]);
    expect(problem("import { core } from '@tauri-apps/api';")).not.toEqual([]);
  });

  // G5
  it('refuses a plugin, whatever the shape of the import', () => {
    expect(
      problem(
        "import { openPath } from '@tauri-apps/plugin-opener';\nopenPath('C:/');",
      ),
    ).not.toEqual([]);
    expect(
      problem("import * as o from '@tauri-apps/plugin-opener';"),
    ).not.toEqual([]);
    expect(
      problem("const o = await import('@tauri-apps/plugin-opener');"),
    ).not.toEqual([]);
    expect(
      problem("export { openUrl } from '@tauri-apps/plugin-opener';"),
    ).not.toEqual([]);
    expect(
      problem("import type { Options } from '@tauri-apps/plugin-opener';"),
    ).toEqual([]);
  });

  it('refuses the global interface', () => {
    expect(problem("window.__TAURI__.core.invoke('a');")).not.toEqual([]);
    expect(problem("window.__TAURI_INTERNALS__.invoke('a');")).not.toEqual([]);
    expect(problem("window['__TAURI__'];")).not.toEqual([]);
  });

  it('reads a drag region from markup and refuses an unknown tauri attribute', () => {
    expect([
      ...page('', '<header data-tauri-drag-region></header>').core,
    ]).toEqual(['core:window:allow-start-dragging']);
    expect(page('', '<p data-tauri-drag-region="deep">x</p>').problems).toEqual(
      [],
    );
    expect(page('', '<p data-tauri-other></p>').problems).not.toEqual([]);
  });
});

describe('what a page reaches', () => {
  const sources: Sources = {
    '/src/routes/p/+page.svelte':
      "<script lang=\"ts\">\nimport { go } from '#lib/zzsub/go';\nimport { gone } from '../../lib/zz-go.js';\nimport type { T } from '#lib/never';\n</script>",
    '/src/lib/zzsub/go.ts':
      "import { invoke } from '@tauri-apps/api/core';\nexport const go = () => invoke('settings_write');",
    '/src/lib/zz-go.js':
      "import { invoke } from '@tauri-apps/api/core';\nexport const gone = () => invoke('settings_read');",
  };
  const options: ScanOptions = {
    ...OPTIONS,
    resolve: makeResolver(Object.keys(sources)),
  };

  // G3, G7
  it('follows a subfolder and a .js file, and skips a type-only import', () => {
    const reached = scanFrom(['/src/routes/p/+page.svelte'], sources, options);
    expect([...reached.keys()].sort()).toEqual([
      '/src/lib/zz-go.js',
      '/src/lib/zzsub/go.ts',
      '/src/routes/p/+page.svelte',
    ]);
    expect([...reached.values()].flatMap(names).sort()).toEqual([
      'settings_read',
      'settings_write',
    ]);
  });

  it('fails on an import it cannot follow', () => {
    expect(messages(scan("import { x } from './missing';"))[0]).toContain(
      'cannot follow',
    );
    expect(messages(scan("import { x } from 'left-pad';"))[0]).toContain(
      'cannot follow',
    );
    expect(messages(scan('const m = await import(name);'))[0]).toContain(
      'not a plain string',
    );
    expect(messages(scan("const m = require('./a');"))[0]).toContain('require');
  });
});

describe('what the resource policy refuses in a page', () => {
  const resource = (s: FileScan) =>
    s.problems.filter((p) => p.kind === 'resource');

  // c2 Finding 1
  it('refuses url(data:) in a style block and a string, and allows a blob or a fragment', () => {
    expect(
      resource(
        page(
          '',
          '<style>.x { background: url(data:image/png;base64,AAAA); }</style>',
        ),
      ),
    ).not.toEqual([]);
    expect(
      resource(scan("const s = 'url(data:image/png;base64,AA)';")),
    ).not.toEqual([]);
    expect(resource(page('', '<style>.x { fill: url(#a); }</style>'))).toEqual(
      [],
    );
    expect(
      resource(page('', '<style>/* url(data:x) */ .x { color: red; }</style>')),
    ).toEqual([]);
  });

  // c1 Finding 3
  it('refuses a fixed style attribute in every quoting, and allows a dynamic one', () => {
    for (const markup of [
      '<div style="color: red"></div>',
      "<div style='color:red'></div>",
      '<div style=color:red></div>',
      '<div style></div>',
    ])
      expect(resource(page('', markup)), markup).not.toEqual([]);
    expect(resource(page('', '<div style="color: {c}"></div>'))).toEqual([]);
    expect(resource(page('', '<div style:color="red"></div>'))).toEqual([]);
  });

  it('refuses an address, a fixed img src, and a style set by attribute', () => {
    expect(resource(page('', '<img src="x.png" alt="">'))).not.toEqual([]);
    expect(resource(page('', '<img src={url} alt="">'))).toEqual([]);
    expect(resource(page("const u = 'https://example.com/a';"))).not.toEqual(
      [],
    );
    expect(
      resource(page('', '<a href="https://example.com">x</a>')),
    ).not.toEqual([]);
    expect(
      resource(page('', '<svg xmlns="http://www.w3.org/2000/svg"></svg>')),
    ).toEqual([]);
    expect(
      resource(scan("document.body.setAttribute('style', 'color: red');")),
    ).not.toEqual([]);
    expect(resource(scan("document.createElement('style');"))).not.toEqual([]);
    expect(resource(scan('// https://example.com\nconst x = 1;'))).toEqual([]);
  });
});

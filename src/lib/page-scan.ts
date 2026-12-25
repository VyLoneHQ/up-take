/**
 * Reads page sources with the TypeScript parser and Svelte's own parser, for
 * `window-grants.test.ts` (PRD-0002). It is test support, not app code: nothing
 * in `src/routes` imports it, so it never reaches a window.
 *
 * What it reports, per file, from the syntax tree and never from text:
 *
 * - the commands a file hands to `invoke` as a literal name;
 * - the core permissions its use of `@tauri-apps/api` needs;
 * - every import a window's page can reach, followed to a file;
 * - *problems*: anything it cannot account for. A use it does not understand is
 *   a problem and not a skip, so a new shape turns the test red instead of
 *   slipping past it.
 *
 * Comments are not nodes and string contents are only ever strings, so neither
 * can count as a call.
 */
import { parse } from 'svelte/compiler';
import ts from 'typescript';

/** A thing the scan could not account for, with where it is. */
export type Problem = {
  file: string;
  line: number;
  kind: 'tauri' | 'resource' | 'import';
  message: string;
};

export type FileScan = {
  path: string;
  commands: { name: string; line: number }[];
  core: Set<string>;
  /** Files this one's value imports resolve to. */
  follows: string[];
  /** True when the file imports `invoke` itself, so its calls are its own. */
  importsInvoke: boolean;
  /** Files whose helpers this one hands `invoke` to: their calls run for it. */
  handsOn: string[];
  /** True when the file touches `@tauri-apps`, `invoke` or the like at all. */
  usesTauri: boolean;
  problems: Problem[];
};

/** The files read, keyed by path (`/src/routes/+page.svelte`). */
export type Sources = Record<string, string>;

type Member =
  | { kind: 'invoke' }
  | { kind: 'listen' }
  | { kind: 'window' }
  | { kind: 'type' };

/**
 * Every member of `@tauri-apps/*` a page may import, and what each needs. A
 * member, a module or a plugin not listed here is a problem. Only
 * `getCurrentWindow().show()` is understood of the window interface.
 */
export const TAURI_IMPORTS: Record<string, Record<string, Member>> = {
  '@tauri-apps/api/core': { invoke: { kind: 'invoke' } },
  '@tauri-apps/api/event': {
    listen: { kind: 'listen' },
    UnlistenFn: { kind: 'type' },
    Event: { kind: 'type' },
    EventCallback: { kind: 'type' },
  },
  '@tauri-apps/api/window': { getCurrentWindow: { kind: 'window' } },
};

export const LISTEN_PERMISSIONS = [
  'core:event:allow-listen',
  'core:event:allow-unlisten',
];
export const SHOW_PERMISSION = 'core:window:allow-show';
export const DRAG_PERMISSION = 'core:window:allow-start-dragging';

export type ScanOptions = {
  /** Turn an import specifier written in `from` into a path in `Sources`. */
  resolve: (from: string, specifier: string) => string | null;
  /** Files that may hand `invoke` on, as an argument, to a function imported
   * from one of the listed files. */
  handOn: Record<string, string[]>;
  /** Files that call `invoke(<parameter>)` inside one helper, whose own calls
   * with a literal first argument are the commands. */
  dynamic: Record<string, { helper: string; param: string }>;
};

const LOCAL = /^(\.{1,2}\/|#lib\/|\$lib\/)/;
const BARE_OK = /^(svelte|svelte\/.+|\$app\/.+|@sveltejs\/kit)$/;
const SVELTE_NODE =
  /^(Root|Fragment|Script|Text|Comment|ExpressionTag|HtmlTag|ConstTag|DebugTag|RenderTag|AttachTag|Attribute|SpreadAttribute|Component|SlotElement|TitleElement|RegularElement|Svelte\w+|\w+Block|\w+Directive)$/;

const lineOf = (sf: ts.SourceFile, node: ts.Node) =>
  sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;

const isStringLike = (
  node: ts.Node,
): node is ts.StringLiteral | ts.NoSubstitutionTemplateLiteral =>
  ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node);

function literalText(node: ts.Node | undefined): string | null {
  return node && isStringLike(node) ? node.text : null;
}

/** What the resource policy refuses in text a page ships. */
function resourceProblems(text: string, file: string, line: number): Problem[] {
  const found: Problem[] = [];
  const add = (message: string) =>
    found.push({ file, line, kind: 'resource', message });
  if (/https?:\/\/(?!www\.w3\.org)/.test(text))
    add(`an address written in a page: ${text.slice(0, 60)}`);
  if (/url\(\s*['"]?(?!blob:|#)/.test(text))
    add(`a url() the policy does not allow: ${text.slice(0, 60)}`);
  if (/\sstyle=(?:"[^"{]*"|'[^'{]*'|[^\s"'{>][^\s>{]*)/.test(text))
    add(`a fixed inline style in a string: ${text.slice(0, 60)}`);
  return found;
}

/** What the script of a file binds, shared with its template's fragments. */
interface FileState {
  bound: Map<string, Member['kind']>;
  fromHandOn: Map<string, string>;
}

const newState = (): FileState => ({ bound: new Map(), fromHandOn: new Map() });

/** The syntax-tree rules, for one TypeScript source file (a `.ts` or `.js`
 * file, or the blanked copy of a `.svelte` file holding only one fragment). */
function scanTree(
  sf: ts.SourceFile,
  path: string,
  options: ScanOptions,
  out: FileScan,
  state: FileState,
): void {
  const problem = (node: ts.Node, kind: Problem['kind'], message: string) =>
    out.problems.push({ file: path, line: lineOf(sf, node), kind, message });
  const tauriProblem = (node: ts.Node, message: string) =>
    problem(node, 'tauri', message);

  /** Local names bound by value imports of `@tauri-apps`, by member kind. */
  const { bound, fromHandOn } = state;
  const handOnFiles = options.handOn[path] ?? [];
  const dynamic = options.dynamic[path];

  const followable = (spec: string, node: ts.Node, typeOnly: boolean) => {
    if (typeOnly) return;
    if (LOCAL.test(spec)) {
      const target = options.resolve(path, spec);
      if (target) out.follows.push(target);
      else problem(node, 'import', `cannot follow the import '${spec}'`);
    } else if (!BARE_OK.test(spec) && !spec.startsWith('@tauri-apps/'))
      problem(node, 'import', `cannot follow the import '${spec}'`);
  };

  const tauriModule = (spec: string, node: ts.Node, how: string) => {
    out.usesTauri = true;
    tauriProblem(node, `${how} of '${spec}' is not one the grants know`);
  };

  const namedImports = (
    spec: string,
    node: ts.Node,
    elements: readonly ts.ImportSpecifier[] | readonly ts.ExportSpecifier[],
    declTypeOnly: boolean,
    isExport: boolean,
  ) => {
    for (const element of elements) {
      const member = (element.propertyName ?? element.name).text;
      const local = element.name.text;
      if (declTypeOnly || element.isTypeOnly) continue;
      out.usesTauri = true;
      const entry = TAURI_IMPORTS[spec]?.[member];
      if (isExport)
        tauriProblem(element, `a re-export of '${member}' from '${spec}'`);
      else if (!entry)
        tauriProblem(element, `'${member}' from '${spec}' is not in the table`);
      else if (entry.kind === 'type') continue;
      else if (local !== member)
        tauriProblem(element, `'${member}' imported under another name`);
      else {
        bound.set(local, entry.kind);
        if (entry.kind === 'invoke') out.importsInvoke = true;
      }
    }
    void node;
  };

  const visitImports = (node: ts.Node) => {
    if (ts.isImportDeclaration(node)) {
      const spec = literalText(node.moduleSpecifier) ?? '';
      const clause = node.importClause;
      const typeOnly = clause?.isTypeOnly === true;
      if (spec.startsWith('@tauri-apps/')) {
        if (!typeOnly) {
          if (!clause) tauriModule(spec, node, 'a bare import');
          else if (clause.name) tauriModule(spec, node, 'a default import');
          else if (
            clause.namedBindings &&
            ts.isNamespaceImport(clause.namedBindings)
          )
            tauriModule(spec, node, 'a namespace import');
          else if (
            clause.namedBindings &&
            ts.isNamedImports(clause.namedBindings)
          )
            namedImports(
              spec,
              node,
              clause.namedBindings.elements,
              false,
              false,
            );
        }
      } else {
        const named =
          clause?.namedBindings && ts.isNamedImports(clause.namedBindings)
            ? clause.namedBindings.elements
            : null;
        // `import { type A }` is erased; a clause with any value member is not.
        const erased =
          typeOnly ||
          (named !== null &&
            named.length > 0 &&
            !clause?.name &&
            named.every((e) => e.isTypeOnly));
        followable(spec, node, erased);
        if (!erased && handOnFiles.length > 0 && named && LOCAL.test(spec)) {
          const target = options.resolve(path, spec);
          if (target && handOnFiles.includes(target))
            for (const e of named)
              if (!e.isTypeOnly) fromHandOn.set(e.name.text, target);
        }
      }
    } else if (ts.isExportDeclaration(node) && node.moduleSpecifier) {
      const spec = literalText(node.moduleSpecifier) ?? '';
      if (spec.startsWith('@tauri-apps/')) {
        if (!node.isTypeOnly) tauriModule(spec, node, 're-export');
      } else followable(spec, node, node.isTypeOnly);
    } else if (ts.isImportEqualsDeclaration(node)) {
      problem(node, 'import', 'an import = require() cannot be followed');
    }
  };

  const classifyInvoke = (id: ts.Identifier) => {
    const parent = id.parent;
    if (ts.isCallExpression(parent) && parent.expression === id) {
      const first = parent.arguments[0];
      const name = literalText(first);
      if (name !== null) {
        out.commands.push({ name, line: lineOf(sf, id) });
        return;
      }
      if (
        dynamic &&
        first &&
        ts.isIdentifier(first) &&
        first.text === dynamic.param &&
        enclosingFunctionName(id) === dynamic.helper
      )
        return;
      tauriProblem(
        id,
        'invoke is called with a command name that is not a plain string',
      );
      return;
    }
    if (ts.isParameter(parent) && parent.name === id) {
      const type = parent.type;
      if (
        type &&
        ts.isTypeReferenceNode(type) &&
        type.typeName.getText(sf) === 'Invoke'
      )
        return;
      tauriProblem(id, "a parameter named invoke must be typed 'Invoke'");
      return;
    }
    if (ts.isImportSpecifier(parent) || ts.isImportClause(parent)) return;
    if (
      ts.isCallExpression(parent) &&
      parent.arguments.includes(id as ts.Expression)
    ) {
      const callee = parent.expression;
      if (
        handOnFiles.length > 0 &&
        ts.isIdentifier(callee) &&
        fromHandOn.has(callee.text)
      ) {
        out.handsOn.push(fromHandOn.get(callee.text) as string);
        return;
      }
      tauriProblem(
        id,
        'invoke is handed on to a function the test does not know',
      );
      return;
    }
    tauriProblem(
      id,
      `invoke is used as something other than a direct call (${ts.SyntaxKind[parent.kind]})`,
    );
  };

  const enclosingFunctionName = (node: ts.Node): string | null => {
    for (let n: ts.Node | undefined = node.parent; n; n = n.parent)
      if (ts.isFunctionDeclaration(n) && n.name) return n.name.text;
    return null;
  };

  const classifyBound = (id: ts.Identifier, kind: Member['kind']) => {
    const parent = id.parent;
    if (ts.isImportSpecifier(parent)) return;
    if (kind === 'listen') {
      if (ts.isCallExpression(parent) && parent.expression === id) {
        for (const p of LISTEN_PERMISSIONS) out.core.add(p);
        return;
      }
      tauriProblem(id, 'listen is used other than by calling it');
      return;
    }
    // The window handle: only `getCurrentWindow().show()` is understood.
    const call = parent;
    const access = call.parent;
    const outer = access?.parent;
    if (
      ts.isCallExpression(call) &&
      call.expression === id &&
      call.arguments.length === 0 &&
      ts.isPropertyAccessExpression(access) &&
      access.expression === call &&
      access.name.text === 'show' &&
      ts.isCallExpression(outer) &&
      outer.expression === access
    ) {
      out.core.add(SHOW_PERMISSION);
      return;
    }
    tauriProblem(
      id,
      'getCurrentWindow is used other than as getCurrentWindow().show()',
    );
  };

  const visit = (node: ts.Node): void => {
    visitImports(node);

    if (ts.isCallExpression(node)) {
      if (node.expression.kind === ts.SyntaxKind.ImportKeyword) {
        const spec = literalText(node.arguments[0]);
        if (spec === null)
          problem(
            node,
            'import',
            'a dynamic import whose module is not a plain string',
          );
        else if (spec.startsWith('@tauri-apps/'))
          tauriModule(spec, node, 'a dynamic import');
        else followable(spec, node, false);
      } else if (
        ts.isIdentifier(node.expression) &&
        node.expression.text === 'require'
      )
        problem(node, 'import', 'require() cannot be followed');
      const callee = node.expression;
      const method = ts.isPropertyAccessExpression(callee)
        ? callee.name.text
        : '';
      if (/^setAttribute(NS)?$/.test(method)) {
        const nameArg = node.arguments[method === 'setAttribute' ? 0 : 1];
        const name = literalText(nameArg);
        if (name === null || /^style$/i.test(name))
          problem(
            node,
            'resource',
            'setAttribute may set a style the policy refuses',
          );
      }
      if (
        method === 'createElement' &&
        /^style$/i.test(literalText(node.arguments[0]) ?? '')
      )
        problem(node, 'resource', 'a <style> element made by script');
      if (
        dynamic &&
        ts.isIdentifier(callee) &&
        callee.text === dynamic.helper
      ) {
        const name = literalText(node.arguments[0]);
        if (name === null)
          tauriProblem(
            node,
            `${dynamic.helper} is called with a command name that is not a plain string`,
          );
        else out.commands.push({ name, line: lineOf(sf, node) });
      }
    }
    if (ts.isImportTypeNode(node)) {
      const arg = node.argument;
      const spec = ts.isLiteralTypeNode(arg) ? literalText(arg.literal) : null;
      if (spec === null)
        problem(
          node,
          'import',
          'an import type whose module is not a plain string',
        );
      else if (!spec.startsWith('@tauri-apps/')) followable(spec, node, false);
    }

    if (isStringLike(node) || ts.isTemplateLiteralToken(node)) {
      const text = (node as ts.StringLiteral).text;
      out.problems.push(...resourceProblems(text, path, lineOf(sf, node)));
      if (text.includes('__TAURI'))
        tauriProblem(node, 'a string naming the window.__TAURI__ interface');
      if (text.includes('data-tauri-drag-region'))
        out.core.add(DRAG_PERMISSION);
    }
    if (ts.isIdentifier(node)) {
      const parent = node.parent;
      if (node.text.includes('__TAURI'))
        tauriProblem(node, 'the window.__TAURI__ interface');
      const isMemberName =
        (ts.isPropertyAccessExpression(parent) && parent.name === node) ||
        (ts.isPropertyAssignment(parent) && parent.name === node);
      if (node.text === 'invoke') {
        if (ts.isPropertyAccessExpression(parent) && parent.name === node)
          tauriProblem(node, 'a member named invoke (another way to reach it)');
        else if (
          ts.isBindingElement(parent) ||
          ts.isVariableDeclaration(parent) ||
          ts.isFunctionDeclaration(parent) ||
          ts.isShorthandPropertyAssignment(parent) ||
          ts.isPropertyAssignment(parent) ||
          ts.isExportSpecifier(parent)
        )
          tauriProblem(
            node,
            'invoke is rebound, stored or passed in an object',
          );
        else if (
          !ts.isPropertySignature(parent) &&
          !ts.isTypeReferenceNode(parent)
        )
          classifyInvoke(node);
        out.usesTauri = true;
      } else if (node.text === 'Invoke') {
        const p = parent;
        const okType =
          ts.isTypeAliasDeclaration(p) ||
          ts.isImportSpecifier(p) ||
          ts.isExportSpecifier(p) ||
          (ts.isTypeReferenceNode(p) &&
            ts.isParameter(p.parent) &&
            p.parent.name.getText(sf) === 'invoke');
        if (!okType)
          tauriProblem(
            node,
            "the type 'Invoke' used other than on a parameter named invoke",
          );
      } else if (!isMemberName && bound.has(node.text)) {
        classifyBound(node, bound.get(node.text) as Member['kind']);
      }
    }
    if (
      dynamic &&
      ts.isIdentifier(node) &&
      node.text === dynamic.helper &&
      !(ts.isCallExpression(node.parent) && node.parent.expression === node) &&
      !(ts.isFunctionDeclaration(node.parent) && node.parent.name === node) &&
      !(ts.isPropertyAccessExpression(node.parent) && node.parent.name === node)
    )
      tauriProblem(node, `${dynamic.helper} is used other than by calling it`);

    ts.forEachChild(node, visit);
  };

  // Pass one binds the imports, pass two classifies the uses.
  for (const statement of sf.statements) visitImports(statement);
  const savedProblems = out.problems.length;
  const savedFollows = out.follows.length;
  visit(sf);
  // Imports at the top level were visited twice; keep the second pass only.
  void savedProblems;
  void savedFollows;
}

function dedupe<T>(items: T[], key: (t: T) => string): T[] {
  const seen = new Set<string>();
  return items.filter((item) => {
    const k = key(item);
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function tsFile(name: string, text: string): ts.SourceFile {
  return ts.createSourceFile(
    name,
    text,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS,
  );
}

/** Syntax errors in a `.ts` or `.js` file, as problems. */
function syntaxProblems(path: string, text: string): Problem[] {
  const result = ts.transpileModule(text, {
    reportDiagnostics: true,
    compilerOptions: { target: ts.ScriptTarget.Latest },
    fileName: path.endsWith('.js') ? 'x.js' : 'x.ts',
  });
  return (result.diagnostics ?? []).map((d) => ({
    file: path,
    line:
      d.file && d.start !== undefined
        ? d.file.getLineAndCharacterOfPosition(d.start).line + 1
        : 0,
    kind: 'import' as const,
    message: `a file the parser cannot read: ${ts.flattenDiagnosticMessageText(d.messageText, ' ')}`,
  }));
}

interface Fragment {
  start: number;
  end: number;
  wrap: boolean;
}

/** `source` with everything outside one fragment blanked, so line numbers and
 * offsets stay those of the real file. */
function blankedFragment(source: string, f: Fragment): string {
  const blank = (s: string) => s.replace(/[^\n]/g, ' ');
  let prefix = blank(source.slice(0, f.start));
  if (f.wrap) {
    let i = prefix.length - 1;
    while (i > 0 && prefix[i] === '\n') i--;
    prefix = `${prefix.slice(0, i)}(${prefix.slice(i + 1)}`;
  }
  const body = source.slice(f.start, f.end);
  return f.wrap ? `${prefix}${body});` : `${prefix}${body}\n`;
}

// biome-ignore lint/suspicious/noExplicitAny: Svelte's syntax tree is untyped here
type Node = any;

function scanSvelte(
  path: string,
  source: string,
  options: ScanOptions,
  out: FileScan,
): void {
  const ast: Node = parse(source, { modern: true });
  const fragments: Fragment[] = [];
  const lineAt = (offset: number) => source.slice(0, offset).split('\n').length;
  const resource = (offset: number, text: string) =>
    out.problems.push(...resourceProblems(text, path, lineAt(offset)));
  const addProblem = (offset: number, kind: Problem['kind'], message: string) =>
    out.problems.push({ file: path, line: lineAt(offset), kind, message });

  for (const script of [ast.instance, ast.module])
    if (script)
      fragments.push({
        start: script.content.start,
        end: script.content.end,
        wrap: false,
      });

  const staticValue = (value: Node): string | null => {
    if (value === true) return '';
    if (Array.isArray(value) && value.every((v: Node) => v.type === 'Text'))
      return value.map((v: Node) => v.data).join('');
    return null;
  };

  const walk = (node: Node): void => {
    if (Array.isArray(node)) {
      for (const child of node) walk(child);
      return;
    }
    if (!node || typeof node !== 'object') return;
    if (typeof node.type === 'string' && !SVELTE_NODE.test(node.type)) {
      fragments.push({
        start: node.start,
        end: node.end,
        wrap: !/Declaration$/.test(node.type),
      });
      return;
    }
    if (node.type === 'Text') resource(node.start, node.data);
    if (node.type === 'Attribute') {
      const value = staticValue(node.value);
      if (value !== null) resource(node.start, value);
      if (node.name === 'style' && value !== null)
        addProblem(
          node.start,
          'resource',
          'a fixed style attribute, which the policy refuses',
        );
      if (node.name === 'data-tauri-drag-region') {
        out.core.add(DRAG_PERMISSION);
        out.usesTauri = true;
      } else if (node.name.startsWith('data-tauri-')) {
        addProblem(
          node.start,
          'tauri',
          `an attribute ${node.name} the grants do not know`,
        );
      }
    }
    if (node.type === 'RegularElement' && node.name === 'img')
      for (const attribute of node.attributes)
        if (attribute.type === 'Attribute' && attribute.name === 'src') {
          const value = staticValue(attribute.value);
          const part = Array.isArray(attribute.value)
            ? attribute.value[0]
            : attribute.value;
          const literal =
            part?.expression?.type === 'Literal' &&
            typeof part.expression.value === 'string';
          if (value !== null || literal)
            addProblem(
              attribute.start,
              'resource',
              'an img with a fixed src, which the policy refuses',
            );
        }
    for (const [key, child] of Object.entries(node))
      if (key !== 'parent' && key !== 'css') walk(child);
  };
  walk(ast.fragment);
  if (ast.css)
    resource(
      ast.css.start,
      ast.css.content.styles.replace(/\/\*[\s\S]*?\*\//g, ''),
    );

  // The script comes first, so its imports are bound for the template.
  const state = newState();
  for (const fragment of fragments) {
    const text = blankedFragment(source, fragment);
    scanTree(tsFile(path, text), path, options, out, state);
  }
}

/** Scan one file. */
export function scanFile(
  path: string,
  source: string,
  options: ScanOptions,
): FileScan {
  const out: FileScan = {
    path,
    commands: [],
    core: new Set(),
    follows: [],
    importsInvoke: false,
    handsOn: [],
    usesTauri: false,
    problems: [],
  };
  if (path.endsWith('.svelte')) scanSvelte(path, source, options, out);
  else {
    out.problems.push(...syntaxProblems(path, source));
    scanTree(tsFile(path, source), path, options, out, newState());
  }
  out.problems = dedupe(
    out.problems,
    (p) => `${p.file}:${p.line}:${p.kind}:${p.message}`,
  );
  out.follows = [...new Set(out.follows)];
  // `invoke`, `listen`, a window handle or a drag region: it is the file's use.
  if (
    out.commands.length > 0 ||
    out.core.size > 0 ||
    out.problems.some((p) => p.kind === 'tauri')
  )
    out.usesTauri = true;
  return out;
}

/** Scan `roots` and every file their value imports reach. */
export function scanFrom(
  roots: string[],
  sources: Sources,
  options: ScanOptions,
): Map<string, FileScan> {
  const done = new Map<string, FileScan>();
  const queue = [...roots];
  while (queue.length > 0) {
    const path = queue.pop() as string;
    if (done.has(path)) continue;
    const source = sources[path];
    if (source === undefined) {
      done.set(path, {
        path,
        commands: [],
        core: new Set(),
        follows: [],
        importsInvoke: false,
        handsOn: [],
        usesTauri: false,
        problems: [
          {
            file: path,
            line: 0,
            kind: 'import',
            message: 'a file that was not read',
          },
        ],
      });
      continue;
    }
    const scan = scanFile(path, source, options);
    done.set(path, scan);
    queue.push(...scan.follows.filter((f) => /\.(svelte|ts|js)$/.test(f)));
  }
  return done;
}

/** The candidate paths a specifier can name. */
export function candidates(base: string): string[] {
  const stem = base.replace(/\.js$/, '');
  return [
    base,
    `${base}.ts`,
    `${base}.js`,
    `${base}.svelte`,
    `${base}.svelte.ts`,
    `${base}.svelte.js`,
    `${stem}.ts`,
    `${base}/index.ts`,
    `${base}/index.js`,
  ];
}

/** Build the resolver over a list of known paths (code and data files). */
export function makeResolver(known: Iterable<string>): ScanOptions['resolve'] {
  const files = new Set(known);
  const join = (dir: string, spec: string) => {
    const parts = dir.split('/');
    for (const part of spec.split('/')) {
      if (part === '..') parts.pop();
      else if (part !== '.') parts.push(part);
    }
    return parts.join('/');
  };
  return (from, spec) => {
    let base: string;
    if (spec.startsWith('#lib/') || spec.startsWith('$lib/'))
      base = `/src/lib/${spec.slice(5)}`;
    else base = join(from.slice(0, from.lastIndexOf('/')), spec);
    return candidates(base).find((c) => files.has(c)) ?? null;
  };
}

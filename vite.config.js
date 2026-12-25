// Tauri doesn't have a Node.js server to do proper SSR, so adapter-static with
// a fallback to index.html puts the site in SPA mode.
// See: https://svelte.dev/docs/kit/single-page-apps
// See: https://v2.tauri.app/start/frontend/sveltekit/ for more info
//
// SvelteKit 3 reads its configuration only from the `sveltekit(...)` plugin;
// `svelte.config.js`, where this lived until 2026-11-24, is refused outright.
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [
    sveltekit({
      preprocess: vitePreprocess(),
      adapter: adapter({
        fallback: 'index.html',
      }),
    }),
  ],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching Rust sources and build output.
      //
      // `**/target/**` is not optional and not redundant: the Cargo build
      // directory sits at the repo root (workspace layout, architecture.md
      // §2), so it is NOT covered by the `src-tauri` pattern the Tauri
      // scaffold ships. Without it Vite watches `target/debug/deps/*.dll`,
      // which cargo holds a link lock on, and `tauri dev` dies at startup
      // with `EBUSY: resource busy or locked`. Only `tauri dev` is affected —
      // `tauri build` runs no watcher, so CI cannot catch a regression here.
      ignored: ['**/src-tauri/**', '**/target/**'],
    },
  },

  // Vitest. Frontend coverage target is 60% (SPECS/quality-bars.md §2) —
  // component tests, not heavy E2E.
  test: {
    include: ['src/**/*.{test,spec}.{js,ts}'],
    // Vitest turns a stylesheet into nothing unless told otherwise; one test
    // reads the shell stylesheet as text.
    css: { include: [/static\/shell\.css/] },
  },

  // **Resolve Svelte's BROWSER build under vitest, and only under vitest**
  // (UP-TAKE `I-23`). Without this every component test dies on
  // `lifecycle_function_unavailable: mount(...) is not available on the
  // server`: the SvelteKit plugin leaves the SSR export conditions in place, so
  // `import Page from './+page.svelte'` reaches `svelte/index-server.js`, which
  // has no `mount`. This is Svelte's own documented workaround for running
  // component tests in a SvelteKit project.
  //
  // **Guarded on `VITEST` rather than applied unconditionally.** A test-only
  // need must not change how the shipped bundle resolves its modules, and
  // `tauri build` goes through this same `vite build` path.
  //
  // ⚠️ **The guard is a PRECAUTION, not a repair, and the difference is
  // measured rather than assumed.** `VITEST=1 pnpm build` was run on
  // 2026-08-26 and **succeeded**: forcing the browser condition does not break
  // the build today. So this line prevents a *change* in resolution semantics,
  // not a failure anybody has seen. An earlier revision of this comment implied
  // the latter, which would have been a claim no run supported.
  //
  // ⚠️ **The DOM environment is NOT set here, on purpose.** It is a
  // `// @vitest-environment jsdom` docblock in the one file that needs it, so
  // the DOM-free suite over `src/lib/**` keeps running in node at the speed
  // `I-23` names as worth protecting. Setting `environment: 'jsdom'` here would
  // make every pure helper test pay for a DOM it never touches.
  // @ts-expect-error process is a nodejs global
  resolve: process.env.VITEST ? { conditions: ['browser'] } : undefined,
}));

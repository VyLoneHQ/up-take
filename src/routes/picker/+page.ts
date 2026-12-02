/**
 * The screen colour picker's route (roadmap 1.61), prerendered for the same
 * reason as the panel's (see `src/routes/panel/+page.ts`).
 * `trailingSlash = 'always'` pairs with `picker.rs`'s
 * `WebviewUrl::App("picker/?i=...")`.
 */
export const prerender = true;
export const trailingSlash = 'always';

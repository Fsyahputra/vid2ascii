/**
 * The one place where the host's theme vocabulary meets the renderer's.
 *
 * A host hands `createVid2AsciiContent` a `getColors()` that returns the page's
 * current pair as `{ ink, bg }` — the names a designer uses for text and paper.
 * The renderer, however, only knows `{ foreground, background }`. Translating
 * here keeps both contracts honest and, more importantly, is the only thing
 * that turns a first paint into the right colours: the renderer is built once,
 * at mount, from these values.
 *
 * Getting this mapping wrong is invisible at a glance — the renderer falls back
 * to its dark defaults and only a later theme change re-tints the plate. That
 * is exactly the bug this module exists to prevent, so `theme.test.mjs` pins it.
 */

/** Used when the host has no theme, or its probe throws. */
export const COLOR_FALLBACK = {
  paper: { ink: "#121212", bg: "#f1efea" },
  ink: { ink: "#eceae4", bg: "#09090b" },
};

/**
 * Read the host pair and translate it to renderer colours.
 *
 * @param {(() => { ink?: string, bg?: string } | null) | undefined} getColors
 * @returns {{ foreground: string, background: string }}
 */
export function resolveRendererColors(getColors) {
  let colors = null;
  try {
    colors = getColors?.() ?? null;
  } catch {
    /* a broken theme probe must not take the plate down */
  }
  return {
    foreground: colors?.ink ?? COLOR_FALLBACK.paper.ink,
    background: colors?.bg ?? COLOR_FALLBACK.paper.bg,
  };
}

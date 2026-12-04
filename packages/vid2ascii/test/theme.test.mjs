#!/usr/bin/env node
/**
 * Regression test for the host theme → renderer colour hand-off.
 *
 * The renderer only reads `{ foreground, background }`. The MediaFrame wrapper
 * took the host's `{ ink, bg }` and handed it straight to `createRenderer`,
 * which silently ignored both keys and used its dark defaults. Nothing threw;
 * the plate just came up dark until a later theme change re-tinted it.
 *
 * Run with: node --test packages/vid2ascii/test/
 */

import test from "node:test";
import assert from "node:assert/strict";

import {
  COLOR_FALLBACK,
  resolveRendererColors,
} from "../src/theme.js";

test("maps the host pair onto the renderer's own keys", () => {
  const colors = resolveRendererColors(() => ({ ink: "#112233", bg: "#fefefe" }));

  assert.deepEqual(colors, { foreground: "#112233", background: "#fefefe" });
  // The regression: the old code produced `{ ink, bg }`, and the renderer read
  // neither key.
  assert.ok(!("ink" in colors), "must not leak the host vocabulary");
  assert.ok(!("bg" in colors), "must not leak the host vocabulary");
});

test("never returns undefined for a host that has no theme yet", () => {
  const colors = resolveRendererColors(undefined);

  assert.equal(colors.foreground, COLOR_FALLBACK.paper.ink);
  assert.equal(colors.background, COLOR_FALLBACK.paper.bg);
});

test("falls back per channel when the host returns null", () => {
  assert.deepEqual(resolveRendererColors(() => null), {
    foreground: COLOR_FALLBACK.paper.ink,
    background: COLOR_FALLBACK.paper.bg,
  });
});

test("a throwing theme probe falls back instead of taking the plate down", () => {
  const colors = resolveRendererColors(() => {
    throw new Error("getComputedStyle exploded");
  });

  assert.equal(colors.foreground, COLOR_FALLBACK.paper.ink);
  assert.equal(colors.background, COLOR_FALLBACK.paper.bg);
});

test("a partial host pair keeps the renderer away from undefined", () => {
  const colors = resolveRendererColors(() => ({ ink: "#000000" }));

  assert.equal(colors.foreground, "#000000");
  assert.equal(colors.background, COLOR_FALLBACK.paper.bg);
});

test("reads the host pair on every call, so a theme change is live", () => {
  let ink = "#000001";
  const getColors = () => ({ ink, bg: "#ffffff" });

  assert.equal(resolveRendererColors(getColors).foreground, ink);
  ink = "#000002";
  assert.equal(resolveRendererColors(getColors).foreground, ink);
});

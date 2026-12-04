/**
 * Assemble `packages/vid2ascii` into its publishable shape.
 *
 *   engine/       wasm glue + .wasm + frame pipeline + renderer + facade
 *   media-frame/  MediaFrame wrapper + declarations
 *
 * `crates/wasm/pkg` and `js/` remain the source of truth. Run wasm-pack first
 * (or pass `--no-wasm` to reuse an existing `crates/wasm/pkg`):
 *
 *   node scripts/build-package.mjs
 *   node scripts/build-package.mjs --no-wasm
 *   npm pack ./packages/vid2ascii
 */

import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoPkg = join(root, "crates/wasm/pkg");
const outDir = join(root, "packages/vid2ascii");
const srcDir = join(outDir, "src");
const engineDir = join(outDir, "engine");
const wrapperDir = join(outDir, "media-frame");

const args = new Set(process.argv.slice(2));
const skipWasm = args.has("--no-wasm");

function run(cmd, cmdArgs, cwd) {
  process.stdout.write(`$ ${cmd} ${cmdArgs.join(" ")}\n`);
  execFileSync(cmd, cmdArgs, { cwd, stdio: "inherit", env: process.env });
}

if (!skipWasm) {
  run(
    "wasm-pack",
    ["build", "--target", "web", "--release", "--out-dir", "pkg"],
    join(root, "crates/wasm"),
  );
} else if (!existsSync(join(repoPkg, "vid2ascii_wasm_bg.wasm"))) {
  throw new Error("--no-wasm given but crates/wasm/pkg has no build; run without the flag once");
}

rmSync(engineDir, { recursive: true, force: true });
rmSync(wrapperDir, { recursive: true, force: true });
mkdirSync(engineDir, { recursive: true });
mkdirSync(wrapperDir, { recursive: true });

// The glue resolves its `.wasm` next to itself at runtime
// (`new URL('vid2ascii_wasm_bg.wasm', import.meta.url)`), so keep the name.
for (const file of ["vid2ascii_wasm.js", "vid2ascii_wasm_bg.wasm", "vid2ascii_wasm.d.ts"]) {
  cpSync(join(repoPkg, file), join(engineDir, file));
}

for (const file of ["index.js", "renderer.js"]) {
  cpSync(join(root, "js", file), join(engineDir, file));
}

for (const file of ["vid2ascii.js", "vid2ascii.d.ts"]) {
  cpSync(join(srcDir, file), join(engineDir, file));
}

// The wrapper is published as-is but must not depend on a self-referential
// package name (bundlers differ). Rewrite the engine specifier to a relative
// path that survives every resolver.
function publishWrapper(from, to) {
  const text = readFileSync(join(srcDir, from), "utf8").replaceAll(
    "@fsyahputra/vid2ascii/engine",
    "../engine/vid2ascii.js",
  );
  writeFileSync(join(wrapperDir, to), text);
}

publishWrapper("media-frame.js", "index.js");
publishWrapper("media-frame.d.ts", "index.d.ts");
// The published wrapper imports `./theme.js`; it is intentionally a separate
// module so the ink→foreground mapping can be unit-tested in Node.
cpSync(join(srcDir, "theme.js"), join(wrapperDir, "theme.js"));

const { version } = JSON.parse(readFileSync(join(outDir, "package.json"), "utf8"));
const wasm = readFileSync(join(engineDir, "vid2ascii_wasm_bg.wasm"));
console.log(
  `assembled @fsyahputra/vid2ascii@${version} (${(wasm.length / 1024).toFixed(0)} KB wasm)`,
);

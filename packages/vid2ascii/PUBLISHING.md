# Publishing `@fsyahputra/vid2ascii`

The build is reproducible and the artifact is verified on this machine; only
credentials are missing.

## Why not public npm

The package is meant to stay **private**. GitHub Packages is the fit: a scoped
package (`@fsyahputra/…`) published there is restricted by default and only
installable by accounts with access to the repo. The public npm registry has no
"unlisted" mode — publishing there makes it world-readable.

npm's GitHub registry wants a **classic** personal access token with
`write:packages` and `read:packages`. The OAuth token `gh` stores does not carry
those scopes, so `gh auth refresh` is not enough.

## One-time authentication

1. Create a classic token:
   <https://github.com/settings/tokens/new?scopes=write:packages,read:packages&description=vid2ascii-pkg>
2. Authenticate npm:

   ```sh
   npm login --registry=https://npm.pkg.github.com
   # username: Fsyahputra
   # password: the token
   # email:    your GitHub email
   ```

   or write `~/.npmrc` instead:

   ```
   @fsyahputra:registry=https://npm.pkg.github.com
   //npm.pkg.github.com/:_authToken=${GITHUB_PACKAGES_TOKEN}
   ```

## Publish

```sh
cd ~/vibe-project/vid2ascii
node scripts/build-package.mjs      # wasm-pack --release, then assemble
npm pack ./packages/vid2ascii       # inspect the artifact first
npm publish ./packages/vid2ascii    # publishConfig already targets GitHub Packages
```

**Status: `0.1.0` is published** (2026-12-03) to GitHub Packages with restricted
access. Verify from any machine with the scope authenticated:

```sh
npm view @fsyahputra/vid2ascii version --registry=https://npm.pkg.github.com
```

## Point porto at the registry

porto already installs it from GitHub Packages. It needs two things, neither of
which is a checked-in credential:

1. `porto/.npmrc` — the scope mapping:

   ```
   @fsyahputra:registry=https://npm.pkg.github.com
   ```

2. `~/.npmrc` — the classic token (`write:packages` for publishing,
   `read:packages` for installing):

   ```
   //npm.pkg.github.com/:_authToken=<token>
   ```

Then:

```sh
cd ~/vibe-project/porto
npm ci     # or: npm install
```

The `package-lock.json` resolves to the tarball GitHub Packages hosts, so builds
are reproducible without a sibling checkout of this repo.

For a **public** release instead (visible to anyone, no token needed for
install), set `publishConfig.access` to `"public"` and publish to
`https://registry.npmjs.org` — note the public registry has no unlisted mode.

## Updating

`crates/wasm/pkg` and `js/` remain the source of truth. After a change:

```sh
node scripts/build-package.mjs
node --test packages/vid2ascii/test/*.test.mjs   # host-theme mapping (repo only)
node scripts/smoke.mjs                          # browser + wrapper first paint
npm pack ./packages/vid2ascii
```

Bump the version in `packages/vid2ascii/package.json`, rebuild, re-pack, publish.

## 0.1.1 — first-paint palette

`0.1.0` built the renderer with the host's `{ ink, bg }` pair, but the renderer
only reads `{ foreground, background }`. Both keys were ignored, so the first
frame used the built-in dark defaults and the correct palette appeared only
after a theme change. `media-frame/theme.js` now translates the pair, and
`examples/web/wrapper-test.html` + `scripts/smoke.mjs` fail if it regresses.

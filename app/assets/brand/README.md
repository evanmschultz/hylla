# Hylla brand authority

This directory is the in-repository authority for the Hylla mark and app icon.
The commissioned originals live beside them under `source/`, so a clone carries
the whole set. The authority files are exact byte copies of those originals;
they have not been optimized, reformatted, or rewritten.

## Sources

Paths are repository-relative: an absolute path resolves on one machine only.

| Authority file | Original | SHA-256 |
| --- | --- | --- |
| `hylla-mark.svg` | `app/assets/brand/source/SVG/carl on nothing.svg` | `65fe67911fbc2f5daca7356b7f571f96672d85c8d6cc26e9972efabb2ad610dc` |
| `hylla-app-icon.svg` | `app/assets/brand/source/SVG/carl on graphite.svg` | `c9830e43dfd19ea0166b79f6ddffa9cd1a811ea71255ca772f1f6acfec06b29f` |

`source/SVG/` holds the seven vector originals; `source/PNG/` the matching `@3x`
rasters. Each is named foreground-on-background: Carl (`#DD9F57`), Graphite
(`#171C1E`), Cloud, or nothing (transparent).

## Palette and selection

- Carl: `#DD9F57`
- Graphite: `#171C1E`
- `hylla-mark.svg` uses Carl on transparency. It is the portable mark for
  layouts where the surrounding surface supplies the background.
- `hylla-app-icon.svg` uses Carl on a full Graphite square. It is the app-icon
  source because the defined background preserves contrast and a consistent
  silhouette across operating-system icon treatments.

The active raster and platform icons are generated from
`hylla-app-icon.svg` with the installed `pnpm tauri icon` command. Only the
configured desktop assets are promoted from the generated output.

The generation audit used Tauri CLI 2.11.2. PNG and ICO bytes reproduced
exactly across fresh runs. ICNS frame bytes also reproduced exactly, but the
ICNS container hash did not: the generator emitted the same 12 uniquely typed
chunks in a different order on each run. The sorted chunk-content manifest
SHA-256 was stable at
`8ba06733477f08c84ef448b00e6200ab77e42f7990b818cf4e553e2e1683714c`.

## Authorization and rights record

The developer commissioned these assets, owns them through Hylla, Inc., and
explicitly authorized their inclusion and use for the Hylla brand and active
application icons on 2026-07-26.

- Commissioned artist: identity not recorded in this repository.
- Artwork owner: Hylla, Inc.
- Repository/app authorization: proprietary Hylla, Inc. brand artwork,
  authorized by its owner for this project and the Hylla application.
- Trademark registration/status: not separately established by this record.
- The repository's Apache-2.0 software license is not asserted as a public
  third-party license for this artwork.

# Hylla brand authority

This directory is the in-repository authority for the Hylla mark and app icon.
The SVG authority files are exact byte copies of the original bare-repository
source files; they have not been optimized, reformatted, or rewritten.

## Sources

| Authority file | Original source name | Orchestration-root-relative source | Absolute source | SHA-256 |
| --- | --- | --- | --- | --- |
| `hylla-mark.svg` | `carl on nothing.svg` | `hylla logos/SVG/carl on nothing.svg` | `/Users/evanschultz/Developer/hylla/hylla/hylla logos/SVG/carl on nothing.svg` | `65fe67911fbc2f5daca7356b7f571f96672d85c8d6cc26e9972efabb2ad610dc` |
| `hylla-app-icon.svg` | `carl on graphite.svg` | `hylla logos/SVG/carl on graphite.svg` | `/Users/evanschultz/Developer/hylla/hylla/hylla logos/SVG/carl on graphite.svg` | `c9830e43dfd19ea0166b79f6ddffa9cd1a811ea71255ca772f1f6acfec06b29f` |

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

The developer explicitly authorized use of these bare-repository source assets
for the Hylla brand and active application icons on 2026-07-26.

- Creator: unknown.
- Copyright owner and copyright status: unknown.
- Trademark owner and trademark status: unknown.
- Artwork license: unknown. The repository's Apache-2.0 software license is
  not asserted here as the license for this artwork.

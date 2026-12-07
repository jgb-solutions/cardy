# Cardy brand

A lightning bolt with speed streaks on a Night tile. No wordmark yet: the name is set in text next to the icon.

Everything here is generated from one source, `source/cardy.svg`. Edit that file, then run:

```bash
bun run brand:assets
```

The script (`scripts/generate-brand-assets.ts`) rasterizes with resvg: no browser, no network and no fonts needed. Never edit the generated files by hand.

## Colours

| Name  | Hex       | Use                           |
| ----- | --------- | ----------------------------- |
| Volt  | `#FFD23F` | The bolt and streaks          |
| Night | `#0B0B14` | Icon tile, profile background |

## Files

| File                                        | Use                                         |
| ------------------------------------------- | ------------------------------------------- |
| `icon.svg`, `icon-512.png`, `icon-1024.png` | App icon, favicon source, README            |
| `profile-400.png`, `profile-1080.png`       | Social profile pictures (full-bleed square) |
| `source/cardy.svg`                          | The single source everything is built from  |

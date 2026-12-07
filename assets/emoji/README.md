# Emoji art

`noto-emoji-svg.tar.zst`: Google's Noto emoji SVGs (from the
[noto-emoji](https://github.com/googlefonts/noto-emoji) tag `v2026-09-24-unicode18_0`), optimized.
Licensed Apache 2.0 (`LICENSE-Apache-2.0.txt`); the flag images are public domain.

Files are named by code point, lowercase hex joined by `_`, without FE0F (`❤️` → `2764.svg`).
The binary embeds the archive and unpacks it into memory at startup.

To rebuild it from a folder of SVGs named that way:

```bash
(cd path/to/svg && COPYFILE_DISABLE=1 tar --format ustar --no-xattrs -cf - $(ls | sort)) | zstd -19 -q -f -o assets/emoji/noto-emoji-svg.tar.zst
```

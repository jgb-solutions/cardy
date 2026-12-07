# App tokens and card keys

Each app that calls Speed has its own random token. The token tells Speed which app is calling (and so which theme, storage folder and rate limits apply). Speed never stores tokens, only their hashes.

## Make one

1. Make a token: 20 random characters of A–Z a–z 0–9 (about 119 bits):

   ```bash
   docker run --rm cardy new-token
   # or, from a checkout: ./target/debug/speed new-token
   ```

   Always make it this way, never by hand: a chosen token is guessable. Speed accepts tokens of 20 to 128 characters of A–Z a–z 0–9; anything else is refused before any lookup.

2. Hash it with Speed. The token goes on stdin, never on the command line:

   ```bash
   printf '%s' "$TOKEN" | docker run -i --rm cardy hash-token
   # or, from a checkout: printf '%s' "$TOKEN" | ./target/debug/speed hash-token
   ```

   The hash is 20 characters: the first 20 of base64url(blake3 in keyed-derivation mode, context `speed token v1`), so 120 bits. Short to store, and still far beyond guessing: an attacker who reads `SPEED_TOKENS` would still need to find a 119-bit token that matches.

3. Add `app=<hash>` to the `SPEED_TOKENS` secret (comma-separated: `blog=<hash>,shop=<hash>`), then restart the service.
4. Give the app the token itself as `SPEED_TOKEN`, with `SPEED_URL` pointing at the service, as secrets (e.g. `wrangler secret put SPEED_TOKEN` on Cloudflare Workers).

The app name in `SPEED_TOKENS` is the folder its files go in, in the bucket and in `FRAMES_DIR` (lowercase letters, digits and `-`). For social cards it must also match a theme in `src/socialcards/render/`; stream frames need no theme.

## Rules

- One token per app. Never share a token between apps or put one in code or in a mobile app.
- Mobile apps never hold a token: they call their own site's oRPC procedure, which calls Speed ([CLIENTS.md](CLIENTS.md)).
- Speed compares hashes in constant time, logs no tokens, and redacts `SPEED_TOKENS` in its debug output.

## Rotate one

`SPEED_TOKENS` may hold two hashes for the same app while it switches:

1. Make a new token and hash, and add `app=<new hash>` next to the old one. Restart the service.
2. Put the new token in the app's secret and deploy the app.
3. Remove the old hash from `SPEED_TOKENS` and restart the service.

If a token leaks, remove its hash first (calls with it fail at once with `UNAUTHENTICATED`; the app falls back to its default card), then issue a new one.

## Card design versions

A card's storage key includes the design version of the template that draws it (see [STORAGE.md](STORAGE.md#keys)). Each app and template has its own constant, in that app's renderer: `EMOJI_CARD_VERSION` and `PAGE_CARD_VERSION` in `src/socialcards/render/demo.rs`, chosen by `Theme::template_version`.

- Bump a constant when that card's look changes (layout, colours, fonts or the emoji art it uses). Only that template's cards get new keys and are drawn again on their next request; every other template and app keeps its keys, so a tweak to one app never sets off a wave of renders for the others. The unit test `version_changes_only_its_own_keys` covers this.
- A change to something several templates share (a bundled font, the emoji art) means bumping each template that uses it, on purpose.
- The key hashes the canonical request as protobuf. The card messages have no `map` fields (whose encoding order isn't fixed), so the same request always encodes, and hashes, the same way. Keep it so: a new field must be a scalar, string, enum, repeated or message field.
- Adding an optional field needs no version bump when its empty value draws the card exactly as before: proto3 leaves an empty string or zero out of the encoding, so old requests keep their keys, and only requests that set the field get new ones. `address` was added this way (`empty_address_keeps_old_keys` checks it, and the earlier goldens stay unchanged).

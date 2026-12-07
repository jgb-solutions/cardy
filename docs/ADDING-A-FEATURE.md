# Adding a feature

Speed is one server with a module per feature. A feature is worth adding when the work is CPU-heavy or much faster in Rust than in TypeScript, and is easy to test. Open an issue first: which feature, why it belongs in a native service, how apps call it, how it's tested.

The shared plumbing is already there and must be reused, not rewritten: tokens (`auth.rs`), rate limits (`limits.rs`), the server with its deadline and per-connection limit (`server.rs`), storage (`storage.rs` for the bucket, `streamframes/store.rs` for temporary files on disk), settings (`config.rs`), metrics and health (`admin.rs`), Sentry-protocol error reporting and JSON logs (`main.rs`).

## Steps

1. **Contract.** `proto/speed/<feature>/v1/<feature>.proto`, package `speed.<feature>.v1`, one `<Feature>Service`. Typed messages only (no HTML, URLs to fetch, or free-form markup), every field with its limits in a comment. `bunx --bun buf lint` must pass. Freeze it once an app uses it: from then on only add fields, never rename, renumber or change types; a breaking change is a new `v2` package.
2. **Build.** Add the proto to `build.rs`, and its module in `src/lib.rs`:

   ```rust
   pub mod <feature> { tonic::include_proto!("speed.<feature>.v1"); }   // inside `pub mod pb`
   ```

3. **Module.** `src/<feature>/mod.rs`, following `socialcards`:
   - read the caller with `request.extensions().get::<CallerApp>()` (set by the interceptor; never trust an app field in the request);
   - per-app limits from `limits::per_app`, counted in `speed_rejected_total{feature,app,reason}`;
   - validation into owned, normalized types, with errors that name the field and rule, never the value;
   - CPU work on the blocking pool (`spawn_blocking`), behind a semaphore and a timeout, with output size caps;
   - work that must finish even if the caller leaves (writes, renders worth keeping) in its own `tokio::spawn` task;
   - **where output goes**: permanent outputs (a key whose content never changes, like social cards) go through `Storage` to the bucket and are returned as URLs, keys under `<app>/<feature>/…`. Anything temporary or refreshing (a TTL, a stream loop) never goes to the bucket: it goes on a local disk volume, one file per item replaced by write-then-rename, regenerated only when a request finds it stale, served behind a CDN cache with `max-age` = time left, regenerable from a cold disk, and swept when unused. `streamframes` (`store.rs`) is the reference, and [STORAGE.md](STORAGE.md#the-rule-bucket-for-permanent-disk-for-temporary) has the rule;
   - metrics `speed_requests_total{feature="<feature>",app,result}` and `speed_request_seconds{feature,result}`, plus the feature's own timings.
   - Nothing is fetched from the network on behalf of a request (no SSRF): fonts, art and data are bundled or come from storage Speed owns.
4. **Wire it.** Add the service to `server::routes` (it gets the token interceptor there; never add a route without it; the one exception is stream frames' read-only `GET /frames/…`, allowed because it only reads files Speed made; it is not a pattern to copy lightly), and build it in `main.rs`. Settings go in `Config` with defaults, redacted in `Debug` if secret.
5. **Tests.** Unit tests for validation and keys; golden or snapshot tests for output; an end-to-end test in `packages/harness/test/` against the real binary (auth, limits, invalid input, the happy path, a dropped caller).
6. **Docs.** A section in [API.md](API.md), the feature row in the README, and any new settings and metrics in [SELF-HOSTING.md](SELF-HOSTING.md).
7. **Client.** Apps generate a client from the frozen proto and call it from their server as in [CLIENTS.md](CLIENTS.md).
8. **Checks** before the PR is ready: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo audit`, `bun run check`, `bun run test`, `bun audit`, a security review, and load-test numbers (cold and warm p50/p95, throughput) in the PR.

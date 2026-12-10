/**
 * End-to-end: stream clips against the real binary, over gRPC-Web and the
 * public read-only route, with the synthetic segments in
 * tests/fixtures/streamframes, stored on a temporary FRAMES_DIR. Needs an
 * ffmpeg: FFMPEG_PATH, else the first `ffmpeg` on PATH (CI sets the minimal
 * build).
 */
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import {
  ClipState,
  Code,
  ConnectError,
  createStreamFramesClient,
  Variant,
} from "../src/index.js";
import { SETUP_TIMEOUT_MS, type Speed, startSpeed } from "./server.js";

const TOKEN = "TestTvAppApp01234567"; // gitleaks:allow (test fixture)
const FIXTURES = resolve(
  import.meta.dir,
  "../../../tests/fixtures/streamframes",
);
const fixture = async (name: string) =>
  new Uint8Array(await Bun.file(join(FIXTURES, name)).arrayBuffer());
const ascii = (b: Uint8Array, from: number, to: number) =>
  new TextDecoder().decode(b.slice(from, to));

const CHANNELS = ["news-24", "music.hd", "dark", "geo-blocked", "capped"];

let speed: Speed;
let framesDir: string;

beforeAll(async () => {
  const ffmpeg = process.env.FFMPEG_PATH ?? Bun.which("ffmpeg");
  if (!ffmpeg) throw new Error("stream frames need ffmpeg: set FFMPEG_PATH");
  framesDir = mkdtempSync(join(tmpdir(), "speed-frames-"));
  speed = await startSpeed(
    { tvapp: TOKEN },
    {
      FFMPEG_PATH: ffmpeg,
      FRAMES_PER_HOUR: "20",
      FRAMES_PER_DAY: "3",
      // The cap of 3 is checked whole; pacing has its own unit tests.
      FRAMES_PACED: "false",
      FRAMES_DIR: framesDir,
    },
  );
  await client().setChannels({ channelIds: CHANNELS });
}, SETUP_TIMEOUT_MS);

afterAll(() => {
  speed?.stop();
  if (framesDir) rmSync(framesDir, { recursive: true, force: true });
});

const client = () =>
  createStreamFramesClient({ baseUrl: speed.baseUrl, token: TOKEN });

/** The public route, as a viewer's browser (through Cloudflare) loads it. */
const frame = (path: string, ip = "198.51.100.7", method = "GET") =>
  fetch(`${speed.baseUrl}/frames/${path}`, {
    method,
    headers: { "cf-connecting-ip": ip },
  });

async function code(
  promise: Promise<unknown>,
): Promise<[Code, string] | undefined> {
  try {
    await promise;
    return undefined;
  } catch (e) {
    const err = ConnectError.from(e);
    return [err.code, err.rawMessage];
  }
}

describe("streamframes: public route and leases", () => {
  test("404 → wanted → NextClips lease → extract → 200 cached", async () => {
    const c = client();
    const missing = await frame("tvapp/news-24/loop.webp");
    expect(missing.status).toBe(404);
    expect(missing.headers.get("cache-control")).toBe("public, max-age=60");
    expect(missing.headers.get("x-content-type-options")).toBe("nosniff");
    expect(await missing.arrayBuffer()).toHaveProperty("byteLength", 0);

    // Without a lease, no decode.
    expect(
      await code(
        c.extractClip({
          channelId: "news-24",
          segments: [await fixture("h264-1080p.ts")],
        }),
      ),
    ).toEqual([Code.FailedPrecondition, "no_lease"]);

    const next = await c.nextClips({ max: 5 });
    expect(next.channelIds).toEqual(["news-24"]);
    expect(next.registered).toBe(CHANNELS.length);
    expect(next.regenerationsLeftToday).toBe(2);

    const made = await c.extractClip({
      channelId: "news-24",
      segments: [await fixture("h264-1080p.ts")],
    });
    expect([made.width, made.height]).toEqual([640, 360]);
    expect(made.maxAgeSeconds).toBe(1800);
    expect(ascii(made.loop, 0, 4)).toBe("RIFF");
    expect(ascii(made.loop, 8, 12)).toBe("WEBP");
    expect(ascii(made.loop, 12, 16)).toBe("VP8X"); // animated: extended format
    expect(ascii(made.still, 8, 12)).toBe("WEBP");

    const loop = await frame("tvapp/news-24/loop.webp");
    expect(loop.status).toBe(200);
    expect(loop.headers.get("content-type")).toBe("image/webp");
    expect(loop.headers.get("cross-origin-resource-policy")).toBe(
      "cross-origin",
    );
    const maxAge = Number(
      loop.headers.get("cache-control")?.match(/^public, max-age=(\d+)$/)?.[1],
    );
    expect(maxAge).toBeGreaterThan(1790);
    expect(new Uint8Array(await loop.arrayBuffer())).toEqual(
      new Uint8Array(made.loop),
    );
    const still = await frame("tvapp/news-24/still.webp");
    expect(new Uint8Array(await still.arrayBuffer())).toEqual(
      new Uint8Array(made.still),
    );
    const head = await frame("tvapp/news-24/loop.webp", undefined, "HEAD");
    expect(head.status).toBe(200);
    expect(head.headers.get("content-length")).toBe(String(made.loop.length));

    // The authenticated read agrees.
    const fresh = await c.getClip({
      channelId: "news-24",
      variant: Variant.LOOP,
    });
    expect(fresh.state).toBe(ClipState.FRESH);
    expect(fresh.image).toEqual(new Uint8Array(made.loop));
    expect(fresh.capturedAt).toBe(made.capturedAt);

    // One folder per app, one hashed folder per channel, two files.
    const [channel] = readdirSync(join(framesDir, "tvapp"));
    expect(channel).toMatch(/^[0-9a-f]{32}$/);
    expect(readdirSync(join(framesDir, "tvapp", channel ?? "")).sort()).toEqual(
      ["loop.webp", "still.webp"],
    );
  });

  test("the public route refuses anything but a strict path", async () => {
    for (const path of [
      "other/news-24/loop.webp", // app without a token
      "tvapp/News-24/loop.webp",
      "tvapp/%2e%2e/loop.webp",
      "tvapp/..%2F..%2Fetc/loop.webp",
      "tvapp/news-24/loop.png",
      "tvapp/news-24/loop.webp/x",
      `tvapp/${"a".repeat(65)}/loop.webp`,
    ]) {
      const r = await frame(path);
      expect([path, r.status]).toEqual([path, 404]);
    }
    // A query string never reaches the disk, and Cloudflare must not keep
    // that 404 under the clip's key.
    const busted = await frame("tvapp/news-24/loop.webp?x=1");
    expect(busted.status).toBe(404);
    expect(busted.headers.get("cache-control")).toBe("no-store");
    // Writes are not a thing here.
    const post = await frame("tvapp/news-24/loop.webp", undefined, "POST");
    expect(post.status).toBe(405);
  });

  test("an unregistered channel is never leased", async () => {
    expect((await frame("tvapp/not-listed/loop.webp")).status).toBe(404);
    expect((await client().nextClips({ max: 5 })).channelIds).toEqual([]);
  });

  test("wanted marks are limited per IP", async () => {
    const ip = "203.0.113.50";
    // The burst is 60 marks; past it, that IP's marks are dropped.
    for (let i = 0; i < 61; i++)
      await frame(`tvapp/unknown-${i}/loop.webp`, ip);
    await frame("tvapp/capped/still.webp", ip);
    expect((await client().nextClips({ max: 5 })).channelIds).toEqual([]);
    // Another IP still counts.
    await frame("tvapp/capped/still.webp", "203.0.113.51");
    expect((await client().nextClips({ max: 5 })).channelIds).toEqual([
      "capped",
    ]);
  });

  test("fragmented MP4 needs and uses its init section", async () => {
    const c = client();
    await frame("tvapp/music.hd/loop.webp");
    expect((await c.nextClips({ max: 5 })).channelIds).toEqual(["music.hd"]);
    const res = await c.extractClip({
      channelId: "music.hd",
      segments: [await fixture("fmp4-480p.m4s")],
      initSegment: await fixture("fmp4-init.mp4"),
    });
    expect([res.width, res.height]).toEqual([640, 360]);
  });

  test("over the daily cap, no lease (the apps show the logo)", async () => {
    const c = client();
    await frame("tvapp/dark/loop.webp");
    const next = await c.nextClips({ max: 5 });
    expect(next.channelIds).toEqual([]);
    expect(next.regenerationsLeftToday).toBe(0);
    // Still wanted: it is leased first once the cap allows.
    expect((await frame("tvapp/dark/loop.webp")).status).toBe(404);
  });

  test("rejects bad ids, out-of-range calls and a missing token", async () => {
    const c = client();
    const segments = [await fixture("hevc-360p.ts")];
    expect(
      (await code(c.extractClip({ channelId: "../x", segments })))?.[0],
    ).toBe(Code.InvalidArgument);
    expect((await code(c.nextClips({ max: 0 })))?.[0]).toBe(
      Code.InvalidArgument,
    );
    expect((await code(c.nextClips({ max: 21 })))?.[0]).toBe(
      Code.InvalidArgument,
    );
    expect(
      (await code(c.setChannels({ channelIds: ["ok", "Not OK"] })))?.[0],
    ).toBe(Code.InvalidArgument);
    expect(
      (
        await code(c.getClip({ channelId: "a", variant: Variant.UNSPECIFIED }))
      )?.[0],
    ).toBe(Code.InvalidArgument);
    await c.reportFailure({ channelId: "geo-blocked" });
    // Unregistered: accepted, but no state is kept for it.
    await c.reportFailure({ channelId: "never-registered" });
    const bad = createStreamFramesClient({
      baseUrl: speed.baseUrl,
      token: "x".repeat(40),
    });
    expect(
      (await code(bad.getClip({ channelId: "a", variant: Variant.LOOP })))?.[0],
    ).toBe(Code.Unauthenticated);
    expect((await code(bad.nextClips({ max: 1 })))?.[0]).toBe(
      Code.Unauthenticated,
    );
  });

  test("segments over 8 MiB in all are refused", async () => {
    const half = new Uint8Array(4 * 1024 * 1024 + 188);
    for (let i = 0; i < half.length; i += 188) half[i] = 0x47;
    // Inside the transport's limit, so validation answers.
    const result = await code(
      client().extractClip({ channelId: "big", segments: [half, half] }),
    );
    expect(result?.[0]).toBe(Code.InvalidArgument);
  });

  test("the admin port exports the stream-frames metrics", async () => {
    const text = await (await fetch(`${speed.adminUrl}/metrics`)).text();
    for (const result of [
      "created",
      "fresh",
      "registered",
      "next",
      "reported",
      "ignored",
    ])
      expect(text).toContain(
        `speed_requests_total{feature="streamframes",app="tvapp",result="${result}"}`,
      );
    for (const result of ["fresh", "missing"])
      expect(text).toContain(
        `speed_streamframes_served_total{app="tvapp",result="${result}"}`,
      );
    expect(text).toContain(
      'speed_streamframes_served_total{app="-",result="invalid"}',
    );
    expect(text).toContain(
      'speed_streamframes_served_total{app="-",result="query"}',
    );
    for (const result of ["queued", "unregistered", "limited"])
      expect(text).toContain(
        `speed_streamframes_wanted_total{app="tvapp",result="${result}"}`,
      );
    expect(text).toContain("speed_streamframes_regeneration_cap 3");
    expect(text).toContain("speed_streamframes_regenerations_today 3");
    expect(text).toContain('speed_streamframes_capped_total{app="tvapp",reason="day"}');
    expect(text).toContain("speed_streamframes_grab_seconds_bucket");
    expect(text).toContain('speed_streamframes_leases_total{app="tvapp"}');
    expect(text).toContain('speed_streamframes_bytes_bucket{variant="loop"');
  });
});

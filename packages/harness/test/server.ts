/**
 * Starts the real Rust binary with local storage for one test file. Build it
 * first (`cargo build`); set SPEED_BIN to test another build (CI uses the
 * debug binary for these tests and the release binary for the load test).
 */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

export const BIN =
  process.env.SPEED_BIN ??
  resolve(import.meta.dir, "../../../target/debug/speed");
export const BASE = "https://cards.example.test";
/**
 * The setup hook's timeout: starting Speed builds the emoji database first
 * (the debug binary, a few seconds, longer when other packages' tests run
 * alongside), well past bun test's 5 s default.
 */
export const SETUP_TIMEOUT_MS = 60_000;
const TARBALL = resolve(
  import.meta.dir,
  "../../../assets/emoji/noto-emoji-svg.tar.zst",
);

let emojiDb: Promise<string> | undefined;

/** The read-only emoji art database, built once per test run as the Dockerfile does. */
export function emojiDatabase(bin = BIN): Promise<string> {
  emojiDb ??= (async () => {
    const out = join(mkdtempSync(join(tmpdir(), "speed-emoji-")), "emoji.sqlite");
    const proc = Bun.spawn([bin, "build-emoji-db", TARBALL, out], {
      stdout: "ignore",
      stderr: "inherit",
    });
    if ((await proc.exited) !== 0) throw new Error("build-emoji-db failed");
    return out;
  })();
  return emojiDb;
}

async function hashToken(token: string): Promise<string> {
  const proc = Bun.spawn([BIN, "hash-token"], {
    stdin: new Blob([token]),
    stdout: "pipe",
  });
  const out = (await new Response(proc.stdout).text()).trim();
  if ((await proc.exited) !== 0 || !/^[A-Za-z0-9_-]{20}$/.test(out))
    throw new Error("hash-token failed");
  return out;
}

function freePort(): number {
  const server = Bun.serve({ port: 0, fetch: () => new Response() });
  const port = server.port;
  server.stop(true);
  if (port === undefined) throw new Error("no free port");
  return port;
}

export interface Speed {
  baseUrl: string;
  adminUrl: string;
  storageDir: string;
  stop(): void;
}

/** `apps` maps app name to its token; `env` adds or overrides settings. */
export async function startSpeed(
  apps: Record<string, string>,
  env: Record<string, string> = {},
): Promise<Speed> {
  const storageDir = mkdtempSync(join(tmpdir(), "speed-test-"));
  const tokens = (
    await Promise.all(
      Object.entries(apps).map(
        async ([app, token]) => `${app}=${await hashToken(token)}`,
      ),
    )
  ).join(",");
  const emoji = await emojiDatabase();
  const port = freePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const adminUrl = `http://127.0.0.1:${freePort()}`;
  const proc = Bun.spawn([BIN], {
    env: {
      ...process.env,
      SPEED_TOKENS: tokens,
      SPEED_STORAGE_DIR: storageDir,
      SPEED_PUBLIC_BASE_URL: BASE,
      EMOJI_DB: emoji,
      KNOWN_DB: join(storageDir, ".known.sqlite"),
      LISTEN_ADDR: `127.0.0.1:${port}`,
      ADMIN_ADDR: adminUrl.slice("http://".length),
      RUST_LOG: "warn",
      ...env,
    },
    stdout: "ignore",
    stderr: "inherit",
  });
  const stop = () => {
    proc.kill();
    rmSync(storageDir, { recursive: true, force: true });
  };
  for (let i = 0; i < 100; i++) {
    try {
      await fetch(baseUrl);
      return { baseUrl, adminUrl, storageDir, stop };
    } catch {
      await Bun.sleep(100);
    }
  }
  stop();
  throw new Error("speed did not start");
}

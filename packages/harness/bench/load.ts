/**
 * Load test: starts the Speed binary (SPEED_BIN, a release build) with local
 * storage and production-like settings, then measures three phases:
 *
 * - cold: new cards (HEAD miss, render, write), RENDER_CONCURRENCY=2 as in production
 * - new process: a fresh process over the same files and known-cards index
 *   (index hit, else HEAD hit; no render)
 * - memory hit: repeat calls for known cards (no storage call)
 *
 * Prints a Markdown table (and appends it to $GITHUB_STEP_SUMMARY in CI),
 * with the process's resident memory (RSS, from `ps`) after each phase.
 * Local storage makes HEAD and PUT near-free; against R2 add its latency
 * (tens of ms) to the cold and storage-hit numbers.
 */
import { appendFileSync, mkdtempSync, rmSync } from "node:fs";
import { cpus, tmpdir } from "node:os";
import { join } from "node:path";
import type { MessageInitShape } from "@bufbuild/protobuf";
import { emojiDatabase } from "../test/server.js";
import {
  CardFormat,
  createSocialCardsClient,
  type GetCardRequestSchema,
  Locale,
} from "../src/index.js";

const BIN = process.env.SPEED_BIN;
if (!BIN) throw new Error("set SPEED_BIN to a release build of speed");
const COLD_CARDS = Number(process.env.COLD_CARDS ?? 60);
const COLD_CONCURRENCY = Number(process.env.COLD_CONCURRENCY ?? 4);
const WARM_CALLS = Number(process.env.WARM_CALLS ?? 5000);
const WARM_CONCURRENCY = Number(process.env.WARM_CONCURRENCY ?? 32);
const TOKEN = "LoadTestDemoApp00001";
const EMOJI = ["😂", "❤️", "🔥", "👍", "🥹", "🇭🇹", "👨‍👩‍👧‍👦", "🎉", "😭", "✨"];
const LOCALES = [Locale.EN, Locale.FR, Locale.ES, Locale.HT];

async function hashToken(token: string): Promise<string> {
  const proc = Bun.spawn([BIN as string, "hash-token"], {
    stdin: new Blob([token]),
    stdout: "pipe",
  });
  const out = (await new Response(proc.stdout).text()).trim();
  if ((await proc.exited) !== 0) throw new Error("hash-token failed");
  return out;
}

function freePort(): number {
  const server = Bun.serve({ port: 0, fetch: () => new Response() });
  const port = server.port;
  server.stop(true);
  if (port === undefined) throw new Error("no free port");
  return port;
}

async function start(storageDir: string, tokens: string) {
  const emoji = await emojiDatabase(BIN as string);
  const port = freePort();
  const proc = Bun.spawn([BIN as string], {
    env: {
      ...process.env,
      SPEED_TOKENS: tokens,
      SPEED_STORAGE_DIR: storageDir,
      SPEED_PUBLIC_BASE_URL: "https://cards.example.test",
      EMOJI_DB: emoji,
      // The known-cards index, shared by both processes as by restarts.
      KNOWN_DB: join(storageDir, ".known.sqlite"),
      LISTEN_ADDR: `127.0.0.1:${port}`,
      ADMIN_ADDR: `127.0.0.1:${freePort()}`,
      RENDER_CONCURRENCY: "2",
      // The load test measures speed, not the rate limits.
      RENDERS_PER_SEC: "100000",
      RENDER_BURST: "100000",
      RENDERS_PER_DAY: "1000000",
      CALLS_PER_SEC: "100000",
      CALL_BURST: "100000",
      RUST_LOG: "warn",
    },
    stdout: "ignore",
    stderr: "inherit",
  });
  const baseUrl = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 100; i++) {
    try {
      await fetch(baseUrl);
      return {
        proc,
        client: createSocialCardsClient({
          baseUrl,
          token: TOKEN,
          timeoutMs: 30_000,
        }),
      };
    } catch {
      await Bun.sleep(100);
    }
  }
  throw new Error("speed did not start");
}

const card = (i: number): MessageInitShape<typeof GetCardRequestSchema> => ({
  locale: LOCALES[i % LOCALES.length] as Locale,
  format: CardFormat.LINK,
  template: {
    case: "emoji",
    value: {
      emoji: EMOJI[i % EMOJI.length] as string,
      title: `Load test card ${i}`,
      subtitle: "Meaning, how people use it, and copy and paste.",
      label: "SMILEYS & EMOTION",
    },
  },
});

type Client = Awaited<ReturnType<typeof start>>["client"];

/** Runs `total` calls with `concurrency` workers; returns per-call ms and wall time. */
async function phase(
  client: Client,
  total: number,
  concurrency: number,
  pick: (n: number) => number,
  expectCreated: boolean,
) {
  const latencies: number[] = [];
  let next = 0;
  let wrong = 0;
  const startedAt = performance.now();
  await Promise.all(
    Array.from({ length: concurrency }, async () => {
      while (next < total) {
        const n = next++;
        const t = performance.now();
        const res = await client.getCard(card(pick(n)));
        latencies.push(performance.now() - t);
        if (res.created !== expectCreated) wrong++;
      }
    }),
  );
  const wallMs = performance.now() - startedAt;
  if (wrong > 0)
    throw new Error(`${wrong} calls had created != ${expectCreated}`);
  return { latencies, wallMs };
}

/** Resident memory of a process in MiB, from `ps` (Linux and macOS). */
async function rssMiB(pid: number): Promise<number> {
  const out = await Bun.$`ps -o rss= -p ${pid}`.text();
  return Number(out.trim()) / 1024;
}

function pct(sorted: number[], p: number): number {
  return sorted[
    Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1)
  ] as number;
}

function row(
  name: string,
  calls: number,
  concurrency: number,
  r: { latencies: number[]; wallMs: number },
) {
  const s = [...r.latencies].sort((a, b) => a - b);
  const f = (ms: number) => (ms < 10 ? ms.toFixed(2) : ms.toFixed(0));
  return `| ${name} | ${calls} | ${concurrency} | ${f(pct(s, 50))} | ${f(pct(s, 95))} | ${f(pct(s, 99))} | ${(calls / (r.wallMs / 1000)).toFixed(0)} |`;
}

const storageDir = mkdtempSync(join(tmpdir(), "speed-load-"));
const tokens = `demo=${await hashToken(TOKEN)}`;
try {
  const first = await start(storageDir, tokens);
  // Warm up the process (glyph cache, emoji art) on one card, not counted.
  await first.client.getCard(card(1_000_000));
  const rssStart = await rssMiB(first.proc.pid);
  const cold = await phase(
    first.client,
    COLD_CARDS,
    COLD_CONCURRENCY,
    (n) => n,
    true,
  );
  const rssCold = await rssMiB(first.proc.pid);
  const memory = await phase(
    first.client,
    WARM_CALLS,
    WARM_CONCURRENCY,
    (n) => n % COLD_CARDS,
    false,
  );
  const rssMemory = await rssMiB(first.proc.pid);
  first.proc.kill();
  await first.proc.exited;

  const second = await start(storageDir, tokens);
  const storage = await phase(
    second.client,
    COLD_CARDS,
    WARM_CONCURRENCY,
    (n) => n,
    false,
  );
  const rssStorage = await rssMiB(second.proc.pid);
  second.proc.kill();

  const table = [
    `### Speed load test (${cpus().length} CPUs, ${cpus()[0]?.model ?? "?"}, RENDER_CONCURRENCY=2, local storage)`,
    "",
    "| Phase | Calls | Concurrency | p50 ms | p95 ms | p99 ms | Calls/s |",
    "|---|---|---|---|---|---|---|",
    row("Cold (render + write)", COLD_CARDS, COLD_CONCURRENCY, cold),
    row("New process (index, else HEAD)", COLD_CARDS, WARM_CONCURRENCY, storage),
    row("Memory hit", WARM_CALLS, WARM_CONCURRENCY, memory),
    "",
    "| RSS (MiB) | After first card | After cold | After memory hits | New process, after its hits |",
    "|---|---|---|---|---|",
    `| speed | ${[rssStart, rssCold, rssMemory, rssStorage].map((m) => m.toFixed(1)).join(" | ")} |`,
    "",
  ].join("\n");
  console.log(table);
  if (process.env.GITHUB_STEP_SUMMARY)
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${table}\n`);
} finally {
  rmSync(storageDir, { recursive: true, force: true });
}

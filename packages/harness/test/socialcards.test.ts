/**
 * End-to-end: starts the real Rust binary with local storage and calls it
 * with a Connect client over gRPC-Web. Build it first (`cargo build`); set
 * SPEED_BIN to test another build (CI uses the release binary).
 */
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { join } from "node:path";
import {
  CardFormat,
  Code,
  ConnectError,
  createSocialCardsClient,
  type GetCardRequestSchema,
  Locale,
} from "../src/index.js";
import type { MessageInitShape } from "@bufbuild/protobuf";
import { BASE, SETUP_TIMEOUT_MS, type Speed, startSpeed } from "./server.js";

const TOKEN = "TestDemoApp000012345";
const OTHER_TOKEN = "TestOtherApp01234567"; // gitleaks:allow (test fixture)
const PNG_MAGIC = [0x89, 0x50, 0x4e, 0x47];

let speed: Speed;
let baseUrl = "";
let adminUrl = "";
let storageDir = "";

beforeAll(async () => {
  speed = await startSpeed({ demo: TOKEN, otherapp: OTHER_TOKEN });
  ({ baseUrl, adminUrl, storageDir } = speed);
}, SETUP_TIMEOUT_MS);

afterAll(() => speed?.stop());

type Req = MessageInitShape<typeof GetCardRequestSchema>;

const emojiCard = (title: string, format = CardFormat.LINK): Req => ({
  locale: Locale.FR,
  format,
  template: {
    case: "emoji",
    value: {
      emoji: "😂",
      title,
      subtitle: "Signification et copier-coller.",
      label: "SMILEYS",
    },
  },
});

async function code(promise: Promise<unknown>): Promise<Code | undefined> {
  try {
    await promise;
    return undefined;
  } catch (e) {
    return ConnectError.from(e).code;
  }
}

describe("socialcards over gRPC-Web", () => {
  test("renders and stores a card, then returns the same URL without rendering", async () => {
    const client = createSocialCardsClient({ baseUrl, token: TOKEN });
    const title = `Visage riant ${crypto.randomUUID().slice(0, 8)}`;
    const first = await client.getCard(emojiCard(title));
    expect(first.created).toBe(true);
    expect(first.contentType).toBe("image/png");
    expect([first.width, first.height]).toEqual([1200, 630]);
    expect(first.key).toMatch(
      /^demo\/socialcards\/link\/fr\/[0-9a-f]{32}\.png$/,
    );
    expect(first.url).toBe(`${BASE}/${first.key}`);

    const file = Bun.file(join(storageDir, first.key));
    expect([...new Uint8Array(await file.slice(0, 4).arrayBuffer())]).toEqual(
      PNG_MAGIC,
    );

    const second = await client.getCard(emojiCard(title));
    expect(second.created).toBe(false);
    expect(second.url).toBe(first.url);
  });

  test("the same new card asked for at once is rendered once", async () => {
    const client = createSocialCardsClient({ baseUrl, token: TOKEN });
    const title = `Ensemble ${crypto.randomUUID().slice(0, 8)}`;
    const results = await Promise.all(
      Array.from({ length: 5 }, () => client.getCard(emojiCard(title))),
    );
    expect(results.filter((r) => r.created).length).toBe(1);
    expect(new Set(results.map((r) => r.url)).size).toBe(1);
  });

  test("a card is still stored when the caller gives up before the render ends", async () => {
    const title = `Délai court ${crypto.randomUUID().slice(0, 8)}`;
    const impatient = createSocialCardsClient({
      baseUrl,
      token: TOKEN,
      timeoutMs: 5,
    });
    expect(await code(impatient.getCard(emojiCard(title)))).toBe(
      Code.DeadlineExceeded,
    );
    // The render and the write go on without the caller; the next call finds the card.
    await Bun.sleep(3000);
    const again = await createSocialCardsClient({
      baseUrl,
      token: TOKEN,
    }).getCard(emojiCard(title));
    expect(again.created).toBe(false);
  });

  test("rejects a missing or wrong token", async () => {
    const bad = createSocialCardsClient({ baseUrl, token: "x".repeat(40) });
    expect(await code(bad.getCard(emojiCard("A")))).toBe(Code.Unauthenticated);
  });

  test("an app with no theme gets FailedPrecondition", async () => {
    const other = createSocialCardsClient({ baseUrl, token: OTHER_TOKEN });
    expect(await code(other.getCard(emojiCard("A")))).toBe(
      Code.FailedPrecondition,
    );
  });

  test("formats not drawn yet are Unimplemented", async () => {
    const client = createSocialCardsClient({ baseUrl, token: TOKEN });
    expect(await code(client.getCard(emojiCard("A", CardFormat.STORY)))).toBe(
      Code.Unimplemented,
    );
  });

  test("rejects invalid input", async () => {
    const client = createSocialCardsClient({ baseUrl, token: TOKEN });
    expect(await code(client.getCard(emojiCard("x".repeat(500))))).toBe(
      Code.InvalidArgument,
    );
    expect(
      await code(client.getCard({ locale: Locale.EN } satisfies Req)),
    ).toBe(Code.InvalidArgument);
  });

  test("the admin port exports the request and rejection counters", async () => {
    const text = await (await fetch(`${adminUrl}/metrics`)).text();
    expect(text).toContain(
      'speed_requests_total{feature="socialcards",app="demo",result="created"}',
    );
    expect(text).toContain("speed_request_seconds_bucket");
    expect(text).toContain('reason="invalid"');
    expect(text).toContain("speed_unauthenticated_total");
    // CPU and memory come from /proc, so only on Linux (CI and production).
    if (process.platform === "linux") {
      expect(text).toContain("process_cpu_seconds_total");
      expect(text).toContain("process_resident_memory_bytes");
    }
  });
});

/**
 * Builds every file in branding/ from one source: branding/source/cardy.svg.
 * Run after any change to the source: `bun run brand:assets`.
 * Rasterizes with resvg (no browser, no network, no fonts).
 */
import { Resvg } from "@resvg/resvg-js";

const root = new URL("../branding/", import.meta.url);
const source = await Bun.file(new URL("source/cardy.svg", root)).text();

const NIGHT = "#0B0B14";

/** Pulls one element (self-closing, or a <g> with its nested groups) out of the source by id. */
function element(id: string): string {
  const start = source.indexOf(` id="${id}"`);
  const open = source.lastIndexOf("<", start);
  if (start < 0 || open < 0) throw new Error(`branding/source/cardy.svg has no element with id="${id}"`);
  const tag = source.slice(open + 1, start);
  const headEnd = source.indexOf(">", start);
  if (source[headEnd - 1] === "/") return source.slice(open, headEnd + 1);
  let depth = 0;
  const re = new RegExp(`<(/?)${tag}\\b[^>]*?(/?)>`, "g");
  re.lastIndex = open;
  for (let m = re.exec(source); m; m = re.exec(source)) {
    if (m[2]) continue;
    depth += m[1] ? -1 : 1;
    if (depth === 0) return source.slice(open, m.index + m[0].length);
  }
  throw new Error(`branding/source/cardy.svg: <${tag} id="${id}"> is not closed`);
}

const tile = element("tile");
const mark = element("mark");

const svg = (viewBox: string, body: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}">${body}</svg>\n`;

const icon = svg("0 0 512 512", tile + mark);
/** Full-bleed square for social profile pictures (networks crop to a circle). */
const profile = svg(
  "0 0 512 512",
  `<rect width="512" height="512" fill="${NIGHT}"/><g transform="translate(256 256) scale(.82) translate(-256 -256)">${mark}</g>`,
);

function png(markup: string, width: number): Uint8Array {
  return new Resvg(markup, { fitTo: { mode: "width", value: width } }).render().asPng();
}

const files: Record<string, string | Uint8Array> = {
  "icon.svg": icon,
  "icon-512.png": png(icon, 512),
  "icon-1024.png": png(icon, 1024),
  "profile-400.png": png(profile, 400),
  "profile-1080.png": png(profile, 1080),
};

for (const [name, data] of Object.entries(files)) {
  await Bun.write(new URL(name, root), data);
  console.log(`branding/${name}`);
}

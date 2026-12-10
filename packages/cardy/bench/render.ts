/**
 * Milliseconds per 1200×630 link card, native and wasm, over the golden cases.
 * Run: `bun bench/render.ts [rounds]` (default 20 rounds of 13 cards each).
 */
import { bundledArt, bundledFonts, createCardy as createNative } from '../src/native.ts'
import { createCardy as createWasm } from '../src/wasm.ts'
import { CASES } from '../test/cases.ts'

const rounds = Number(process.argv[2] ?? 20)

async function bench(name: string, cardy: { render: (i: (typeof CASES)[number][1]) => Promise<unknown> }) {
  for (const [, input] of CASES) await cardy.render(input) // warm caches
  const times: number[] = []
  for (let r = 0; r < rounds; r++) {
    for (const [, input] of CASES) {
      const t = performance.now()
      await cardy.render(input)
      times.push(performance.now() - t)
    }
  }
  times.sort((a, b) => a - b)
  const at = (q: number) => (times[Math.floor(q * (times.length - 1))] ?? 0).toFixed(1)
  const mean = (times.reduce((a, b) => a + b, 0) / times.length).toFixed(1)
  console.log(`${name.padEnd(7)} n=${times.length}  mean ${mean} ms  p50 ${at(0.5)}  p95 ${at(0.95)}  max ${at(1)}`)
}

await bench('native', await createNative())
await bench('wasm', await createWasm({ fonts: await bundledFonts(), art: await bundledArt() }))

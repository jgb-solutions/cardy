/**
 * Golden images: every template in en/fr/es/ht, drawn through validate and
 * render. Emoji cards compare with the PNGs Cardy's Rust service draws
 * (tests/golden at the repo root); page and ranking cards with test/golden/,
 * rewritten by `UPDATE_GOLDEN=1` after a design change (bump the theme version). Same tolerance as the Rust test: a pixel differs when a channel
 * moves by more than 24, and at most 0.2% of pixels may differ.
 * `UPDATE_DIFF=1` writes each TS render next to a failing case in test/out/.
 */
import { beforeAll, describe, expect, test } from 'bun:test'
import { type Cardy, createCardy } from '../src/native.ts'
import { CASES, diffRatio, goldenFile, isTsGolden, MAX_DIFF_RATIO } from './cases.ts'

describe('golden images', () => {
  let cardy: Cardy
  beforeAll(async () => {
    cardy = await createCardy()
  })
  for (const [name, input] of CASES) {
    test(name, async () => {
      const { png } = await cardy.render(input)
      if (process.env.UPDATE_GOLDEN && isTsGolden(name)) await Bun.write(goldenFile(name), png)
      const golden = await Bun.file(goldenFile(name)).bytes()
      const ratio = diffRatio(png, golden)
      if (ratio > MAX_DIFF_RATIO && process.env.UPDATE_DIFF) {
        await Bun.write(new URL(`out/${name}.png`, import.meta.url), png)
      }
      expect(ratio).toBeLessThanOrEqual(MAX_DIFF_RATIO)
    })
  }
})

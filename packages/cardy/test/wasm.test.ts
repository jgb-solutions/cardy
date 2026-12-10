/** The WebAssembly renderer draws the same pixels as the native one. */
import { beforeAll, describe, expect, test } from 'bun:test'
import { bundledArt, bundledFonts } from '../src/native.ts'
import { type Cardy, createCardy } from '../src/wasm.ts'
import { CASES, diffRatio, GOLDEN, MAX_DIFF_RATIO } from './cases.ts'


describe('golden images (wasm)', () => {
  let cardy: Cardy
  beforeAll(async () => {
    cardy = await createCardy({ fonts: await bundledFonts(), art: await bundledArt() })
  })
  for (const [name, input] of CASES) {
    test(name, async () => {
      const { png } = await cardy.render(input)
      const golden = await Bun.file(new URL(`${name}.png`, GOLDEN)).bytes()
      expect(diffRatio(png, golden)).toBeLessThanOrEqual(MAX_DIFF_RATIO)
    })
  }
})

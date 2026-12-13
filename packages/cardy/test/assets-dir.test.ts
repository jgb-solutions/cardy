/** `assetsDir`: the fonts and emoji read from a folder, as in a compiled Bun binary. */
import { afterAll, beforeAll, expect, test } from 'bun:test'
import { copyFile, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createCardy } from '../src/native.ts'
import { CASES, diffRatio, GOLDEN, MAX_DIFF_RATIO } from './cases.ts'

const pkg = (p: string) => new URL(`../${p}`, import.meta.url).pathname
let dir: string
beforeAll(async () => {
  dir = await mkdtemp(join(tmpdir(), 'cardy-assets-'))
  for (const p of ['fonts/NotoSans-wdth-wght.ttf', 'fonts/BagelFatOne-Regular.ttf', 'assets/noto-emoji-svg.tar.zst']) {
    await copyFile(pkg(p), join(dir, p.slice(p.indexOf('/') + 1)))
  }
})
afterAll(() => rm(dir, { recursive: true, force: true }))

test('cards draw the same from a flat assets folder', async () => {
  const cardy = await createCardy({ assetsDir: dir })
  const [name, input] = CASES[0]!
  const { png } = await cardy.render(input)
  const golden = await Bun.file(new URL(`${name}.png`, GOLDEN)).bytes()
  expect(diffRatio(png, golden)).toBeLessThanOrEqual(MAX_DIFF_RATIO)
})

test('a folder missing the files fails at creation', async () => {
  await expect(createCardy({ assetsDir: join(dir, 'nope') })).rejects.toThrow()
})

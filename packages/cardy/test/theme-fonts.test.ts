/** Theme fonts: an app's own heading and body fonts, defaults unchanged. */
import { beforeAll, expect, test } from 'bun:test'
import { bundledFonts, createCardy, demoTheme, type Theme } from '../src/native.ts'
import { CASES, diffRatio, GOLDEN, MAX_DIFF_RATIO } from './cases.ts'

let fonts: Awaited<ReturnType<typeof bundledFonts>>
beforeAll(async () => {
  fonts = await bundledFonts()
})

const [name, input] = CASES[0]!
const golden = () => Bun.file(new URL(`${name}.png`, GOLDEN)).bytes()

test('a theme without fonts draws the golden image', async () => {
  const cardy = await createCardy({ theme: { ...demoTheme, fonts: {} } })
  expect(diffRatio((await cardy.render(input)).png, await golden())).toBeLessThanOrEqual(MAX_DIFF_RATIO)
})

test('a heading font changes the title', async () => {
  // Noto Sans as the "brand" heading: clearly different from Bagel Fat One.
  const theme: Theme = { ...demoTheme, fonts: { heading: { family: 'Brand Heading', data: fonts.notoSans } } }
  const cardy = await createCardy({ theme })
  const { png } = await cardy.render(input)
  expect(diffRatio(png, await golden())).toBeGreaterThan(0.01)
})

test('a body font changes the subtitle and footer', async () => {
  const theme: Theme = { ...demoTheme, fonts: { body: { family: 'Brand Body', data: fonts.bagelFatOne } } }
  const cardy = await createCardy({ theme })
  const { png } = await cardy.render(input)
  expect(diffRatio(png, await golden())).toBeGreaterThan(0.01)
})

test('bad theme fonts are refused at creation', async () => {
  const bad = (heading: { family: string; data: Uint8Array }) =>
    createCardy({ theme: { ...demoTheme, fonts: { heading } } })
  await expect(bad({ family: '', data: fonts.notoSans })).rejects.toThrow(TypeError)
  await expect(bad({ family: 'x'.repeat(64), data: fonts.notoSans })).rejects.toThrow(TypeError)
  await expect(bad({ family: 'a;b{}', data: fonts.notoSans })).rejects.toThrow(TypeError)
  await expect(bad({ family: 'Ok', data: new Uint8Array() })).rejects.toThrow(TypeError)
})

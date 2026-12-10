/** Copies the fonts and emoji art the package ships from the repo's assets/ (one source of truth). */
import { cp, mkdir } from 'node:fs/promises'

const root = new URL('../../../assets/', import.meta.url)
const here = new URL('../', import.meta.url)
const files: [string, string][] = [
  ['fonts/NotoSans-wdth-wght.ttf', 'fonts/'],
  ['fonts/BagelFatOne-Regular.ttf', 'fonts/'],
  ['fonts/OFL-NotoSans.txt', 'fonts/'],
  ['fonts/OFL-BagelFatOne.txt', 'fonts/'],
  ['emoji/noto-emoji-svg.tar.zst', 'assets/'],
  ['emoji/LICENSE-Apache-2.0.txt', 'assets/'],
]
for (const [from, dir] of files) {
  await mkdir(new URL(dir, here), { recursive: true })
  await cp(new URL(from, root), new URL(dir + from.split('/').pop(), here))
}

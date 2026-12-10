/** Emits dist/ (JS and declarations, relative `.ts` imports turned into `.js`) and copies the fonts and emoji. */
import { $, Glob } from 'bun'

await $`bun scripts/assets.ts`
await $`rm -rf dist`
await $`bunx --bun tsc -p tsconfig.build.json`
for await (const path of new Glob('dist/**/*.d.ts').scan()) {
  const text = await Bun.file(path).text()
  await Bun.write(path, text.replace(/(from '\.{1,2}\/[^']+)\.ts'/g, "$1.js'"))
}

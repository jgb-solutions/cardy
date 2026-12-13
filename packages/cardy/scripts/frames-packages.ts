/**
 * Publish step (.github/workflows/publish-npm.yml): turns the native builds (.github/workflows/frames-native.yml)
 * into the per-platform packages and points this package's optionalDependencies at them, all at this package's
 * version. The optional dependencies are written only here, at publish time: in the repo they'd make every
 * install look for packages of a version that isn't published yet.
 *
 *   bun scripts/frames-packages.ts <artifacts dir> <out dir> <crates hash>
 *
 * <artifacts dir> holds one folder per platform, `frames-native-linux-<arch>-gnu/`, each with
 * stream-frames.node, ffmpeg, COPYING.LGPLv2.1 and FFMPEG.txt.
 */
import { chmod, copyFile, mkdir } from 'node:fs/promises'
import { join, resolve } from 'node:path'

const [artifacts, outDir, hash] = process.argv.slice(2)
if (!artifacts || !outDir || !hash || !/^[0-9a-f]{16}$/.test(hash)) {
  throw new Error('usage: bun scripts/frames-packages.ts <artifacts dir> <out dir> <16-character crates hash>')
}
const here = resolve(import.meta.dir, '..')
const pkgPath = join(here, 'package.json')
const pkg = (await Bun.file(pkgPath).json()) as Record<string, unknown> & { version: string }
const FILES = ['stream-frames.node', 'ffmpeg', 'COPYING.LGPLv2.1', 'FFMPEG.txt'] as const
const PLATFORMS = [
  { arch: 'x64', cpu: 'x64' },
  { arch: 'arm64', cpu: 'arm64' },
] as const

const optional: Record<string, string> = {}
for (const { arch, cpu } of PLATFORMS) {
  const name = `@jgb-solutions/cardy-frames-linux-${arch}-gnu`
  const from = join(artifacts, `frames-native-linux-${arch}-gnu`)
  const dir = join(outDir, `cardy-frames-linux-${arch}-gnu`)
  await mkdir(dir, { recursive: true })
  for (const f of FILES) {
    if (!(await Bun.file(join(from, f)).exists())) throw new Error(`${from}: missing ${f}`)
    await copyFile(join(from, f), join(dir, f))
  }
  await chmod(join(dir, 'ffmpeg'), 0o755)
  const ffmpeg = (await Bun.file(join(dir, 'FFMPEG.txt')).text()).trim()
  if (!ffmpeg.includes('LGPL-2.1') || /enable-(gpl|nonfree|version3)/.test(ffmpeg)) {
    throw new Error(`${name}: ffmpeg isn't an LGPL-only build`)
  }
  await Bun.write(
    join(dir, 'package.json'),
    `${JSON.stringify(
      {
        name,
        version: pkg.version,
        description: `The native half of @jgb-solutions/cardy/frames for Linux ${arch} (glibc): the stream-frames Node-API module and a minimal LGPL ffmpeg. Installed by @jgb-solutions/cardy; don't depend on it directly.`,
        license: 'MIT AND LGPL-2.1-or-later',
        repository: { type: 'git', url: 'git+https://github.com/jgb-solutions/cardy.git', directory: 'crates' },
        os: ['linux'],
        cpu: [cpu],
        libc: ['glibc'],
        files: [...FILES, 'README.md'],
        // Which build of crates/ this is (git's tree hash), for anyone checking what they run.
        cardyNativeHash: hash,
      },
      null,
      2,
    )}\n`,
  )
  await Bun.write(
    join(dir, 'README.md'),
    `# ${name}

The native half of [\`@jgb-solutions/cardy/frames\`](https://github.com/jgb-solutions/cardy/tree/main/packages/cardy#stream-frames)
for Linux ${arch} with glibc 2.36 or later. \`@jgb-solutions/cardy\` installs it as an optional dependency; don't
depend on it directly.

- \`stream-frames.node\`: the Node-API module built from [crates/](https://github.com/jgb-solutions/cardy/tree/main/crates)
  (MIT), build ${hash}.
- \`ffmpeg\`: a minimal static ffmpeg (pipe input, MPEG-TS and MP4 demuxers, H.264, HEVC and MPEG-2 decoders, PPM out;
  no network protocols), licensed under the LGPL 2.1 or later (\`COPYING.LGPLv2.1\`). Its version, source tarball,
  checksum and exact configure line are in \`FFMPEG.txt\`:

\`\`\`
${ffmpeg}
\`\`\`

The build script is [crates/stream-frames/build-ffmpeg.sh](https://github.com/jgb-solutions/cardy/blob/main/crates/stream-frames/build-ffmpeg.sh)
and the build itself [crates/Dockerfile](https://github.com/jgb-solutions/cardy/blob/main/crates/Dockerfile).
`,
  )
  optional[name] = pkg.version
}

pkg.optionalDependencies = optional
await Bun.write(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`)
console.log(`platform packages in ${outDir}; optionalDependencies set to ${pkg.version}`)

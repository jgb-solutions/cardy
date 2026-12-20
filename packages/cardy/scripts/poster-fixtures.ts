/**
 * Draws the poster template's test pictures into test/fixtures/: an invented 2:3 movie poster (JPEG) and an
 * invented portrait (WebP), so the golden images need no one's artwork. Run: bun scripts/poster-fixtures.ts
 */
import { resolve } from 'node:path'
import { Renderer } from '@takumi-rs/core'

const r = new Renderer()
await r.registerFont({ data: await Bun.file(resolve(import.meta.dir, '../fonts/NotoSans-wdth-wght.ttf')).bytes(), generic: 'sans-serif' })
const out = resolve(import.meta.dir, '../test/fixtures')

const poster = {
  type: 'container',
  style: { display: 'flex', flexDirection: 'column', justifyContent: 'flex-end', alignItems: 'center', position: 'relative', width: 668, height: 1002, padding: 48, backgroundImage: 'linear-gradient(180deg, #1d2b64 0%, #b8467a 58%, #f8b55f 100%)', fontFamily: 'Noto Sans' },
  children: [
    { type: 'container', style: { position: 'absolute', left: 184, top: 300, width: 300, height: 300, borderRadius: 150, backgroundImage: 'linear-gradient(180deg, #ffe7a3, #ff8a5c)' }, children: [] },
    { type: 'container', style: { position: 'absolute', left: 0, top: 620, width: 668, height: 382, backgroundImage: 'linear-gradient(180deg, rgba(20,16,40,0), #141028 60%)' }, children: [] },
    { type: 'text', text: 'THE LONG DUSK', style: { position: 'relative', fontSize: 64, fontWeight: 800, letterSpacing: 4, color: '#fff3e0', textAlign: 'center', lineHeight: 1 } },
    { type: 'text', text: 'COMING SOON', style: { position: 'relative', fontSize: 28, fontWeight: 600, letterSpacing: 10, color: '#f8b55f', marginTop: 24 } },
  ],
}
await Bun.write(`${out}/poster.jpg`, await r.render(poster as never, { width: 668, height: 1002, format: 'jpeg', quality: 82 }))

const photo = {
  type: 'container',
  style: { display: 'flex', position: 'relative', width: 500, height: 750, backgroundImage: 'linear-gradient(160deg, #3a4a5c, #1b232c)' },
  children: [
    { type: 'container', style: { position: 'absolute', left: 150, top: 170, width: 200, height: 240, borderRadius: 110, backgroundColor: '#c99a7b' }, children: [] },
    { type: 'container', style: { position: 'absolute', left: 60, top: 450, width: 380, height: 400, borderRadius: 190, backgroundColor: '#2f6f73' }, children: [] },
  ],
}
await Bun.write(`${out}/photo.webp`, await r.render(photo as never, { width: 500, height: 750, format: 'webp', quality: 85 }))

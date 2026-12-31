// Cache only build artifacts. Private data always travels through the sync layer.
import { readFile, writeFile, readdir } from 'node:fs/promises'
import { createHash } from 'node:crypto'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('./web/dist/', import.meta.url))
const index = (await readFile(root + 'index.html', 'utf8'))
  .replace('</head>', '<link rel="manifest" href="/manifest.webmanifest"><link rel="icon" href="/icon-192.png"><link rel="apple-touch-icon" href="/icon-192.png"></head>')
  .replace('</body>', '<script defer src="/install.js"></script></body>')
await writeFile(root + 'index.html', index)
await writeFile(root + 'install.js', `if ('serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js', {updateViaCache:'none'})
    .catch(() => console.warn('WNote 离线应用资源注册失败'))
}`)
const files = new Set(['/', '/install.js', '/icon-192.png', '/icon-512.png', '/manifest.webmanifest'])
for (const m of index.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)) files.add(m[1])
const runtime = await readFile(new URL('./shell-worker.js', import.meta.url), 'utf8')
const digest = createHash('sha256').update(index).update(runtime)
for (const name of [...files].slice(1)) digest.update(await readFile(root + name))
const cache = 'wnote-shell-' + digest.digest('hex').slice(0,16)
const chunks = (await readdir(root + 'assets')).map(f=>'/assets/'+f)
await writeFile(root + 'sw.js', 'const cacheName = '+JSON.stringify(cache)+
  ', shell = '+JSON.stringify([...files])+', chunks = new Set('+JSON.stringify(chunks)+');\n'+runtime)

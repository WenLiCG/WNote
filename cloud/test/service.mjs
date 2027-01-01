// Disposable workerd with no connections to any Cloudflare account.
import { randomBytes } from 'node:crypto'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { readFile } from 'node:fs/promises'
const dep = createRequire(createRequire(import.meta.url).resolve('wrangler'))
if (process.platform === 'win32' && process.env.TEMP?.includes('#')) {
  process.env.TMP = process.env.TEMP = fileURLToPath(new URL('.', import.meta.url))
}
const { build } = dep('esbuild')
const { Miniflare, convertV4MiniflareOptions } = dep('miniflare')

export async function service(web = false) {
  const key = randomBytes(32).toString('hex')
  const config = JSON.parse(await readFile('wrangler.jsonc','utf8'))
  const bundle = await build({ entryPoints:[config.main], format:'esm', bundle:true, external:['cloudflare:*','node:*'], write:false })
  const worker = {
    modules:true, script:bundle.outputFiles[0].text, compatibilityDate:config.compatibility_date, compatibilityFlags:config.compatibility_flags,
    bindings:{ OWNER_KEY:key }, r2Buckets:['BUCKET'], durableObjects:{ LIBRARY:{ className:'Library',useSQLite:true } }
  }
  if (web) worker.assets = { directory:config.assets.directory, binding:'ASSETS',
    routerConfig:{ has_user_worker:true, invoke_user_worker_ahead_of_assets:true } }
  const mf = new Miniflare(convertV4MiniflareOptions({ cf:false, host:'127.0.0.1', port:0, workers:[worker] }))
  try {
    const { origin } = await mf.ready
    if (!origin.startsWith('http://127.0.0.1:')) throw new Error('Test service must bind to loopback')
    return { key, origin, close:()=>mf.dispose() }
  } catch (error) {
    await mf.dispose()
    throw error
  }
}

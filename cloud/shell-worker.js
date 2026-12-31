// The build injects cacheName, shell and chunks. Keep the prior worker in
// control until existing editor windows close, including during a schema update.
self.addEventListener('install', event => {
  event.waitUntil(caches.open(cacheName).then(cache =>
    cache.addAll(shell.map(path => new Request(path, { cache: 'reload' })))))
})
self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) {
      if (name.startsWith('wnote-shell-') && name !== cacheName) await caches.delete(name)
    }
    await self.clients.claim()
  })())
})
self.addEventListener('fetch', event => {
  const req = event.request
  const url = new URL(req.url)
  if (req.method !== 'GET' || url.origin !== self.location.origin || url.search) return
  if (!shell.includes(url.pathname) && !chunks.has(url.pathname)) return
  event.respondWith((async () => {
    const cache = await caches.open(cacheName)
    const hit = await cache.match(url.pathname)
    if (hit) return hit
    const response = await fetch(req)
    if (response.ok && !response.redirected) await cache.put(url.pathname, response.clone())
    return response
  })())
})

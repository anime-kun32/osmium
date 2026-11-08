// A service worker giving the page the cross-origin isolation shared memory needs (the game's threads share one memory), for servers
// that don't send the headers themselves: every response of the page's scope gets them. osmium.js registers it when the page isn't
// isolated, then reloads once. A server sending the headers (web/serve.py) doesn't need it.
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));
self.addEventListener('fetch', e => {
  const r = e.request;
  if (r.cache === 'only-if-cached' && r.mode !== 'same-origin') return;
  e.respondWith(fetch(r).then(res => {
    // opaque responses can't be changed (and aren't the page's own)
    if (res.status === 0) return res;
    const h = new Headers(res.headers);
    h.set('Cross-Origin-Opener-Policy', 'same-origin');
    h.set('Cross-Origin-Embedder-Policy', 'require-corp');
    h.set('Cross-Origin-Resource-Policy', 'cross-origin');
    return new Response(res.body, { status: res.status, statusText: res.statusText, headers: h });
  }));
});

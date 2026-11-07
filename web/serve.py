#!/usr/bin/env python3
"""Serves target/web (or the folder given) on http://localhost:8000 with the headers that make the page cross-origin isolated
(osmium needs shared memory between its threads), and fetches osu!'s servers for the page at /proxy?url=... (they don't allow
cross-origin requests, so the game's http goes through here; only ppy.sh hosts)."""
import http.server, os, shutil, sys, urllib.error, urllib.parse, urllib.request

class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith('/proxy?'): return self.proxy()
        super().do_GET()

    def proxy(self):
        url = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query).get('url', [''])[0]
        host = urllib.parse.urlsplit(url).hostname or ''
        if urllib.parse.urlsplit(url).scheme not in ('http', 'https') or not (host == 'ppy.sh' or host.endswith('.ppy.sh')):
            return self.send_error(403, 'only ppy.sh')
        try: r = urllib.request.urlopen(urllib.request.Request(url, headers={'User-Agent': 'osmium'}), timeout=30)
        except urllib.error.HTTPError as e: r = e
        except OSError as e: return self.send_error(502, str(e))
        with r:
            self.send_response(r.status)
            for k in ('Content-Type', 'Content-Length', 'Content-Disposition'):
                if r.headers.get(k): self.send_header(k, r.headers[k])
            self.end_headers()
            try: shutil.copyfileobj(r, self.wfile, 64 << 10)
            except OSError: pass  # the game cancelled (closed the response)

    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.wasm': 'application/wasm', '.js': 'text/javascript'}
    def end_headers(self):
        self.send_header('Cross-Origin-Opener-Policy', 'same-origin')
        self.send_header('Cross-Origin-Embedder-Policy', 'require-corp')
        self.send_header('Cache-Control', 'no-cache')
        super().end_headers()

root = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'target', 'web')
os.chdir(root)
port = int(os.environ.get('PORT', 8000))
print(f'osmium: http://localhost:{port}/')
http.server.ThreadingHTTPServer(('localhost', port), Handler).serve_forever()

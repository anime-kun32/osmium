#!/usr/bin/env python3
"""Serves target/web (or the folder given) on http://localhost:8000 with the headers that make the page cross-origin isolated
(osmium needs shared memory between its threads)."""
import http.server, os, sys

class Handler(http.server.SimpleHTTPRequestHandler):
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

#!/usr/bin/env python3
"""Local fake author service for examples/dynamic-text-catalog.

GET /engines -> catalog; POST /reply -> one answer.
No credentials required. For isolated local testing only.
"""
from __future__ import annotations

import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


ENGINES = {
    "revision": "demo-rev-1",
    "expiresAt": "2100-01-01T00:00:00Z",
    "engines": [
        {"id": "author-alpha", "label": "Author Alpha", "rev": "a1"},
        {"id": "author-beta", "label": "Author Beta", "rev": "b1"},
    ],
}


class Handler(BaseHTTPRequestHandler):
    def _json(self, code: int, body):
        data = json.dumps(body).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.startswith("/engines"):
            self._json(200, ENGINES)
            return
        self._json(404, {"error": "not_found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length else b"{}"
        try:
            body = json.loads(raw.decode("utf-8"))
        except Exception:
            self._json(400, {"error": "bad_json"})
            return
        if self.path.startswith("/reply"):
            engine = body.get("engine", "?")
            turns = body.get("turns") or []
            last = ""
            if turns:
                last = str(turns[-1].get("content") if isinstance(turns[-1], dict) else turns[-1])
            self._json(200, {"text": f"[{engine}] echo: {last}"})
            return
        self._json(404, {"error": "not_found"})

    def log_message(self, fmt, *args):
        return


def main():
    host = "localhost"
    server = ThreadingHTTPServer((host, 0), Handler)
    port = server.server_port
    print(f"mock_service listening on http://{host}:{port} (GET /engines, POST /reply)")
    server.serve_forever()


if __name__ == "__main__":
    main()

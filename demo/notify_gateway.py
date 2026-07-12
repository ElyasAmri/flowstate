#!/usr/bin/env python3
"""Demo notification gateway.

Stands in for an SMS/email provider: the runtime POSTs structured JSON here
(FLOWSTATE_NOTIFY_WEBHOOK) and this prints it to the terminal — the "and the
citizen's phone buzzes" moment, visible live on stage.
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("content-length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")
        print("\n\033[1;35m━━━ 📱 إشعار للمواطن / citizen notification ━━━\033[0m")
        print(f"  إلى / to: {body.get('contact')}")
        line = f"  الطلب / case {body.get('reference')}: {body.get('caseStatus')}"
        if body.get("outcome"):
            line += f" — {body.get('outcome')}"
        print(line)
        print(f"  {body.get('message')}")
        print("\033[1;35m━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━\033[0m")
        sys.stdout.flush()
        self.send_response(204)
        self.end_headers()

    def log_message(self, *args):  # keep the terminal clean for the demo
        pass


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8091
    print(f"notification gateway listening on 127.0.0.1:{port}")
    HTTPServer(("127.0.0.1", port), Handler).serve_forever()

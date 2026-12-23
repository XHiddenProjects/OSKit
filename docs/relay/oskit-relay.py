#!/usr/bin/env python3
"""OSKit privacy relay: fetches web pages for the OSKit Browser so the sites see the relay's IP address, not yours.

Run it on a computer or server you trust (python3 oskit-relay.py --port 8088 --token SECRET), then in the
OSKit Browser open Menu > Settings and privacy, type the relay address (for example https://relay.example.org
or http://192.168.1.20:8088), the token, and turn "Hide my IP" on.

What it does:
  * fetches the page itself (HTTP or HTTPS, including sites the firmware cannot reach securely)
  * sends no cookies, no referrer, and a generic User-Agent; follows redirects; limits size and time
  * refuses addresses on private networks (so the relay cannot be used to reach your own network)
  * keeps no logs of pages (only start-up messages)
What it cannot do: hide the page from the relay itself. The relay operator can see every page you open. Use a
relay you run or trust, and put it behind HTTPS (a reverse proxy such as Caddy or nginx) so the link between your
computer and the relay is encrypted too.
"""
import argparse, ipaddress, socket, ssl, sys, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_BYTES = 2_000_000
UA = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0"


def private(host: str) -> bool:
    try:
        for info in socket.getaddrinfo(host, None):
            ip = ipaddress.ip_address(info[4][0])
            if ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_reserved or ip.is_multicast:
                return True
    except OSError:
        return True
    return False


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


def make_handler(args):
    class H(BaseHTTPRequestHandler):
        server_version = "OSKitRelay"

        def log_message(self, *a):  # no request logging
            pass

        def deny(self, code, msg):
            self.send_response(code)
            self.send_header("Content-Type", "text/plain")
            self.end_headers()
            self.wfile.write(msg.encode())

        def do_GET(self):
            u = urllib.parse.urlparse(self.path)
            if u.path != "/fetch":
                return self.deny(404, "OSKit relay")
            q = urllib.parse.parse_qs(u.query)
            if args.token and q.get("t", [""])[0] != args.token:
                return self.deny(403, "wrong token")
            url = q.get("url", [""])[0]
            opener = urllib.request.build_opener(NoRedirect())
            for _ in range(6):
                p = urllib.parse.urlparse(url)
                if p.scheme not in ("http", "https") or not p.hostname:
                    return self.deny(400, "bad address")
                if not args.allow_private and private(p.hostname):
                    return self.deny(403, "private addresses are blocked")
                req = urllib.request.Request(url, headers={"User-Agent": UA, "Accept": "text/html,*/*;q=0.8", "Accept-Language": "en", "DNT": "1"})
                try:
                    r = opener.open(req, timeout=15)
                except urllib.error.HTTPError as e:
                    if e.code in (301, 302, 303, 307, 308) and e.headers.get("Location"):
                        url = urllib.parse.urljoin(url, e.headers["Location"])
                        continue
                    r = e
                except Exception as e:  # noqa
                    return self.deny(502, f"could not fetch: {e}")
                body = r.read(MAX_BYTES)
                self.send_response(getattr(r, "status", None) or r.code)
                self.send_header("Content-Type", r.headers.get("Content-Type", "application/octet-stream"))
                self.send_header("X-Final-URL", url)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(body)
                return
            self.deny(508, "too many redirects")

    return H


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--host", default="0.0.0.0")
    ap.add_argument("--port", type=int, default=8088)
    ap.add_argument("--token", default="", help="shared secret the browser must send")
    ap.add_argument("--allow-private", action="store_true", help="allow private-network targets (not recommended)")
    a = ap.parse_args()
    if not a.token:
        print("warning: no --token set; anyone who can reach this port can use the relay", file=sys.stderr)
    print(f"OSKit relay listening on {a.host}:{a.port}")
    ThreadingHTTPServer((a.host, a.port), make_handler(a)).serve_forever()

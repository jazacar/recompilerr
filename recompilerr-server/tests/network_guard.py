#!/usr/bin/env python3
"""Runs a command, and fails if it made a web request to the internet.

    python3 tests/network_guard.py cargo test

HTTP clients are sent to a proxy that refuses every request and remembers who asked for which host.
Local addresses do not use it. It shows the name of the test with `cargo nextest`, and only its file
with `cargo test`. Cargo is behind the proxy too, so download the crates before.
"""

import collections
import glob
import os
import socketserver
import subprocess
import sys
import threading

requests = collections.Counter()


def client_name(port):
    """The command with this local port. Only Linux knows it."""
    try:
        with open("/proc/net/tcp") as table:
            rows = [line.split() for line in table]
        inode = next(row[9] for row in rows if row[1] == f"0100007F:{port:04X}")
        for link in glob.glob("/proc/[0-9]*/fd/*"):
            try:
                if os.readlink(link) != f"socket:[{inode}]":
                    continue
                process = link.split("/fd/")[0]
                with open(f"{process}/cmdline", "rb") as file:
                    program, *args = file.read().decode(errors="replace").rstrip("\0").split("\0")
                return " ".join([os.path.basename(program), *args])
            except OSError:
                continue
    except (OSError, StopIteration):
        pass
    return "unknown"


class Refuse(socketserver.StreamRequestHandler):
    timeout = 10

    def handle(self):
        parts = self.rfile.readline(4096).decode(errors="replace").split()
        if len(parts) > 1:
            requests[client_name(self.client_address[1]), parts[1]] += 1
            self.wfile.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")


class Proxy(socketserver.ThreadingTCPServer):
    daemon_threads = True


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    with Proxy(("127.0.0.1", 0), Refuse) as proxy:
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{proxy.server_address[1]}"
        env = dict(os.environ)
        for name in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"):
            env[name] = env[name.lower()] = url
        env["NO_PROXY"] = env["no_proxy"] = "localhost,127.0.0.0/8,127.0.0.1,::1"
        code = subprocess.run(sys.argv[1:], env=env).returncode
        proxy.shutdown()
    if requests:
        print("\nThe tests made real requests. Use a fake or a local server:", file=sys.stderr)
        for (client, host), count in requests.most_common():
            print(f"  {client}: {count} x {host}", file=sys.stderr)
        code = code or 1
    sys.exit(code)


if __name__ == "__main__":
    main()

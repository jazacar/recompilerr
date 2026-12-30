"""Serves the probe projects over HTTP, with the backend of git."""
import http.server
import os
import shutil
import subprocess

ROOT = "/tmp/git"
for name in ("hostile", "hanging", "normal", "deadlocked", "recovers"):
    repo = f"{ROOT}/{name}"
    shutil.copytree(f"/probe/{name}", repo)
    # The real addresses of the server, for the hostile project to attack them
    with open(f"{repo}/addresses", "w") as file:
        file.write(os.environ["PROBE_ADDRESSES"])
    git = ["git", "-C", repo, "-c", "user.name=probe", "-c", "user.email=probe@example.invalid"]
    for args in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "probe"]):
        subprocess.run(git + args, check=True)


class Handler(http.server.BaseHTTPRequestHandler):
    def answer(self):
        path, _, query = self.path.partition("?")
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        env = {"PATH": os.environ["PATH"], "GIT_PROJECT_ROOT": ROOT, "GIT_HTTP_EXPORT_ALL": "1",
               "PATH_INFO": path, "QUERY_STRING": query, "REQUEST_METHOD": self.command,
               "CONTENT_TYPE": self.headers.get("Content-Type", ""),
               "HTTP_CONTENT_ENCODING": self.headers.get("Content-Encoding", ""),
               "GIT_PROTOCOL": self.headers.get("Git-Protocol", "")}
        out = subprocess.run(["git", "http-backend"], input=body, env=env, capture_output=True).stdout
        head, _, content = out.partition(b"\r\n\r\n")
        headers = dict(line.split(": ", 1) for line in head.decode().split("\r\n") if ": " in line)
        self.send_response(int(headers.pop("Status", "200").split()[0]))
        for name, value in headers.items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(content)

    do_GET = do_POST = answer


http.server.ThreadingHTTPServer(("0.0.0.0", 80), Handler).serve_forever()

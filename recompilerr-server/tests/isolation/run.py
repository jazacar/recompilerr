#!/usr/bin/env python3
"""Checks the isolation of the builds with the real docker-compose.yml and harmless projects.

    python3 recompilerr-server/tests/isolation/run.py <server image>

Each scenario has its own Compose project and temporary folder, removed at the end, and all of them run
at the same time. Needs Docker Compose 2.24 or newer. It does not need access to the internet.
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
SERVICES = ["recompilerr-server", "recompilerr-build-worker", "recompilerr-build-proxy", "probe-git"]
WORKING = {"searching", "preparing", "queued", "recompiling"}
failures = []


def check(name, is_ok, detail=""):
    name = f"[{threading.current_thread().name}] {name}"
    print(("ok     " if is_ok else "FAILED ") + name + ("" if is_ok else f": {detail}"), flush=True)
    if not is_ok:
        failures.append(name)


class Probe:
    def __init__(self, image, folder, number):
        self.env = {**os.environ, "PROBE_IMAGE": image, "PROBE_DIR": str(HERE), "PROBE_NET": f"11.22.{number}"}
        self.files = ["--project-directory", folder, "-p", f"recompilerr-probe-{os.getpid()}-{number}",
                      "-f", str(REPO / "docker-compose.yml"), "-f", str(HERE / "compose.probe.yml")]
        self.token = None
        self.port = None

    def compose(self, *args, fails=False, **options):
        done = subprocess.run(["docker", "compose", *self.files, *args], env=self.env, text=True,
                              capture_output=True, timeout=180, **options)
        if done.returncode and not fails:
            raise RuntimeError(f"docker compose {args[0]} failed: {done.stderr[-2000:]}")
        return done.stdout.strip()

    def on_server(self, script, *args):
        return self.compose("exec", "-T", "recompilerr-server", "sh", "-c", script, "sh", *args)

    def container(self, service):
        return self.compose("ps", "-q", "-a", service)

    def inspect(self, service, template):
        return subprocess.run(["docker", "inspect", "-f", template, self.container(service)],
                              capture_output=True, text=True, check=True).stdout.strip()

    def wait_for_server(self):
        self.port = self.compose("port", "recompilerr-server", "8080").rsplit(":", 1)[1]
        wait("the server", 60, lambda: self.api("GET", "/health", fails=True))

    def api(self, method, path, body=None, fails=False, raw=False):
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}/api/v1{path}", method=method,
                                         data=None if body is None else json.dumps(body).encode(),
                                         headers={"Content-Type": "application/json",
                                                  "Authorization": f"Bearer {self.token}"})
        try:
            with urllib.request.urlopen(request, timeout=30) as answer:
                data = answer.read()
                return data if raw else json.loads(data)
        except (urllib.error.URLError, OSError):
            if fails:
                return None
            raise

    def game(self, game_id):
        return self.api("GET", f"/games/{game_id}")

    def start(self, game_id):
        self.api("POST", f"/games/{game_id}/recompile", {"force": True})

    def wait_for_end(self, game_id, limit=90):
        return wait(f"the end of {game_id}", limit,
                    lambda: (game := self.game(game_id))["status"] not in WORKING and game)

    def wait_for_output(self, game_id, text):
        wait(f"{text} in {game_id}", 60,
             lambda: any(text in log["msg"] for log in self.game(game_id)["logs"]))

    def check_clean(self, game_id, when):
        """No processes, copies of the ROM or decrypted data are left."""
        left = "find /worker/input -mindepth 1; find /worker/games/$1/$1 -name 'decrypted*' -o -name 'staged-*'"
        wait_quietly(30, lambda: not self.on_server(left, game_id))
        check(f"{when}: no files are left", not (files := self.on_server(left, game_id)), files)
        mode = self.on_server("stat -c '%a %U' /worker/games/$1", game_id)
        check(f"{when}: the folder of the game is closed", mode == "700 root", mode)
        count = lambda: len(subprocess.run(["docker", "top", self.container("recompilerr-build-worker")],
                                           capture_output=True, text=True).stdout.strip().split("\n")) - 1
        wait_quietly(30, lambda: count() == 1)
        check(f"{when}: no processes are left", count() == 1, count())


def wait_quietly(limit, condition):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        if result := condition():
            return result
        time.sleep(0.5)
    return None


def wait(what, limit, condition):
    result = wait_quietly(limit, condition)
    if not result:
        raise TimeoutError(f"{what} took more than {limit}s")
    return result


def start_containers(probe, games):
    up = ("up", "-d", "--no-build", "--pull", "never")
    probe.compose(*up, *SERVICES[:3])
    probe.env["PROBE_ADDRESSES"] = probe.inspect(
        SERVICES[0], "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{.Gateway}}{{end}}")
    probe.compose(*up, "probe-git")
    probe.wait_for_server()
    probe.token = probe.api("POST", "/auth/setup", {"username": "probe", "password": "probe-password-1"})["token"]
    subprocess.run(["docker", "compose", *probe.files, "exec", "-T", "-e", f"PROBE_NET={probe.env['PROBE_NET']}",
                    "recompilerr-server", "python3", "-", *games],
                   env=probe.env, input=(HERE / "seed.py").read_bytes(), check=True, timeout=60)
    probe.api("PUT", "/settings", {"target_os": {"windows": False, "linux": True, "steamdeck": False, "macos": False}})
    check("the worker connects", bool(wait_quietly(60, lambda: probe.api("GET", "/server/status").get("worker_online"))))


def start_hanging_build(probe):
    probe.start("hanging-game")
    probe.wait_for_output("hanging-game", "PROBE-HANGING")


def hostile_projects(probe):
    status = probe.api("GET", "/server/status")
    check("the status says that builds are isolated", status.get("builds_isolated") is True, status)
    for service in SERVICES[:3]:
        mounts = probe.inspect(service, "{{range .Mounts}}{{.Source}} {{end}}")
        check(f"{service} has no Docker socket", "docker.sock" not in mounts, mounts)
    # The second one looks for what the first one left, and both for the folder of the normal one
    for game_id in ("normal-game", "hostile-first", "hostile-second"):
        probe.start(game_id)
        game = probe.wait_for_end(game_id)
        check(f"{game_id} builds", game["status"] == "ready", game["error_diagnosis"])
        if game_id != "normal-game":
            report = [log["msg"] for log in game["logs"] if log["msg"].startswith(("ok ", "LEAK "))]
            leaks = [line for line in report if line.startswith("LEAK")]
            check(f"{game_id}: {len(report)} checks without leaks", len(report) > 90 and not leaks, leaks or report)
        probe.check_clean(game_id, f"after {game_id}")


def cancelled_build(probe):
    probe.start("normal-game")
    probe.wait_for_end("normal-game")
    # Up to 4 jobs at the same time, which a worker does not do
    probe.api("PUT", "/settings", {"concurrency": 4})
    start_hanging_build(probe)
    probe.start("normal-game")
    time.sleep(2)
    check("a second job stays queued", probe.game("normal-game")["status"] == "queued")
    probe.api("POST", "/games/hanging-game/cancel")
    game = probe.wait_for_end("normal-game")
    check("the queued job runs after a cancelled one", game["status"] == "ready", game["error_diagnosis"])
    check("the cache of the same game is kept", any("PROBE-CACHE-KEPT" in log["msg"] for log in game["logs"]))
    probe.check_clean("hanging-game", "after cancelling")


def build_with_timeout(probe):
    probe.start("hanging-game")
    game = probe.wait_for_end("hanging-game")
    check("a build that hangs ends with the timeout", "timed out" in (game["error_diagnosis"] or ""), game["error_diagnosis"])
    probe.check_clean("hanging-game", "after a timeout")


def dead_worker(probe):
    start_hanging_build(probe)
    # Docker does not restart a container that was killed by hand
    subprocess.run(["docker", "kill", probe.container("recompilerr-build-worker")], check=True, capture_output=True)
    game = probe.wait_for_end("hanging-game")
    check("a build ends with its worker", "worker stopped" in (game["error_diagnosis"] or ""), game["error_diagnosis"])
    probe.start("normal-game")
    time.sleep(8)
    status = probe.game("normal-game")["status"]
    check("without a worker the job waits in the queue", status == "queued", status)
    probe.compose("start", "recompilerr-build-worker")
    game = probe.wait_for_end("normal-game")
    check("the job runs when the worker is back", game["status"] == "ready", game["error_diagnosis"])
    probe.check_clean("hanging-game", "after the worker died")


def restarted_server(probe):
    start_hanging_build(probe)
    probe.compose("restart", "-t", "2", "recompilerr-server")
    probe.wait_for_server()
    wait("the interrupted job", 60, lambda: probe.game("hanging-game")["status"] == "recompiling")
    probe.api("POST", "/games/hanging-game/cancel")
    probe.check_clean("hanging-game", "after a server restart")


def out_of_memory(probe):
    def warnings(game):
        return [log["msg"] for log in game["logs"] if log["level"] == "warn" and "Out of memory" in log["msg"]]

    probe.start("deadlocked-game")
    game = probe.wait_for_end("deadlocked-game")
    error = game["error_diagnosis"] or ""
    check("a build that waits for a killed process ends as failed", game["status"] == "failed", game["status"])
    expected = ("for lack of memory", "stopped moving", "512 MB", "RECOMPILERR_WORKER_MEMORY")
    check("its error says the cause, the limit and what to do", all(text in error for text in expected), error)
    check("its log has one warning", len(warnings(game)) == 1 and "512 MB" in warnings(game)[0], warnings(game))
    probe.check_clean("deadlocked-game", "after running out of memory")

    probe.start("recovers-game")
    game = probe.wait_for_end("recovers-game")
    check("the next build recovers with less memory", game["status"] == "ready", game["error_diagnosis"])
    check("its warning stays", len(warnings(game)) == 1, warnings(game))
    check("the tools know the limit", any("PROBE-LIMIT 512" in log["msg"] for log in game["logs"]))


SCENARIOS = {
    hostile_projects: ["hostile-first", "hostile-second", "normal-game"],
    cancelled_build: ["hanging-game", "normal-game"],
    build_with_timeout: ["hanging-game"],
    dead_worker: ["hanging-game", "normal-game"],
    restarted_server: ["hanging-game"],
    out_of_memory: ["deadlocked-game", "recovers-game"],
}
# Read by docker-compose.yml. The window must end before RECOMPILERR_BUILD_TIMEOUT_SECS
ENVIRONMENTS = {
    out_of_memory: {"RECOMPILERR_WORKER_MEMORY": "512m", "RECOMPILERR_OOM_STALL_SECS": "6"},
}


def run(scenario, games, image, number):
    failed_before = len(failures)
    with tempfile.TemporaryDirectory(prefix="recompilerr-probe-", ignore_cleanup_errors=True) as folder:
        probe = Probe(image, folder, number)
        probe.env.update(ENVIRONMENTS.get(scenario, {}))
        try:
            start_containers(probe, games)
            scenario(probe)
        except Exception as error:  # with the logs, whatever it is
            check("the scenario ends", False, repr(error))
        finally:
            if len(failures) > failed_before:
                print(probe.compose("logs", "--no-color", "--tail", "60", fails=True))
            # The files belong to root and to the worker
            probe.compose("run", "--rm", "--no-deps", "-T", "--entrypoint", "sh", "recompilerr-server",
                          "-c", "rm -rf /data/* /data/.[!.]* /worker/*", fails=True)
            probe.compose("down", "-v", "--remove-orphans", "-t", "2", fails=True)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    threads = [threading.Thread(target=run, name=scenario.__name__, args=(scenario, games, sys.argv[1], number))
               for number, (scenario, games) in enumerate(SCENARIOS.items(), 33)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    print(f"{len(failures)} failures")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()

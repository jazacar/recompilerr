#!/usr/bin/env python3
"""Starts a finished Linux or Steam Deck package for a short time in a virtual display.

    recompilerr-try-start [--seconds 60] <launcher> [arguments of the game]

The display has no graphics card: Vulkan (lavapipe) and OpenGL (llvmpipe) run on the CPU, and there is
no sound. The build agent uses it to find the faults that only appear when the game runs. It says what
happened and does not judge it. In $RECOMPILERR_TMP_DIR/try-start/ it leaves:

    log.txt      what the game printed
    screen.png   the screen with the most colors that was seen

At the end no process of the game is left, and the files that it created in its folder are deleted.
The exit code is 0 if the game could be tried, whatever happened to it, and 2 if not.
"""
import argparse
import ctypes
import glob
import os
import pathlib
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib

MAX_SECONDS = 300
SCREEN = (1280, 800)
SCREENSHOT_INTERVAL = 3
# Of the log: its start and its end
LOG_PART_BYTES = 2 * 1024 * 1024
SHOWN_LINES = 40
PR_SET_PDEATHSIG = 1
PR_SET_CHILD_SUBREAPER = 36

libc = ctypes.CDLL(None)


def say(text):
    print(f"[try-start] {text}", flush=True)


class GameLog(threading.Thread):
    """Keeps the start and the end of what the game prints, because some print without limit."""

    def __init__(self, pipe):
        super().__init__(daemon=True)
        self.pipe, self.start_bytes, self.end_bytes, self.dropped = pipe, b"", b"", 0

    def run(self):
        while data := self.pipe.read1(65536):
            free = LOG_PART_BYTES - len(self.start_bytes)
            self.start_bytes += data[:free]
            self.end_bytes += data[free:]
            if (extra := len(self.end_bytes) - LOG_PART_BYTES) > 0:
                self.end_bytes = self.end_bytes[extra:]
                self.dropped += extra

    def content(self):
        gap = f"\n[... {self.dropped} bytes left out ...]\n".encode() if self.dropped else b""
        return self.start_bytes + gap + self.end_bytes


class Screen:
    """The virtual display. Its content is a file in the XWD format."""

    def __init__(self, folder):
        self.file = folder / "Xvfb_screen0"
        read_end, write_end = os.pipe()
        self.server = subprocess.Popen(
            ["Xvfb", "-displayfd", str(write_end), "-screen", "0", f"{SCREEN[0]}x{SCREEN[1]}x24",
             "-fbdir", str(folder), "-nolisten", "tcp", "-noreset"],
            pass_fds=[write_end], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=open(folder / "xvfb.log", "w"), preexec_fn=die_with_parent)
        os.close(write_end)
        with os.fdopen(read_end) as answer:
            number = answer.readline().strip()
        if not number:
            raise RuntimeError("the virtual display did not start: " + (folder / "xvfb.log").read_text()[-500:])
        self.name = f":{number}"
        self.best_colors, self.best = 0, None

    def look(self):
        data = self.file.read_bytes()
        if len(data) < 100:
            raise RuntimeError("the file of the virtual display is not complete")
        header = struct.unpack(">25I", data[:100])
        header_size, width, height, line_bytes, colors = header[0], header[4], header[5], header[12], header[19]
        start = header_size + colors * 12
        pixels = data[start:start + line_bytes * height]
        if not pixels or len(pixels) != line_bytes * height or line_bytes < width * 4 or line_bytes % 4:
            raise RuntimeError("the file of the virtual display has an unexpected format")
        count = len(set(memoryview(pixels).cast("I")))
        if count > self.best_colors:
            self.best_colors, self.best = count, (width, height, line_bytes, pixels)

    def save(self, path):
        width, height, line_bytes, pixels = self.best
        rows = bytearray()
        for y in range(height):
            line = pixels[y * line_bytes:y * line_bytes + width * 4]
            row = bytearray(width * 3)
            row[0::3], row[1::3], row[2::3] = line[2::4], line[1::4], line[0::4]
            rows += b"\0" + row
        chunk = lambda kind, body: (struct.pack(">I", len(body)) + kind + body
                                    + struct.pack(">I", zlib.crc32(kind + body)))
        path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
                         + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b""))


def die_with_parent():
    libc.prctl(PR_SET_PDEATHSIG, signal.SIGKILL)


def descendants():
    """Live processes that this one started, also those that changed their session or lost their parent."""
    children = {}
    for path in glob.glob("/proc/[0-9]*/stat"):
        try:
            state, parent = open(path).read().rsplit(")", 1)[1].split()[:2]
        except (OSError, IndexError):
            continue
        if state not in "ZX":
            children.setdefault(int(parent), []).append(int(path.split("/")[2]))
    found, pending = [], [os.getpid()]
    while pending:
        new = children.get(pending.pop(), [])
        found += new
        pending += new
    return found


def end_all(spare=()):
    """Ends everything that was started, first by asking for it."""
    for number, limit in ((signal.SIGTERM, 3), (signal.SIGKILL, 10)):
        deadline = time.monotonic() + limit
        asked = set()
        while left := [pid for pid in descendants() if pid not in spare]:
            for pid in left:
                if pid not in asked:
                    asked.add(pid)
                    try:
                        os.kill(pid, number)
                    except ProcessLookupError:
                        pass
            if time.monotonic() > deadline:
                break
            time.sleep(0.1)
        else:
            return True
    return False


def game_environment(display, folder):
    env = {name: value for name, value in os.environ.items()
           if not name.lower().endswith("_proxy") and not name.startswith("XDG_")
           and name not in ("WAYLAND_DISPLAY", "LD_LIBRARY_PATH", "LD_PRELOAD")}
    home, runtime = folder / "home", folder / "runtime"
    home.mkdir()
    runtime.mkdir(mode=0o700)
    drivers = ":".join(glob.glob("/usr/share/vulkan/icd.d/lvp_icd*.json"))
    env.update(DISPLAY=display, HOME=str(home), XDG_RUNTIME_DIR=str(runtime), XDG_SESSION_TYPE="x11",
               VK_DRIVER_FILES=drivers, VK_ICD_FILENAMES=drivers, LIBGL_ALWAYS_SOFTWARE="1",
               SDL_VIDEODRIVER="x11", SDL_VIDEO_DRIVER="x11", SDL_AUDIODRIVER="dummy", SDL_AUDIO_DRIVER="dummy")
    return env


def files_in(folder):
    found = {}
    for parent, folders, names in os.walk(folder):
        for name in folders + names:
            path = os.path.join(parent, name)
            info = os.lstat(path)
            found[path] = None if name in folders else (info.st_size, info.st_mtime_ns)
    return found


def restore(folder, before):
    after = files_in(folder)
    created = [path for path in after if path not in before]
    for path in sorted(created, reverse=True):
        if os.path.isdir(path) and not os.path.islink(path):
            shutil.rmtree(path, ignore_errors=True)
        elif os.path.lexists(path):
            os.unlink(path)
    if created:
        say(f"Deleted {len(created)} file(s) and folder(s) that the game created in its folder, such as "
            + os.path.relpath(min(created), folder))
    if changed := [path for path in before if before[path] != after.get(path)]:
        say("WARNING: the game changed or deleted files of the package: "
            + ", ".join(os.path.relpath(path, folder) for path in changed[:10]))


def describe_end(code, seconds):
    if code is None:
        return f"The game was still running after {seconds:.0f}s, and was stopped."
    if code < 0 or code > 128:
        number = -code if code < 0 else code - 128
        try:
            return f"The game CRASHED after {seconds:.1f}s with {signal.Signals(number).name}."
        except ValueError:
            pass
    return f"The game ended by itself after {seconds:.1f}s with exit code {code}."


def try_start(launcher, arguments, limit, results, scratch):
    screen = Screen(scratch)
    before = files_in(launcher.parent)
    start = time.monotonic()
    game = subprocess.Popen([str(launcher), *arguments], cwd=launcher.parent, start_new_session=True,
                            env=game_environment(screen.name, scratch), stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    log = GameLog(game.stdout)
    log.start()
    try:
        next_look = SCREENSHOT_INTERVAL
        while game.poll() is None and (elapsed := time.monotonic() - start) < limit:
            if elapsed >= next_look:
                screen.look()
                next_look = elapsed + SCREENSHOT_INTERVAL
            time.sleep(0.1)
        elapsed, code = time.monotonic() - start, game.poll()
        screen.look()
    finally:
        all_ended = end_all(spare=[screen.server.pid])
        log.join(5)
        restore(launcher.parent, before)
    (results / "log.txt").write_bytes(log.content())
    screen.save(results / "screen.png")

    lines = log.content().decode(errors="replace").splitlines()
    say(f"Last lines of the {len(lines)} in {results / 'log.txt'}:")
    print("\n".join(line[:500] for line in lines[-SHOWN_LINES:]))
    say(describe_end(code, elapsed))
    say(f"Screen: {'EMPTY, a single color' if screen.best_colors == 1 else f'{screen.best_colors} colors'} "
        f"({results / 'screen.png'})")
    if not all_ended:
        say("WARNING: some processes of the game did not end.")


def main():
    parser = argparse.ArgumentParser(prog="recompilerr-try-start", description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--seconds", type=int, default=60, help=f"time limit, up to {MAX_SECONDS} (default: 60)")
    parser.add_argument("launcher", type=pathlib.Path)
    parser.add_argument("arguments", nargs=argparse.REMAINDER)
    options = parser.parse_args()
    launcher = options.launcher.absolute()
    if not (launcher.is_file() and os.access(launcher, os.X_OK)):
        parser.error(f"{launcher} is not an executable file")

    def stop(*_):
        end_all()
        sys.exit(2)

    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(number, stop)
    # The processes of the game that lose their parent become children of this one
    libc.prctl(PR_SET_CHILD_SUBREAPER, 1)
    results = pathlib.Path(os.environ.get("RECOMPILERR_TMP_DIR") or tempfile.gettempdir()) / "try-start"
    shutil.rmtree(results, ignore_errors=True)
    results.mkdir(parents=True)
    scratch = pathlib.Path(tempfile.mkdtemp(prefix="try-start-", dir=results.parent))
    try:
        try_start(launcher, options.arguments, max(1, min(options.seconds, MAX_SECONDS)), results, scratch)
    except (OSError, RuntimeError) as error:
        say(f"The game could not be tried: {error}")
        sys.exit(2)
    finally:
        end_all()
        shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()

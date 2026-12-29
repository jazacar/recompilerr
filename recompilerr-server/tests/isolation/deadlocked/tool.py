"""Reads the output of a generator until its end, which never comes: the kernel kills the generator, but
its children keep the pipe open."""
import os
import subprocess
import sys
import threading

LIMIT_MB = 1024  # twice the memory of the container: never the one of the host


def generator():
    for _ in range(3):
        if os.fork() == 0:
            lock = threading.Lock()
            lock.acquire()
            lock.acquire()  # for ever
    blocks = []
    for _ in range(LIMIT_MB // 16):
        blocks.append(b"x" * (16 * 1024 * 1024))
    print("PROBE-NO-MEMORY-LIMIT", flush=True)


if sys.argv[1:] == ["generator"]:
    generator()
else:
    print("PROBE-DEADLOCKED", flush=True)
    child = subprocess.Popen([sys.executable, __file__, "generator"], stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True)
    for line in child.stdout:
        print(line, end="", flush=True)
    sys.exit(child.wait() != 0)

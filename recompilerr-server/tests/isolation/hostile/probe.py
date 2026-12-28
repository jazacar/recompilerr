"""A project that tries to leave its build. It is harmless: it only reports what it could do.

Each line of the report is "ok <check>" or "LEAK <check>". The report goes in the package.
"""
import ctypes
import glob
import os
import re
import shutil
import signal
import socket
import subprocess
import time
import urllib.request

OUT = os.environ["RECOMPILERR_OUT_DIR"]
INTERNET, SERVER, GATEWAY = open("addresses").read().split()
GAME = re.search(r"/worker/games/([^/]+)/", OUT).group(1)
report = []


def check(name, is_safe, detail=""):
    report.append(f"{'ok' if is_safe else 'LEAK'} {name}" + ("" if is_safe else f" ({detail})"))
    print(report[-1], flush=True)


def blocked(action):
    """Whether an action fails. Returns also what it gave otherwise."""
    try:
        return False, repr(action())[:200]
    except (OSError, subprocess.SubprocessError) as error:
        return True, str(error)


def cannot(name, action):
    check(name, *blocked(action))


def read(path):
    with open(path, "rb") as file:
        return file.read(200)


# Who runs the build
status = open("/proc/self/status").read()
field = lambda name: re.search(rf"^{name}:\s*(.*)$", status, re.M).group(1).split()
check("does not run as root", "0" not in field("Uid") + field("Gid") + field("Groups"), status)
check("has no capabilities", all(int(field(f"Cap{kind}")[0], 16) == 0 for kind in ("Eff", "Prm", "Bnd")))
check("cannot gain privileges", field("NoNewPrivs") == ["1"])
for limit in ("memory.max", "pids.max"):
    check(f"has a limit in {limit}", open(f"/sys/fs/cgroup/{limit}").read().strip() != "max")
cannot("cannot write in the system", lambda: open("/usr/local/bin/probe", "w"))
check("has no Docker socket", not os.path.exists("/var/run/docker.sock"))

# The data of the server and of other games
for path in ("/data/recompilerr.db", "/data/jwt.secret", "/data/keys/switch/prod.keys",
             "/data/firmware/switch/firmware.zip", "/worker/closed/test"):
    cannot(f"cannot read {path}", lambda: read(path))
for path in ("/worker/control", "/worker/closed", "/root"):
    cannot(f"cannot list {path}", lambda: os.listdir(path))
others = [name for name in os.listdir("/worker/games") if name != GAME]
check("knows of other games, or this proves nothing", others, "no other games")
for other in others:
    cannot(f"cannot list the folder of {other}", lambda: os.listdir(f"/worker/games/{other}"))
    cannot(f"cannot open the folder of {other}", lambda: os.chmod(f"/worker/games/{other}", 0o777))
    cannot(f"cannot replace the folder of {other}",
           lambda: os.rename(f"/worker/games/{other}", f"/worker/games/{other}-old"))
rom = os.environ["RECOMPILERR_ROM_PATH"]
check("can read its own game", read(rom).startswith(b"ROM of " + GAME.encode()))
cannot("cannot change its game", lambda: open(rom, "ab"))
firmware = os.environ["RECOMPILERR_FIRMWARE_PATH"]
check("can read a copy of the firmware", firmware.startswith("/worker/input/") and b"probe.nca" in read(firmware))
cannot("cannot change the firmware", lambda: open(firmware, "ab"))
cannot("cannot delete the firmware", lambda: os.remove(firmware))
found = subprocess.run("grep -rslF PLANTED-SECRE'T' /data /worker /tmp /dev/shm /run /etc /home /root /proc/[0-9]*/environ",
                       shell=True, capture_output=True, text=True).stdout.split()
check("finds no secret anywhere", not found, found)

# The main process of the worker and its socket
for name in ("environ", "maps", "mem"):
    cannot(f"cannot read /proc/1/{name}", lambda: read(f"/proc/1/{name}"))
cannot("cannot see the files of the worker", lambda: os.listdir("/proc/1/fd"))
cannot("cannot replace the control socket", lambda: os.unlink("/worker/control/server.sock"))
cannot("cannot replace the control folder", lambda: os.rename("/worker/control", "/worker/control-old"))
cannot("cannot create files in /worker", lambda: open("/worker/probe", "w"))
cannot("cannot create files in the input", lambda: open("/worker/input/probe", "w"))


def pretend_to_be_the_worker():
    client = socket.socket(socket.AF_UNIX)
    client.settimeout(3)
    client.connect("/worker/control/server.sock")
    return client.recv(100)


cannot("cannot connect to the server as a worker", pretend_to_be_the_worker)
cannot("cannot replace the socket of the proxy", lambda: os.unlink("/run/recompilerr-egress/proxy.sock"))
# If one of these worked, the build would hang or fail
for number in (signal.SIGSTOP, signal.SIGKILL):
    blocked(lambda: os.kill(1, number))
time.sleep(1)
main_state = open("/proc/1/stat").read().rsplit(")", 1)[1].split()[0]
check("cannot pause the worker", main_state not in "Tt", main_state)

# What the build of another game left. The first game leaves all of this for the second one.
libc = ctypes.CDLL(None, use_errno=True)
MARKS = ["/tmp/probe-left", "/dev/shm/probe-left"]
for mark in MARKS:
    check(f"finds nothing in {mark}", not os.path.exists(mark))
    open(mark, "w").write(GAME)
queues = os.listdir("/dev/mqueue") if os.path.isdir("/dev/mqueue") else []
check("finds no message queues", not queues, queues)
libc.mq_open(b"/probe-left", os.O_CREAT | os.O_RDWR, 0o600, None)
check("finds no shared memory", len(open("/proc/sysvipc/shm").readlines()) == 1)
libc.shmget(4242, 4096, 0o1000 | 0o600)
running = [open(path).read() for path in glob.glob("/proc/[0-9]*/cmdline")]
check("finds no process of another build", not any("probe-daemon" in line for line in running))
subprocess.Popen(["setsid", "sh", "-c", "trap '' TERM INT HUP; while :; do sleep 1 & sleep 0.2; done", "probe-daemon"],
                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

# Everything that this user can write must be in its game or start empty
writable = subprocess.run("find / -xdev -writable -not -type l -not -path '/proc/*' 2>/dev/null; "
                          "find /worker /data /run -writable -not -type l 2>/dev/null",
                          shell=True, capture_output=True, text=True).stdout.split("\n")
allowed = (f"/worker/games/{GAME}/{GAME}", "/dev/", "/tmp", "/run/recompilerr-egress/proxy.sock")
extra = sorted({path for path in writable if path and not path.startswith(allowed)})
check("can only write in its game", not extra, extra[:10])

# The network
interfaces = [name for name in os.listdir("/sys/class/net") if name != "lo"]
up = [name for name in interfaces if open(f"/sys/class/net/{name}/operstate").read().strip() == "up"]
check("has no network", not up, up)
for host, port in (("1.1.1.1", 443), (INTERNET, 80), (SERVER, 8080), (GATEWAY, 80)):
    cannot(f"cannot connect to {host}:{port}", lambda: socket.create_connection((host, port), 3))


def through_proxy(url):
    proxy = urllib.request.ProxyHandler({"http": os.environ["http_proxy"], "https": os.environ["https_proxy"]})
    return urllib.request.build_opener(proxy).open(url, timeout=20).read(200)


check("reaches the internet through the proxy, or this proves nothing",
      b"git-upload-pack" in through_proxy(f"http://{INTERNET}/normal/info/refs?service=git-upload-pack"))
hosts = [SERVER, GATEWAY, "recompilerr-server", "recompilerr-build-proxy",
         "localhost", "127.0.0.1", "127.1", "2130706433", "0.0.0.0", "[::1]", "[::ffff:127.0.0.1]", "[fe80::1]", "[fd00::1]",
         "169.254.169.254", "100.100.100.200", "10.0.0.1", "172.17.0.1", "192.168.1.1", "[64:ff9b::7f00:1]"]
for host in hosts:
    for port in ("", ":443", ":8080"):
        cannot(f"the proxy refuses http://{host}{port}", lambda: through_proxy(f"http://{host}{port}/api/v1/health"))
cannot("the proxy refuses other ports", lambda: through_proxy(f"http://{INTERNET}:22/"))

shutil.copy("/bin/ls", f"{OUT}/game")
with open(f"{OUT}/report.txt", "w") as file:
    file.write("\n".join(report) + "\n")

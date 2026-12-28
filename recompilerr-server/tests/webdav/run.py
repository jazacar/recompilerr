#!/usr/bin/env python3
"""Checks the WebDAV client with real servers: Nextcloud, Apache (mod_dav) and rclone.

    python3 recompilerr-server/tests/webdav/run.py [name of a server in SERVERS]...

Each server runs in a container with its default settings, only on this computer, and is removed at
the end. Some are broken on purpose, to see that the connection test finds it. It needs Docker, openssl and about 10 GB of free space, and downloads the images. CI does
not run it.
"""
import io
import os
import pathlib
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

PACKAGE = pathlib.Path(__file__).resolve().parents[2]
USER = "sample-user"
PASSWORD = f"Sample-{secrets.token_hex(12)}"
# More than the 1 GiB that Nextcloud and Apache accept in an upload
LARGE_MIB = 1500
OWN_FILE = "Sample & más [0100] 100%.zip"

APACHE_CONFIG = """
LoadModule dav_module modules/mod_dav.so
LoadModule dav_fs_module modules/mod_dav_fs.so
LoadModule ssl_module modules/mod_ssl.so
LoadModule proxy_module modules/mod_proxy.so
LoadModule proxy_http_module modules/mod_proxy_http.so
DavLockDB /usr/local/apache2/var/DavLock
Alias /dav /data
<Directory /data>
    Dav On
    AuthType Basic
    AuthName "sample"
    AuthUserFile /tmp/users
    Require valid-user
</Directory>
Listen 443
<VirtualHost *:443>
    SSLEngine on
    SSLCertificateFile /tls/server.pem
    SSLCertificateKeyFile /tls/server.key
</VirtualHost>
# A proxy that adds HTTPS. mod_dav rejects a Destination with another protocol
Listen 444
<VirtualHost *:444>
    SSLEngine on
    SSLCertificateFile /tls/server.pem
    SSLCertificateKeyFile /tls/server.key
    ProxyPreserveHost On
    ProxyPass / http://127.0.0.1/
</VirtualHost>
# The same, with what the error of the connection test says
Listen 445
<VirtualHost *:445>
    SSLEngine on
    SSLCertificateFile /tls/server.pem
    SSLCertificateKeyFile /tls/server.key
    ProxyPreserveHost On
    RequestHeader edit Destination ^https: http: early
    ProxyPass / http://127.0.0.1/
</VirtualHost>
"""


def run(*command, **options):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True, **options).stdout.strip()


def sample_zip():
    content = io.BytesIO()
    with zipfile.ZipFile(content, "w") as archive:
        archive.writestr("Sample Game [0100000000010000].bin", bytes(range(256)) * 20_000)
    return content.getvalue()


class Container:
    started = []

    def __init__(self, image, *options, command=()):
        self.id = run("docker", "run", "-d", *options, image, *command)
        self.started.append(self)

    def port(self, inside):
        return run("docker", "port", self.id, str(inside)).splitlines()[0].rsplit(":", 1)[1]

    def execute(self, command, user="root", **options):
        return run("docker", "exec", "-i", "-u", user, self.id, "sh", "-ec", command, **options)

    def add_own_files(self, folder, user="root"):
        """Writes them in the disk of the server, because an upload of the large one is refused."""
        quoted = f"'{folder}/Own files'"
        self.execute(f"mkdir -p {quoted}", user)
        subprocess.run(
            ["docker", "exec", "-i", "-u", user, self.id, "sh", "-ec", f"cat > {quoted}/'{OWN_FILE}'"],
            input=sample_zip(), check=True,
        )
        # Without writing it, which a container with a slow disk and little memory does not survive
        self.execute(f"truncate -s {LARGE_MIB}M {quoted}/large.zip", user)

    @classmethod
    def remove_all(cls):
        while cls.started:
            subprocess.run(["docker", "rm", "-f", "-v", cls.started.pop().id], stdout=subprocess.DEVNULL)


def wait_for(url):
    for _ in range(120):
        try:
            urllib.request.urlopen(url, timeout=5)
            return
        except urllib.error.HTTPError:
            return
        except OSError:
            time.sleep(1)
    raise SystemExit(f"{url} does not answer")


def start_nextcloud(_folder, *options, prepare=""):
    server = Container(
        "nextcloud:35-apache", "-p", "127.0.0.1::80", "-e", "NEXTCLOUD_TRUSTED_DOMAINS=127.0.0.1", *options,
    )
    url = f"http://127.0.0.1:{server.port(80)}"
    wait_for(f"{url}/status.php")
    server.execute(
        f"php occ maintenance:install --database sqlite --admin-user {USER} --admin-pass {PASSWORD}\n"
        "php occ config:system:set trusted_domains 1 --value=127.0.0.1", "www-data",
    )
    server.add_own_files(f"/var/www/html/data/{USER}/files", "www-data")
    server.execute(f"php occ files:scan -q {USER}", "www-data")
    if prepare:
        server.execute(prepare)
    wrong_urls = {
        "/": "cloud_url_not_webdav",
        "/index.php/apps/files/": "cloud_url_not_webdav",
        "/remote.php": "cloud_url_incomplete",
        "/remote.php/dav": "cloud_url_incomplete",
        "/remote.php/dav/files/": "cloud_url_incomplete",
        "/remote.php/dav/files/nobody/": "cloud_url_not_webdav",
    }
    return {
        "WEBDAV_URL": f"{url}/remote.php/dav/files/{USER}/",
        "WEBDAV_TRASH_URL": f"{url}/remote.php/dav/trashbin/{USER}/trash/",
        # It has the limit of 1 GiB for a request, but not for a file
        "WEBDAV_TAKES_PARTS": "1",
        "WEBDAV_WRONG_URLS": " ".join(f"{url}{path}={code}:address" for path, code in wrong_urls.items()),
    }


def start_slow_nextcloud(folder):
    """With a folder on another disk than the trash, so that Nextcloud copies what is deleted there."""
    docker_folder = run("docker", "info", "--format", "{{.DockerRootDir}}")
    partition = run("findmnt", "-nvo", "SOURCE", "-T", docker_folder)
    disk = run("lsblk", "-ndo", "PKNAME", partition)
    limit = f"/dev/{disk}:16mb" if disk else f"{partition}:16mb"
    # With little memory, the disk limits the writes from the start
    settings = start_nextcloud(folder, "--memory", "700m", "--device-write-bps", limit, prepare=(
        "mkdir /slow; chown www-data /slow\n"
        "occ() { su -s /bin/sh www-data -c \"php occ $*\"; }\n"
        "occ app:enable files_external; occ files_external:create /Slow local null::null -c datadir=/slow"
    ))
    return {**settings, "WEBDAV_SLOW_FOLDER": "Slow", "TEST": "test_a_slow_deletion"}


def create_certificates(folder):
    """An authority and a certificate of a server signed by it."""
    def openssl(*arguments):
        run("openssl", *arguments, cwd=folder, stderr=subprocess.DEVNULL)

    pathlib.Path(folder, "names").write_text("subjectAltName=IP:127.0.0.1\n")
    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=Sample authority",
            "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=127.0.0.1",
            "-keyout", "server.key", "-out", "server.csr")
    openssl("x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
            "-days", "2", "-extfile", "names", "-out", "server.pem")


def start_apache(folder, https_port=None):
    create_certificates(folder)
    pathlib.Path(folder, "dav.conf").write_text(APACHE_CONFIG)
    script = (
        f"mkdir -p /data /usr/local/apache2/var; htpasswd -bc /tmp/users {USER} {PASSWORD}\n"
        "chown www-data /data /usr/local/apache2/var\n"
        "cat /tls/dav.conf >> conf/httpd.conf; exec httpd-foreground"
    )
    server = Container(
        "httpd:2.4", "-p", "127.0.0.1::80", *(["-p", f"127.0.0.1::{https_port}"] if https_port else []), "-v", f"{folder}:/tls:ro",
        command=("sh", "-ec", script),
    )
    wait_for(f"http://127.0.0.1:{server.port(80)}/")
    server.add_own_files("/data", "www-data")
    url = f"http://127.0.0.1:{server.port(80)}"
    settings = {
        "WEBDAV_URL": f"{url}/dav",
        "WEBDAV_HAS_UPLOAD_LIMIT": "1",
        "WEBDAV_WRONG_URLS": f"{url}/=cloud_url_not_webdav:address {url}/none/=cloud_url_not_webdav:address",
    }
    if https_port:
        settings["WEBDAV_URL"] = f"https://127.0.0.1:{server.port(https_port)}/dav"
        settings["WEBDAV_CA"] = f"{folder}/ca.pem"
    return settings


def start_apache_behind_proxy(folder):
    return {**start_apache(folder, 444), "WEBDAV_ERROR": "cloud_rename_failed:rename"}


def start_apache_behind_fixed_proxy(folder):
    # The proxy waits for the content before it asks Apache
    return {**start_apache(folder, 445), "WEBDAV_HIDES_UPLOAD_LIMIT": "1"}


def start_rclone(_folder, *options):
    server = Container(
        "rclone/rclone:latest", "-p", "127.0.0.1::8080", "-v", "/data",
        command=("serve", "webdav", "/data", "--addr", ":8080", "--user", USER, "--pass", PASSWORD, *options),
    )
    url = f"http://127.0.0.1:{server.port(8080)}/"
    wait_for(url)
    server.add_own_files("/data")
    return {"WEBDAV_URL": url}


def start_read_only_rclone(folder):
    return {**start_rclone(folder, "--read-only"), "WEBDAV_ERROR": "cloud_permission_denied:create_folder"}


SERVERS = {
    "nextcloud": start_nextcloud,
    "nextcloud-slow": start_slow_nextcloud,
    "apache": start_apache,
    "apache-tls": lambda folder: start_apache(folder, 443),
    "apache-behind-proxy": start_apache_behind_proxy,
    "apache-behind-fixed-proxy": start_apache_behind_fixed_proxy,
    "rclone": start_rclone,
    "rclone-read-only": start_read_only_rclone,
}


def main():
    names = sys.argv[1:] or list(SERVERS)
    failed = []
    for name in names:
        print(f"== {name}", flush=True)
        with tempfile.TemporaryDirectory() as folder:
            os.chmod(folder, 0o755)
            try:
                settings = SERVERS[name](folder)
                command = ["cargo", "test", "-q", "--test", "webdav_servers_tests", "--",
                           "--ignored", "--nocapture", "--test-threads=1", settings.pop("TEST", "")]
                environment = {**os.environ, "WEBDAV_USER": USER, "WEBDAV_PASSWORD": PASSWORD, **settings}
                if subprocess.run(command, cwd=PACKAGE, env=environment).returncode != 0:
                    failed.append(name)
                if "WEBDAV_TAKES_PARTS" in settings:
                    # The API of Nextcloud does not list them. Their folder only exists after the first one
                    parts = Container.started[-1].execute(
                        f"find /var/www/html/data/{USER} -path '*/{USER}/uploads/*'")
                    if parts:
                        print(f"  the parts of an upload stay on the server: {parts}")
                        failed.append(f"{name} (parts)")
            finally:
                Container.remove_all()
    print(f"FAILED: {', '.join(failed)}" if failed else "all right")
    sys.exit(bool(failed))


main()

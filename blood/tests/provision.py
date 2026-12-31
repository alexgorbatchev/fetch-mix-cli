"""Exercise real dependency commands with loopback releases and a fake package manager."""

from functools import cache
import hashlib
from http.server import BaseHTTPRequestHandler
import io
import json
import os
from pathlib import Path
import platform
import pty
import select
import shlex
import shutil
import signal
from socketserver import ThreadingTCPServer
import subprocess
import sys
import tarfile
import tempfile
import threading
import time

RELEASE = "/fixture/fetch-track/releases"
SYSTEM = {"Darwin": "darwin", "Linux": "linux"}[platform.system()]
ARCH = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "amd64"}[platform.machine()]
TOOLS = ("fetch-track", "yt-dlp", "ffmpeg")

DOWNLOADER = r'''#!/bin/sh
set -eu
if [ "${1:-}" = --version ]; then
    echo VERSION
    exit 0
fi
printf '%s %s\n' VERSION "$(yt-dlp --version)" >> "$FIXTURE_ROOT/downloader.log"
test "$1" = --out-dir
cp "$FIXTURE_ROOT/tone.wav" "$2/tone.wav"
printf '{"type":"complete","result":{"path":"%s/tone.wav"}}\n' "$2"
'''


@cache
def release_archive(version):
    program = DOWNLOADER.replace("VERSION", version).encode()
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        member = tarfile.TarInfo("fixture/fetch-track")
        member.size = len(program)
        member.mode = 0o755
        archive.addfile(member, io.BytesIO(program))
    return buffer.getvalue()


class Handler(BaseHTTPRequestHandler):
    def do_HEAD(self):
        if self.path != RELEASE + "/latest":
            self.send_error(404)
            return
        self.send_response(302)
        self.send_header("Location", f"{RELEASE}/tag/v{self.server.version}")
        self.end_headers()

    def do_GET(self):
        version = self.server.version
        target = f"fetch-track_{version}_{SYSTEM}_{ARCH}.tar.gz"
        prefix = f"{RELEASE}/download/v{version}/"
        archive = release_archive(version)
        digest = hashlib.sha256(archive).hexdigest()
        if self.server.corrupt:
            digest = "0" * len(digest)
        data = {
            "/mix": b"<h1>Fixture</h1><p>[00:00] Ada - First</p>",
            prefix + "checksums.txt": f"{digest}  {target}\n".encode(),
            prefix + target: archive,
        }.get(self.path)
        if data is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def executable(path, script):
    path.write_text(script)
    path.chmod(0o755)


def prepare(root, endpoint, tone):
    root.mkdir()
    bin_dir = root / "bin"
    bin_dir.mkdir()
    shutil.copyfile(tone, root / "tone.wav")
    curl = shlex.quote(shutil.which("curl"))
    executable(bin_dir / "curl", f'''#!/bin/sh
for arg do
    case "$arg" in
        "{endpoint}/"*) ;;
        *://*) printf '%s\n' "$arg" >> "$FIXTURE_ROOT/blocked.log"; exit 97 ;;
    esac
done
exec {curl} --noproxy '*' "$@"
''')
    # Restrict PATH to staged commands, including on systems with a real apt-get.
    for command in ("cp", "openssl", "tar", "unzip"):
        tool = shutil.which(command)
        if tool:
            (bin_dir / command).symlink_to(tool)
    executable(bin_dir / ("brew" if SYSTEM == "darwin" else "apt-get"), '''#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$FIXTURE_ROOT/package.log"
case "$*" in
    'install ffmpeg'|'install -y ffmpeg')
        cp "$FIXTURE_ROOT/ffmpeg-install" "$FIXTURE_ROOT/bin/ffmpeg" ;;
    'upgrade ffmpeg'|'install --only-upgrade -y ffmpeg')
        cp "$FIXTURE_ROOT/ffmpeg-update" "$FIXTURE_ROOT/bin/ffmpeg" ;;
    *) exit 2 ;;
esac
''')
    executable(root / "ffmpeg-install", "#!/bin/sh\necho 'ffmpeg version 7.0'\n")
    executable(root / "ffmpeg-update", "#!/bin/sh\necho 'ffmpeg version 7.1'\n")
    return {
        "PATH": str(bin_dir), "HOME": str(root), "XDG_DATA_HOME": str(root / "data"),
        "XDG_CACHE_HOME": str(root / "cache"), "LC_ALL": "C", "AGENT": "1",
        "FIXTURE_ROOT": str(root), "FETCH_MIX_DEV": "0",
        "FETCH_TRACK_RUST_RELEASE_BASE_URL": endpoint,
        "FETCH_TRACK_RUST_RELEASE_OWNER": "fixture", "FETCH_TRACK_RUST_RELEASE_REPO": "fetch-track",
        "FETCH_MIX_RUST_RELEASE_BASE_URL": endpoint,
        "FETCH_MIX_RUST_RELEASE_OWNER": "fixture", "FETCH_MIX_RUST_RELEASE_REPO": "wrong-runtime",
    }


def run(cli, env, *args, code=0):
    result = subprocess.run([cli, *args], env=env, capture_output=True, text=True, timeout=15)
    assert result.returncode == code, (args, result.returncode, result.stdout, result.stderr)
    assert not (Path(env["FIXTURE_ROOT"]) / "blocked.log").exists(), args
    return result


def machine(cli, env, *args, code=0):
    result = run(cli, env, "--json", *args, code=code)
    return json.loads(result.stdout)


def consent(cli, env, url, answer):
    output = Path(env["FIXTURE_ROOT"]) / "mix"
    master, tty = pty.openpty()
    try:
        with subprocess.Popen(
            [cli, "--no-cache", "--out-dir", str(output), url],
            env=dict(env, AGENT="0"), stdin=tty, stderr=tty, stdout=subprocess.PIPE,
            text=True, start_new_session=True,
        ) as process:
            try:
                observed = b""
                deadline = time.monotonic() + 5
                while b"[y/N]" not in observed:
                    wait = deadline - time.monotonic()
                    assert wait > 0 and select.select([master], [], [], wait)[0], observed
                    observed += os.read(master, 4096)
                if answer is None:
                    process.send_signal(signal.SIGINT)
                else:
                    os.write(master, answer)
                stdout, _ = process.communicate(timeout=5)
                assert process.returncode == {None: 130, b"no\n": 1, b"yes\n": 0}[answer], stdout
            finally:
                if process.poll() is None:
                    os.killpg(process.pid, signal.SIGKILL)
    finally:
        os.close(tty)
        os.close(master)


def ready_tools(root, version="1.99.0"):
    executable(root / "bin/fetch-track", DOWNLOADER.replace("VERSION", version))
    executable(root / "bin/yt-dlp", """#!/bin/sh
test "$1" = --version && echo 2026.01.01
""")


def verify_default(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    for args in (("deps",), ("dependencies", "check")):
        result = machine(cli, env, *args, code=1)
        assert result["status"] == "error" and result["changed"] == [], result
        assert tuple(record["name"] for record in result["dependencies"]) == TOOLS, result
        assert all(not record["installed"] and not record["satisfied"] for record in result["dependencies"]), result
    assert not (root / "package.log").exists() and not (root / "data").exists()
    unavailable = machine(cli, env, "self", "upgrade", code=1)
    assert unavailable["status"] == "error" and "Blood release channel" in unavailable["error"], unavailable


def verify_consent(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    ready_tools(root)
    url = endpoint + "/mix"
    download = ("--no-cache", "--out-dir", str(root / "auto"), url)
    assert machine(cli, env, "--dry-run", "--auto-install", *download)["status"] == "preview"
    assert machine(cli, env, "--list-candidates", "--auto-install", *download)["status"] == "success"
    denied = machine(cli, env, *download, code=1)
    assert "ffmpeg" in denied["error"] and not (root / "package.log").exists(), denied
    consent(cli, env, url, b"no\n")
    consent(cli, env, url, None)
    assert not (root / "package.log").exists()
    consent(cli, env, url, b"yes\n")
    assert (root / "mix/01 - tone.wav").is_file()
    (root / "bin/ffmpeg").unlink()
    result = machine(cli, env, "--auto-install", *download)
    assert result["status"] == "success" and (root / "auto/01 - tone.wav").is_file(), result
    install = "install ffmpeg" if SYSTEM == "darwin" else "install -y ffmpeg"
    assert (root / "package.log").read_text().splitlines() == [install, install]


def verify_comments_cancellation(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    ready = root / "extractor.pid"
    executable(root / "bin/yt-dlp", """#!/bin/sh
if [ "$1" = --version ]; then
    echo 2026.01.01
    exit 0
fi
echo "$$" > "$FIXTURE_ROOT/extractor.pid"
exec /bin/sleep 6
""")
    stopped = False
    with subprocess.Popen(
        [cli, "youtube", "abc123-De_f", "--dry-run", "--no-cache", "--json"],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    ) as process:
        try:
            deadline = time.monotonic() + 4
            while not ready.exists() or not ready.stat().st_size:
                assert process.poll() is None and time.monotonic() < deadline
                time.sleep(0.02)
            process.send_signal(signal.SIGTERM)
            stdout, stderr = process.communicate(timeout=2)
            assert process.returncode == 130 and json.loads(stdout)["error"] == "cancelled", (stdout, stderr)
            status = subprocess.run(
                ["/bin/ps", "-o", "stat=", "-p", ready.read_text().strip()],
                capture_output=True, text=True, timeout=2,
            ).stdout.strip()
            assert not status or status.startswith("Z"), status
            stopped = True
        finally:
            if process.poll() is None:
                process.kill()
            if not stopped and ready.exists() and ready.stat().st_size:
                try:
                    os.kill(int(ready.read_text()), signal.SIGKILL)
                except ProcessLookupError:
                    pass


def stalled_command():
    # Run in the command's process group and publish both PIDs only when ready.
    return f"""#!{sys.executable}
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

root = Path(os.environ["FIXTURE_ROOT"])
child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(12)"])
signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
try:
    ready = root / "operation.tmp"
    ready.write_text(f"{{os.getpid()}} {{child.pid}}")
    ready.rename(root / "operation.pid")
    time.sleep(12)
finally:
    if child.poll() is None:
        child.terminate()
        child.wait(timeout=2)
"""


def interrupt_dependency(cli, env, signum, *args, package=False):
    root = Path(env["FIXTURE_ROOT"])
    ready = root / "operation.pid"
    children = []
    with subprocess.Popen(
        [cli, "--json", *args], env=env, start_new_session=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    ) as process:
        try:
            deadline = time.monotonic() + 5
            while not ready.exists():
                assert process.poll() is None and time.monotonic() < deadline, args
                time.sleep(0.01)
            children = [int(pid) for pid in ready.read_text().split()]
            if not package:
                leader, descendant = children
                group = os.getpgid(leader)
                isolated = group == leader == os.getpgid(descendant)
            process.send_signal(signum)
            if package:
                # The admitted transaction must stay alive until it finishes.
                time.sleep(0.2)
                assert process.poll() is None, args
                (root / "finish-package").touch()
            try:
                stdout, stderr = process.communicate(timeout=2)
            except subprocess.TimeoutExpired:
                raise AssertionError(f"{args}: CLI still waiting after parent-only {signum.name}") from None
            assert process.returncode == 130, (args, stdout, stderr)
            result = json.loads(stdout)
            assert result["status"] == "error" and result["error"] == "cancelled", result
            assert not result.get("changed") and not result.get("dependencies"), result
            if not package:
                assert isolated, (args, group, children)
            for pid in children:
                status = subprocess.run(
                    ["/bin/ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True, timeout=2,
                ).stdout.strip()
                assert not status or status.startswith("Z"), (pid, status)
            children.clear()
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
            for pid in children:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass


def verify_dependency_cancellation(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    executable(root / "bin/fetch-track", stalled_command())
    managed = root / "data/fetch-mix/bin"
    managed.mkdir(parents=True)
    unexpected = """#!/bin/sh
echo "$0" >> "$FIXTURE_ROOT/unexpected"
exit 1
"""
    executable(managed / "fetch-track", unexpected)
    executable(root / "bin/yt-dlp", unexpected)
    interrupt_dependency(cli, env, signal.SIGINT, "deps", "verify")
    assert not (root / "unexpected").exists(), "tried the managed fallback or next probe"
    (root / "operation.pid").unlink()
    interrupt_dependency(
        cli, env, signal.SIGTERM, "--no-cache", "--auto-install", "--out-dir", str(root / "mix"), endpoint + "/mix",
    )
    assert not (root / "unexpected").exists() and not (root / "package.log").exists()
    assert not (root / "mix/mix_manifest.json").exists()
    (root / "operation.pid").unlink()
    executable(root / "bin/yt-dlp", stalled_command())
    interrupt_dependency(cli, env, signal.SIGINT, "youtube", "--dry-run", "--no-cache", "abc123-De_f")


def verify_release_cancellation(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    releases = root / "data/fetch-mix/bin/.fetch-track-releases"
    active = releases / "install-existing"
    active.mkdir(parents=True)
    executable(active / "fetch-track", DOWNLOADER.replace("VERSION", "1.29.0"))
    (releases / "active").write_text(active.name)
    curl = root / "bin/curl"
    curl.rename(root / "bin/fixture-curl")
    executable(root / "bin/stall-release", stalled_command())
    executable(curl, """#!/bin/sh
for arg do
    case "$arg" in
        */latest|*/checksums.txt|*/download/*)
            echo "$arg" >> "$FIXTURE_ROOT/requests"
            case "$arg" in
                *"$FETCH_TRACK_RUST_RELEASE_BASE_URL"/*"$STALL_RELEASE") exec stall-release ;;
            esac
            ;;
    esac
done
exec fixture-curl "$@"
""")
    for suffix, signum, count in (("/latest", signal.SIGINT, 1), (".tar.gz", signal.SIGTERM, 3)):
        interrupt_dependency(
            cli, dict(env, STALL_RELEASE=suffix), signum, "deps", "update", "fetch-track", "ffmpeg",
        )
        assert len((root / "requests").read_text().splitlines()) == count
        assert (releases / "active").read_text() == active.name
        assert set(releases.iterdir()) == {active, releases / "active"}
        assert not (root / "package.log").exists() and not (root / "blocked.log").exists()
        (root / "operation.pid").unlink()
        (root / "requests").unlink()


def verify_package_cancellation(cli, root, endpoint, tone):
    env = prepare(root, endpoint, tone)
    manager = root / "bin" / ("brew" if SYSTEM == "darwin" else "apt-get")
    manager.rename(root / "bin/fixture-package")
    executable(manager, f"""#!{sys.executable}
import os
from pathlib import Path
import sys
import time

root = Path(os.environ["FIXTURE_ROOT"])
ready = root / "operation.tmp"
ready.write_text(str(os.getpid()))
ready.rename(root / "operation.pid")
deadline = time.monotonic() + 5
while not (root / "finish-package").exists():
    if time.monotonic() >= deadline:
        sys.exit(2)
    time.sleep(0.01)
os.execvp("fixture-package", ["fixture-package", *sys.argv[1:]])
""")
    executable(root / "ffmpeg-install", """#!/bin/sh
echo probe >> "$FIXTURE_ROOT/unexpected"
echo 'ffmpeg version 7.0'
""")
    interrupt_dependency(cli, env, signal.SIGTERM, "deps", "install", "ffmpeg", "fetch-track", package=True)
    assert (root / "bin/ffmpeg").is_file(), "admitted package transaction did not finish"
    assert len((root / "package.log").read_text().splitlines()) == 1
    assert not (root / "unexpected").exists(), "package install was followed by another probe"
    assert not (root / "data").exists() and not (root / "blocked.log").exists()


def verify_updates(cli, root, endpoint, tone, server):
    env = prepare(root, endpoint, tone)
    ready_tools(root, "1.0.0")
    install = machine(cli, env, "deps", "install")
    assert install["changed"] == ["fetch-track", "ffmpeg"], install
    assert all(record["satisfied"] for record in install["dependencies"]), install
    assert machine(cli, env, "deps", "install")["changed"] == []
    server.version = "1.31.0"
    update = machine(cli, env, "deps", "upgrade", "fetch-track", "ffmpeg")
    assert update["changed"] == ["fetch-track", "ffmpeg"], update
    assert [r["detectedVersion"] for r in update["dependencies"]] == ["1.31.0", "2026.01.01", "7.1"], update
    server.version = "1.32.0"
    server.corrupt = True
    failed = machine(cli, env, "deps", "update", "unknown", "fetch-track", code=1)
    assert failed["changed"] == [] and 'unknown dependency "unknown"' in failed["error"], failed
    assert "ChecksumMismatch" in failed["error"], failed
    assert failed["dependencies"][0]["detectedVersion"] == "1.31.0", failed
    managed = root / "data/fetch-mix/bin"
    executable(managed / "yt-dlp", "#!/bin/sh\necho 2026.02.01\n")
    executable(root / "bin/yt-dlp", "#!/bin/sh\necho 2023.01.01\n")
    shadow = managed / "ffmpeg"
    executable(shadow, "#!/bin/sh\necho 'ffmpeg version 1.0'\n")
    conflict = machine(cli, env, "--no-cache", "--out-dir", str(root / "conflict"), endpoint + "/mix", code=1)
    assert "shadow the selected ffmpeg" in conflict["error"], conflict
    shadow.unlink()
    for directory in ("managed", "overridden"):
        result = machine(cli, env, "--no-cache", "--out-dir", str(root / directory), endpoint + "/mix")
        assert result["status"] == "success", result
        assert (root / directory / "01 - tone.wav").is_file()
        ready_tools(root)
    assert (root / "downloader.log").read_text().splitlines() == ["1.31.0 2026.02.01", "1.99.0 2026.01.01"]


def main():
    cli = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="fetch-mix-provision-") as temporary:
        root = Path(temporary)
        tone = root / "tone.wav"
        subprocess.run(
            ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "sine=duration=0.05", str(tone)],
            check=True, timeout=15,
        )
        with ThreadingTCPServer(("127.0.0.1", 0), Handler) as server:
            server.version = "1.30.0"
            server.corrupt = False
            endpoint = f"http://127.0.0.1:{server.server_address[1]}"
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                verify_default(cli, root / "default", endpoint, tone)
                verify_consent(cli, root / "consent", endpoint, tone)
                verify_comments_cancellation(cli, root / "comments", endpoint, tone)
                verify_dependency_cancellation(cli, root / "probe-cancel", endpoint, tone)
                verify_release_cancellation(cli, root / "release-cancel", endpoint, tone)
                verify_package_cancellation(cli, root / "package-cancel", endpoint, tone)
                verify_updates(cli, root / "updates", endpoint, tone, server)
            finally:
                server.shutdown()
                thread.join()
    print("Dependency provisioning fixtures passed")


if __name__ == "__main__":
    main()

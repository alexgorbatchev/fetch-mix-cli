#!/usr/bin/env python3
"""Self-update and the discovery cache, for the Blood build and, when named, the released one.

Updates run against a loopback release stub and replace only throwaway copies of
a binary. Cache records are read with no network access.
"""
import hashlib
import http.server
import io
import itertools
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading

NEW_VERSION = "99.0.0"
REPLACEMENT = b"#!/bin/sh\necho replaced\n"


class Releases(http.server.BaseHTTPRequestHandler):
    tag = f"v{NEW_VERSION}"
    missing = ""
    requests: list

    def respond(self, body):
        self.requests.append(self.path)
        if self.path.endswith("/releases/latest") and self.missing != "latest":
            self.send_response(302)
            self.send_header("Location", self.path.replace("/releases/latest", f"/releases/tag/{self.tag}"))
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        data = b""
        status = 404
        if "/releases/download/" in self.path and self.missing != "asset":
            archive = io.BytesIO()
            with tarfile.open(fileobj=archive, mode="w:gz") as tar:
                info = tarfile.TarInfo("fetch-mix" if self.missing != "binary" else "other")
                info.size, info.mode = len(REPLACEMENT), 0o755
                tar.addfile(info, io.BytesIO(REPLACEMENT))
            data, status = archive.getvalue(), 200
        elif "/releases/tag/" in self.path:
            status = 200
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if body:
            self.wfile.write(data)

    def do_GET(self):
        self.respond(True)

    def do_HEAD(self):
        self.respond(False)

    def log_message(self, *_):
        pass


def upgrade(binary, root, base, flags, variables=None):
    home = Path(tempfile.mkdtemp(dir=root))
    installed = home / "fetch-mix"
    shutil.copy2(binary, installed)
    env = {"PATH": os.environ["PATH"], "HOME": str(home), "AGENT": "0",
           "FETCH_MIX_RUST_RELEASE_BASE_URL": base, "FETCH_MIX_RUST_RELEASE_OWNER": "owner",
           "FETCH_MIX_RUST_RELEASE_REPO": "repo", **(variables or {})}
    env = {key: value for key, value in env.items() if value is not None}
    result = subprocess.run([installed, *flags], env=env, capture_output=True, text=True, timeout=60)
    after = installed.read_bytes()
    state = "replaced" if after == REPLACEMENT else "kept" if after == Path(binary).read_bytes() else "damaged"
    return result.returncode, result.stdout, result.stderr, state


def check_updates(root, binaries):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Releases)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    version = subprocess.run([binaries[0], "--version"], capture_output=True, text=True, check=True).stdout.strip()
    cases = [("newer", f"v{NEW_VERSION}", "", base, None, "replaced"),
             ("current", f"v{version}", "", base, None, "kept"),
             ("no release", f"v{NEW_VERSION}", "latest", base, None, "kept"),
             ("no asset", f"v{NEW_VERSION}", "asset", base, None, "kept"),
             ("no binary", f"v{NEW_VERSION}", "binary", base, None, "kept"),
             ("remote http", f"v{NEW_VERSION}", "", "http://example.invalid", None, "kept"),
             ("partial source", f"v{NEW_VERSION}", "", base, {"FETCH_MIX_RUST_RELEASE_REPO": None}, "kept")]
    try:
        for name, tag, missing, source, variables, expected in cases:
            for flags, agent in itertools.product((["self", "upgrade"], ["self", "upgrade", "--json"]), "01"):
                seen = []
                for binary in binaries:
                    Releases.tag, Releases.missing, Releases.requests = tag, missing, []
                    code, out, err, state = upgrade(binary, root, source, flags, {"AGENT": agent, **(variables or {})})
                    assert state == expected, (name, binary, code, out, err)
                    seen.append((code, out, err, Releases.requests))
                assert seen[0] == seen[-1], (name, flags, seen)
                assert (seen[0][0] == 0) == (name in ("newer", "current")), (name, seen[0])
    finally:
        server.shutdown()
        server.server_close()
    return len(cases) * 4


def check_shared_cache(root, binaries):
    """Both builds answer from the released tool's records, with every tool unable to connect."""
    home = Path(tempfile.mkdtemp(dir=root))
    records = home / ".tmp"
    records.mkdir()
    page = "https://www.mixesdb.com/w/Fixture_Set"
    digest = hashlib.sha256(page.encode()).hexdigest()[:16]
    (records / f"scrape_{digest}.json").write_text(json.dumps(
        {"url": page, "markdown": "# [00:00] Ada - First\n# [05:00] Lin - Second\n"}))
    (records / "yt_tracks_abc123-De_f.json").write_text(json.dumps(
        {"videoId": "abc123-De_f", "videoTitle": "Video Fixture",
         "tracks": [{"artist": "Ada", "title": "Video", "rawString": "Ada - Video"}]}))
    env = {"PATH": "/nonexistent", "HOME": str(home), "AGENT": "1"}
    for args, titles in ((["Fixture Set", "--candidate-url", page], ["First", "Second"]),
                         (["youtube", "abc123-De_f"], ["Video"])):
        for binary in binaries:
            result = subprocess.run([binary, *args, "--dry-run", "--json"], env=env, cwd=home,
                                    capture_output=True, text=True, timeout=60)
            assert result.returncode == 0, (binary, args, result.stdout, result.stderr)
            found = [row["title"] for row in json.loads(result.stdout)["tracks"]]
            assert found == titles, (binary, args, found)
    return 2 * len(binaries)


def main():
    binaries = [str(Path(arg).resolve()) for arg in sys.argv[1:]]
    with tempfile.TemporaryDirectory(prefix="fetch-mix-release-") as directory:
        root = Path(directory).resolve()
        runs = check_updates(root, binaries) + check_shared_cache(root, binaries)
    print(f"Self-update and cache fixtures passed ({runs} cases, {len(binaries)} binaries).")


if __name__ == "__main__":
    main()

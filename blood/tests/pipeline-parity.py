#!/usr/bin/env python3
"""Run two fetch-mix binaries through the same pipelines and compare everything they produce.

    pipeline-parity.py <released-binary> <blood-binary>

Pages, the model, yt-dlp, fetch-track and ffmpeg are local stubs, and networking is limited to
loopback where sandbox-exec exists. Outputs, exit codes, events and written files must match.
"""

from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import re
import shutil
from socketserver import ThreadingTCPServer
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread

LOOPBACK_ONLY = """(version 1)(allow default)(deny network*)
(allow network* (local ip "localhost:*"))(allow network* (remote ip "localhost:*"))
(allow network* (local unix-socket))(allow network* (remote unix-socket))"""
WRAP = [shutil.which("sandbox-exec"), "-p", LOOPBACK_ONLY] if shutil.which("sandbox-exec") else []

PAGES = {
    "/two-set": "<h1>Tracklist</h1><p>[00:00] Ada - First</p><p>[05:23] Lin - Second</p>",
    "/long-set": "<h1>Tracklist</h1><p>[00:00] Ada - First</p><p>[1:02:03] Lin - Second</p><p>ID - ID</p>",
    "/plain-set": "<h1>Tracklist</h1><p>Ada - First \"quoted\"</p><p>Lin - Second/Half</p>",
    "/empty": "<h1>Nothing here</h1>",
}
EXTRACTION = {
    "found": True,
    "commentId": "",
    "tracks": [{"artist": "Model", "title": "One", "timestamp": "00:00"},
               {"artist": "Model", "title": "Two", "timestamp": "04:10"}],
    "skippedItems": [{"rawText": "Spoken intro", "timestamp": "00:00", "reason": "speech"}],
}

FETCH_TRACK = r'''#!/usr/bin/env python3
import json, os, socket, sys, wave

if sys.argv[1:] == ["--version"]:
    print("1.20.0")
    sys.exit(0)
words = sys.argv[1:]
query = words[words.index("--") + 1]
options = words[:words.index("--")]
output = options[options.index("--out-dir") + 1]
target = options[options.index("--progress-target") + 1]

# One connection carries every event, so that they arrive in order.
peer = None
if target.startswith("unix://"):
    peer = socket.socket(socket.AF_UNIX)
    peer.connect(target[7:])
elif target.startswith("tcp://"):
    host, port = target[6:].rsplit(":", 1)
    peer = socket.create_connection((host, int(port)))

def emit(**event):
    line = (json.dumps(event) + "\n").encode()
    peer.sendall(line) if peer else os.write(2, line)

with open(os.environ["FIXTURE_LOG"], "a") as log:
    kept = [word for word in options if word not in (output, target)]
    log.write(json.dumps([kept, query]) + "\n")
if os.environ.get("FIXTURE_FAIL", "\0") in query:
    print("synthetic downloader failure", file=sys.stderr)
    sys.exit(1)
path = os.path.join(output, query.replace("/", "_") + ".wav")
with wave.open(path, "wb") as audio:
    audio.setnchannels(1)
    audio.setsampwidth(2)
    audio.setframerate(8000)
    audio.writeframes(b"\0\0" * 400)
emit(type="phase_start", phase="search", message="Searching for " + query, step=1, total_steps=4, percent=0)
emit(type="candidate_selected", candidate={"title": query, "source": "youtube", "duration": 420.0, "url": "https://example.invalid/a"})
emit(type="phase_start", phase="download", message="Downloading", step=2, total_steps=4, percent=25)
emit(type="progress", phase="download", percent=50, message="half")
emit(type="complete", percent=100, result={"path": path, "duration_seconds": 0.05, "bandwidth_hz": 19500,
     "bandwidth_rating": "Great", "suggested_gain_db": -1.5, "title": "First", "artist": "Ada",
     "album": "Fixture", "cover_art": True})
'''

YT_DLP = r'''#!/bin/sh
if [ "${1:-}" = --version ]; then echo 2026.01.01; exit 0; fi
case "$*" in
    *broken11111*) echo "WARNING: noise" >&2; echo "ERROR: synthetic extractor failure" >&2; exit 1 ;;
    *chatter1111*) printf '%s\n' '{"title":"Chatter","comments":[{"text":"nice"}]}' ;;
    *) printf '%s\n' '{"title":"Comment Set","comments":[{"text":"00:00 Ada - First\n05:23 Lin - Second\n10:42 Jo - Third","like_count":3}]}' ;;
esac
'''


class Fixtures(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body, status=200):
        self.send_response(status)
        self.send_header("Content-Type", "text/html" if body.startswith("<") else "application/json")
        self.send_header("Content-Length", str(len(body.encode())))
        self.end_headers()
        self.wfile.write(body.encode())

    def do_GET(self):
        self.reply(PAGES[self.path]) if self.path in PAGES else self.reply("missing", 404)

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        extraction = EXTRACTION | ({"found": False} if request["model"] == "none" else {})
        self.reply(json.dumps({"model": request["model"], "done": True, "created_at": "2026-01-01T00:00:00Z",
                               "message": {"role": "assistant", "content": json.dumps(extraction)}}))


def stubs(root):
    binaries = root / "bin"
    binaries.mkdir()
    for name, script in (("fetch-track", FETCH_TRACK), ("yt-dlp", YT_DLP),
                         ("ffmpeg", "#!/bin/sh\necho 'ffmpeg version 7.0'\n"),
                         ("ffprobe", "#!/bin/sh\necho 'ffprobe version 7.0'\n")):
        (binaries / name).write_text(script)
        (binaries / name).chmod(0o755)
    (binaries / "python3").symlink_to(sys.executable)
    return binaries


def normalise(text, root, base):
    text = text.replace(os.path.realpath(root), "$ROOT").replace(str(root), "$ROOT").replace(base, "$BASE")
    text = re.sub(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)", "$TIME", text)
    text = re.sub(r'("job_id":\s*)"[0-9a-f]+"', r'\1"$JOB"', text)
    return text.replace("$ROOT//", "$ROOT/")


def execute(binary, base, scenario):
    """Run a scenario's commands in one fresh directory and describe what happened."""
    with TemporaryDirectory(prefix="fetch-mix-pipeline.") as temporary:
        root = Path(temporary)
        binaries = stubs(root)
        work = root / "work"
        work.mkdir()
        env = {"PATH": f"{binaries}:/usr/bin:/bin", "HOME": str(root), "XDG_DATA_HOME": str(root / "data"),
               "XDG_CACHE_HOME": str(root / "cache"), "TMPDIR": os.environ.get("TMPDIR", "/tmp"), "LC_ALL": "C",
               "NO_PROXY": "127.0.0.1", "COLUMNS": "100", "FIXTURE_LOG": str(root / "downloads.log")}
        steps = []
        for arguments, extra in scenario:
            settings = {key: value.replace("$BASE", base) for key, value in extra.items()}
            words = [word.replace("$BASE", base) for word in arguments]
            done = subprocess.run([*WRAP, binary, *words], cwd=work, env=env | settings, capture_output=True,
                                  text=True, stdin=subprocess.DEVNULL, timeout=60)
            steps.append((done.returncode, normalise(done.stdout, root, base), normalise(done.stderr, root, base)))
        files = {}
        for path in sorted(work.rglob("*")):
            name = str(path.relative_to(work))
            if path.is_file():
                files[name] = (normalise(path.read_text(), root, base) if path.suffix in (".json", ".m3u")
                               else path.stat().st_size)
            else:
                files[name] = "directory"
        log = root / "downloads.log"
        return {"steps": steps, "files": files,
                "downloads": normalise(log.read_text(), root, base) if log.exists() else ""}


def scenarios():
    model = {"OLLAMA_HOST": "$BASE"}
    none = model | {"OLLAMA_MODEL": "none"}
    modes = (([], {}), ([], {"AGENT": "1"}), (["--json"], {}), (["--verbose"], {}))
    for flags, env in modes:
        label = " ".join([*flags, *env]) or "human"
        for page in ("two-set", "long-set", "plain-set"):
            yield f"{label}: preview {page}", [(["--no-cache", "--dry-run", *flags, f"$BASE/{page}"], env)]
            yield f"{label}: download {page}", [(["--no-cache", *flags, "-o", "mix", f"$BASE/{page}"], env)]
        yield f"{label}: resume", [
            (["--no-cache", *flags, "-o", "mix", "$BASE/two-set"], env | {"FIXTURE_FAIL": "Second"}),
            (["--no-cache", *flags, "-o", "mix", "$BASE/two-set"], env),
            (["--no-cache", *flags, "-o", "mix", "$BASE/two-set"], env),
        ]
        yield f"{label}: all fail", [(["--no-cache", *flags, "$BASE/two-set"], env | {"FIXTURE_FAIL": " - "})]
        yield f"{label}: model page", [(["--no-cache", "--dry-run", *flags, "$BASE/plain-set"], env | model)]
        yield f"{label}: comments", [(["youtube", "abc123-De_f", "--no-cache", "--dry-run", *flags], env | model)]
        yield f"{label}: comments download", [(["youtube", "abc123-De_f", "--no-cache", *flags, "-o", "mix"], env | model)]
        yield f"{label}: list", [(["--list-candidates", *flags, "$BASE/two-set"], env)]
        for page in ("empty", "missing"):
            yield f"{label}: {page} page", [(["--no-cache", *flags, f"$BASE/{page}"], env)]
        for video, extra in (("abc123-De_f", {}), ("abc123-De_f", none), ("chatter1111", model), ("broken11111", model)):
            yield (f"{label}: comments failure {video} {' '.join(extra.values())}",
                   [(["youtube", video, "--no-cache", "--dry-run", *flags], env | extra)])
        for target in ("stdout", "stderr"):
            yield f"{label}: events to {target}", [
                (["--no-cache", *flags, "--progress-target", target, "-o", "mix", "$BASE/two-set"], env)]
        yield f"{label}: events for a partial run", [
            (["--no-cache", *flags, "--progress-target", "stderr", "-o", "mix", "$BASE/two-set"],
             env | {"FIXTURE_FAIL": "Second"})]
        yield f"{label}: passthrough flags", [
            (["--no-cache", "--skip-verify", "--skip-metadata", "-s", "bandcamp", *flags, "-o", "mix", "$BASE/two-set"], env)]
        yield f"{label}: dependencies", [(["deps", "verify", *flags], env)]


def report(name, expected, actual):
    print(f"--- {name}")
    for key in ("steps", "files", "downloads"):
        if expected[key] != actual[key]:
            print(f"  released {key}: {json.dumps(expected[key])[:1800]}")
            print(f"  blood    {key}: {json.dumps(actual[key])[:1800]}")


def main():
    released, blood = (str(Path(value).resolve()) for value in sys.argv[1:3])
    with ThreadingTCPServer(("127.0.0.1", 0), Fixtures) as server:
        server.daemon_threads = True
        worker = Thread(target=server.serve_forever)
        worker.start()
        base = f"http://127.0.0.1:{server.server_address[1]}"
        total = different = 0
        try:
            for name, scenario in scenarios():
                expected = execute(released, base, scenario)
                actual = execute(blood, base, scenario)
                total += 1
                if expected != actual:
                    different += 1
                    report(name, expected, actual)
        finally:
            server.shutdown()
            worker.join()
    print(f"{total} runs, {different} differences")
    sys.exit(1 if different else 0)


if __name__ == "__main__":
    main()

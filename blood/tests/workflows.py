"""Exercise the Blood CLI with synthetic search, web, model and comment fixtures."""

from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
from socketserver import ThreadingTCPServer
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Event, Thread
import time
from urllib.parse import parse_qs, urlsplit


FIXTURE_KEY = "synthetic-api-key"
SET_NAMES = ["First Fixture", "Second Fixture"]
MODEL_RESULT = {
    "found": True,
    "commentId": "",
    "tracks": [{"artist": "AI Fixture", "title": "Extracted", "timestamp": "02:30"}],
    "skippedItems": [{"rawText": "Spoken intro", "timestamp": "00:00", "reason": "speech"}],
}


class Fixtures(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def send(self, data, status=200):
        body = data.encode() if isinstance(data, str) else json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def stall(self):
        # Deliver a partial body so cancellation must interrupt response reads.
        self.send_response(200)
        self.send_header("Content-Length", "100")
        self.end_headers()
        self.wfile.write(b"{")
        self.wfile.flush()
        self.server.stalled.set()
        self.server.release.wait(timeout=15)

    def do_GET(self):
        self.server.gets.append(self.path)
        split = urlsplit(self.path)
        if split.path == "/w/api.php":
            query = parse_qs(split.query)["srsearch"]
            if query == ["stalled fixture"]:
                self.stall()
                return
            if query in (["mirror fixture"], ["fallback fixture"]):
                self.send({}, 503)
                return
            assert parse_qs(split.query) == {
                "action": ["query"], "list": ["search"], "srsearch": ["synthetic fixture"], "format": ["json"]
            }
            self.send({"query": {"search": [{"title": title} for title in SET_NAMES]}})
        elif split.path == "/w/index.php":
            params = parse_qs(split.query)
            assert params["action"] == ["raw"]
            title = params["title"][0].replace("_", " ")
            if title == "Stalled Fixture":
                self.stall()
                return
            if title == "Raw Fallback":
                self.send({}, 502)
                return
            assert title in SET_NAMES
            self.send(f"Tracklist\nAda - {title}\nLin - Closer")
        elif self.path in ("/w/First_Fixture", "/w/Second_Fixture", "/w/Raw_Fallback", "/page"):
            title = self.path.rsplit("/", 1)[1].replace("_", " ")
            self.send(f'<h1>Tracklist</h1><p>Ada - {title} “quoted” \\ path</p><p>Lin - Closer</p>')
        elif self.path == "/stall":
            self.stall()
        elif self.path == "/large-page":
            self.send("<h1>Tracklist</h1><p>Ada - First</p><p>" + "x" * (512 * 1024) + "</p>")
        elif split.path == "/mirror/stalled":
            self.stall()
        elif split.path == "/mirror/working":
            self.send([{"title": {"rendered": "Mirror Fixture"}, "link": self.server.base + "/page"}])
        elif self.path.startswith("/redirect/"):
            remaining = int(self.path.rsplit("/", 1)[1])
            self.send_response(302)
            self.send_header("Location", f"/redirect/{remaining - 1}" if remaining else "/page")
            self.end_headers()
        elif self.path == "/missing-page":
            self.send_response(404)
            self.end_headers()
        elif self.path == "/offline-page":
            self.send_response(503, 'Offline for "maintenance"')
            self.end_headers()
        elif self.path == "/redirect-to-error":
            self.send_response(302)
            self.send_header("Location", "/offline-page")
            self.end_headers()
        elif self.path == "/redirect-with-credentials":
            self.send_response(302)
            self.send_header("Location", self.server.base.replace("://", f"://fixture:{FIXTURE_KEY}@") + "/missing-page")
            self.end_headers()
        elif self.path == "/early-hints":
            self.send_response_only(103)
            self.send_header("Link", '</fixture>; rel="preload"')
            self.end_headers()
            self.send("<h1>Tracklist</h1><p>Ada - First</p><p>Lin - Closer</p>")
        elif self.path == "/oversized":
            try:
                self.send("<h1>Tracklist</h1><p>Ada - First</p>" + " " * (8 * 1024 * 1024))
            except (BrokenPipeError, ConnectionResetError):
                pass
        else:
            self.send({}, 404)

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers.get("Authorization"), request))
        model = request["model"]
        if model == "stall":
            self.stall()
            return
        if model == "failure":
            self.send({"error": FIXTURE_KEY}, 502)
            return
        if model == "malformed":
            self.send({"choices": [{"message": {"content": "not JSON"}}]})
            return
        extracted = dict(MODEL_RESULT)
        if model in ("comments", "unknown-comment"):
            extracted["commentId"] = "1" if model == "comments" else "99"
        if model == "not-found":
            extracted["found"] = False
        message = {"content": json.dumps(extracted)}
        self.send({"message": message} if self.path == "/api/chat"
                  else {"choices": [{"message": message}]})


@contextmanager
def fixture_environment():
    curl = shutil.which("curl")
    assert curl
    with TemporaryDirectory(prefix="fetch-mix-blood-workflows.") as root:
        with ThreadingTCPServer(("127.0.0.1", 0), Fixtures) as server:
            server.daemon_threads = True
            server.calls = []
            server.gets = []
            server.stalled = Event()
            server.release = Event()
            worker = Thread(target=server.serve_forever)
            worker.start()
            try:
                base = f"http://127.0.0.1:{server.server_address[1]}"
                server.base = base
                wrapper = Path(root, "curl")
                wrapper.write_text("""#!/bin/sh
printf '%s\\n' "$$" >> "$HOME/curl-pids"
for arg do
    shift
    case "$arg" in
        --config)
            if [ -n "$FIXTURE_STALL_CONFIG" ]; then
                exec "$FIXTURE_CURL" --disable --silent -- "$FIXTURE_BASE/stall"
            fi
            ;;
        https://www.mixesdb.com/w/*)
            arg="$FIXTURE_BASE/w/${arg#*/w/}"
            ;;
        "$FIXTURE_BASE"/*) ;;
        https://www.openingtrack.com/*mirror*fixture*)
            arg="$FIXTURE_BASE/mirror/stalled"
            ;;
        https://tracklist.club/*mirror*fixture*|https://www.openingtrack.com/*fallback*fixture*)
            arg="$FIXTURE_BASE/mirror/working"
            ;;
        http://*|https://*) exit 77 ;;
    esac
    set -- "$@" "$arg"
done
exec "$FIXTURE_CURL" "$@"
""")
                wrapper.chmod(0o755)
                video = Path(root, "yt-dlp")
                info = json.dumps({
                    "title": "Video Fixture",
                    "formats": [{"url": "https://example.invalid/private-media"}],
                    "comments": [
                        {"text": "00:00 Ada - One\n05:23 Lin - Two\n10:42 Jo - Three", "like_count": 2},
                        {"text": "Ada / First\nLin / Second\nJo / Third"},
                    ],
                })
                video.write_text(f"""#!/bin/sh
if [ "$1" = --version ]; then
    printf '%s\\n' 2025.07.01
else
    printf '%s\\n' '{info}'
fi
""")
                video.chmod(0o755)
                clean_env = {
                    "PATH": os.pathsep.join([root, "/usr/bin", "/bin"]),
                    "HOME": root,
                    "XDG_DATA_HOME": root,
                    "FIXTURE_BASE": base,
                    "FIXTURE_CURL": curl,
                    "NO_PROXY": "127.0.0.1",
                }
                yield base, clean_env, server
            finally:
                server.release.set()
                server.shutdown()
                worker.join()


def assert_cancelled(cli, args, env, server, signum):
    home = Path(env["HOME"])
    log = home / "curl-pids"
    previous = len(log.read_text().splitlines()) if log.exists() else 0
    server.stalled.clear()
    with subprocess.Popen([cli, *args], env=env, cwd=home, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as process:
        try:
            assert server.stalled.wait(timeout=5), "request did not reach the fixture"
            process.send_signal(signum)
            started = time.monotonic()
            stdout, stderr = process.communicate(timeout=2)
            assert process.returncode == 130, (process.returncode, stdout, stderr)
            assert json.loads(stdout) == {"status": "error", "error": "cancelled"}, stdout
            pids = log.read_text().splitlines()[previous:]
            assert pids, "the fixture curl never started"
            for pid in pids:
                assert process_status(pid) == "", f"curl {pid} was not reaped"
            print(f"{signum.name}: {args[-1]} cancelled in {time.monotonic() - started:.3f}s")
        finally:
            if process.poll() is None:
                process.kill()
            if log.exists():
                for pid in log.read_text().splitlines()[previous:]:
                    if process_status(pid).split("/")[-1] == "curl":
                        try:
                            os.kill(int(pid), signal.SIGKILL)
                        except ProcessLookupError:
                            pass


def process_status(pid):
    return subprocess.run(["ps", "-o", "comm=", "-p", pid], capture_output=True,
                          text=True, timeout=2).stdout.strip()


def verify_cancellation(cli):
    with fixture_environment() as (base, clean_env, server):
        home = Path(clean_env["HOME"])
        output = home / "planned"
        cache = home / ".tmp"
        env = clean_env | {"FETCH_MIX_DEV": "1"}
        hosted = env | {"LITELLM_BASE_URL": base, "LITELLM_KEY": FIXTURE_KEY}
        args = ["--json", "--dry-run", "--out-dir", str(output)]
        for signum in (signal.SIGINT, signal.SIGTERM):
            for target, expected in [
                (base + "/stall", ["/stall"]),
                ("stalled fixture", ["/w/api.php"]),
                ("mirror fixture", ["/w/api.php", "/mirror/stalled"]),
                ("https://www.mixesdb.com/w/Stalled_Fixture", ["/w/index.php"]),
            ]:
                requests, calls = len(server.gets), len(server.calls)
                log = home / "curl-pids"
                attempts = len(log.read_text().splitlines()) if log.exists() else 0
                assert_cancelled(cli, [*args, target], env, server, signum)
                assert [urlsplit(path).path for path in server.gets[requests:]] == expected
                assert len(log.read_text().splitlines()) == attempts + len(expected), "unexpected fallback request"
                assert len(server.calls) == calls
                assert not output.exists() and not cache.exists()

            requests, calls = len(server.gets), len(server.calls)
            assert_cancelled(cli, [*args, "-p", "litellm", "-m", "stall", base + "/page"], hosted, server, signum)
            assert server.gets[requests:] == ["/page"]
            assert [entry[0] for entry in server.calls[calls:]] == ["/v1/chat/completions"]
            assert not output.exists()
            drop_page_cache(cache)

            requests, calls = len(server.gets), len(server.calls)
            assert_cancelled(cli, [*args, "-p", "litellm", base + "/large-page"],
                             hosted | {"FIXTURE_STALL_CONFIG": "1"}, server, signum)
            assert server.gets[requests:] == ["/large-page", "/stall"]
            assert len(server.calls) == calls
            assert not output.exists()
            drop_page_cache(cache)

            calls = len(server.calls)
            assert_cancelled(cli, ["youtube", *args, "-p", "litellm", "-m", "stall", "abc123-De_f"],
                             hosted, server, signum)
            assert [entry[0] for entry in server.calls[calls:]] == ["/v1/chat/completions"]
            assert not output.exists()
            assert [entry.name[:9] for entry in cache.iterdir()] == ["yt_cache_"], "only completed comments are cached"
            for entry in cache.iterdir():
                entry.unlink()
            cache.rmdir()


def drop_page_cache(cache):
    """A fetched page is cached before extraction, so cancelling extraction keeps it."""
    entries = list(cache.iterdir())
    assert [entry.name[:7] for entry in entries] == ["scrape_"], entries
    entries[0].unlink()
    cache.rmdir()


def verify(cli):
    with fixture_environment() as (base, clean_env, server):
        calls = server.calls
        def run(*args, env=None, selection="", status=0):
            result = subprocess.run([cli, *args], input=selection, text=True,
                                    capture_output=True, env=clean_env | (env or {}), cwd=clean_env["HOME"], timeout=10)
            assert result.returncode == status, (result.returncode, result.stdout, result.stderr)
            assert FIXTURE_KEY not in result.stdout + result.stderr
            return result

        configured = {"OLLAMA_HOST": base, "OLLAMA_MODEL": "fixture-model",
                      "LITELLM_BASE_URL": base, "LITELLM_KEY": FIXTURE_KEY}
        rows = json.loads(run("models", "ls", "--json", env=configured).stdout)["providers"]
        assert len(rows) == 9
        assert rows[0]["ID"] == "ollama" and rows[0]["DefaultModel"] == "fixture-model"
        assert [row["ID"] for row in rows if row["IsDefault"]] == ["ollama"]
        assert rows[1]["Active"] and rows[1]["Status"] == "Detected"
        assert json.loads(run("providers", "show", "Google Gemini", "--json").stdout)["ID"] == "gemini"
        assert json.loads(run("ai", "inspect", "missing", "--json", status=1).stdout)["status"] == "error"
        assert "Provider" in run("ai").stdout
        assert "Usage:" in run("ai", "inspect").stdout
        assert json.loads(run("ai", "inspect", "--json", status=1).stdout)["status"] == "error"
        assert run("ai", "ls", env={"AGENT": "1"}).stdout.startswith("ollama\t")
        assert not calls

        query = ["--dry-run", "--no-cache", "synthetic fixture"]
        chosen = run(*query, "-i", selection="2\n")
        assert "Target Directory  : Second Fixture/" in chosen.stdout
        assert "Choose option (1-2) [1]" in chosen.stdout
        assert 'Selected: "Second Fixture"' in chosen.stdout
        for selection in ("", "garbage\n", "99\n"):
            assert "Target Directory  : First Fixture/" in run(*query, "-i", selection=selection).stdout
        agent = run(*query, "-i", selection="2\n", env={"AGENT": "1"})
        assert "result: 1\tFirst Fixture\n" in agent.stdout and "Choose option" not in agent.stdout + agent.stderr
        machine = run(*query, "-i", "--json", selection="2\n")
        assert json.loads(machine.stdout)["title"] == "Second Fixture"
        assert 'Selected: "Second Fixture"' in machine.stderr
        streamed = run(*query, "-i", "--progress-target", "stdout", selection="2\n")
        assert json.loads(streamed.stdout.splitlines()[-1])["type"] == "complete"
        assert 'Selected: "Second Fixture"' in streamed.stderr
        listed = json.loads(run(*query, "-i", "--list-candidates", env=configured).stdout)
        assert [entry["title"] for entry in listed["candidates"]] == SET_NAMES
        fallback = json.loads(run("--list-candidates", "fallback fixture").stdout)
        assert fallback["candidates"] == [{"title": "Mirror Fixture", "url": base + "/page"}]
        raw_fallback = run("--json", "--dry-run", "--no-cache", "https://www.mixesdb.com/w/Raw_Fallback")
        assert json.loads(raw_fallback.stdout)["tracks"][0]["title"].startswith("Raw Fallback")
        page_args = ["--json", "--dry-run", "--no-cache"]
        assert json.loads(run(*page_args, base + "/redirect/4").stdout)["status"] == "preview"
        assert json.loads(run(*page_args, base + "/early-hints").stdout)["status"] == "preview"
        for path, description, effective_path in (
            ("/missing-page", "client error (404 Not Found)", "/missing-page"),
            ("/offline-page", r'server error (503 Offline for \"maintenance\")', "/offline-page"),
            ("/redirect-to-error", r'server error (503 Offline for \"maintenance\")', "/offline-page"),
        ):
            failure = run(*page_args, base + path, status=1)
            message = f"HTTP status {description} for url ({base}{effective_path})"
            assert json.loads(failure.stdout) == {"status": "error", "error": message}, failure.stdout
        redacted = base + "/redirect-with-credentials"
        failure = run(*page_args, redacted, status=1)
        assert json.loads(failure.stdout)["error"] == f"HTTP status client error (404 Not Found) for url ({redacted})"
        assert json.loads(run(*page_args, base + "/redirect/9").stdout)["status"] == "preview"
        failure = run(*page_args, base + "/redirect/10", status=1)
        assert json.loads(failure.stdout)["error"] == f"error following redirect for url ({base}/redirect/0)"
        large = json.loads(run(*page_args, base + "/oversized").stdout)
        assert [row["artist"] for row in large["tracks"]] == ["Ada"], "a page over 8 MiB was not read whole"
        assert not calls

        page = ["--json", "--dry-run", "--no-cache", base + "/page"]
        web = json.loads(run(*page, env=configured).stdout)
        assert [(row["artist"], row["title"], row.get("timestamp")) for row in web["tracks"]] == [
            ("AI Fixture", "Extracted", "02:30")
        ]
        assert web["skipped"] == MODEL_RESULT["skippedItems"]
        path, auth, request = calls[-1]
        assert path == "/api/chat" and auth is None and request["model"] == "fixture-model"
        assert request["format"]["properties"]["tracks"]["type"] == "array"
        system, user = request["messages"]
        assert system["role"] == "system" and "quoted" not in system["content"]
        assert user["role"] == "user" and '“quoted” \\ path' in json.loads(user["content"])["content"]

        proxy = {"LITELLM_API_BASE": base + "/proxy/", "LITELLM_KEY": FIXTURE_KEY,
                 "LITELLM_MODEL": "ignored-by-cli"}
        run(*page, "-p", "litellm", "-m", "explicit-model", env=proxy)
        path, auth, request = calls[-1]
        assert path == "/proxy/v1/chat/completions" and auth == f"Bearer {FIXTURE_KEY}"
        assert request["model"] == "explicit-model"
        assert request["response_format"]["json_schema"]["strict"] is True
        custom = {"OPENAI_BASE_URL": base + "/compatible/v1", "OPENAI_API_KEY": FIXTURE_KEY}
        for model in ("failure", "malformed", "not-found"):
            result = run(*page, "-p", "custom", "-m", model, env=custom)
            assert json.loads(result.stdout)["tracks"][0]["artist"] == "Ada"
            assert "ERR:" not in result.stderr, "a failed model falls back to the local parser quietly"
        assert calls[-1][0] == "/compatible/v1/chat/completions"
        bad_endpoint = {"OPENAI_BASE_URL": "http://127.0.0.1/?fixture=query"}
        attempted = len(calls)
        explicit = run(*page, "-p", "custom", env=bad_endpoint, status=1)
        assert json.loads(explicit.stdout)["status"] == "error"
        automatic = run(*page, env=bad_endpoint)
        assert json.loads(automatic.stdout)["tracks"][0]["artist"] == "Ada"
        assert len(calls) == attempted
        unknown = run(*page, "-p", "unknown", status=1)
        assert json.loads(unknown.stdout)["status"] == "error"

        youtube = ["youtube", "abc123-De_f", "--dry-run", "--no-cache", "--json"]
        ai_video = json.loads(run(*youtube, "-m", "comments", env=configured).stdout)
        assert ai_video["title"] == "Video Fixture" and ai_video["tracks"][0]["artist"] == "AI Fixture"
        assert json.loads(calls[-1][2]["messages"][1]["content"])[0]["id"] == "1"
        offered = json.loads(calls[-1][2]["messages"][1]["content"])
        assert [comment["like_count"] for comment in offered] == [2], "only timestamped comments are offered"
        for model, message in (
            ("not-found", "AI could not identify a valid tracklist in the candidate comments"),
            ("malformed", "AI response was not the requested tracklist JSON"),
        ):
            failed = run(*youtube, "-p", "custom", "-m", model, env=custom, status=1)
            assert json.loads(failed.stdout) == {"status": "error", "error": message}, failed.stdout
        unconfigured = run(*youtube, status=1)
        assert json.loads(unconfigured.stdout)["error"].startswith("no AI provider configured; "), unconfigured.stdout

        cached_video = ["youtube", "abc123-De_f", "--dry-run", "--json"]
        cli_cache = {"FETCH_MIX_DEV": "1"}
        home = Path(clean_env["HOME"])
        cache = home / ".tmp"
        extractor = home / "yt-dlp"
        disabled = extractor.with_suffix(".disabled")
        assert json.loads(run(*cached_video, "--no-cache", "-m", "comments",
                              env=cli_cache | configured).stdout) == ai_video
        assert not cache.exists(), "bypass wrote a cache for a successful extraction"
        cold = run(*cached_video, "-m", "comments", env=cli_cache | configured)
        assert json.loads(cold.stdout) == ai_video
        extractor.rename(disabled)
        attempted = len(calls)
        warm = run(*cached_video, env=cli_cache)
        assert warm.stdout == cold.stdout, "warm YouTube cache lost the extracted tracklist"
        assert run(*cached_video, "-m", "comments", env=cli_cache | configured).stdout == cold.stdout
        assert len(calls) == attempted
        assert json.loads(run(*cached_video, "-p", "custom", env=cli_cache | bad_endpoint,
                              status=1).stdout)["status"] == "error"
        alias = json.loads(run("yt", "https://youtu.be/abc123-De_f?t=10",
                               "--dry-run", "--json", env=cli_cache).stdout)
        assert alias["tracks"] == ai_video["tracks"] and alias["skipped"] == ai_video["skipped"]
        assert alias["source_url"] == "https://youtu.be/abc123-De_f?t=10"

        resolved = cache / "yt_tracks_abc123-De_f.json"
        raw = cache / "yt_cache_abc123-De_f.json"
        assert "formats" not in raw.read_text()
        assert FIXTURE_KEY not in resolved.read_text() and base not in resolved.read_text()
        original = resolved.read_bytes()
        entry = json.loads(original)
        assert entry["videoId"] == "abc123-De_f" and entry["videoTitle"] == "Video Fixture"
        for invalid in (b"{", json.dumps(entry | {"videoId": "xyz123-De_f"}).encode(),
                        json.dumps(entry | {"tracks": []}).encode()):
            resolved.write_bytes(invalid)
            attempted = len(calls)
            repaired = run(*cached_video, "-m", "comments", env=cli_cache | configured)
            assert repaired.stdout == cold.stdout and len(calls) == attempted + 1
            assert resolved.read_bytes() == original

        bypass = run(*cached_video, "--no-cache", env=cli_cache, status=1)
        assert json.loads(bypass.stdout)["status"] == "error"
        disabled.rename(extractor)
        assert json.loads(run(*cached_video, "--no-cache", "-m", "comments",
                              env=cli_cache | configured).stdout) == ai_video
        assert resolved.read_bytes() == original

        # The released tool's records: comment ids and authors are kept, and an empty list is an answer.
        resolved.unlink()
        raw.unlink()
        extractor.write_text(extractor.read_text().replace('"like_count": 2', '"like_count": 2, "id": "Ug1", "author": "Ada Fan"'))
        run(*cached_video, "-m", "comments", env=cli_cache | configured)
        kept = json.loads(raw.read_text())["comments"][0]
        assert kept["id"] == "Ug1" and kept["author"] == "Ada Fan", kept

        resolved.unlink()
        raw.write_text(json.dumps({"title": "Empty", "comments": []}))
        extractor.rename(disabled)
        empty = run(*cached_video, env=cli_cache, status=1)
        assert json.loads(empty.stdout)["error"] == "no comments found that look like a tracklist", empty.stdout

        # A process yt-dlp leaves behind keeps the pipes open; its output is still used.
        raw.unlink()
        disabled.rename(extractor)
        script = extractor.read_text()
        extractor.write_text(script.replace("else\n", "else\n    /bin/sleep 30 &\n"))
        assert json.loads(run(*cached_video, "-m", "comments", env=cli_cache | configured).stdout) == ai_video
        extractor.write_text(script)

        # Pages are shared with the released tool through scrape_<hash>.json, whatever their source.
        shared = cache / f"scrape_{hashlib.sha256((base + '/page').encode()).hexdigest()[:16]}.json"
        cached_page = ["--json", "--dry-run", base + "/page"]
        fetched = run(*cached_page, env=cli_cache)
        assert json.loads(shared.read_text())["url"] == base + "/page"
        before = len(server.gets)
        assert run(*cached_page, env=cli_cache).stdout == fetched.stdout and len(server.gets) == before
        elsewhere = home / "scrape-entry.json"
        elsewhere.write_text(json.dumps({"url": base + "/page", "markdown": "# Tracklist\nLinked - Entry\n" + " " * (8 * 1024 * 1024)}))
        shared.unlink()
        shared.symlink_to(elsewhere)
        linked = json.loads(run(*cached_page, env=cli_cache).stdout)
        assert [row["artist"] for row in linked["tracks"]] == ["Linked"] and len(server.gets) == before, linked
        shared.unlink()

        resolved.unlink(missing_ok=True)
        raw.write_text("{")
        run(*cached_video, env=cli_cache, status=1)
        assert not resolved.exists(), "a failed extraction must not be cached"
        assert run(*cached_video, "-m", "comments", env=cli_cache | configured).stdout == cold.stdout

        cached_page = ["synthetic fixture", "--json", "--dry-run", "--candidate-url", base + "/page"]
        extracted = json.loads(run(*cached_page, env=cli_cache | configured).stdout)
        gets, posts = len(server.gets), len(calls)
        selected_page = run(*cached_page, "--sources", "youtube", env=cli_cache)
        assert json.loads(selected_page.stdout)["tracks"][0]["artist"] == "Ada"
        reparsed = json.loads(run(*cached_page, env=cli_cache).stdout)
        assert extracted["tracks"][0]["artist"] == "AI Fixture" and reparsed["tracks"][0]["artist"] == "Ada"
        assert len(server.gets) == gets and len(calls) == posts
        refreshed = json.loads(run(*cached_page, env=cli_cache | configured).stdout)
        assert refreshed == extracted and len(server.gets) == gets and len(calls) == posts + 1
        run(*cached_page, "--no-cache", env=cli_cache)
        assert len(server.gets) == gets + 1


if __name__ == "__main__":
    cli = str(Path(sys.argv[1]).resolve())
    verify(cli)
    verify_cancellation(cli)

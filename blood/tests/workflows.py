"""Exercise the Blood CLI with synthetic search, web, model and comment fixtures."""

from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler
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

    def do_GET(self):
        split = urlsplit(self.path)
        if split.path == "/w/api.php":
            assert parse_qs(split.query) == {
                "action": ["query"], "list": ["search"], "srsearch": ["synthetic fixture"], "format": ["json"]
            }
            self.send({"query": {"search": [{"title": title} for title in SET_NAMES]}})
        elif split.path == "/w/index.php":
            params = parse_qs(split.query)
            assert params["action"] == ["raw"]
            title = params["title"][0].replace("_", " ")
            assert title in SET_NAMES
            self.send(f"Tracklist\nAda - {title}\nLin - Closer")
        elif self.path in ("/w/First_Fixture", "/w/Second_Fixture", "/page"):
            title = self.path.rsplit("/", 1)[1].replace("_", " ")
            self.send(f'<h1>Tracklist</h1><p>Ada - {title} “quoted” \\ path</p><p>Lin - Closer</p>')
        else:
            self.send({}, 404)

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers.get("Authorization"), request))
        model = request["model"]
        if model == "stall":
            self.server.stalled.set()
            self.server.release.wait(timeout=10)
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
            server.stalled = Event()
            server.release = Event()
            worker = Thread(target=server.serve_forever)
            worker.start()
            try:
                base = f"http://127.0.0.1:{server.server_address[1]}"
                wrapper = Path(root, "curl")
                wrapper.write_text("""#!/bin/sh
for arg do
    case "$arg" in
        https://www.mixesdb.com/w/*)
            exec "$FIXTURE_CURL" --disable --fail --silent -- "$FIXTURE_BASE/w/${arg#*/w/}"
            ;;
        "$FIXTURE_BASE"/*) ;;
        http://*|https://*) exit 77 ;;
    esac
done
exec "$FIXTURE_CURL" "$@"
""")
                wrapper.chmod(0o755)
                video = Path(root, "yt-dlp")
                info = json.dumps({
                    "title": "Video Fixture",
                    "comments": [
                        {"text": "Track order:\nAda / First\nLin / Second\nJo / Third", "like_count": 2},
                        {"text": "Ada - One\nLin - Two\nJo - Three"},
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


def verify(cli):
    with fixture_environment() as (base, clean_env, server):
        calls = server.calls
        def run(*args, env=None, selection="", status=0):
            result = subprocess.run([cli, *args], input=selection, text=True,
                                    capture_output=True, env=clean_env | (env or {}), timeout=10)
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
        assert chosen.stdout.startswith("Second Fixture\n")
        assert "Choose option (1-2) [1]" in chosen.stderr
        assert "Selected: Second Fixture" in chosen.stderr
        for selection in ("", "garbage\n", "99\n"):
            assert run(*query, "-i", selection=selection).stdout.startswith("First Fixture\n")
        agent = run(*query, "-i", selection="2\n", env={"AGENT": "1"})
        assert "First Fixture" in agent.stdout and agent.stderr == ""
        machine = run(*query, "-i", "--json", selection="2\n")
        assert json.loads(machine.stdout)["title"] == "First Fixture" and machine.stderr == ""
        streamed = run(*query, "-i", "--progress-target", "stdout", selection="2\n")
        assert json.loads(streamed.stdout.splitlines()[-1])["type"] == "complete"
        assert "Selected: Second Fixture" in streamed.stderr
        listed = json.loads(run(*query, "-i", "--list-candidates", env=configured).stdout)
        assert [entry["title"] for entry in listed["candidates"]] == SET_NAMES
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
            assert result.stderr == ""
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
        local_video = json.loads(run(*youtube, "-m", "unknown-comment", env=configured).stdout)
        assert [track["title"] for track in local_video["tracks"]] == ["One", "Two", "Three"]

        with subprocess.Popen([cli, *page, "-m", "stall"], env=clean_env | configured,
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True) as process:
            try:
                assert server.stalled.wait(timeout=5)
                process.send_signal(signal.SIGINT)
                stdout, stderr = process.communicate(timeout=5)
                assert process.returncode == 130, (process.returncode, stdout, stderr)
                assert json.loads(stdout)["status"] == "error"
            finally:
                if process.poll() is None:
                    process.kill()
                server.release.set()


if __name__ == "__main__":
    verify(str(Path(sys.argv[1]).resolve()))

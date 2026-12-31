#!/bin/sh
set -eu

cli=${1:-./fetch_mix_cli}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/fetch-mix-blood.XXXXXXXX")
server=
cleanup() {
    if [ -n "$server" ]; then
        kill "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    fi
    rm -r -- "$tmp"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# A provider configured in the caller's environment would receive fixture content.
unset ANTHROPIC_API_KEY DEEPSEEK_API_KEY GEMINI_API_KEY GROQ_API_KEY LITELLM_API_BASE LITELLM_API_KEY \
    LITELLM_BASE_URL LITELLM_KEY LITELLM_MODEL LITELLM_URL OLLAMA_HOST OLLAMA_MODEL OLLAMA_URL \
    OPENAI_API_KEY OPENAI_BASE_URL OPENROUTER_API_KEY

AGENT=0 COLUMNS=96 "$cli" --help >"$tmp/root-help"
grep -Fq 'youtube [url-or-id]...' "$tmp/root-help"
grep -Fq 'completion <shell>' "$tmp/root-help"
grep -Fxq 'Use "fetch-mix [command] --help" for more information about a command.' "$tmp/root-help"
AGENT=0 COLUMNS=96 "$cli" ai --help >"$tmp/ai-help"
grep -Fq 'inspect [provider]' "$tmp/ai-help"
grep -Fxq 'Use "fetch-mix ai [command] --help" for more information about a command.' "$tmp/ai-help"

printf '<h1>Tracklist</h1><p>[00:00] Ada - First</p><p>[05:23] Lin - Second</p>\n' > "$tmp/loopback-set.html"
python3 - "$tmp" <<'PY' &
import functools
import http.server
from pathlib import Path
from socketserver import ThreadingTCPServer
import sys

root = Path(sys.argv[1])
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(root))
with ThreadingTCPServer(("127.0.0.1", 0), handler) as server:
    server.daemon_threads = True
    (root / "port").write_text(str(server.server_address[1]))
    server.serve_forever()
PY
server=$!
attempts=0
while [ ! -s "$tmp/port" ]; do
    attempts=$((attempts + 1))
    [ "$attempts" -lt 50 ] || exit 1
    sleep 0.1
done
url=http://127.0.0.1:$(cat "$tmp/port")/loopback-set.html

"$cli" --json --no-cache --dry-run --out-dir "$tmp/preview" "$url" > "$tmp/preview.json"
[ ! -e "$tmp/preview" ]
jq -e --arg url "$url" '.status == "preview" and .source_url == $url and
    [.tracks[] | [.artist, .title, .timestamp, .status]] ==
    [["Ada", "First", "00:00", "planned"], ["Lin", "Second", "05:23", "planned"]]' "$tmp/preview.json" >/dev/null

mkdir "$tmp/bin"
# Sends one line to the progress destination the parent asked for, as fetch-track does.
cat > "$tmp/bin/emit-event" <<'FIXTURE'
#!/usr/bin/env python3
import os
import socket
import sys

target, text = sys.argv[1], sys.argv[2]
# A line too long for an argument arrives on stdin.
line = ((sys.stdin.read() if text == "-" else text) + "\n").encode()
if target.startswith("unix://"):
    with socket.socket(socket.AF_UNIX) as peer:
        peer.connect(target[len("unix://"):])
        peer.sendall(line)
elif target.startswith("tcp://"):
    host, port = target[len("tcp://"):].rsplit(":", 1)
    with socket.create_connection((host, int(port))) as peer:
        peer.sendall(line)
elif target.startswith("fd://"):
    os.write(int(target[len("fd://"):]), line)
else:
    os.write(1 if target == "stdout" else 2, line)
FIXTURE
chmod +x "$tmp/bin/emit-event"
cat > "$tmp/bin/fetch-track" <<'FIXTURE'
#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then
    printf '1.20.0\n'
    exit 0
fi
output=
target=stderr
while [ "$#" -gt 0 ]; do
    case "$1" in
        --out-dir) output=$2; shift 2 ;;
        --progress-target) target=$2; shift 2 ;;
        --) shift; break ;;
        *) shift ;;
    esac
done
[ "$#" -eq 1 ]
printf '%s\n' "$1" >> "$FETCH_MIX_FIXTURE_LOG"
if [ "${FETCH_MIX_CANCEL_READY:-}" ] && [ "$1" = 'Lin - Second' ]; then
    FIXTURE_TARGET=$target exec python3 -c '
import os
import json
from pathlib import Path
import subprocess
import time

with subprocess.Popen(["sleep", "4"]) as grandchild:
    message = "fixture transfer" + "x" * int(os.environ.get("FETCH_MIX_CANCEL_FILL", "0"))
    line = json.dumps(dict(type="progress", phase="download", percent=25, message=message))
    # The parent stops reading under backpressure, so the send must not delay readiness.
    emitter = subprocess.Popen(["emit-event", os.environ["FIXTURE_TARGET"], "-"], stdin=subprocess.PIPE, text=True)
    emitter.stdin.write(line)
    emitter.stdin.close()
    Path(os.environ["FETCH_MIX_CANCEL_READY"]).write_text(f"{os.getpid()} {grandchild.pid}")
    time.sleep(4)
'
fi
if [ "$1" = 'Lin - Second' ] && [ "${FETCH_MIX_FAIL_SECOND:-0}" = 1 ]; then
    printf 'synthetic downloader failure\n' >&2
    exit 1
fi
test -n "$output"
ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'sine=frequency=440:duration=0.05' "$output/$1.wav"
emit-event "$target" "$(jq -cn --arg path "$output/$1.wav" '{"type":"complete","result":{"path":$path,"duration_seconds":0.05,"bandwidth_hz":22050,"bandwidth_rating":"fixture"}}')"
FIXTURE
cat > "$tmp/bin/yt-dlp" <<'FIXTURE'
#!/bin/sh
test "${1:-}" = --version && printf '2026.01.01\n'
FIXTURE
chmod +x "$tmp/bin/fetch-track" "$tmp/bin/yt-dlp"
export PATH="$tmp/bin:$PATH"
export FETCH_MIX_FIXTURE_LOG="$tmp/fixture.log"
export FETCH_MIX_FAIL_SECOND=1
if "$cli" --json --no-cache --out-dir "$tmp/mix" "$url" > "$tmp/partial.json"; then
    exit 1
fi
jq -e '.status == "partial" and [.tracks[].status] == ["completed", "failed"]' "$tmp/partial.json" >/dev/null
test -s "$tmp/mix/01 - Ada - First.wav"
test ! -e "$tmp/mix/02 - Lin - Second.wav"
export FETCH_MIX_FAIL_SECOND=0
"$cli" --json --no-cache --out-dir "$tmp/mix" "$url" > "$tmp/complete.json"
jq -e '.status == "success" and [.tracks[].status] == ["completed", "completed"]' "$tmp/complete.json" >/dev/null
jq -e '.[ "tracks" ][1].bandwidthHz == 22050' "$tmp/mix/mix_manifest.json" >/dev/null
printf '%s\n' 'Ada - First' 'Lin - Second' 'Lin - Second' > "$tmp/expected.log"
cmp "$tmp/expected.log" "$tmp/fixture.log"
printf '%s\n' '#EXTM3U' '#EXTINF:-1,Ada - First' '01 - Ada - First.wav' '#EXTINF:-1,Lin - Second' '02 - Lin - Second.wav' > "$tmp/expected.m3u"
cmp "$tmp/expected.m3u" "$tmp/mix/playlist.m3u"

"$cli" --no-cache --dry-run --progress-target fd://3 --out-dir "$tmp/preview" "$url" 3>"$tmp/events.ndjson" >"$tmp/preview-human.txt"
jq -e -s 'map(.sequence) == [1,2,3,4,5,6] and
    (map(.job_id) | unique | length == 1)' "$tmp/events.ndjson" >/dev/null
jq -e -s 'last | .type == "complete" and .percent == 100 and .summary.total_tracks == 2' "$tmp/events.ndjson" >/dev/null
jq -e -s 'map(select(.type == "track_start") | .track.status) == ["planned", "planned"]' "$tmp/events.ndjson" >/dev/null

python3 - "$cli" "$tmp" "$url" <<'PY'
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

cli, temporary, url = sys.argv[1:]
root = Path(temporary)
for signum in (signal.SIGINT, signal.SIGTERM):
    output = root / signum.name
    ready = root / f"{signum.name}.ready"
    events = root / f"{signum.name}.ndjson"
    env = dict(os.environ, FETCH_MIX_CANCEL_READY=str(ready))
    with events.open("w") as stream, subprocess.Popen(
        [cli, "--json", "--no-cache", "--progress-target", "stderr", "--out-dir", output, url],
        env=env, stdout=subprocess.PIPE, stderr=stream, text=True,
    ) as process:
        deadline = time.monotonic() + 3
        while not ready.exists() or "fixture transfer" not in events.read_text():
            assert process.poll() is None and time.monotonic() < deadline, events.read_text()
            time.sleep(0.02)
        process.send_signal(signum)
        stdout, _ = process.communicate(timeout=2)
        assert process.returncode == 130, (process.returncode, stdout, events.read_text())
    result = json.loads(stdout)
    assert (result["status"], result["error"]) == ("error", "cancelled"), result
    assert [track["status"] for track in result["tracks"]] == ["completed", "pending"], result
    with (output / "mix_manifest.json").open() as manifest:
        assert [track["status"] for track in json.load(manifest)["tracks"]] == ["completed", "pending"]
    assert (output / "01 - Ada - First.wav").is_file() and not list(output.glob(".fetch-mix-track*"))
    # Narration shares stderr with the events.
    records = [json.loads(line) for line in events.read_text().splitlines() if line.startswith("{")]
    forwarded, = (record for record in records if record.get("message") == "fixture transfer")
    assert forwarded["track"]["index"] == 2 and forwarded["percent"] == 65.625, forwarded
    assert records[-1]["type"] == "error" and "track" not in records[-1], records[-1]
    for pid in ready.read_text().split():
        status = subprocess.run(["ps", "-o", "stat=", "-p", pid], capture_output=True, text=True).stdout.strip()
        assert not status or status.startswith("Z"), (pid, status)

ready = root / "backpressure.ready"
output = root / "backpressure"
env = dict(os.environ, FETCH_MIX_CANCEL_READY=str(ready), FETCH_MIX_CANCEL_FILL=str(900 * 1024))
reader, writer = os.pipe()
try:
    with subprocess.Popen(
        [cli, "--json", "--no-cache", "--progress-target", f"fd://{writer}", "--out-dir", output, url],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, pass_fds=(writer,),
    ) as process:
        deadline = time.monotonic() + 3
        while not ready.exists():
            assert process.poll() is None and time.monotonic() < deadline
            time.sleep(0.02)
        # Keep the progress pipe full while shutting down the active downloader.
        time.sleep(0.1)
        process.send_signal(signal.SIGTERM)
        stdout, stderr = process.communicate(timeout=3)
        assert process.returncode == 130, (process.returncode, stdout, stderr)
        assert json.loads(stdout)["error"] == "cancelled"
finally:
    os.close(reader)
    os.close(writer)
PY

cat > "$tmp/bin/yt-dlp" <<'FIXTURE'
#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then
    printf '2026.01.01\n'
    exit 0
fi
case " $* " in
    *' --skip-download '*) ;;
    *) exit 1 ;;
esac
jq -cn '{title: "Comment Set", comments: [{text: "[00:00] Ada - First\n[05:23] Lin - Second\n[10:42] Jo - Third", like_count: 22}]}'
FIXTURE
chmod +x "$tmp/bin/yt-dlp"
# Comment extraction needs an AI provider; tests/workflows.py covers the configured case.
if "$cli" youtube --json --no-cache --dry-run --out-dir "$tmp/preview" abc123-De_f >"$tmp/video.json"; then
    exit 1
fi
jq -e '.status == "error" and (.error | startswith("no AI provider configured"))' "$tmp/video.json" >/dev/null
test ! -e "$tmp/preview"

if [ -n "${FETCH_MIX_NATIVE_TRACK:-}" ]; then
    "$FETCH_MIX_NATIVE_TRACK" --version
    ffmpeg -nostdin -hide_banner -loglevel error -f lavfi -i 'sine=frequency=14000:sample_rate=48000:duration=1' "$tmp/source.flac"
    export FETCH_MIX_FIXTURE_SOURCE="$tmp/source.flac"
    printf '<h1>Tracklist</h1><p>Ada - First</p>\n' > "$tmp/native-set.html"
    rm "$tmp/bin/fetch-track"
    ln -s "$FETCH_MIX_NATIVE_TRACK" "$tmp/bin/fetch-track"
    cat > "$tmp/bin/yt-dlp" <<'NATIVE_FIXTURE'
#!/bin/sh
set -eu
mode=download
previous=
pattern=
for word in "$@"; do
    case "$word" in
        --version) printf '2026.10.01\n'; exit 0 ;;
        --dump-single-json) mode=probe ;;
        --flat-playlist) mode=search ;;
    esac
    if [ "$previous" = -o ]; then pattern=$word; fi
    previous=$word
done
case "$mode" in
    probe) printf '%s\n' '{"title":"Ada - First","artist":"Ada","duration":420,"ext":"flac"}' ;;
    search) printf '%s\n' '{"id":"fixture","title":"Ada - First","duration":420,"webpage_url":"https://example.invalid/audio"}' ;;
    download)
        test -n "$pattern"
        file=${pattern%/*}/Ada\ -\ First.flac
        cp "$FETCH_MIX_FIXTURE_SOURCE" "$file"
        printf '__FETCH_PATH__"%s"\n' "$file"
        ;;
esac
NATIVE_FIXTURE
    chmod +x "$tmp/bin/yt-dlp"
    mkdir "$tmp/native-home" "$tmp/native-data" "$tmp/native-cache"
    HOME="$tmp/native-home" XDG_DATA_HOME="$tmp/native-data" XDG_CACHE_HOME="$tmp/native-cache" \
        "$cli" --json --no-cache --skip-verify --skip-metadata --sources youtube --out-dir "$tmp/native" \
        "http://127.0.0.1:$(cat "$tmp/port")/native-set.html" >"$tmp/native.json"
    jq -e '.status == "success" and (.tracks | length) == 1 and .tracks[0].status == "completed"' "$tmp/native.json" >/dev/null
    cmp "$tmp/source.flac" "$tmp/native/01 - Ada - First.flac"
    ffprobe -v error -show_entries stream=codec_name -of csv=p=0 "$tmp/native/01 - Ada - First.flac" | grep -qx flac
fi

old_pwd=$PWD
case "$cli" in
    /*) absolute_cli=$cli ;;
    *) absolute_cli=$old_pwd/$cli ;;
esac
cd "$tmp"
FETCH_MIX_DEV=1 "$absolute_cli" --dry-run --json "$url" >"$tmp/first.json"
kill "$server"
wait "$server" 2>/dev/null || true
server=
FETCH_MIX_DEV=1 "$absolute_cli" --dry-run --json "$url" >"$tmp/cached.json"
cmp "$tmp/first.json" "$tmp/cached.json"
if FETCH_MIX_DEV=1 "$absolute_cli" --no-cache --dry-run --json "$url" >"$tmp/uncached.json"; then
    exit 1
fi
jq -e '.status == "error" and (.error | length) > 0' "$tmp/uncached.json" >/dev/null

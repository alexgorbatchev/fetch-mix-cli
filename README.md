Discover a DJ set's tracklist and turn it into a numbered, resumable audio playlist.

See the [Blood port README](blood/README.md) for its build, supported workflows, and cache behavior.

# What It Does

- **Discover sets:** Search MixesDB and mirror sites, or read a tracklist URL directly. 1001Tracklists addresses become searches.
- **Extract tracks:** Parse tracklists locally or with a configured AI provider, including YouTube comment extraction.
- **Download playlists:** Run `fetch-track` for each track, number verified artifacts, and save an M3U playlist and resume manifest.
- **Serve programs:** Return one JSON result with `--json`, and stream NDJSON progress to stdout, stderr, Unix/TCP sockets, or inherited Unix descriptors.
- **Manage tools:** Verify versions, install missing dependencies, and replace the executable with the latest release.

# How It Works

- Give a query, tracklist URL, or YouTube URL. Queries select the first result; `--interactive` offers a human selection prompt.
- List sources with `--list-candidates` and pass the chosen one back with `--candidate-url`.
- Preview with `--dry-run`, then download into the mix-title directory or `--out-dir`.
- Run the same tracklist into the same directory to resume completed, nonempty artifacts.

# How it Really Works

- Web discovery queries MixesDB and mirror sites; direct URLs read the supplied page. Optional AI extraction sends page content or YouTube comments to the configured provider, whose usage may incur charges. When AI fails on a page, the local parser reads it; YouTube comments require AI.
- Every track runs as a separate `fetch-track` process with streamed progress, paced by a random 1.0-2.5 second delay. On Unix each child runs in its own process group: cancellation sends it SIGTERM and sends SIGKILL only to members still running after 10 seconds, longer than fetch-track waits for its own tools, so tools such as yt-dlp can remove their temporary files. YouTube comment extraction gives yt-dlp 5 seconds. A second Ctrl-C or SIGTERM kills the running groups at once and exits. On Windows, children belong to a job that ends with fetch-mix.
- Atomic JSON manifests record complete track identity, file names, quality metrics, and failures; changed tracklists require another directory, and unreadable manifests are kept as they are.
- Cached page and extraction results live in an existing `.tmp/` or the platform cache directory. Repeat runs reuse complete artifacts and retry failed tracks; `--no-cache` disables Mix caches.
- Failed tracks do not stop the rest. Any failed download or playlist write makes the command exit 1 after the remaining tracks. Success exits 0 and cancellation exits 130.
- Text output displays home paths as `~`; JSON results and progress events carry openable paths.

# Installation

Download the archive for your platform from [GitHub Releases](https://github.com/alexgorbatchev/fetch-mix-cli/releases) and put the `fetch-mix` executable on `PATH`. Releases cover Linux, macOS, and Windows on amd64 and arm64. Contributor build instructions are in [AGENTS.md](AGENTS.md).

At runtime use `fetch-track` 1.4.0+, yt-dlp 2024.08.01+, and ffmpeg 4.4+. The track downloader additionally needs ffprobe 4.4+. YouTube comment extraction invokes yt-dlp with Node as its JavaScript runtime.

# Setup

- Check tools with `fetch-mix dependencies`. Install missing ones with `fetch-mix dependencies install`, or allow it during a run with `--auto-install`. A tool on `PATH` that meets the minimum version is used before the managed copy.
- Or install [`fetch-track`](https://github.com/alexgorbatchev/fetch-track-cli), [yt-dlp](https://github.com/yt-dlp/yt-dlp#installation) and [ffmpeg/ffprobe](https://ffmpeg.org/download.html) yourself. Install [Node](https://nodejs.org/en/download) for YouTube comment extraction.
- Web tracklists work with the local parser. YouTube comments require a configured AI provider unless extraction is cached. Use `fetch-mix ai list` and `fetch-mix ai inspect <provider>` to inspect selection without printing secrets. Configuration is in the [setup reference](skills/fetch-mix/references/setup.md).

# Quick Start

```sh
fetch-mix --dry-run "DJ set artist date"
fetch-mix --out-dir ./my-mix "DJ set artist date"
fetch-mix youtube --dry-run "https://www.youtube.com/watch?v=VIDEO_ID"
fetch-mix --json --list-candidates "DJ set artist date"
fetch-mix --json --candidate-url "https://www.mixesdb.com/w/PAGE" "DJ set artist date"
AGENT=1 fetch-mix --progress-target stdout --out-dir ./my-mix "DJ set artist date"
fetch-mix dependencies
fetch-mix self upgrade
```

Sample Output (`AGENT=1 fetch-mix ai inspect ollama`, Ollama configuration absent):

```text
provider: ollama
name: Ollama (Local)
default_model: llama3.2
env_var: OLLAMA_HOST
status: Not Detected (default: http://localhost:11434)
```

# Options & Flags

| Flag | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--json` | | false | Global; print one structured result, with diagnostics on stderr |
| `--verbose` | `-v` | false | Global; show downloader diagnostics |
| `--help` | `-h` | false | Show aligned command help |
| `--version` | | false | Root only; print raw version |
| `--interactive` | `-i` | false | Root only; choose a matching set in human mode |

`fetch-mix` and `fetch-mix youtube`:

| Flag | Short | Default | Description |
| :--- | :--- | :--- | :--- |
| `--list-candidates` | | false | List matching sets as JSON without extracting or downloading |
| `--candidate-url <url>` | | empty | Use this exact source without searching again |
| `--out-dir <path>` | `-o` | mix-title directory | Output directory |
| `--dry-run` | | false | Preview without audio writes |
| `--auto-install` | | false | Install missing tools without prompting |
| `--no-cache` | | false | Disable Mix discovery/extraction caching |
| `--sources <list>` | `-s` | youtube,soundcloud | Track search sources: youtube, soundcloud, bandcamp |
| `--skip-verify` | | false | Skip track audio-quality checks |
| `--skip-metadata` | | false | Skip cover art and tagging |
| `--llm-provider <name>` | `-p` | auto | Select AI provider |
| `--llm-model <name>` | `-m` | empty | Override provider model |
| `--progress-target <uri>` | | empty | NDJSON destination |
| `--progress-socket <uri>` | | empty | Fallback progress destination |

The [usage skill](skills/fetch-mix/SKILL.md) covers commands, aliases, JSON results, side effects, and environment precedence; [progress](skills/fetch-mix/references/progress.md) covers the event stream. `fetch-mix skill` prints the installation pointer. `--no-cache` leaves the separate downloader's cache policy unchanged.

# Go Implementation

Versions up to 2.1.5 were written in Go. The last Go revision is on the `go-legacy` branch. Manifests, caches, and JSON results are compatible. A directory that a Go version started resumes only when both versions read the same tracks: this version also reads positions and names that the Go parser left out or kept list markers in, and refuses the directory when they differ.

# License

[MIT](LICENSE), Copyright © 2026 Alex Gorbatchev.

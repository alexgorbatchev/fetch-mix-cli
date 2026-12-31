# fetch-mix in Blood

Find a DJ set tracklist, preview its entries, and build a numbered playlist. The port uses Blood 0.0.28 and the pinned command kit, progress stream, and dependency manager. Its commands, flags, help, output, exit codes, events, and written files follow the Rust CLI.

```sh
just blood setup
just blood check
just blood build
blood/bin/fetch-mix --dry-run --json https://example.com/your-tracklist
blood/bin/fetch-mix --out-dir "My DJ Set" https://example.com/your-tracklist
blood/bin/fetch-mix youtube --dry-run <VIDEO-ID>
```

Web discovery uses curl and starts with MixesDB. HTTP errors from the selected page include the status and final URL. Redirects with embedded credentials report the original URL. Provide an exact page with `--candidate-url` or use `--list-candidates` to inspect search results. Use `--interactive` (`-i`) to choose a numbered result. Empty, invalid, or closed input selects the first result. Agent and JSON modes always select the first result. YouTube mode reads comments with yt-dlp and needs a configured AI provider to pick the tracklist out of them. It does not download the video. Use `--no-cache` to bypass all tracklist cache reads and writes.

Downloads require fetch-track 1.4.0+, yt-dlp 2024.08.01+, and FFmpeg 4.4+. Each track is staged before it is published under a numbered filename. A manifest records the outcome of each track. Rerunning the same set resumes the incomplete tracks, and a changed tracklist needs a different output directory. Existing numbered files are never overwritten. The playlist uses relative filenames.

Use `AGENT=1` for compact output. The progress stream supports standard streams, Unix sockets, TCP, and inherited descriptors. Downloader events are forwarded as they arrive with the corresponding track and the mix's overall progress. Pair `--json` with a separate progress destination such as `--progress-target stderr` if a caller needs exactly one JSON document on stdout.

During a download, SIGINT or SIGTERM stops the downloader's process group, removes the current track's staging directory, and exits 130. A later run resumes from the saved manifest. The CLI caps downloader output and gives a stalled progress destination one second per event to resume reading.

## Dependencies and updates

```sh
fetch-mix dependencies verify --json
fetch-mix dependencies install
fetch-mix dependencies update fetch-track yt-dlp
fetch-mix --auto-install --out-dir "My Set" https://example.com/your-tracklist
fetch-mix self upgrade
```

A download offers to install missing or outdated tools at an interactive human
terminal. Use `--auto-install` to grant consent in advance, including in JSON
and agent modes. An install already running can finish before interruption
stops the remaining work. Dry runs and candidate listings never install tools. A cold
YouTube comment lookup needs yt-dlp, including during a dry run. A cached tracklist
or cached comments can be read without yt-dlp.

`dependencies install` installs unsatisfied tools, or the tools named on the
command line. `dependencies update` updates all required tools unless given
specific names. Both commands authorize the requested changes. Verification
tries executables on `PATH` first, then checks the fetch-mix managed directory.
Release installs use the managed directory under `XDG_DATA_HOME` or
`~/.local/share/fetch-mix/bin`. FFmpeg uses the platform's package manager.
If you override the fetch-track release source, set all three
`FETCH_TRACK_RUST_RELEASE_BASE_URL`, `FETCH_TRACK_RUST_RELEASE_OWNER`, and
`FETCH_TRACK_RUST_RELEASE_REPO` variables. The source must publish matching
`fetch-track_<version>_<os>_<arch>` archives and a `checksums.txt` manifest.
`self upgrade` reports an error in this build because it has no Blood release
channel.

## Optional AI extraction

Run `fetch-mix ai list` or `fetch-mix ai inspect <provider>` to see which
providers and models are configured. Both commands accept `--json` and show
configuration status without connecting to providers or printing API keys.
Set `--llm-provider <id>` (`-p`) to choose a provider explicitly or
`--llm-model <model>` (`-m`) to override its default model.

Provider priority, environment variable names, and defaults are in the
[setup reference](../skills/fetch-mix/references/setup.md#ai-providers).
A configured provider receives the selected page's text or multiline YouTube
comments as source data and may incur charges. For web pages, the local parser takes over if
the request fails or returns no usable tracks. YouTube extraction reports the
failure instead. For YouTube, a successful AI
extraction is cached by video ID and reused without calling yt-dlp or the AI
provider. Use `--no-cache` to re-extract with different provider settings. Web
tracklists cache scraped page text and still use the configured provider on
repeat runs. AI requests use curl with a two-minute request limit. Ollama uses
its native chat API and Anthropic uses tool output. Other providers use
OpenAI-compatible chat completions.
Model support for structured output varies.

## Differences from the Rust CLI

- Release downloads and web requests use `curl`, so installing missing tools
  needs it.
- Each track is downloaded into a private staging directory and linked into the
  output directory without overwriting, and the claim on an output directory is
  recorded under the cache directory.
- Queries naming a non-HTTP address or carrying credentials are refused.
- yt-dlp runs with `--ignore-config`, and the AI provider receives only each
  candidate comment's text and like count under a request-local ID.
- Both builds share one tracklist cache, but convert HTML pages to text
  differently. A converted page is kept as whichever build fetched it wrote it.
- `self upgrade` does not work on Windows. The repository publishes Rust
  releases, so upgrading a Blood build from the default source installs the Rust
  program.

## Testing

`FETCH_MIX_RUST_CLI="$PWD/bin/fetch-mix" just blood check` also compares a
compiled Rust binary with the Blood one, both on argument handling and on full
pipelines against loopback stubs.

The smoke tests cover dependency commands with loopback release assets and a
simulated package manager. The download fixture uses a loopback web server and
generates short tones with FFmpeg. Python 3, jq, and FFmpeg are required.

To check a compiled fetch-track against the Blood CLI, run
`FETCH_MIX_NATIVE_TRACK="$(command -v fetch-track)" just blood smoke`. The test
uses a fixture yt-dlp and generated audio.

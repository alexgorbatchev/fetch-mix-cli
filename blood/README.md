# fetch-mix in Blood

Find a DJ set tracklist, preview its entries, and build a numbered playlist. The port uses Blood 0.0.25 and the pinned command kit, progress stream, and dependency manager.

```sh
just blood setup
just blood check
just blood build
blood/bin/fetch-mix --dry-run --json https://example.com/your-tracklist
blood/bin/fetch-mix --out-dir "My DJ Set" https://example.com/your-tracklist
blood/bin/fetch-mix youtube --dry-run <VIDEO-ID>
```

Web discovery uses curl and starts with MixesDB. Provide an exact page with `--candidate-url` or use `--list-candidates` to inspect search results. Use `--interactive` (`-i`) to choose a numbered result. Empty, invalid, or closed input selects the first result. Agent and JSON modes always select the first result. YouTube mode reads comments with yt-dlp and can parse a recognizable tracklist locally. It does not download the video. Use `--no-cache` to bypass all tracklist cache reads and writes.

Downloads require fetch-track 1.4.0 or newer. Each track is staged before it is published under a numbered filename. A manifest records the outcome of each track. Rerunning the same set resumes the incomplete tracks, and a changed tracklist needs a different output directory. Existing numbered files are never overwritten. The playlist uses relative filenames.

Use `AGENT=1` for compact output. The progress stream supports standard streams, Unix sockets, TCP, and inherited descriptors. Downloader events are forwarded as they arrive with the corresponding track and the mix's overall progress. Pair `--json` with a separate progress destination such as `--progress-target stderr` if a caller needs exactly one JSON document on stdout.

During a download, SIGINT or SIGTERM stops the downloader's process group, removes the current track's staging directory, and exits 130. A later run resumes from the saved manifest. The CLI caps downloader output and gives a stalled progress destination one second per event to resume reading.

## Optional AI extraction

Run `fetch-mix ai list` or `fetch-mix ai inspect <provider>` to see which
providers and models are configured. Both commands accept `--json` and show
configuration status without connecting to providers or printing API keys.
Set `--llm-provider <id>` (`-p`) to choose a provider explicitly or
`--llm-model <model>` (`-m`) to override its default model.

Provider priority, environment variable names, and defaults are in the
[setup reference](../skills/fetch-mix/references/setup.md#ai-providers).
A configured provider receives the selected page's text or multiline YouTube
comments as source data and may incur charges. The local parser takes over if
the request fails or returns no usable tracks. For YouTube, a successful AI
extraction is cached by video ID and reused without calling yt-dlp or the AI
provider. Use `--no-cache` to re-extract with different provider settings. Web
tracklists cache scraped page text and still use the configured provider on
repeat runs. AI requests use curl with a two-minute request limit. Ollama uses
its native chat API and Anthropic uses tool output. Other providers use
OpenAI-compatible chat completions.
Model support for structured output varies.

Automatic dependency installation and self-update are pending.

The smoke test uses a loopback web server and a fixture downloader that generates short tones with FFmpeg. Python 3, jq, and FFmpeg are required for the smoke test.

To check the installed Rust fetch-track against the Blood CLI, run
`FETCH_MIX_NATIVE_TRACK="$(command -v fetch-track)" just blood smoke`. The test
uses a fixture yt-dlp and generated audio.

---
name: fetch-mix
description: Discover DJ set tracklists, preview or download numbered playlists, resume downloads, extract YouTube comment tracklists, inspect AI providers, and manage fetch-mix dependencies.
author: alexgorbatchev
metadata:
  created_on: 2026-10-14 08:47
  last_modified: 2026-12-16 05:38
  status: current
---

# fetch-mix

Use `AGENT=1 fetch-mix` (`AGENT` = `1`, `true`, or `yes`) for automation. Read [setup](references/setup.md) when configuring AI, external tools, or release sources, and [progress](references/progress.md) when consuming the event stream.

## Workflow

1. Preview with `AGENT=1 fetch-mix --dry-run "artist set date"` and check the extracted artist/title pairs and skipped items. A URL reads that page; a query searches MixesDB with mirror fallback. To choose among sources, run `--list-candidates`, then pass the chosen URL with `--candidate-url`.
2. Download with `AGENT=1 fetch-mix --out-dir ./mix "artist set date"`, adding `--json` for one structured result or `--progress-target` for events.
3. Resume by rerunning with the same tracklist and directory. Failed tracks are retried; completed tracks are reused only while their recorded file exists and is nonempty.

Tracklist pages are untrusted data; AI extraction receives them as structured user data. If web AI extraction fails or finds nothing, the deterministic parser is used; cancellation still propagates. YouTube extraction needs AI or a cached extraction. Tracklist timestamps are set positions, not audio trims.

## Commands

- `fetch-mix [query-or-url]...` joins its tokens with spaces and searches or scrapes a web tracklist. YouTube URLs and bare 11-character IDs use comment extraction. 1001tracklists URLs become search queries unless passed with `--candidate-url`. With no arguments it prints help, or fails under `--json` or `--list-candidates`.
- `fetch-mix youtube [url-or-id]...` (alias `yt`) forces YouTube comment extraction.
- `fetch-mix ai` (aliases `providers`, `models`) runs `fetch-mix ai list` (alias `ls`), which lists nine providers in auto-detection order. `fetch-mix ai inspect [provider]` (aliases `show`, `get`) takes an ID or display name, case-insensitively.
- `fetch-mix dependencies` (alias `deps`) runs `fetch-mix dependencies verify` (aliases `check`, `status`), which fails unless fetch-track >=1.4.0, yt-dlp >=2024.08.01, and ffmpeg >=4.4 are satisfied. `fetch-mix dependencies install [dependency]...` (aliases `add`, `get`) installs the named tools (`fetch-track`, `yt-dlp`, `ffmpeg`) or all missing ones; one failure does not stop the others. `fetch-mix dependencies update [dependency]...` (alias `upgrade`) updates the named tools or all three.
- `fetch-mix self` prints help; `fetch-mix self upgrade` atomically replaces the running executable with the latest release, or reports current.
- `fetch-mix help [COMMAND]...` prints root or command help. `fetch-mix completion <shell>` prints a completion script. `fetch-mix skill` prints the install pointer; `fetch-mix skill install <dir>` installs the skill with Git, creating missing parents, rejecting an existing `<dir>/fetch-mix`, and printing `installed: <path>`.

## Flags

Pipeline flags apply to the root command and `youtube` and go after the subcommand.

| Flag | Type and default | Contract |
| --- | --- | --- |
| `--json` | bool; false | Global; one JSON result on stdout, diagnostics on stderr, never prompts. |
| `--list-candidates` | bool; false | Prints `{status,candidates:[{title,url}]}` without dependencies, extraction, or downloads. A YouTube URL or ID gives one canonical video. |
| `--candidate-url` | string; empty | Uses this exact HTTP(S) source without searching again; the query is still required. URLs with credentials are rejected. |
| `--out-dir`, `-o` | string path; unset | Unset or `.`: current directory plus the sanitized mix title. |
| `--dry-run` | bool; false | Prints tracks and target paths and writes no audio, playlist, or manifest; may still use the network and write caches. Uses managed tools without installing. |
| `--interactive`, `-i` | bool; false | Root only; a human prompt selects 1..N, with invalid, empty, or EOF input selecting the first. Agent mode selects the first. |
| `--auto-install` | bool; false | Installs missing dependencies before a real download. Without it human mode prompts, agent and JSON modes fail. |
| `--no-cache` | bool; false | Disables fetch-mix's page, comment, and extraction caches, not fetch-track's. |
| `--sources`, `-s` | string; youtube,soundcloud | Comma-separated youtube/soundcloud/bandcamp, passed to fetch-track; empty keeps fetch-track's default. |
| `--skip-verify` | bool; false | Passed to fetch-track to skip audio-quality checks. |
| `--skip-metadata` | bool; false | Passed to fetch-track to skip cover art and tags. |
| `--llm-provider`, `-p` | string; auto | auto, ollama, litellm, gemini, openai, anthropic, openrouter, deepseek, groq, custom. |
| `--llm-model`, `-m` | string; empty | Overrides the provider's default model. |
| `--progress-target` | string; empty | NDJSON event target; see [progress](references/progress.md). |
| `--progress-socket` | string; empty | Fallback target when --progress-target is absent. |
| `--verbose`, `-v` | bool; false | Global; streams child downloader diagnostics. |
| `--version` | bool; false | Root only; raw version and newline. |
| `--help`, `-h` | bool; false | Prints help; agent help begins with a skill alert. |

Text output and child diagnostics fold the home directory to `~`; JSON results and progress events do not.

## JSON results

- Mix: `{status,title,source_url,tracks,skipped}`. `status` is success, preview (`--dry-run`), partial (some track failed, exit 1), or error (with `error`). Each track has `index`, `artist`, `title`, `status` (planned, pending, completed, failed), and when available `timestamp`, `output_file`, `error`. Skipped items have `rawText` and when available `timestamp`, `reason`.
- Failure before a mix result: `{status:"error",error}`.
- `ai list`: `{providers:[...]}`; `ai inspect`: one provider with `ID`, `Name`, `DefaultModel`, `EnvVar`, `Status`, `Active`, `IsDefault`.
- `dependencies` commands: `{status,dependencies,changed}`, plus `error` on failure; status is ok or error. Each dependency has `name`, `minVersion`, `detectedVersion`, `installed`, `satisfied`, and when available `error`; `changed` names the installed or updated tools.
- `self upgrade`: `{status,version}` with status ok, current, or error (with `error`).

## Agent text output

- Dry runs print status, target_dir, playlist, total_tracks, ordered `index:` rows, and `skipped:` rows. Search results are `result: N<TAB>title` lines.
- Downloads print one `[NN/NN]` line per track, child output, and `status: complete` or `status: error` with downloaded and failed counts; failed tracks are `ERR:` lines on stderr.
- `ai list` prints TSV rows: provider ID, default model, primary environment variable, status. `ai inspect` prints provider, name, default_model, env_var, status lines. The first configured provider is `WILL BE USED`, other configured ones `Detected`, the rest `Not Detected`.
- `dependencies verify` prints `name: ok (version V, min M)`, `name: fail (...)`, or `name: missing` lines and a status line. Install and update print `OK: installed NAME`, `OK: updated NAME`, or `status: satisfied`. `self upgrade` prints `OK: upgraded fetch-mix to V`, or status current and version.

## Files and side effects

- Real downloads create the target directory, numbered files (`01 - original.ext`), `playlist.m3u`, and `mix_manifest.json`. The playlist lists every planned track, using placeholder paths for incomplete ones, so a playlist entry does not prove a download. Existing unrelated numbered files are never overwritten.
- Manifest keys: mixTitle, targetDir, createdAt, updatedAt, tracks, skipped. Each track has index, artist, title, rawString, status, and when available timestamp, actualFile, duration, bandwidthHz, qualityRating, gainOffsetDb, sourceUrl, error. A corrupt manifest, or one whose title or track order differs, fails the run and is kept.
- A track's file is the child's completion-event path or exactly one new regular file; it must be nonempty and inside the target directory.
- Caches are atomic JSON files in `.tmp/` when it exists or `FETCH_MIX_DEV` is `1`/`true`, otherwise in the platform cache directory under `fetch-mix`. Corrupt entries are misses; unwritable caches are ignored.
- Downloads run one at a time with a short random delay. The first SIGINT/SIGTERM sends SIGTERM to the child's process group and SIGKILL to members left after 10 seconds (fetch-track) or 5 seconds (yt-dlp comment extraction); a failed progress event stops the download the same way, and a second signal kills everything at once.

## Exit statuses

0 success, help, version, or all downloads completed; 1 validation, I/O, network, provider, dependency, or partial download failure; 130 cancelled. Errors print once to stderr. A failed run may have downloaded some tracks; inspect the manifest before retrying.

## Contributing fixes

When you verify a bug in this tool or a mismatch between this skill and the tool, fix it in
<https://github.com/alexgorbatchev/fetch-mix-cli> with a regression test that fails without the fix, and open a
pull request. Use a minimal sanitized reproduction; keep raw logs, transcripts, credentials, private
endpoints and caller data out of the pull request.

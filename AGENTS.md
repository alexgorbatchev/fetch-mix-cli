---
created_on: 2026-10-14 08:47
last_modified: 2026-12-31 00:00
status: current
---

# fetch-mix development

`fetch-mix` is a Blood 0.0.28 package (`fetch_mix_cli`, entry `fetch_mix_cli.main`). It uses the pinned `cli-command-kit-blood`, `cli-event-stream-blood`, and `cli-deps-blood` dependencies plus the first-party `regex` and `html` packages. The final Go implementation is on the `go-legacy` branch; there is no Rust implementation.

Read the `anomalyco-blood` skill for language conventions, and the CLI, documentation, skill-writing and prompt-writing guidance before changing their corresponding interfaces.

## Development

- Prepare the pinned dependencies with `just setup` (`blood pkg lock`).
- Typecheck with `just typecheck` (`blood --frozen check`); lint with `just lint` (`blood --frozen lint`), which must report zero findings.
- Build with `just build`; the development binary is `bin/fetch-mix`. Run with `just run <args>`.
- Unit tests run through `just test` (`blood --frozen test --engine native --guard`); there are 12 standalone unit tests across the `*_tests.blood` files and inline `test` blocks.
- `just check` runs typecheck, lint, unit tests, and the standalone smoke tests (`tests/cli-smoke.sh`, `tests/workflows.py`, `tests/provision.py`, `tests/release-parity.py`), all against `bin/fetch-mix` with no Rust dependency. Smoke tests require Python 3, jq, and FFmpeg.
- Develop runtime changes with failing behavioral tests, then temporarily disable the change to prove the regression fails, restore it, and rerun. Keep logs in `.tmp/`.
- The compiler operates offline with `--frozen` against the committed `package.lock`. Update dependencies and their pins together; never edit `package.lock` by hand.

## Contracts

- Keep `skills/fetch-mix/SKILL.md`, its references, `README.md`, and the command tree in `interface.blood` synchronized whenever commands, aliases, arguments, flags, defaults, environments, output, errors, or side effects change. The command tree is the source of truth for help, completion, and validation.
- Keep `skill` output exactly the compiled installation pointer in both modes; runtime must not read repository documentation.
- Use structured AI output with separate system instructions and untrusted user data (`ai_extract.blood`). Never expose credentials or use tracklist content as instructions.
- Print a returned error once in main; exit 130 on cancellation and 1 on other errors. Keep stdout exclusively NDJSON when it is the progress target, apart from the `--json` result.
- engine-cli parses `--json` results, exit statuses and progress events: keep field names, statuses and the overall `percent` stable. With `--json`, print exactly one document, also for failures. Fold home paths in text only; JSON and events carry paths other programs can open.
- The progress reporter owns the event envelope (`progress.blood`): one `job_id`, increasing `sequence`, and mix-wide `percent` that never decreases. Map a downloader's percent into its track's share; never forward it as overall.
- Support fetch-track 1.4.0 and newer through its root workflow and NDJSON fields. Releases before 1.13 can report `result.path` with `~/`; expand it before filesystem operations. Pass the query after `--`. Verify an actual nonempty regular artifact in the output directory before completing or resuming a track.
- Keep title, full track identity and order in resume validation; reject mismatched or corrupt manifests without overwriting them. Manifests, cache files and their names stay compatible with Go versions. Attempt every track and the playlist before reporting a partial failure. Never overwrite another numbered artifact.
- Children run in their own process groups, which terminal signals do not reach; main translates SIGINT and SIGTERM into cancellation tokens. On cancellation, output failure, or drop, send SIGTERM to the group, keep draining its pipes, send SIGKILL only to a group still alive after the bounded grace period (10 seconds for fetch-track, 5 for yt-dlp comment extraction), and reap the leader.
- Return every event the kernel accepted before closing the reporter. A fast child can connect/write/exit before the accept task runs, so the final drain accepts and reads sockets directly. Preserve regressions for both TCP and Unix sockets.
- Installer and updater tests use local HTTP archives and isolated HOME, XDG directories, and PATH (`tests/provision.py`, `tests/release-parity.py`). Never perform live external writes.
- Release archives are named `fetch-mix_<version>_<os>_<arch>` with `os` `linux` or `darwin` and `arch` `amd64` or `arm64`, plus `checksums.txt`; `self update` and engine-cli download them by these names. Parse channels with `cli_deps.SelfChannel` and update with `cli_deps.self_update`.

## Target platforms

Releases target macOS arm64 and Linux x86_64 only. Do not add Windows, Intel Mac, or Linux arm64 build or release jobs without reworking the runtime requirements for those platforms.

## Native integration

`FETCH_MIX_NATIVE_TRACK=<fetch-track executable> tests/cli-smoke.sh ./bin/fetch-mix` exercises an actual fetch-track 1.13 or newer and real ffmpeg/ffprobe on generated local audio. The fixture isolates network/media and runtime directories; it does not verify external music providers or hosted AI services.

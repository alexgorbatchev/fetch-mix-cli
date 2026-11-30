---
created_on: 2026-10-14 08:47
last_modified: 2026-11-30 15:00
status: current
---

# fetch-mix development

Read applicable CLI, documentation, skill-writing and prompt-writing guidance before changing their corresponding interfaces. The final Go implementation is on the `go-legacy` branch.

## Development

- This is an independent Cargo package with revision-pinned GitHub dependencies on `deps-rust`, `cli-command-kit-rust`, and the `cli-event-stream` crate inside `fetch-track-cli`.
- Prepare development dependencies with `just setup`.
- Build with `just build`; the development binary is `bin/fetch-mix`. Run with `just run <args>` or `just run-ai <args>`.
- Run `just check` for package-scoped formatting, strict Clippy, behavioral tests, and at least 90% line and function coverage. Coverage requires cargo-llvm-cov and llvm-tools. CI runs it on Linux and macOS and lints all targets on Windows.
- `just test` and `just coverage` own a unique `TMPDIR` through `scripts/run-tests.sh`; the runner stops its command and descendant process groups before deleting scratch, including on cancellation. Test fixtures use `common::scratch()` and compile executable fixtures inside that test's `TempDir`, never in a process-global retained directory. Direct Cargo test runs honor `TMPDIR`, falling back to the repository's `.tmp/`.
- Develop runtime changes with failing behavioral tests, then temporarily disable the change to prove the regression fails, restore it, and rerun. Keep logs in `.tmp/`.
- Preserve the MIT license and source attribution. Keep Cargo.lock tracked.

## Contracts

- Keep `skills/fetch-mix/SKILL.md`, its references, README, and live clap command tree synchronized whenever commands, aliases, arguments, flags, defaults, environments, output, errors, or side effects change. Run the skill drift test and skill-writer validator.
- Keep `skill` output exactly the compiled installation pointer in both modes; runtime must not read repository documentation.
- Use native genai structured output with separate system instructions and untrusted user data. Never expose credentials or use tracklist content as instructions.
- Print a returned error once in main; exit 130 on cancellation and 1 on other errors. Keep stdout exclusively NDJSON when it is the progress target, apart from the `--json` result.
- engine-cli parses `--json` results, exit statuses and progress events: keep field names, statuses and the overall `percent` stable. With `--json`, print exactly one document, also for failures; runtime validation therefore belongs after argument parsing. Fold home paths in text only; JSON and events carry paths other programs can open.
- `JobReporter` owns the event envelope: one `job_id`, increasing `sequence`, and mix-wide `percent` that never decreases. Map a downloader's percent into its track's share; never forward it as overall.
- Support fetch-track 1.4.0 and newer through its root workflow and NDJSON fields. Releases before 1.13 can report result.path with `~/`; expand it before filesystem operations. Pass the query after `--`. Verify an actual nonempty regular artifact in the output directory before completing or resuming a track.
- Keep title, full track identity and order in resume validation; reject mismatched or corrupt manifests without overwriting them. Manifests, cache files and their names stay compatible with Go versions. Attempt every track and the playlist before reporting a partial failure. Never overwrite another numbered artifact.
- Use `cli-event-stream::Reporter` directly for NDJSON transport, including readiness, duplicated descriptor ownership, and shared open-file flag restoration. Keep the mix event schema and timestamp enrichment in this package.
- Children run in their own process groups, which terminal signals do not reach; main translates SIGINT and SIGTERM into token cancellation. On cancellation, output failure, or drop, send SIGTERM to the group, keep draining its pipes, send SIGKILL only to a group still alive after the bounded grace period, and reap the leader. A SIGKILL-only path leaks the one-file yt-dlp unpack directory. Keep inherited-pipe draining bounded after leader exit. Run external tools through `process::capture_with`, which registers running groups so that a second signal can kill them before exiting. On Windows it uses the dependency library's Job Object runner.
- Return every event the kernel accepted before `Server::finish`. A fast child can connect/write/exit before the async accept task runs, so the final drain accepts and reads the sockets directly rather than through the reactor, and only waits (up to 200 ms) for a peer that is still open. Preserve regressions for both TCP and Unix sockets.
- Installer and updater tests use local HTTP archives and isolated HOME, XDG directories, and PATH. Never perform live external writes.
- Releases default to this repository's GitHub Releases; explicit sources use all-or-none BASE_URL/OWNER/REPO environment variables. Release archives are named `fetch-mix_<version>_<os>_<arch>` with Go platform names, plus `checksums.txt`; self-update and engine-cli download them by these names. Parse channels with `cli_deps::ReleaseChannel` and update with `cli_deps::Updater`; retain typed current and installed outcomes. Dependency installation uses the native ReleaseClient archive integration.

## Native integration

`FETCH_MIX_NATIVE_TRACK=<fetch-track executable> bash scripts/run-tests.sh cargo test --test native_track -- --ignored` exercises an actual fetch-track 1.13 or newer and real ffmpeg/ffprobe on generated local audio. The test isolates network/media fixtures and runtime directories; it does not verify external music providers or hosted AI services.

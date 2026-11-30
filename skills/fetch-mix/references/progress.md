# Structured progress

`--progress-target` overrides `--progress-socket`, which overrides `FETCH_MIX_PROGRESS_TARGET`. A target is `unix://<path>`, `tcp://<host:port>`, `fd://<nonnegative descriptor>`, `stdout`, or `stderr`. `stdout://` and `stderr://` are accepted. Absolute paths, `./`, `../`, and `.sock` paths select Unix sockets; `host:port` selects TCP. Unix sockets and descriptors require Unix. The connection timeout is ten seconds, and a failed connection fails the command.

The caller listens before starting fetch-mix. Each event is one UTF-8 JSON line. With a stdout target, stdout carries NDJSON (followed by the result document with `--json`) and other output uses stderr. A cancelled write may end with an incomplete final line; consumers process only newline-terminated records.

Every event contains `job_id` (one per run), `sequence` (starting at 1), UTC `timestamp`, `type`, and `percent`. `percent` is completion of the whole mix, from 0 to 100, and never decreases: extraction ends at 10, each track has an equal share up to 99, and the final event is 100. Optional fields are `phase`, `step`, `total_steps`, `message`, `track`, `candidate`, `result`, `summary`, and `error`.

| Type | Contract |
| :--- | :--- |
| `phase_start` | `phase`: search, scrape, youtube_comments, download, or dry_run. |
| `progress` | Phase parse when the tracklist is extracted. |
| `track_start` | A track begins; `step` of `total_steps`. In a preview, `track.status` is planned. |
| `track_complete` | A track ends with `track.status` completed, failed, or skipped (already downloaded). Completed tracks carry `result` with the numbered file. |
| `complete` without `track` | The mix ended. `summary` describes it; `error` is set when tracks or the playlist failed. |
| `error` without `track` | The run failed or was cancelled before completing. `phase` is the last phase, or dependencies. |

Events with `track` that fetch-mix does not emit itself come from the track's fetch-track process: `phase_start`, `candidate_found`, `candidate_selected`, `progress`, `metadata_found`, `complete`, `error` and others. Their additional fields are preserved, their `job_id` and `sequence` are replaced, and their `percent` becomes the track's share of the mix.

- `track`: `index`, `total_tracks`, `artist`, `title`, `status`, and available `timestamp` (position in the set), `actual_file`, `error`, `duration_seconds`, `bandwidth_hz`, `bandwidth_rating`, `suggested_gain_db`.
- `result`: fetch-track's result for the track. In `track_complete`, `path` is the numbered file.
- `summary`: `mix_title`, `target_dir`, `playlist_path`, `total_tracks`, `downloaded`, `failed`, `skipped` (lines that are not tracks).

Paths are not home-folded; a relative output directory gives paths relative to the working directory.

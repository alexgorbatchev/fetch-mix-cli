use crate::{
    CancellationToken, Error, Result,
    cache::atomic_write,
    manifest::{Manifest, safe_name},
    model::{SkippedItem, Track},
    parser::{format_duration, normalize_timestamp},
    process,
    progress::{Event, JobReporter, Server},
    ui::{LiveOutput, Ui},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};
#[derive(Clone)]
pub struct DownloadOptions {
    pub title: String,
    pub tracks: Vec<Track>,
    pub skipped: Vec<SkippedItem>,
    pub output: Option<PathBuf>,
    pub dry_run: bool,
    pub sources: String,
    pub skip_verify: bool,
    pub skip_metadata: bool,
    pub verbose: bool,
    pub reporter: Option<JobReporter>,
    pub executable: PathBuf,
    pub path: Option<OsString>,
    /// Where the downloader's progress socket is created.
    pub socket_dir: PathBuf,
    pub force_tcp: bool,
    pub delay: Duration,
    /// Time a cancelled downloader gets to exit after SIGTERM before SIGKILL.
    pub termination_grace: Duration,
}
/// Time a cancelled downloader gets after SIGTERM. It exceeds the grace period
/// fetch-track gives its own children, so it can finish terminating them.
pub const DOWNLOADER_GRACE: Duration = cli_deps::DEFAULT_TERMINATION_GRACE.saturating_mul(2);
/// Overall completion when discovery and extraction are done.
pub const EXTRACTED: f64 = 10.0;
/// Overall completion when the last track is done. The rest belongs to the
/// playlist and the final event.
const DOWNLOADED: f64 = 99.0;
impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            title: String::new(),
            tracks: Vec::new(),
            skipped: Vec::new(),
            output: None,
            dry_run: false,
            sources: "youtube,soundcloud".into(),
            skip_verify: false,
            skip_metadata: false,
            verbose: false,
            reporter: None,
            executable: "fetch-track".into(),
            path: None,
            socket_dir: std::env::temp_dir(),
            force_tcp: false,
            delay: Duration::from_secs(1),
            termination_grace: DOWNLOADER_GRACE,
        }
    }
}
/// Replaces characters that file systems reserve.
pub fn sanitize(input: &str) -> String {
    let mut output = String::new();
    let mut invalid = false;
    for ch in input.chars() {
        if ch.is_control() || "/\\?%*:|\"<>".contains(ch) {
            if !invalid {
                output.push('-')
            }
            invalid = true
        } else {
            output.push(ch);
            invalid = false
        }
    }
    output.trim().into()
}
fn directory_name(title: &str) -> String {
    let name = sanitize(title);
    if name.is_empty() || matches!(name.as_str(), "." | "..") {
        "Downloaded DJ Set".into()
    } else {
        name
    }
}
pub fn target_dir(options: &DownloadOptions) -> PathBuf {
    options
        .output
        .as_ref()
        .filter(|p| p.as_os_str() != "" && p.as_path() != Path::new("."))
        .cloned()
        .unwrap_or_else(|| PathBuf::from(directory_name(&options.title)))
}
fn planned_name(index: usize, track: &Track) -> String {
    format!(
        "{index:02} - {} - {}",
        sanitize(&track.artist),
        sanitize(&track.title)
    )
}
fn track_info(track: &Track, index: usize, total: usize, status: &str) -> Value {
    let mut info = json!({"index":index,"total_tracks":total,"artist":track.artist,"title":track.title,"status":status});
    if !track.timestamp.is_empty() {
        info["timestamp"] = track.timestamp.clone().into();
    }
    info
}
async fn emit(options: &DownloadOptions, event: Event, token: &CancellationToken) -> Result<()> {
    if let Some(reporter) = &options.reporter {
        reporter.emit(event, token).await?
    }
    Ok(())
}
/// Overall completion after `position` of `total` tracks, where a fraction is
/// the share of the next one.
fn completion(position: f64, total: usize) -> f64 {
    EXTRACTED + (DOWNLOADED - EXTRACTED) * position / total.max(1) as f64
}
fn summary(options: &DownloadOptions, directory: &Path, downloaded: usize, failed: usize) -> Value {
    json!({"mix_title":options.title,"target_dir":directory.to_string_lossy(),"playlist_path":directory.join("playlist.m3u").to_string_lossy(),"total_tracks":options.tracks.len(),"downloaded":downloaded,"failed":failed,"skipped":options.skipped.len()})
}
/// Whether any position in the set reaches an hour, so all show hours.
pub fn has_hours(tracks: &[Track], skipped: &[SkippedItem]) -> bool {
    tracks
        .iter()
        .map(|t| &t.timestamp)
        .chain(skipped.iter().map(|t| &t.timestamp))
        .any(|t| {
            let mut parts = t.trim().split(':');
            let hours = parts.next().and_then(|h| h.parse::<u64>().ok());
            parts.count() == 2 && hours.is_some_and(|h| h > 0)
        })
}
pub async fn download(options: &DownloadOptions, ui: &Ui, token: &CancellationToken) -> Result<()> {
    download_into(options, &mut None, ui, token).await
}
/// Downloads the mix, or previews it. `plan` receives the state of every track,
/// also when the download fails.
pub async fn download_into(
    options: &DownloadOptions,
    plan: &mut Option<Manifest>,
    ui: &Ui,
    token: &CancellationToken,
) -> Result<()> {
    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let directory = target_dir(options);
    if options.dry_run {
        *plan = Some(Manifest::plan(
            &directory,
            &options.title,
            &options.tracks,
            &options.skipped,
            "planned",
        )?);
        return preview(options, &directory, ui, token).await;
    }
    std::fs::create_dir_all(&directory)?;
    let manifest = plan.insert(Manifest::load_or_create(
        &directory,
        &options.title,
        &options.tracks,
        &options.skipped,
    )?);
    manifest.save(&directory)?;
    acquire(options, &directory, manifest, ui, token).await
}
async fn preview(
    options: &DownloadOptions,
    directory: &Path,
    ui: &Ui,
    token: &CancellationToken,
) -> Result<()> {
    let total = options.tracks.len();
    let hours = has_hours(&options.tracks, &options.skipped);
    let mut event = Event::new("phase_start", "dry_run");
    event.message = format!("Dry run preview for {:?} ({total} tracks)", options.title);
    event.percent = Some(EXTRACTED);
    event.summary = Some(summary(options, directory, 0, 0));
    emit(options, event, token).await?;
    for (i, track) in options.tracks.iter().enumerate() {
        let mut event = Event::new("track_start", "dry_run");
        event.step = Some(i + 1);
        event.total_steps = Some(total);
        event.percent = Some(completion((i + 1) as f64, total));
        event.track = Some(track_info(track, i + 1, total, "planned"));
        emit(options, event, token).await?;
    }
    let playlist = directory.join("playlist.m3u");
    let (folder, playlist) = (Ui::path(directory), Ui::path(&playlist));
    if ui.human() {
        ui.line("")?;
        ui.separator()?;
        ui.line("DRY RUN PREVIEW - No files will be downloaded")?;
        ui.separator()?;
        ui.line(format!("Target Directory  : {folder}/"))?;
        ui.line(format!("Playlist File     : {playlist}"))?;
        ui.line(format!("Total Tracks      : {total}"))?;
        if !options.sources.is_empty() {
            ui.line(format!("Sources           : {}", options.sources))?;
        }
        ui.line("\nPlanned Track Downloads:")?;
        for (i, track) in options.tracks.iter().enumerate() {
            let position = position(&track.timestamp, hours);
            ui.line(format!("  {position}{}", planned_name(i + 1, track)))?;
        }
        if !options.skipped.is_empty() {
            ui.line(format!(
                "\nSkipped / Non-Track Items ({}):",
                options.skipped.len()
            ))?;
        }
        for item in &options.skipped {
            let position = position(&item.timestamp, hours);
            let reason = match item.reason.as_str() {
                "" => String::new(),
                reason => format!(" ({reason})"),
            };
            ui.line(format!("  - {position}{}{reason}", item.raw_text))?;
        }
        ui.line("")?;
        ui.separator()?;
        ui.line("[DRY RUN COMPLETE] Plan verified. No downloads performed.")?;
        ui.separator()?;
    } else {
        ui.status("status", "dry_run")?;
        ui.status("target_dir", folder)?;
        ui.status("playlist", playlist)?;
        ui.status("total_tracks", total)?;
        let stamp = |timestamp: &str| match normalize_timestamp(timestamp, hours) {
            text if text.is_empty() => text,
            text => format!("\ttimestamp:{text}"),
        };
        for (i, track) in options.tracks.iter().enumerate() {
            ui.line(format!(
                "index:{:02}\tartist:{}\ttitle:{}{}",
                i + 1,
                track.artist,
                track.title,
                stamp(&track.timestamp)
            ))?;
        }
        for item in &options.skipped {
            ui.line(format!(
                "skipped:{}\treason:{}{}",
                item.raw_text,
                item.reason,
                stamp(&item.timestamp)
            ))?;
        }
    }
    let mut event = Event::new("complete", "dry_run");
    event.message = "Dry run preview completed".into();
    event.summary = Some(summary(options, directory, 0, 0));
    emit(options, event, token).await
}
/// A track's position in the set as a line prefix.
pub fn position(timestamp: &str, hours: bool) -> String {
    match normalize_timestamp(timestamp, hours) {
        text if text.is_empty() => text,
        text => format!("[{text}] "),
    }
}
async fn acquire(
    options: &DownloadOptions,
    directory: &Path,
    manifest: &mut Manifest,
    ui: &Ui,
    token: &CancellationToken,
) -> Result<()> {
    let total = options.tracks.len();
    let hours = has_hours(&options.tracks, &options.skipped);
    ui.line(format!("\nOutput Directory: {}", Ui::path(directory)))?;
    ui.line("Starting sequential track downloads via fetch-track CLI...")?;
    let mut start = Event::new("phase_start", "download");
    start.step = Some(1);
    start.total_steps = Some(total);
    start.message = format!(
        "Starting sequential download of {total} tracks for {:?}",
        options.title
    );
    start.percent = Some(EXTRACTED);
    emit(options, start, token).await?;
    let mut completed = 0;
    let mut failed = 0;
    for (i, track) in options.tracks.iter().enumerate() {
        if token.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let place = format!("[{:02}/{total:02}]", i + 1);
        let event = |kind: &str, message: String, share: f64| {
            let mut event = Event::new(kind, "download");
            event.step = Some(i + 1);
            event.total_steps = Some(total);
            event.message = message;
            event.percent = Some(completion(i as f64 + share, total));
            event
        };
        ui.separator()?;
        let entry = &manifest.tracks[i];
        if entry.status == "completed"
            && safe_name(&entry.actual_file)
            && regular_nonempty(&directory.join(&entry.actual_file))
        {
            completed += 1;
            ui.line(format!(
                "{place} Skipping already downloaded track: {}",
                entry.actual_file
            ))?;
            let message = format!(
                "Skipping already downloaded track {place}: {}",
                entry.actual_file
            );
            let mut done = event("track_complete", message, 1.0);
            let mut info = track_info(track, i + 1, total, "skipped");
            info["actual_file"] = entry.actual_file.clone().into();
            done.track = Some(info);
            emit(options, done, token).await?;
            continue;
        }
        let name = format!("{} - {}", track.artist, track.title);
        let at = normalize_timestamp(&track.timestamp, hours);
        let at = match at.as_str() {
            "" => at,
            at => format!(" [{at}]"),
        };
        ui.line(format!("{place} Fetching track: {name}{at}"))?;
        let message = format!("Fetching track {place}: {name}");
        let mut begin = event("track_start", message, 0.0);
        begin.track = Some(track_info(track, i + 1, total, "pending"));
        emit(options, begin, token).await?;
        let outcome = download_one(options, track, i, directory, ui, token).await;
        let entry = &mut manifest.tracks[i];
        let done = match outcome {
            Err(error) if error.is_cancelled() => return Err(error),
            Err(error) => {
                failed += 1;
                entry.status = "failed".into();
                entry.actual_file.clear();
                entry.error = error.to_string();
                if ui.human() {
                    ui.line(format!(
                        "  [ERROR] Failed to download track {name:?}: {}",
                        entry.error
                    ))?;
                } else {
                    ui.diagnostic(format!(
                        "ERR: failed to download track {name:?}: {}",
                        entry.error
                    ))?;
                }
                let message = format!("Track failed {place}: {name}");
                let mut done = event("track_complete", message, 1.0);
                let mut info = track_info(track, i + 1, total, "failed");
                info["error"] = entry.error.clone().into();
                done.error = entry.error.clone();
                done.track = Some(info);
                done
            }
            Ok((file, result, source)) => {
                completed += 1;
                entry.status = "completed".into();
                entry.error.clear();
                entry.source_url = source;
                entry.duration = result["duration_seconds"].as_f64().unwrap_or_default();
                entry.bandwidth_hz = result["bandwidth_hz"].as_u64().unwrap_or_default();
                entry.quality_rating = text(&result, "bandwidth_rating").into();
                entry.gain_offset_db = result["suggested_gain_db"].as_f64().unwrap_or_default();
                entry.actual_file = file;
                describe(entry, &result, ui)?;
                let message = format!("Track completed {place}: {}", entry.actual_file);
                let mut done = event("track_complete", message, 1.0);
                let mut info = track_info(track, i + 1, total, "completed");
                info["actual_file"] = entry.actual_file.clone().into();
                for key in [
                    "duration_seconds",
                    "bandwidth_hz",
                    "bandwidth_rating",
                    "suggested_gain_db",
                ] {
                    if let Some(value) = result.get(key) {
                        info[key] = value.clone();
                    }
                }
                done.track = Some(info);
                done.result = Some(result);
                done
            }
        };
        manifest.save(directory)?;
        emit(options, done, token).await?;
        if i + 1 < total && !options.delay.is_zero() {
            let jitter = Duration::from_millis(fastrand::u64(0..1500));
            crate::cancellable(token, async {
                tokio::time::sleep(options.delay + jitter).await;
                Ok(())
            })
            .await?;
        }
    }
    let playlist = match generate_playlist(directory, &options.tracks, manifest) {
        Ok(path) => {
            ui.line(format!(
                "  Generated M3U playlist file: {}",
                Ui::path(&path)
            ))?;
            None
        }
        Err(error) => {
            ui.line(format!("  Failed to generate playlist file: {error}"))?;
            Some(error.to_string())
        }
    };
    let outcome = if failed > 0 || playlist.is_some() {
        Err(Error::Partial {
            failed,
            total,
            playlist,
        })
    } else {
        Ok(())
    };
    let mut event = Event::new("complete", "complete");
    event.message = format!("Set download completed: {completed} downloaded, {failed} failed");
    if let Err(error) = &outcome {
        event.error = error.to_string();
    }
    event.summary = Some(summary(options, directory, completed, failed));
    emit(options, event, token).await?;
    if ui.human() {
        ui.separator()?;
        ui.line("Download Process Finished!")?;
        ui.line(format!("  Downloaded: {completed} tracks"))?;
        ui.line(format!("  Failed: {failed} tracks"))?;
        if failed > 0 {
            ui.line(format!("\nFailed Tracks ({failed}):"))?;
        }
        for entry in manifest.tracks.iter().filter(|e| e.status == "failed") {
            ui.line(format!(
                "  - [{:02}/{total:02}] {} - {} ({})",
                entry.index, entry.track.artist, entry.track.title, entry.error
            ))?;
        }
        ui.separator()?;
    } else {
        let status = if outcome.is_ok() { "complete" } else { "error" };
        ui.status("status", status)?;
        ui.status("downloaded", completed)?;
        ui.status("failed", failed)?;
    }
    outcome
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn describe(entry: &crate::manifest::Entry, result: &Value, ui: &Ui) -> Result<()> {
    if !ui.human() {
        return Ok(());
    }
    if !entry.quality_rating.is_empty() {
        let gain = if entry.gain_offset_db == 0.0 {
            String::new()
        } else {
            format!(" | Gain Offset: {:+.1} dB", entry.gain_offset_db)
        };
        ui.line(format!(
            "  - Quality: {} ({} kHz){gain}",
            entry.quality_rating,
            entry.bandwidth_hz / 1000
        ))?;
    }
    let (title, album) = (text(result, "title"), text(result, "album"));
    if !title.is_empty() && !album.is_empty() {
        ui.line(format!(
            "  - Metadata: {title:?} ({album}, {})",
            text(result, "release_year")
        ))?;
    }
    ui.line(format!("  [OK] Completed: {}", entry.actual_file))
}
fn regular_nonempty(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}
fn files(directory: &Path) -> Result<BTreeSet<String>> {
    Ok(std::fs::read_dir(directory)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            !n.starts_with('.') && !matches!(n.as_str(), "playlist.m3u" | "mix_manifest.json")
        })
        .collect())
}
#[derive(Default)]
struct ChildResult {
    result: Value,
    source: String,
    error: String,
}
/// Passes a downloader event on as part of the mix: it names its track, and its
/// completion becomes that track's share of the whole.
async fn forward(
    options: &DownloadOptions,
    mut event: Event,
    context: &Value,
    index: usize,
    state: &mut ChildResult,
    ui: &Ui,
    token: &CancellationToken,
) -> Result<()> {
    let narrate = ui.human() && !options.verbose;
    match event.kind.as_str() {
        "phase_start" if narrate => {
            let step = match event.phase.as_str() {
                "search" => Some(format!("Searching sources: {}", options.sources)),
                "download" => Some("Downloading audio stream & artwork...".into()),
                "verify" => Some("Inspecting audio quality & spectrum...".into()),
                "metadata" => Some("Enriching metadata & cover art...".into()),
                _ => None,
            };
            if let Some(step) = step {
                ui.line(format!("  - {step}"))?;
            }
        }
        "complete" => {
            if let Some(value) = &event.result {
                state.result = value.clone()
            }
        }
        "candidate_selected" => {
            if let Some(candidate) = &event.candidate {
                state.source = text(candidate, "url").into();
                if narrate {
                    let length = match candidate["duration_seconds"].as_f64() {
                        Some(seconds) if seconds > 0.0 => format!(
                            " [{} {}]",
                            text(candidate, "source"),
                            format_duration(seconds)
                        ),
                        _ => String::new(),
                    };
                    ui.line(format!(
                        "  - Selected: {:?}{length}",
                        text(candidate, "title")
                    ))?
                }
            }
        }
        "error" => state.error = event.error.clone(),
        _ => {}
    }
    event.percent = event
        .percent
        .map(|percent| percent.clamp(0.0, 100.0) / 100.0)
        .filter(|share| share.is_finite())
        .map(|share| completion(index as f64 + share, options.tracks.len()));
    if event.track.is_none() {
        event.track = Some(context.clone())
    }
    emit(options, event, token).await
}
async fn download_one(
    options: &DownloadOptions,
    track: &Track,
    index: usize,
    directory: &Path,
    ui: &Ui,
    token: &CancellationToken,
) -> Result<(String, Value, String)> {
    let before = files(directory)?;
    let mut server = Server::start(&options.socket_dir, options.force_tcp, token).await?;
    let mut args = vec![
        "--out-dir".into(),
        directory
            .to_str()
            .ok_or_else(|| Error::Invalid("output directory is not UTF-8".into()))?
            .into(),
    ];
    if !options.sources.is_empty() {
        args.extend(["--sources".into(), options.sources.clone()]);
    }
    for (flag, enabled) in [
        ("--skip-verify", options.skip_verify),
        ("--skip-metadata", options.skip_metadata),
        ("--verbose", options.verbose),
    ] {
        if enabled {
            args.push(flag.into())
        }
    }
    // The query follows `--`, since an artist's name can begin with a hyphen.
    let query = if track.raw_string.is_empty() {
        format!("{} - {}", track.artist, track.title)
    } else {
        track.raw_string.clone()
    };
    args.extend([
        "--progress-target".into(),
        server.target.clone(),
        "--".into(),
        query,
    ]);
    let mut state = ChildResult::default();
    let context = track_info(track, index + 1, options.tracks.len(), "pending");
    let mut live = LiveOutput::new(ui);
    let display = options.verbose || !ui.human();
    let child = token.child_token();
    let output = {
        let capture = process::capture_with(
            &options.executable,
            &args,
            options.path.as_deref(),
            options.termination_grace,
            &child,
            |bytes, stderr| {
                if display {
                    live.feed(bytes, stderr)
                } else {
                    Ok(())
                }
            },
        );
        tokio::pin!(capture);
        // A failed event stops forwarding and the downloader, which still gets
        // its termination grace period before the error is returned.
        let mut failure = None;
        let mut events = true;
        let output = loop {
            tokio::select! {
                output = &mut capture => break output,
                event = server.next(), if events && failure.is_none() => match event {
                    Some(event) => {
                        let forwarded = match event {
                            Ok(event) => {
                                forward(options, event, &context, index, &mut state, ui, token).await
                            }
                            Err(error) => Err(error),
                        };
                        if let Err(error) = forwarded {
                            failure = Some(error);
                            child.cancel();
                        }
                    }
                    None => events = false,
                },
            }
        };
        if let Some(error) = failure {
            return Err(error);
        }
        output?
    };
    for event in server.finish().await? {
        forward(options, event, &context, index, &mut state, ui, token).await?
    }
    if display {
        live.finish()?
    }
    let ChildResult {
        mut result,
        source,
        mut error,
    } = state;
    if !output.status.success() {
        if error.is_empty() {
            error = cli_deps::sanitize_stderr(&String::from_utf8_lossy(&output.stderr));
        }
        if error.is_empty() {
            error = format!("fetch-track {}", output.status);
        }
        return Err(Error::Invalid(error));
    }
    let file = if let Some(path) = result["path"].as_str().filter(|s| !s.is_empty()) {
        // Releases before 1.13 fold the home directory in reported paths.
        let path = if let Some(tail) = path.strip_prefix("~/") {
            dirs::home_dir()
                .ok_or_else(|| Error::Invalid("home directory unavailable".into()))?
                .join(tail)
        } else {
            PathBuf::from(path)
        };
        let canonical = std::fs::canonicalize(&path)?;
        if canonical.parent() != Some(std::fs::canonicalize(directory)?.as_path()) {
            return Err(Error::Invalid(
                "fetch-track artifact is outside the output directory".into(),
            ));
        }
        canonical
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Error::Invalid("artifact filename is not UTF-8".into()))?
            .to_owned()
    } else {
        let after = files(directory)?;
        let new: Vec<_> = after.difference(&before).cloned().collect();
        if new.len() != 1 {
            return Err(Error::Invalid(format!(
                "fetch-track succeeded without one identifiable artifact ({} new files)",
                new.len()
            )));
        }
        new[0].clone()
    };
    if !safe_name(&file) || !regular_nonempty(&directory.join(&file)) {
        return Err(Error::Invalid(
            "fetch-track artifact is not a nonempty regular file".into(),
        ));
    }
    let prefix = format!("{:02} - ", index + 1);
    let numbered = if file.starts_with(&prefix) {
        file.clone()
    } else {
        format!("{prefix}{file}")
    };
    if numbered != file {
        if directory.join(&numbered).exists() {
            return Err(Error::Invalid(
                "numbered artifact already exists; refusing to overwrite".into(),
            ));
        }
        std::fs::rename(directory.join(&file), directory.join(&numbered))?;
    }
    if result.is_null() {
        result = json!({})
    }
    result["path"] = directory.join(&numbered).to_string_lossy().into();
    Ok((numbered, result, source))
}
pub fn generate_playlist(
    directory: &Path,
    tracks: &[Track],
    manifest: &Manifest,
) -> Result<PathBuf> {
    let available = files(directory)?;
    let mut playlist = String::from("#EXTM3U\n");
    for (i, track) in tracks.iter().enumerate() {
        let entry = manifest.tracks.get(i);
        let prefix = format!("{:02} - ", i + 1);
        let actual = entry
            .filter(|e| {
                e.status == "completed"
                    && safe_name(&e.actual_file)
                    && regular_nonempty(&directory.join(&e.actual_file))
            })
            .map(|e| e.actual_file.clone())
            .or_else(|| available.iter().find(|n| n.starts_with(&prefix)).cloned())
            .unwrap_or_else(|| planned_name(i + 1, track));
        let label = format!("{} - {}", track.artist, track.title).replace(['\n', '\r'], " ");
        playlist.push_str(&format!("#EXTINF:-1,{label}\n{actual}\n"));
    }
    let path = directory.join("playlist.m3u");
    atomic_write(&path, playlist.as_bytes())?;
    Ok(path)
}

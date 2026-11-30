use super::*;
use crate::manifest::{Entry, Manifest};

/// What a run reads and reports to, apart from the set itself.
struct Run<'a> {
    matches: &'a ArgMatches,
    environment: &'a Environment,
    ui: Ui,
    json: bool,
    reporter: Option<JobReporter>,
    token: &'a CancellationToken,
    endpoints: Endpoints,
}
/// A tracklist and where it came from.
struct Set {
    title: String,
    source_url: String,
    tracks: Vec<Track>,
    skipped: Vec<SkippedItem>,
}
#[derive(Serialize)]
struct Candidates {
    status: &'static str,
    candidates: Vec<SearchResult>,
}
#[derive(Serialize)]
struct TrackResult {
    index: usize,
    artist: String,
    title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    timestamp: String,
    status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    output_file: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}
#[derive(Serialize)]
struct MixResult {
    status: &'static str,
    title: String,
    source_url: String,
    tracks: Vec<TrackResult>,
    skipped: Vec<SkippedItem>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

fn option<'a>(matches: &'a ArgMatches, name: &str) -> &'a str {
    matches
        .get_one::<String>(name)
        .map(String::as_str)
        .unwrap_or_default()
}
fn validate_candidate(value: &str) -> Result<()> {
    let valid = reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
            && url.username().is_empty()
            && url.password().is_none()
    });
    if valid {
        Ok(())
    } else {
        Err(Error::Invalid(
            "candidate-url must be an absolute HTTP or HTTPS URL".into(),
        ))
    }
}

pub(super) async fn run_pipeline(
    matches: &ArgMatches,
    mode: Mode,
    environment: &Environment,
    force_youtube: bool,
    token: &CancellationToken,
    endpoints: Endpoints,
) -> Result<()> {
    let json = matches.get_flag("json");
    let machine = json || matches.get_flag("list-candidates");
    let mut query = matches
        .get_many::<String>("query")
        .map(|s| s.map(String::as_str).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
        .trim()
        .to_owned();
    if query.is_empty() {
        if machine {
            let error = Error::Invalid("a target is required".into());
            return report_failure(true, Err(error));
        }
        return print_help(mode, if force_youtube { &["youtube"] } else { &[] });
    }
    let result = async {
        let candidate = option(matches, "candidate-url");
        if !candidate.is_empty() {
            validate_candidate(candidate)?;
            query = candidate.to_owned();
        }
        llm::validate(option(matches, "llm-provider"))?;
        validate_sources(option(matches, "sources"))?;
        let (reporter, stdout) = connect(matches, environment, token).await?;
        let ui = if machine || stdout {
            Ui::new(mode, std::io::stderr())
        } else {
            Ui::new(mode, std::io::stdout())
        };
        let run = Run {
            matches,
            environment,
            ui,
            json,
            reporter,
            token,
            endpoints,
        };
        let result = run.execute(&query, force_youtube).await;
        if let (Err(error), Some(reporter)) = (&result, &run.reporter) {
            reporter.fail(&error.to_string()).await;
        }
        result
    }
    .await;
    report_failure(machine, result)
}
/// Connects the requested progress target, and tells whether it is stdout.
async fn connect(
    matches: &ArgMatches,
    environment: &Environment,
    token: &CancellationToken,
) -> Result<(Option<JobReporter>, bool)> {
    let target = [
        option(matches, "progress-target"),
        option(matches, "progress-socket"),
        environment
            .get("FETCH_MIX_PROGRESS_TARGET")
            .map(String::as_str)
            .unwrap_or_default(),
    ]
    .into_iter()
    .map(str::trim)
    .find(|target| !target.is_empty());
    let Some(target) = target else {
        return Ok((None, false));
    };
    let connected = async {
        let target = Target::parse(target)?;
        let reporter = Reporter::connect(&target, token).await?;
        Ok((Some(JobReporter::new(reporter)), target == Target::Stdout))
    }
    .await;
    connected.map_err(|error: cli_event_stream::Error| match Error::from(error) {
        Error::Cancelled => Error::Cancelled,
        error => Error::Invalid(format!("initializing progress reporter: {error}")),
    })
}

impl Run<'_> {
    fn flag(&self, name: &str) -> bool {
        self.matches.get_flag(name)
    }
    async fn report(
        &self,
        kind: &str,
        phase: &str,
        percent: f64,
        message: impl Into<String>,
    ) -> Result<()> {
        if let Some(reporter) = &self.reporter {
            let mut event = Event::new(kind, phase);
            event.message = message.into();
            event.percent = Some(percent);
            reporter.emit(event, self.token).await?
        }
        Ok(())
    }
    async fn execute(&self, query: &str, force_youtube: bool) -> Result<()> {
        let youtube = force_youtube || youtube::video_id(query).is_some();
        if self.flag("list-candidates") {
            let candidates = if youtube {
                let id = youtube::video_id(query).ok_or_else(|| {
                    Error::Invalid("expected a YouTube URL or 11-character video ID".into())
                })?;
                vec![SearchResult {
                    title: query.into(),
                    url: format!("https://www.youtube.com/watch?v={id}"),
                }]
            } else {
                self.candidates(&Discovery::new(self.endpoints.clone())?, query)
                    .await?
            };
            return write_json(&Candidates {
                status: "success",
                candidates,
            });
        }
        let dry_run = self.flag("dry-run");
        let dependencies = if dry_run && !youtube {
            None
        } else {
            let dependencies = Dependencies::new(self.environment)?;
            if !dry_run {
                let prompt = self.ui.human() && !self.json;
                dependencies
                    .ensure(self.flag("auto-install"), prompt, &self.ui, self.token)
                    .await?;
            }
            Some(dependencies)
        };
        let cache = (!self.flag("no-cache")).then(Cache::resolve);
        let set = match &dependencies {
            Some(dependencies) if youtube => {
                self.comments(dependencies, query, cache.as_ref()).await?
            }
            _ => self.page(query, cache.as_ref()).await?,
        };
        self.report(
            "progress",
            "parse",
            download::EXTRACTED,
            format!("Extracted {} tracks", set.tracks.len()),
        )
        .await?;
        if !dry_run {
            let hours = download::has_hours(&set.tracks, &set.skipped);
            self.ui
                .line(format!("\nFound {} tracks:", set.tracks.len()))?;
            for track in &set.tracks {
                self.ui.line(format!(
                    "  {}{} - {}",
                    download::position(&track.timestamp, hours),
                    track.artist,
                    track.title
                ))?;
            }
        }
        let mut options = DownloadOptions {
            title: set.title.clone(),
            tracks: set.tracks,
            skipped: set.skipped,
            output: self.matches.get_one::<PathBuf>("out-dir").cloned(),
            dry_run,
            sources: option(self.matches, "sources").into(),
            skip_verify: self.flag("skip-verify"),
            skip_metadata: self.flag("skip-metadata"),
            verbose: self.flag("verbose"),
            reporter: self.reporter.clone(),
            ..Default::default()
        };
        if let Some(dependencies) = dependencies.filter(|_| !dry_run) {
            options.executable = dependencies.executable("fetch-track", self.token).await?;
            options.path = Some(dependencies.child_path(self.token).await?);
        }
        let mut plan = None;
        let result = download::download_into(&options, &mut plan, &self.ui, self.token).await;
        if !self.json {
            return result;
        }
        write_json(&summarize(&options, set.source_url, plan, &result))?;
        result.map_err(|error| Error::Reported(Box::new(error)))
    }
    async fn llm(&self) -> Result<Llm> {
        let (provider, model) = (
            option(self.matches, "llm-provider"),
            option(self.matches, "llm-model"),
        );
        Llm::new(ProviderConfig::resolve(provider, model, self.environment)?).await
    }
    async fn comments(
        &self,
        dependencies: &Dependencies,
        query: &str,
        cache: Option<&Cache>,
    ) -> Result<Set> {
        self.report(
            "phase_start",
            "youtube_comments",
            0.0,
            format!("Processing YouTube video comments for {query}"),
        )
        .await?;
        self.ui.line(format!(
            "Processing YouTube video tracklist comments: {query}..."
        ))?;
        let (executable, path) = dependencies.preview("yt-dlp", self.token).await?;
        let llm = self.llm().await;
        let result = youtube::process(
            query,
            &executable,
            Some(&path),
            cache,
            llm.as_ref()
                .map_err(|error| Error::Invalid(error.to_string())),
            self.token,
        )
        .await?;
        self.ui
            .line(format!("\nFound tracklist for: {:?}", result.video_title))?;
        Ok(Set {
            title: result.video_title,
            source_url: query.into(),
            tracks: result.tracks,
            skipped: result.skipped_items,
        })
    }
    /// Whether the query is an address to read, rather than one to search for.
    fn direct(&self, query: &str) -> bool {
        !option(self.matches, "candidate-url").is_empty() || web::is_direct(query)
    }
    /// The sets a query matches, or the page an address names.
    async fn candidates(&self, discovery: &Discovery, query: &str) -> Result<Vec<SearchResult>> {
        if self.direct(query) {
            self.ui
                .line("Direct crawlable URL detected. Bypassing search...")?;
            return Ok(vec![SearchResult {
                title: web::title_from_url(query),
                url: query.into(),
            }]);
        }
        let message = format!("Searching for {query:?}...");
        self.report("phase_start", "search", 0.0, message.as_str())
            .await?;
        self.ui.line(message)?;
        discovery.search(query, self.token).await
    }
    async fn choose(&self, mut results: Vec<SearchResult>, query: &str) -> Result<SearchResult> {
        match results.len() {
            0 => {
                return Err(Error::Invalid(format!(
                    "no matching DJ sets found for {query:?}"
                )));
            }
            1 => {
                let result = results.remove(0);
                if !self.direct(query) {
                    self.ui.line(format!("Found set: {:?}", result.title))?;
                }
                return Ok(result);
            }
            _ => {}
        }
        if self.ui.human() {
            self.ui.line("\nMatching sets:")?;
        }
        for (index, result) in results.iter().enumerate() {
            let index = index + 1;
            if self.ui.human() {
                self.ui.line(format!("  [{index}] {}", result.title))?;
            } else {
                self.ui.line(format!("result: {index}\t{}", result.title))?;
            }
        }
        let mut choice = 0;
        if self.ui.human() && self.flag("interactive") {
            self.ui
                .line(format!("Choose option (1-{}) [1]:", results.len()))?;
            choice = read_line(self.token)
                .await?
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|choice| (1..=results.len()).contains(choice))
                .unwrap_or(1)
                - 1;
        }
        let result = results.swap_remove(choice);
        self.ui.line(format!("Selected: {:?}", result.title))?;
        Ok(result)
    }
    async fn page(&self, query: &str, cache: Option<&Cache>) -> Result<Set> {
        let discovery = Discovery::new(self.endpoints.clone())?;
        let results = self.candidates(&discovery, query).await?;
        let selected = self.choose(results, query).await?;
        self.report(
            "phase_start",
            "scrape",
            2.0,
            format!("Scraping tracklist from {}", selected.url),
        )
        .await?;
        self.ui
            .line(format!("\nScraping tracklist from: {}...", selected.url))?;
        let markdown = discovery.scrape(&selected.url, cache, self.token).await?;
        let extraction = match self.llm().await {
            Ok(llm) => {
                llm.extract_content(&markdown, &selected.title, self.token)
                    .await
            }
            Err(error) => Err(error),
        };
        let (tracks, skipped) = match extraction {
            Ok(value) if !value.tracks.is_empty() => (value.tracks, value.skipped_items),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            attempt => {
                let (tracks, skipped) = crate::parser::parse(&markdown);
                if tracks.is_empty() {
                    let reason = match attempt {
                        Err(error) => format!(": {error}"),
                        Ok(_) => String::new(),
                    };
                    return Err(Error::Invalid(format!(
                        "could not extract any tracks from the tracklist page{reason}"
                    )));
                }
                (tracks, skipped)
            }
        };
        Ok(Set {
            title: selected.title,
            source_url: selected.url,
            tracks,
            skipped,
        })
    }
}

fn summarize(
    options: &DownloadOptions,
    source_url: String,
    plan: Option<Manifest>,
    result: &Result<()>,
) -> MixResult {
    let directory = download::target_dir(options);
    let tracks = plan
        .map(|plan| plan.tracks)
        .unwrap_or_default()
        .into_iter()
        .map(|entry: Entry| TrackResult {
            index: entry.index,
            artist: entry.track.artist,
            title: entry.track.title,
            timestamp: entry.track.timestamp,
            status: entry.status,
            output_file: match entry.actual_file.as_str() {
                "" => String::new(),
                file => directory.join(file).to_string_lossy().into_owned(),
            },
            error: entry.error,
        })
        .collect::<Vec<_>>();
    let failed = tracks.iter().any(|track| track.status == "failed");
    let status = match result {
        _ if failed => "partial",
        Err(_) => "error",
        Ok(()) if options.dry_run => "preview",
        Ok(()) => "success",
    };
    MixResult {
        status,
        title: options.title.clone(),
        source_url,
        tracks,
        skipped: options.skipped.clone(),
        error: match result {
            Err(error) if status == "error" => error.to_string(),
            _ => String::new(),
        },
    }
}

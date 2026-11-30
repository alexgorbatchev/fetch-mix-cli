use crate::{
    CancellationToken, Error, Result,
    cache::Cache,
    dependencies::{Dependencies, read_line, unsatisfied},
    download::{self, DownloadOptions},
    llm::{self, Environment, Llm, ProviderConfig},
    model::{SearchResult, SkippedItem, Track},
    progress::{Event, JobReporter, Reporter, Target},
    releases,
    ui::Ui,
    web::{self, Discovery, Endpoints},
    youtube,
};
use cli_command_kit::{
    HelpOptions, Mode, Spec, TechInfo,
    clap::{Arg, ArgAction, ArgMatches, Command},
};
use serde::Serialize;
use std::{io::Write, path::PathBuf};
mod metadata;
mod pipeline;
use metadata::{ai, dependencies, upgrade};
use pipeline::run_pipeline;
pub fn help_options() -> HelpOptions {
    let width = cli_command_kit::terminal_width();
    let env = [
        (
            "AGENT",
            "1, true or yes selects compact non-interactive output",
        ),
        (
            "FETCH_MIX_PROGRESS_TARGET",
            "Progress destination when flags are omitted",
        ),
        ("FETCH_MIX_DEV", "1 or true selects local .tmp caching"),
    ]
    .map(|(name, description)| Spec {
        name: name.into(),
        description: description.into(),
    });
    let root = TechInfo {
        env: env.into(),
        ..Default::default()
    };
    HelpOptions {
        catalog: [("fetch-mix".to_owned(), root)].into(),
        skill: Some(
            cli_command_kit::SkillSource::new("alexgorbatchev/fetch-mix-cli", "main")
                .expect("the fixed skill source names a GitHub repository"),
        ),
        tree: cli_command_kit::TreeOptions {
            terminal_width: Some(if width == 0 { 80 } else { width }),
            ..Default::default()
        },
        ..Default::default()
    }
}
fn flag(name: &'static str, help: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .help(help)
        .action(ArgAction::SetTrue)
}
fn pipeline(command: Command, target: &'static str, help: &'static str) -> Command {
    command
        .arg(
            Arg::new("query")
                .value_name(target)
                .num_args(0..)
                .help(help),
        )
        .arg(flag(
            "list-candidates",
            "List matching sets as JSON without extracting or downloading",
        ))
        .arg(
            Arg::new("candidate-url")
                .long("candidate-url")
                .default_value("")
                .help("Use this exact selected source URL without searching again"),
        )
        .arg(
            Arg::new("out-dir")
                .long("out-dir")
                .short('o')
                .value_parser(cli_command_kit::clap::value_parser!(PathBuf))
                .help("Output directory; default is the current directory plus the mix title"),
        )
        .arg(flag("dry-run", "Preview tracks without downloading audio"))
        .arg(flag(
            "auto-install",
            "Install missing dependencies without prompting",
        ))
        .arg(flag("no-cache", "Disable discovery and extraction caches"))
        .arg(flag("skip-verify", "Skip downloaded audio quality checks"))
        .arg(flag("skip-metadata", "Skip cover art and metadata tagging"))
        .arg(
            Arg::new("sources")
                .long("sources")
                .short('s')
                .default_value("youtube,soundcloud")
                .help("Comma-separated search sources: youtube,soundcloud,bandcamp"),
        )
        .arg(
            Arg::new("llm-provider")
                .long("llm-provider")
                .short('p')
                .default_value("auto")
                .help("AI provider ID from ai list, or auto detection"),
        )
        .arg(
            Arg::new("llm-model")
                .long("llm-model")
                .short('m')
                .default_value("")
                .help("Override the provider's default model"),
        )
        .arg(
            Arg::new("progress-target")
                .long("progress-target")
                .default_value("")
                .help("NDJSON target: stdout, stderr, unix://, tcp:// or fd://"),
        )
        .arg(
            Arg::new("progress-socket")
                .long("progress-socket")
                .default_value("")
                .help("Alias target, used when --progress-target is absent"),
        )
}
fn validate_sources(value: &str) -> Result<()> {
    if value.is_empty()
        || value
            .split(',')
            .all(|s| matches!(s.trim(), "youtube" | "soundcloud" | "bandcamp"))
    {
        Ok(())
    } else {
        Err(Error::Invalid(
            "sources must contain youtube, soundcloud or bandcamp, separated by commas".into(),
        ))
    }
}
pub fn command(mode: Mode) -> Command {
    let ai = Command::new("ai")
        .visible_aliases(["providers", "models"])
        .about("Inspect AI providers")
        .subcommand(
            Command::new("list")
                .visible_alias("ls")
                .about("List supported AI providers"),
        )
        .subcommand(
            Command::new("inspect")
                .visible_aliases(["show", "get"])
                .about("Inspect a provider's configuration")
                .arg(
                    Arg::new("provider")
                        .help("Provider ID or name from ai list, such as ollama or openai"),
                ),
        );
    let names = || {
        Arg::new("dependency")
            .num_args(0..)
            .help("fetch-track, yt-dlp, or ffmpeg")
    };
    let dependencies = Command::new("dependencies")
        .visible_alias("deps")
        .about("Manage external executables")
        .subcommand(
            Command::new("verify")
                .visible_aliases(["check", "status"])
                .about("Verify required executables and versions"),
        )
        .subcommand(
            Command::new("install")
                .visible_aliases(["add", "get"])
                .about("Install named or missing dependencies")
                .arg(names()),
        )
        .subcommand(
            Command::new("update")
                .visible_alias("upgrade")
                .about("Update named or all dependencies")
                .arg(names()),
        );
    let root = pipeline(
        Command::new("fetch-mix")
            .version(env!("CARGO_PKG_VERSION"))
            .about("Discover DJ set tracklists and download numbered playlists")
            .disable_version_flag(true),
        "query-or-url",
        "DJ set query, tracklist URL, or YouTube URL or video ID",
    )
    .arg(
        Arg::new("version")
            .long("version")
            .action(ArgAction::SetTrue)
            .help("Print the raw version"),
    )
    .arg(flag("interactive", "Choose among matching DJ sets").short('i'))
    .arg(flag("json", "Print one structured JSON result").global(true))
    .arg(
        flag("verbose", "Show downloader diagnostics")
            .short('v')
            .global(true),
    )
    .subcommand(pipeline(
        Command::new("youtube")
            .visible_alias("yt")
            .about("Extract a YouTube comment tracklist"),
        "url-or-id",
        "YouTube video URL or video ID",
    ))
    .subcommand(ai)
    .subcommand(dependencies)
    .subcommand(
        Command::new("self")
            .about("Manage this executable")
            .subcommand(
                Command::new("upgrade").about("Replace this executable with the latest release"),
            ),
    );
    cli_command_kit::setup(root, mode, &help_options()).expect("valid command tree")
}
fn print_help(mode: Mode, path: &[&str]) -> Result<()> {
    let mut root = command(mode);
    let mut target = &mut root;
    for name in path {
        target = target.find_subcommand_mut(name).expect("known command");
    }
    target.print_help()?;
    println!();
    Ok(())
}
fn write_json<T: Serialize + ?Sized>(value: &T) -> Result<()> {
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}
#[derive(Serialize)]
struct Failure {
    status: &'static str,
    error: String,
}
/// Prints the failure result of a JSON command that has not printed a result.
fn report_failure(machine: bool, result: Result<()>) -> Result<()> {
    match result {
        Err(error) if machine && !matches!(error, Error::Reported(_)) => {
            write_json(&Failure {
                status: "error",
                error: error.to_string(),
            })?;
            Err(Error::Reported(Box::new(error)))
        }
        result => result,
    }
}
pub async fn execute(
    matches: &ArgMatches,
    mode: Mode,
    environment: &Environment,
    token: &CancellationToken,
    endpoints: Endpoints,
) -> Result<()> {
    if matches.get_flag("version") {
        std::io::stdout().write_all(concat!(env!("CARGO_PKG_VERSION"), "\n").as_bytes())?;
        return Ok(());
    }
    let root = command(mode);
    if cli_command_kit::write_completion(&root, matches, &mut std::io::stdout())?
        || cli_command_kit::write_skill(&root, matches, &help_options(), &mut std::io::stdout())?
    {
        return Ok(());
    }
    let json = matches.get_flag("json");
    match matches.subcommand() {
        Some(("ai", args)) => report_failure(json, ai(args, json, mode, environment)),
        Some(("dependencies", args)) => report_failure(
            json,
            dependencies(args, json, mode, environment, token).await,
        ),
        Some(("self", args)) if args.subcommand_name().is_some() => {
            report_failure(json, upgrade(json, mode, environment, token).await)
        }
        Some(("self", _)) => print_help(mode, &["self"]),
        Some(("youtube", args)) => {
            run_pipeline(args, mode, environment, true, token, endpoints).await
        }
        _ => run_pipeline(matches, mode, environment, false, token, endpoints).await,
    }
}

pub mod cache;
pub mod cli;
pub mod dependencies;
pub mod download;
pub mod llm;
pub mod manifest;
pub mod model;
pub mod parser;
pub mod process;
pub mod progress;
pub mod releases;
pub mod ui;
pub mod web;
pub mod youtube;
pub use tokio_util::sync::CancellationToken;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Dependencies(cli_deps::Error),
    #[error("AI extraction failed: {0}")]
    Llm(#[from] genai::Error),
    /// Every track was attempted, but the mix is incomplete.
    #[error("{}", incomplete(*failed, *total, playlist.as_deref()))]
    Partial {
        failed: usize,
        total: usize,
        playlist: Option<String>,
    },
    /// The JSON result already describes this failure.
    #[error(transparent)]
    Reported(Box<Error>),
}
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn is_cancelled(&self) -> bool {
        match self {
            Self::Cancelled => true,
            Self::Reported(error) => error.is_cancelled(),
            _ => false,
        }
    }
}

fn incomplete(failed: usize, total: usize, playlist: Option<&str>) -> String {
    let tracks = (failed > 0).then(|| {
        format!(
            "{failed} of {total} tracks failed to download; rerun the same set to retry failed tracks"
        )
    });
    playlist
        .map(|error| format!("generating playlist: {error}"))
        .into_iter()
        .chain(tracks)
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn cancellable<T>(
    token: &CancellationToken,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! { biased; _ = token.cancelled() => Err(Error::Cancelled), value = future => value }
}

impl From<cli_deps::Error> for Error {
    fn from(error: cli_deps::Error) -> Self {
        match error {
            cli_deps::Error::Cancelled => Self::Cancelled,
            error => Self::Dependencies(error),
        }
    }
}
impl From<cli_event_stream::Error> for Error {
    fn from(error: cli_event_stream::Error) -> Self {
        match error {
            cli_event_stream::Error::Invalid(message) => Self::Invalid(message),
            cli_event_stream::Error::Cancelled => Self::Cancelled,
            cli_event_stream::Error::Io(error) => Self::Io(error),
            cli_event_stream::Error::Json(error) => Self::Json(error),
        }
    }
}

use crate::{CancellationToken, Error, Result, llm::Environment, releases, ui::Ui};
use std::{ffi::OsString, path::PathBuf, sync::Arc};

/// The managed tools. A global copy that satisfies the minimum version takes
/// precedence over the managed one in `bin_dir`.
pub struct Dependencies {
    pub manager: cli_deps::Manager,
}
/// The tools a batch operation changed, and what kept it from changing others.
#[derive(Default)]
pub struct Changes {
    pub changed: Vec<String>,
    pub error: Option<Error>,
}
impl Changes {
    fn fail(&mut self, error: Error) {
        self.error = Some(match self.error.take() {
            None => error,
            Some(first) => Error::Invalid(format!("{first}\n{error}")),
        });
    }
}
impl Dependencies {
    pub fn new(environment: &Environment) -> Result<Self> {
        let directory = cli_deps::ensure_managed_bin_dir("fetch-mix")?;
        let path = cli_deps::managed_path(&directory, std::env::var_os("PATH").as_deref())?;
        let runner = Arc::new(cli_deps::ProcessRunner {
            path: Some(path),
            ..Default::default()
        });
        let release = releases::from_environment("FETCH_TRACK", "fetch-track-cli", environment)?;
        let mut track = cli_deps::Dependency::new("fetch-track", "1.4.0");
        track.install_url = "https://github.com/alexgorbatchev/fetch-track-cli".into();
        track.installer = Some(Arc::new(cli_deps::ReleaseInstaller {
            client: release.client,
            owner: release.owner,
            repo: release.repository,
            binary: "fetch-track".into(),
        }));
        let mut youtube = cli_deps::Dependency::new("yt-dlp", "2024.08.01");
        youtube.install_url = "https://github.com/yt-dlp/yt-dlp#installation".into();
        youtube.installer = Some(Arc::new(cli_deps::YtDlpInstaller {
            client: cli_deps::ReleaseClient::github()?,
        }));
        let mut ffmpeg = cli_deps::Dependency::new("ffmpeg", "4.4");
        ffmpeg.version_args = vec!["-version".into()];
        ffmpeg.install_url = "https://ffmpeg.org/download.html".into();
        ffmpeg.installer = Some(Arc::new(cli_deps::PackageInstaller {
            package: "ffmpeg".into(),
            runner: runner.clone(),
        }));
        let manager = cli_deps::Manager::new(cli_deps::Config {
            app_name: "fetch-mix".into(),
            dependencies: vec![track, youtube, ffmpeg],
            runner: Some(runner),
            bin_dir: Some(directory),
            // Version checks repeat while resolving executables and the child
            // PATH; installation clears the affected entries.
            cache: Some(Arc::new(cli_deps::MemoryCache::default())),
            search_path: None,
        })?;
        Ok(Self { manager })
    }
    /// The satisfying global or managed executable for `name`.
    pub async fn executable(&self, name: &str, token: &CancellationToken) -> Result<PathBuf> {
        Ok(self.manager.executable(name, token).await?)
    }
    /// The PATH for child processes, which resolves each tool to the copy
    /// `executable` selects, including lookups the child makes itself.
    pub async fn child_path(&self, token: &CancellationToken) -> Result<OsString> {
        Ok(self.manager.child_path(token).await?)
    }
    /// How to run `name` without requiring that every tool is satisfied, for
    /// previews. Nothing is installed.
    pub async fn preview(
        &self,
        name: &str,
        token: &CancellationToken,
    ) -> Result<(PathBuf, OsString)> {
        let path = match self.child_path(token).await {
            Ok(path) => path,
            Err(error) if error.is_cancelled() => return Err(error),
            Err(_) => {
                cli_deps::managed_path(self.manager.bin_dir(), std::env::var_os("PATH").as_deref())?
            }
        };
        match self.executable(name, token).await {
            Ok(executable) => Ok((executable, path)),
            Err(error) if error.is_cancelled() => Err(error),
            Err(_) => Ok((name.into(), path)),
        }
    }
    /// Installs or updates `names`, or every unsatisfied tool (install) or every
    /// tool (update). A failure does not keep the others from changing.
    pub async fn change(
        &self,
        names: &[String],
        update: bool,
        token: &CancellationToken,
    ) -> Result<Changes> {
        let mut changes = Changes::default();
        if names.is_empty() {
            let outcome = if update {
                self.manager.update_all(token).await?
            } else {
                self.manager.install_unsatisfied(token).await?
            };
            changes.changed = outcome.completed;
            for failure in outcome.failures {
                changes.fail(Error::Invalid(format!(
                    "{}: {}",
                    failure.name, failure.error
                )));
            }
            return Ok(changes);
        }
        for name in names {
            let result = if update {
                self.manager.update(name, token).await
            } else {
                self.manager.install(name, token).await
            };
            match result {
                Ok(()) => changes.changed.push(name.clone()),
                Err(cli_deps::Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => changes.fail(Error::Invalid(format!("{name}: {error}"))),
            }
        }
        Ok(changes)
    }
    /// Makes sure every tool is usable, installing missing ones with consent.
    /// Messages are diagnostics, so results stay machine-readable.
    pub async fn ensure(
        &self,
        auto_install: bool,
        prompt: bool,
        ui: &Ui,
        token: &CancellationToken,
    ) -> Result<()> {
        let reports = self.manager.verify(token).await?;
        let Some(missing) = unsatisfied(&reports) else {
            return Ok(());
        };
        let consent = if auto_install {
            true
        } else if !prompt {
            false
        } else {
            ui.diagnostic(format!("Missing or outdated dependencies: {missing}"))?;
            ui.diagnostic("Install them into the managed directory? [y/N]")?;
            matches!(
                read_line(token).await?.trim().to_ascii_lowercase().as_str(),
                "y" | "yes"
            )
        };
        if !consent {
            return Err(cli_deps::Error::Unsatisfied(missing).into());
        }
        ui.diagnostic(format!("Installing dependencies: {missing}"))?;
        let changes = self.change(&[], false, token).await?;
        for name in &changes.changed {
            ui.diagnostic(format!("installed: {name}"))?;
        }
        if let Some(error) = changes.error {
            return Err(error);
        }
        // An installer can succeed without providing a satisfying version.
        let reports = self.manager.verify(token).await?;
        match unsatisfied(&reports) {
            None => Ok(()),
            Some(missing) => Err(cli_deps::Error::Unsatisfied(missing).into()),
        }
    }
}
/// Describes the unsatisfied tools, if any.
pub fn unsatisfied(reports: &[cli_deps::DependencyReport]) -> Option<String> {
    let missing = reports
        .iter()
        .filter(|report| !report.satisfied)
        .map(cli_deps::DependencyReport::summary)
        .collect::<Vec<_>>();
    (!missing.is_empty()).then(|| missing.join(", "))
}
pub async fn read_line(token: &CancellationToken) -> Result<String> {
    if token.is_cancelled() {
        return Err(Error::Cancelled);
    }
    // A detached native input thread avoids Tokio's uninterruptible stdin task
    // delaying runtime shutdown after cancellation. Only one prompt is active.
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = std::io::stdin().read_line(&mut line).map(|_| line);
        let _ = sender.send(result);
    });
    crate::cancellable(token, async {
        Ok(receiver
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))??)
    })
    .await
}

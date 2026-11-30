use super::*;

/// A provider as JSON callers read it.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ProviderResult {
    #[serde(rename = "ID")]
    id: &'static str,
    name: &'static str,
    default_model: String,
    env_var: &'static str,
    status: &'static str,
    active: bool,
    is_default: bool,
}
impl From<llm::ProviderStatus> for ProviderResult {
    fn from(state: llm::ProviderStatus) -> Self {
        Self {
            id: state.provider.id,
            name: state.provider.name,
            default_model: state.model,
            env_var: state.provider.environment[0],
            status: state.status,
            active: state.active,
            is_default: state.default,
        }
    }
}
#[derive(Serialize)]
struct ProviderList {
    providers: Vec<ProviderResult>,
}
pub(super) fn ai(
    matches: &ArgMatches,
    json: bool,
    mode: Mode,
    environment: &Environment,
) -> Result<()> {
    let ui = Ui::new(mode, std::io::stdout());
    let mut providers = llm::statuses(environment)
        .into_iter()
        .map(ProviderResult::from)
        .collect::<Vec<_>>();
    if let Some(("inspect", args)) = matches.subcommand() {
        let Some(name) = args.get_one::<String>("provider") else {
            if json {
                return Err(Error::Invalid("a target is required".into()));
            }
            return print_help(mode, &["ai", "inspect"]);
        };
        let found = llm::find(name)?;
        providers.retain(|provider| provider.id == found.id);
        let provider = &providers[0];
        if json {
            return write_json(provider);
        }
        ui.status("provider", provider.id)?;
        ui.status("name", provider.name)?;
        ui.status("default_model", &provider.default_model)?;
        ui.status("env_var", provider.env_var)?;
        return ui.status("status", provider.status);
    }
    if json {
        return write_json(&ProviderList { providers });
    }
    if !ui.human() {
        for provider in &providers {
            ui.line(format!(
                "{}\t{}\t{}\t{}",
                provider.id, provider.default_model, provider.env_var, provider.status
            ))?
        }
        return Ok(());
    }
    let mut table = comfy_table::Table::new();
    table
        .set_header(["Provider", "Default model", "Environment", "Status"])
        .set_content_arrangement(comfy_table::ContentArrangement::Dynamic)
        .set_width(u16::try_from(cli_command_kit::terminal_width().max(80)).unwrap_or(u16::MAX));
    for provider in &providers {
        table.add_row([
            provider.id,
            &provider.default_model,
            provider.env_var,
            provider.status,
        ]);
    }
    ui.line(table.to_string())
}

#[derive(Serialize)]
struct DependencyResult {
    status: &'static str,
    dependencies: Vec<cli_deps::DependencyReport>,
    changed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}
pub(super) async fn dependencies(
    matches: &ArgMatches,
    json: bool,
    mode: Mode,
    environment: &Environment,
    token: &CancellationToken,
) -> Result<()> {
    let dependencies = Dependencies::new(environment)?;
    let ui = Ui::new(mode, std::io::stdout());
    let (action, args) = matches.subcommand().unwrap_or(("verify", matches));
    let mut changes = crate::dependencies::Changes::default();
    if action != "verify" {
        let update = action == "update";
        let names = args
            .get_many::<String>("dependency")
            .map(|names| names.cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        if ui.human() && !json {
            let verb = if update { "Updating" } else { "Installing" };
            ui.line(match names.as_slice() {
                [] if update => "Updating all dependencies to latest versions...".into(),
                [] => "Checking and installing missing dependencies...".into(),
                names => format!("{verb} {}...", names.join(", ")),
            })?;
        }
        changes = dependencies.change(&names, update, token).await?;
        if !json {
            let done = if update { "updated" } else { "installed" };
            for name in &changes.changed {
                if ui.human() {
                    ui.line(format!("[OK] {name} {done} successfully."))?;
                } else {
                    ui.line(format!("OK: {done} {name}"))?;
                }
            }
            if let Some(error) = changes.error {
                return Err(error);
            }
            if changes.changed.is_empty() {
                if ui.human() {
                    ui.line("All dependencies are already satisfied.")?;
                } else {
                    ui.status("status", "satisfied")?;
                }
            }
            return Ok(());
        }
    }
    let reports = dependencies.manager.verify(token).await?;
    let missing =
        unsatisfied(&reports).map(|missing| Error::from(cli_deps::Error::Unsatisfied(missing)));
    if json {
        let errors = [&changes.error, &missing]
            .into_iter()
            .flatten()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        write_json(&DependencyResult {
            status: if errors.is_empty() { "ok" } else { "error" },
            dependencies: reports,
            changed: changes.changed,
            error: (!errors.is_empty()).then(|| errors.join("\n")),
        })?;
        return match errors.is_empty() {
            true => Ok(()),
            false => Err(Error::Reported(Box::new(Error::Invalid(errors.join("\n"))))),
        };
    }
    for report in &reports {
        let version = match report.detected_version.as_str() {
            "" => "unknown",
            version => version,
        };
        ui.line(match (ui.human(), report.satisfied, report.installed) {
            (true, true, _) => format!(
                "{}: {version} (min {}) [OK]",
                report.name, report.min_version
            ),
            (true, _, false) => {
                format!("{}: missing in PATH [FAIL] - {}", report.name, report.error)
            }
            (true, ..) => format!(
                "{}: {version} (min {}) [FAIL] - {}",
                report.name, report.min_version, report.error
            ),
            (_, true, _) => format!(
                "{}: ok (version {version}, min {})",
                report.name, report.min_version
            ),
            (_, _, false) => format!("{}: missing", report.name),
            _ => format!(
                "{}: fail (version {version}, min {})",
                report.name, report.min_version
            ),
        })?;
    }
    match missing {
        Some(error) => {
            if !ui.human() {
                ui.status("status", "error")?;
            }
            Err(error)
        }
        None if ui.human() => ui.line("\nAll required dependencies are installed and operational."),
        None => ui.status("status", "ok"),
    }
}

#[derive(Serialize)]
struct UpgradeResult {
    status: &'static str,
    version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}
pub(super) async fn upgrade(
    json: bool,
    mode: Mode,
    environment: &Environment,
    token: &CancellationToken,
) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let ui = Ui::new(mode, std::io::stdout());
    if ui.human() && !json {
        ui.line(format!(
            "Checking for a newer fetch-mix release (current version: {current})..."
        ))?;
    }
    let update = async {
        let updater = cli_deps::Updater {
            channel: Some(releases::from_environment(
                "FETCH_MIX",
                "fetch-mix-cli",
                environment,
            )?),
        };
        Ok::<_, Error>(updater.update_running(current, token).await?)
    }
    .await;
    let (status, version) = match update {
        Ok(cli_deps::Update::Current(version)) => ("current", version),
        Ok(cli_deps::Update::Installed(version)) => ("ok", version),
        Err(error) if json => {
            write_json(&UpgradeResult {
                status: "error",
                version: current.into(),
                error: Some(error.to_string()),
            })?;
            return Err(Error::Reported(Box::new(error)));
        }
        Err(error) => return Err(error),
    };
    if json {
        return write_json(&UpgradeResult {
            status,
            version,
            error: None,
        });
    }
    match (ui.human(), status) {
        (true, "current") => ui.line(format!("fetch-mix is already up to date ({version}).")),
        (true, _) => ui.line(format!("[OK] Upgraded fetch-mix to version {version}.")),
        (_, "current") => {
            ui.status("status", status)?;
            ui.status("version", version)
        }
        _ => ui.line(format!("OK: upgraded fetch-mix to {version}")),
    }
}

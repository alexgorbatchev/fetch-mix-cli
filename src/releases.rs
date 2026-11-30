use crate::{Error, Result, llm::Environment};

const GITHUB: &str = "https://github.com";
const OWNER: &str = "alexgorbatchev";

/// The release channel of `repository`: GitHub Releases, or the source that the
/// `<prefix>_RUST_RELEASE_*` variables name together.
pub fn from_environment(
    prefix: &str,
    repository: &str,
    environment: &Environment,
) -> Result<cli_deps::ReleaseChannel> {
    let values = ["BASE_URL", "OWNER", "REPO"].map(|suffix| {
        environment
            .get(&format!("{prefix}_RUST_RELEASE_{suffix}"))
            .map(String::as_str)
            .unwrap_or_default()
            .trim()
    });
    if values.iter().all(|value| value.is_empty()) {
        return Ok(cli_deps::ReleaseChannel::new(GITHUB, OWNER, repository)?);
    }
    if values.iter().any(|value| value.is_empty()) {
        return Err(Error::Invalid(format!(
            "{prefix}_RUST_RELEASE_BASE_URL, OWNER and REPO must all be configured"
        )));
    }
    let [base, owner, repository] = values;
    Ok(cli_deps::ReleaseChannel::new(base, owner, repository)?)
}

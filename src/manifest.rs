use crate::{
    Error, Result,
    cache::atomic_write,
    model::{SkippedItem, Track},
};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
const FILE: &str = "mix_manifest.json";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub index: usize,
    #[serde(flatten)]
    pub track: Track,
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actual_file: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub duration: f64,
    #[serde(default, skip_serializing_if = "is_zero_hz")]
    pub bandwidth_hz: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quality_rating: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_offset_db: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}
fn is_zero(value: &f64) -> bool {
    *value == 0.0
}
fn is_zero_hz(value: &u64) -> bool {
    *value == 0
}
impl Entry {
    pub fn planned(index: usize, track: &Track, status: &str) -> Self {
        Self {
            index,
            track: track.clone(),
            status: status.into(),
            actual_file: String::new(),
            duration: 0.0,
            bandwidth_hz: 0,
            quality_rating: String::new(),
            gain_offset_db: 0.0,
            source_url: String::new(),
            error: String::new(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub mix_title: String,
    pub target_dir: String,
    pub created_at: String,
    pub updated_at: String,
    pub tracks: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedItem>,
}
impl Manifest {
    pub fn plan(
        directory: &Path,
        title: &str,
        tracks: &[Track],
        skipped: &[SkippedItem],
        status: &str,
    ) -> Result<Self> {
        let now = chrono::Utc::now().to_rfc3339();
        Ok(Self {
            mix_title: title.into(),
            target_dir: utf8(directory)?,
            created_at: now.clone(),
            updated_at: now,
            tracks: tracks
                .iter()
                .enumerate()
                .map(|(i, track)| Entry::planned(i + 1, track, status))
                .collect(),
            skipped: skipped.to_vec(),
        })
    }
    pub fn load_or_create(
        directory: &Path,
        title: &str,
        tracks: &[Track],
        skipped: &[SkippedItem],
    ) -> Result<Self> {
        let path = directory.join(FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Self::plan(directory, title, tracks, skipped, "pending");
            }
            Err(e) => {
                return Err(Error::Invalid(format!(
                    "reading mix manifest {}: {e}",
                    path.display()
                )));
            }
        };
        let invalid = |problem: String| {
            Error::Invalid(format!(
                "invalid mix manifest {}: {problem}; repair it or choose a new --out-dir",
                path.display()
            ))
        };
        let mut manifest: Self =
            serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
        if manifest.mix_title != title
            || manifest.tracks.len() != tracks.len()
            || manifest
                .tracks
                .iter()
                .zip(tracks)
                .enumerate()
                .any(|(i, (a, b))| a.index != i + 1 || a.track != *b)
        {
            return Err(Error::Invalid("output directory contains a different tracklist; choose a new --out-dir to preserve existing downloads".into()));
        }
        for entry in &manifest.tracks {
            if !matches!(entry.status.as_str(), "pending" | "completed" | "failed") {
                return Err(invalid(format!(
                    "track {} has unknown status {:?}",
                    entry.index, entry.status
                )));
            }
            if !entry.actual_file.is_empty() && !safe_name(&entry.actual_file) {
                return Err(invalid(format!(
                    "track {} names a file outside the directory",
                    entry.index
                )));
            }
        }
        manifest.target_dir = utf8(directory)?;
        manifest.skipped = skipped.to_vec();
        Ok(manifest)
    }
    pub fn save(&self, directory: &Path) -> Result<()> {
        let mut manifest = self.clone();
        manifest.updated_at = chrono::Utc::now().to_rfc3339();
        atomic_write(
            &directory.join(FILE),
            &serde_json::to_vec_pretty(&manifest)?,
        )
    }
}
fn utf8(directory: &Path) -> Result<String> {
    directory
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Invalid("output directory is not UTF-8".into()))
}
pub fn safe_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains(['\n', '\r'])
}

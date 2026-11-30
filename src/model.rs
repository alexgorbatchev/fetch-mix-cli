use serde::{Deserialize, Deserializer, Serialize};

/// Reads an explicit `null` as the default value: yt-dlp and AI providers send
/// `null` for values they do not know.
pub fn nullable<'de, T, D>(deserializer: D) -> std::result::Result<T, D::Error>
where
    T: Deserialize<'de> + Default,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    #[serde(default, deserialize_with = "nullable")]
    pub artist: String,
    #[serde(default, deserialize_with = "nullable")]
    pub title: String,
    #[serde(default, deserialize_with = "nullable")]
    pub raw_string: String,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "String::is_empty"
    )]
    pub timestamp: String,
}
impl Track {
    pub fn new(artist: &str, title: &str, timestamp: &str) -> Self {
        let artist = artist.trim().to_owned();
        let title = title.trim().to_owned();
        Self {
            raw_string: format!("{artist} - {title}"),
            artist,
            title,
            timestamp: timestamp.trim().to_owned(),
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedItem {
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "String::is_empty"
    )]
    pub timestamp: String,
    #[serde(default, deserialize_with = "nullable")]
    pub raw_text: String,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "String::is_empty"
    )]
    pub reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extraction {
    #[serde(default, deserialize_with = "nullable")]
    pub found: bool,
    #[serde(default, deserialize_with = "nullable")]
    pub comment_id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub tracks: Vec<Track>,
    #[serde(default, deserialize_with = "nullable")]
    pub skipped_items: Vec<SkippedItem>,
}
impl Extraction {
    pub fn normalize(&mut self) {
        self.tracks = self
            .tracks
            .iter()
            .filter(|t| !t.artist.trim().is_empty() && !t.title.trim().is_empty())
            .map(|t| Track::new(&t.artist, &t.title, &t.timestamp))
            .collect();
    }
}

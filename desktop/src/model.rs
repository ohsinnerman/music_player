//! The API contract (mirrors backend/src/domain/types.ts) plus local-file fields.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Artwork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large: Option<String>,
}

impl Artwork {
    /// Best URL up to the given size: 0 small, 1 medium, 2 large.
    pub fn pick(&self, size: u8) -> Option<&str> {
        let order: [&Option<String>; 3] = match size {
            0 => [&self.small, &self.medium, &self.large],
            1 => [&self.medium, &self.large, &self.small],
            _ => [&self.large, &self.medium, &self.small],
        };
        order.into_iter().flatten().next().map(String::as_str)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct NamedRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AlbumRef {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<NamedRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumRef>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub artwork: Artwork,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default = "full")]
    pub stream_kind: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// A file on this PC (provider "local").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    /// For local files: "FLAC 24/96" etc., from the tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

fn full() -> String {
    "full".into()
}

impl Track {
    pub fn artist_names(&self) -> String {
        let names: Vec<&str> = self.artists.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect();
        if names.is_empty() { "Unknown artist".into() } else { names.join(", ") }
    }
    pub fn is_local(&self) -> bool {
        self.local_path.is_some()
    }
    pub fn is_preview(&self) -> bool {
        self.stream_kind == "preview"
    }
    /// Key for the cover in the image cache (URL, or the file for local songs).
    pub fn art_key(&self, size: u8) -> Option<String> {
        if let Some(p) = &self.local_path {
            return Some(format!("file-art:{p}"));
        }
        self.artwork.pick(size).map(str::to_owned)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<NamedRef>,
    #[serde(default)]
    pub artwork: Artwork,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub album_type: Option<String>,
    #[serde(default)]
    pub tracks: Option<Vec<Track>>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub image: Artwork,
    #[serde(default)]
    pub followers: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub image: Artwork,
    #[serde(default)]
    pub followers: Option<u64>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub top_tracks: Vec<Track>,
    #[serde(default)]
    pub albums: Vec<Album>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub artwork: Artwork,
    #[serde(default)]
    pub owner: Option<NamedRef>,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub tracks: Option<Vec<Track>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Genre {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub colors: Vec<String>,
    #[serde(default)]
    pub image: Option<String>,
}

/// Anything the catalogue returns in a section or as the top search hit.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    Track(Track),
    Album(Album),
    Artist(Artist),
    Playlist(Playlist),
    Genre(Genre),
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SearchResults {
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    #[serde(default)]
    pub top: Option<Item>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GenrePage {
    pub genre: Genre,
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Lyrics {
    #[serde(default)]
    pub synced: Option<Vec<LyricLine>>,
    #[serde(default)]
    pub plain: Option<String>,
    #[serde(default)]
    pub instrumental: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StreamInfo {
    pub url: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Deserialize)]
pub struct Envelope<T> {
    pub data: T,
}

pub fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let s = secs.floor() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_with_mixed_items() {
        let json = r##"{"data":[{"id":"s1","title":"Hot","layout":"shelf","items":[
            {"kind":"track","id":"audius:1","title":"A","artists":[{"id":"x","name":"X"}],"durationMs":1000,"artwork":{},"explicit":false,"streamKind":"full","provider":"audius"},
            {"kind":"album","id":"deezer:2","title":"B","artists":[],"artwork":{"large":"u"},"albumType":"album","provider":"deezer"},
            {"kind":"genre","id":"g","name":"Rock","colors":["#000","#fff"]},
            {"kind":"something-new","id":"?"}
        ]}]}"##;
        let env: Envelope<Vec<Section>> = serde_json::from_str(json).unwrap();
        let items = &env.data[0].items;
        assert!(matches!(items[0], Item::Track(_)));
        assert!(matches!(items[1], Item::Album(_)));
        assert!(matches!(items[2], Item::Genre(_)));
        assert!(matches!(items[3], Item::Unknown));
    }

    #[test]
    fn artwork_falls_back() {
        let a = Artwork { small: None, medium: Some("m".into()), large: None };
        assert_eq!(a.pick(0), Some("m"));
        assert_eq!(a.pick(2), Some("m"));
    }

    #[test]
    fn formats_time() {
        assert_eq!(fmt_time(0.0), "0:00");
        assert_eq!(fmt_time(61.9), "1:01");
        assert_eq!(fmt_time(3725.0), "1:02:05");
    }
}

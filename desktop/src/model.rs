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
    /// More from a local file's tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Box<FileInfo>>,
}

/// Tags of a song on this PC that the catalogue model has no place for.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    #[serde(default)]
    pub track_no: Option<u32>,
    #[serde(default)]
    pub disc_no: Option<u32>,
    #[serde(default)]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    /// ReplayGain (dB) and peaks (linear).
    #[serde(default)]
    pub rg_track: Option<f32>,
    #[serde(default)]
    pub rg_album: Option<f32>,
    #[serde(default)]
    pub rg_track_peak: Option<f32>,
    #[serde(default)]
    pub rg_album_peak: Option<f32>,
    /// The tags had no title or no artist (the name came from the file name or the AI).
    #[serde(default)]
    pub untagged: bool,
    /// The title / artist shown came from the file name, not the tags.
    #[serde(default)]
    pub title_from_name: bool,
    #[serde(default)]
    pub artist_from_name: bool,
    /// File name, for identification.
    #[serde(default)]
    pub file_name: String,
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
            // The file's own cover first; the album cover from the web when it has none.
            return Some(match self.artwork.pick(size) {
                Some(u) => format!("file-art:{p}\n{u}"),
                None => format!("file-art:{p}"),
            });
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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Lyrics {
    #[serde(default)]
    pub synced: Option<Vec<LyricLine>>,
    #[serde(default)]
    pub plain: Option<String>,
    #[serde(default)]
    pub instrumental: bool,
}

/* ───────────── Accounts ───────────── */

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub email: String,
    pub display_name: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthPayload {
    #[serde(default)]
    pub user: Option<User>,
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Features {
    #[serde(default)]
    pub identify: bool,
    #[serde(default)]
    pub ai: bool,
    #[serde(default)]
    pub listen: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ServerConfig {
    #[serde(default)]
    pub registration: bool,
    #[serde(default)]
    pub features: Features,
}

/// A playlist stored in the user's account (`/me/playlists`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPlaylist {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub track_count: Option<usize>,
    #[serde(default)]
    pub tracks: Option<Vec<Track>>,
    #[serde(default)]
    pub artwork: Artwork,
}

/* ───────────── AI identification ───────────── */

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongMatch {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AiUse {
    #[serde(default)]
    pub used: bool,
    #[serde(default)]
    pub available: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identification {
    #[serde(default)]
    pub r#match: Option<SongMatch>,
    #[serde(default)]
    pub lyrics: Option<Lyrics>,
    #[serde(default)]
    pub ai: AiUse,
    #[serde(default)]
    pub can_listen: bool,
    #[serde(default)]
    pub transcript: Option<String>,
}

/// What we know about a file's identity (kept between runs).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Ident {
    /// "found" | "nolyrics" | "error"
    pub status: String,
    #[serde(default)]
    pub matched: Option<SongMatch>,
    #[serde(default)]
    pub can_listen: bool,
    #[serde(default)]
    pub listened: bool,
    /// Unix seconds.
    #[serde(default)]
    pub at: u64,
}

/* ───────────── Web details for songs on this PC ───────────── */

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SummarySource {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumInfo {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub summary_source: Option<SummarySource>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub fans: Option<u64>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub summary_source: Option<SummarySource>,
}

/* ───────────── Headphone EQ (AutoEq) ───────────── */

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EqFilter {
    /// "PK" | "LSC" | "HSC"
    #[serde(rename = "type")]
    pub kind: String,
    pub fc: f64,
    pub gain_db: f64,
    pub q: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HeadphoneProfile {
    pub name: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub rig: Option<String>,
    pub path: String,
    #[serde(default)]
    pub preamp_db: f64,
    #[serde(default)]
    pub filters: Vec<EqFilter>,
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

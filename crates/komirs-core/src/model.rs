use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MangaStatus {
    Unknown,
    Ongoing,
    Completed,
    Hiatus,
    Cancelled,
}

impl MangaStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Tidak diketahui",
            Self::Ongoing => "Berlanjut",
            Self::Completed => "Tamat",
            Self::Hiatus => "Hiatus",
            Self::Cancelled => "Dihentikan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadingMode {
    VerticalWebtoon,
    SinglePage,
}

impl ReadingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VerticalWebtoon => "vertical_webtoon",
            Self::SinglePage => "single_page",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "single_page" => Self::SinglePage,
            _ => Self::VerticalWebtoon,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::VerticalWebtoon => "Gulir Vertikal (Webtoon)",
            Self::SinglePage => "Halaman Tunggal",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manga {
    pub source_id: String,
    pub manga_id: String,
    pub title: String,
    pub cover_url: Option<String>,
    pub latest_chapter: Option<String>,
    pub web_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MangaDetail {
    pub manga: Manga,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub status: MangaStatus,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub rating: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MangaPage {
    pub items: Vec<Manga>,
    pub has_next: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub source_id: String,
    pub manga_id: String,
    pub chapter_id: String,
    pub number: f32,
    pub name: String,
    pub published_at: Option<String>,
    pub web_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub index: usize,
    pub image_url: String,
    pub referer: Option<String>,
    /// Optional width and height reported by API (e.g. Shinigami dims) to avoid layout shift.
    pub dims: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    ShinigamiApi,
    VoratoonRsc,
    NhentaiApi,
    CosplayRule34,
    HtmlSelector,
    LocalFolder,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ShinigamiApi => "REST JSON API",
            Self::VoratoonRsc => "Next.js RSC Stream",
            Self::NhentaiApi => "nhentai API v2",
            Self::CosplayRule34 => "CosplayRule34 API/HTML",
            Self::HtmlSelector => "HTML Selector (TOML)",
            Self::LocalFolder => "Lokal (.cbz / Folder)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub kind: SourceKind,
    pub base_url: String,
    pub api_url: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceHeaders {
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    #[serde(default)]
    pub image_proxy_prefix: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceEndpoints {
    pub popular: Option<String>,
    pub latest: Option<String>,
    pub search: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceSelectors {
    pub list_item: Option<String>,
    pub title: Option<String>,
    pub url: Option<String>,
    pub cover: Option<String>,
    pub detail_title: Option<String>,
    pub detail_description: Option<String>,
    pub detail_author: Option<String>,
    pub detail_status: Option<String>,
    pub detail_genres: Option<String>,
    pub chapter_item: Option<String>,
    pub chapter_title: Option<String>,
    pub chapter_url: Option<String>,
    pub page_image: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    pub source: SourceConfigMeta,
    #[serde(default)]
    pub headers: SourceHeaders,
    #[serde(default)]
    pub endpoints: SourceEndpoints,
    #[serde(default)]
    pub selectors: SourceSelectors,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfigMeta {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub base_url: String,
    pub api_url: Option<String>,
}

fn default_lang() -> String {
    "id".to_string()
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceOverride {
    pub source_id: String,
    pub base_url: String,
    pub api_url: Option<String>,
    pub cookie: String,
    pub user_agent: String,
    pub enabled: bool,
}

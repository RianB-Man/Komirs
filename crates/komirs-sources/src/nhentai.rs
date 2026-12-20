use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, NetClient, Page, SourceInfo,
    SourceKind,
};
use serde::Deserialize;
use std::sync::{Arc, RwLock};

const DEFAULT_THUMB_CDN: &str = "https://t1.nhentai.net";
const DEFAULT_IMG_CDN: &str = "https://i1.nhentai.net";

pub struct NhentaiSource {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub base_url: String,
    pub api_url: String,
    pub user_agent: String,
    pub cookie: String,
    pub enabled: bool,
    pub net: NetClient,
    pub cdn_cache: Arc<RwLock<Option<(String, String)>>>,
}

#[derive(Debug, Deserialize)]
struct CdnDto {
    #[serde(default)]
    image_servers: Vec<String>,
    #[serde(default)]
    thumb_servers: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PaginatedGalleriesDto {
    #[serde(default)]
    result: Vec<GalleryListItemDto>,
    #[serde(default)]
    num_pages: u32,
}

#[derive(Debug, Deserialize)]
struct GalleryListItemDto {
    id: u64,
    #[serde(default)]
    english_title: String,
    #[serde(default)]
    japanese_title: Option<String>,
    #[serde(default)]
    thumbnail: String,
    #[serde(default)]
    num_pages: u32,
}

#[derive(Debug, Deserialize)]
struct GalleryDetailDto {
    id: u64,
    title: GalleryTitleDto,
    cover: CoverInfoDto,
    #[serde(default)]
    scanlator: String,
    #[serde(default)]
    upload_date: i64,
    #[serde(default)]
    tags: Vec<TagDto>,
    #[serde(default)]
    num_pages: u32,
    #[serde(default)]
    num_favorites: u64,
    #[serde(default)]
    pages: Vec<PageInfoDto>,
}

#[derive(Debug, Deserialize)]
struct GalleryTitleDto {
    #[serde(default)]
    english: String,
    #[serde(default)]
    japanese: Option<String>,
    #[serde(default)]
    pretty: String,
}

#[derive(Debug, Deserialize)]
struct CoverInfoDto {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize)]
struct TagDto {
    #[serde(rename = "type", default)]
    tag_type: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct PageInfoDto {
    #[serde(default)]
    number: u32,
    #[serde(default)]
    path: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

impl NhentaiSource {
    pub fn new(
        id: String,
        name: String,
        lang: String,
        base_url: String,
        api_url: Option<String>,
        user_agent: String,
        cookie: String,
        enabled: bool,
        net: NetClient,
    ) -> Self {
        let resolved_api = api_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{}/api/v2", base_url.trim_end_matches('/')));

        Self {
            id,
            name,
            lang,
            base_url,
            api_url: resolved_api,
            user_agent,
            cookie,
            enabled,
            net,
            cdn_cache: Arc::new(RwLock::new(None)),
        }
    }

    fn ua_opt(&self) -> Option<&str> {
        (!self.user_agent.trim().is_empty()).then_some(self.user_agent.as_str())
    }

    fn referer_str(&self) -> String {
        format!("{}/", self.base_url.trim_end_matches('/'))
    }

    /// Splits cookie vs `Authorization` header (`Key <api_key>` or `User <token>`).
    fn auth_parts(&self) -> (Option<&str>, Vec<(&str, &str)>) {
        let raw = self.cookie.trim();
        let mut headers = vec![("Accept", "application/json")];
        if raw.is_empty() {
            return (None, headers);
        }
        if raw.starts_with("Key ") || raw.starts_with("User ") {
            headers.push(("Authorization", raw));
            return (None, headers);
        }
        (Some(raw), headers)
    }

    async fn get_json_text(&self, url: &str) -> Result<String> {
        let referer = self.referer_str();
        let (cookie_opt, headers) = self.auth_parts();
        self.net
            .get_text(url, self.ua_opt(), Some(&referer), cookie_opt, &headers)
            .await
    }

    async fn cdn_bases(&self) -> (String, String) {
        if let Ok(guard) = self.cdn_cache.read() {
            if let Some(cached) = guard.as_ref() {
                return cached.clone();
            }
        }

        let cdn_url = format!("{}/cdn", self.api_url.trim_end_matches('/'));
        let pair = match self.get_json_text(&cdn_url).await {
            Ok(raw) => match serde_json::from_str::<CdnDto>(&raw) {
                Ok(dto) => (
                    dto.thumb_servers
                        .into_iter()
                        .next()
                        .map(|s| s.trim_end_matches('/').to_string())
                        .unwrap_or_else(|| DEFAULT_THUMB_CDN.to_string()),
                    dto.image_servers
                        .into_iter()
                        .next()
                        .map(|s| s.trim_end_matches('/').to_string())
                        .unwrap_or_else(|| DEFAULT_IMG_CDN.to_string()),
                ),
                Err(_) => (DEFAULT_THUMB_CDN.to_string(), DEFAULT_IMG_CDN.to_string()),
            },
            Err(_) => (DEFAULT_THUMB_CDN.to_string(), DEFAULT_IMG_CDN.to_string()),
        };

        if let Ok(mut guard) = self.cdn_cache.write() {
            *guard = Some(pair.clone());
        }
        pair
    }

    fn map_list_item(&self, item: &GalleryListItemDto, thumb_base: &str) -> Manga {
        let id_str = item.id.to_string();
        let title = if !item.english_title.trim().is_empty() {
            item.english_title.trim().to_string()
        } else {
            item.japanese_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&id_str)
                .to_string()
        };
        let cover_url = (!item.thumbnail.trim().is_empty())
            .then(|| join_cdn_path(thumb_base, &item.thumbnail));
        let base = self.base_url.trim_end_matches('/');

        Manga {
            source_id: self.id.clone(),
            manga_id: id_str.clone(),
            title,
            cover_url,
            latest_chapter: (item.num_pages > 0).then(|| format!("{} hal", item.num_pages)),
            web_url: format!("{base}/g/{id_str}/"),
        }
    }

    fn map_detail_dto(
        &self,
        dto: &GalleryDetailDto,
        thumb_base: &str,
    ) -> (MangaDetail, Vec<Chapter>) {
        let id_str = dto.id.to_string();
        let base = self.base_url.trim_end_matches('/');
        let title = pick_non_empty(&[
            Some(dto.title.english.as_str()),
            Some(dto.title.pretty.as_str()),
            dto.title.japanese.as_deref(),
        ])
        .unwrap_or_else(|| id_str.clone());

        let cover_url =
            (!dto.cover.path.trim().is_empty()).then(|| join_cdn_path(thumb_base, &dto.cover.path));

        let collect_tags = |kind: &str| -> Vec<String> {
            dto.tags
                .iter()
                .filter(|t| t.tag_type.eq_ignore_ascii_case(kind) && !t.name.trim().is_empty())
                .map(|t| t.name.trim().to_string())
                .collect()
        };

        let groups = collect_tags("group");
        let artists = collect_tags("artist");
        let author = if !groups.is_empty() {
            Some(groups.join(", "))
        } else if !artists.is_empty() {
            Some(artists.join(", "))
        } else {
            None
        };
        let artist = (!artists.is_empty()).then(|| artists.join(", "));

        let mut genres = Vec::new();
        for kind in ["language", "category", "parody", "tag"] {
            for name in collect_tags(kind) {
                if !genres.contains(&name) {
                    genres.push(name);
                }
            }
        }

        let uploaded = format_unix_date(dto.upload_date);
        let mut desc_parts = vec![format!("Kode galeri: #{id_str}"), format!("{} halaman", dto.num_pages), format!("{} favorit", dto.num_favorites)];
        if !uploaded.is_empty() {
            desc_parts.push(format!("Diunggah: {uploaded}"));
        }
        if !dto.scanlator.trim().is_empty() {
            desc_parts.push(format!("Scanlator: {}", dto.scanlator.trim()));
        }
        if let Some(jp) = dto
            .title
            .japanese
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != title)
        {
            desc_parts.push(format!("Judul asli: {jp}"));
        }

        let web_url = format!("{base}/g/{id_str}/");
        let chapter_name = if dto.num_pages > 0 {
            format!("Galeri Lengkap ({} halaman)", dto.num_pages)
        } else {
            "Galeri Lengkap".to_string()
        };

        let manga = Manga {
            source_id: self.id.clone(),
            manga_id: id_str.clone(),
            title,
            cover_url,
            latest_chapter: Some(format!("{} hal", dto.num_pages)),
            web_url: web_url.clone(),
        };

        let detail = MangaDetail {
            manga,
            author,
            artist,
            status: MangaStatus::Completed,
            description: Some(desc_parts.join(" | ")),
            genres,
            rating: None,
        };

        let chapters = vec![Chapter {
            source_id: self.id.clone(),
            manga_id: id_str.clone(),
            chapter_id: id_str,
            number: 1.0,
            name: chapter_name,
            published_at: (!uploaded.is_empty()).then_some(uploaded),
            web_url,
        }];

        (detail, chapters)
    }

    fn map_pages_dto(&self, gallery_id: &str, dto: &GalleryDetailDto, img_base: &str) -> Vec<Page> {
        let ref_url = format!("{}/g/{gallery_id}/", self.base_url.trim_end_matches('/'));
        let mut pages: Vec<Page> = dto
            .pages
            .iter()
            .filter(|p| !p.path.trim().is_empty())
            .enumerate()
            .map(|(fallback_idx, p)| Page {
                index: if p.number > 0 {
                    (p.number - 1) as usize
                } else {
                    fallback_idx
                },
                image_url: join_cdn_path(img_base, &p.path),
                referer: Some(ref_url.clone()),
                dims: (p.width > 0 && p.height > 0).then_some((p.width, p.height)),
            })
            .collect();
        pages.sort_by_key(|p| p.index);
        pages
    }
}

#[async_trait]
impl ComicSource for NhentaiSource {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            lang: self.lang.clone(),
            kind: SourceKind::NhentaiApi,
            base_url: self.base_url.clone(),
            api_url: Some(self.api_url.clone()),
            enabled: self.enabled,
        }
    }

    async fn popular(&self, page: u32) -> Result<MangaPage> {
        if page > 1 {
            return Ok(MangaPage {
                items: Vec::new(),
                has_next: false,
            });
        }
        let (thumb_base, _) = self.cdn_bases().await;
        let url = format!("{}/galleries/popular", self.api_url.trim_end_matches('/'));
        let raw = self.get_json_text(&url).await?;
        let items_dto: Vec<GalleryListItemDto> =
            serde_json::from_str(&raw).context("gagal mem-parsing respons populer nhentai v2")?;
        let items = items_dto
            .iter()
            .map(|g| self.map_list_item(g, &thumb_base))
            .collect();
        Ok(MangaPage {
            items,
            has_next: false,
        })
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        let p = page.max(1);
        let (thumb_base, _) = self.cdn_bases().await;
        let url = format!(
            "{}/galleries?page={p}",
            self.api_url.trim_end_matches('/')
        );
        let raw = self.get_json_text(&url).await?;
        let resp: PaginatedGalleriesDto =
            serde_json::from_str(&raw).context("gagal mem-parsing daftar terbaru nhentai v2")?;
        let items = resp
            .result
            .iter()
            .map(|g| self.map_list_item(g, &thumb_base))
            .collect();
        Ok(MangaPage {
            items,
            has_next: p < resp.num_pages,
        })
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.latest(page).await;
        }
        let p = page.max(1);
        let (thumb_base, _) = self.cdn_bases().await;

        let mut items = Vec::new();
        let code = trimmed.trim_start_matches('#');
        if p == 1 && !code.is_empty() && code.chars().all(|c| c.is_ascii_digit()) {
            let direct_url = format!(
                "{}/galleries/{code}",
                self.api_url.trim_end_matches('/')
            );
            if let Ok(raw) = self.get_json_text(&direct_url).await {
                if let Ok(detail) = serde_json::from_str::<GalleryDetailDto>(&raw) {
                    let (d, _) = self.map_detail_dto(&detail, &thumb_base);
                    items.push(d.manga);
                }
            }
        }

        let mut parsed = url::Url::parse(&format!(
            "{}/search",
            self.api_url.trim_end_matches('/')
        ))?;
        {
            let mut pairs = parsed.query_pairs_mut();
            pairs.append_pair("query", trimmed);
            pairs.append_pair("sort", "popular");
            pairs.append_pair("page", &p.to_string());
        }

        let raw = self.get_json_text(parsed.as_str()).await?;
        let resp: PaginatedGalleriesDto =
            serde_json::from_str(&raw).context("gagal mem-parsing hasil pencarian nhentai v2")?;
        for g in &resp.result {
            let mapped = self.map_list_item(g, &thumb_base);
            if !items.iter().any(|existing| existing.manga_id == mapped.manga_id) {
                items.push(mapped);
            }
        }

        Ok(MangaPage {
            items,
            has_next: p < resp.num_pages,
        })
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let gid = normalize_gallery_id(manga_id)?;
        let (thumb_base, _) = self.cdn_bases().await;
        let url = format!("{}/galleries/{gid}", self.api_url.trim_end_matches('/'));
        let raw = self.get_json_text(&url).await?;
        let dto: GalleryDetailDto =
            serde_json::from_str(&raw).context("gagal mem-parsing detail galeri nhentai v2")?;
        Ok(self.map_detail_dto(&dto, &thumb_base))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let gid = normalize_gallery_id(chapter_id)?;
        let (_, img_base) = self.cdn_bases().await;
        let url = format!("{}/galleries/{gid}", self.api_url.trim_end_matches('/'));
        let raw = self.get_json_text(&url).await?;
        let dto: GalleryDetailDto =
            serde_json::from_str(&raw).context("gagal mem-parsing halaman galeri nhentai v2")?;
        Ok(self.map_pages_dto(&gid, &dto, &img_base))
    }
}

pub fn normalize_gallery_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let without_host = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        rest.find('/').map(|i| &rest[i..]).unwrap_or(rest)
    } else {
        trimmed
    };
    let clean = without_host
        .trim_matches('/')
        .trim_start_matches("g/")
        .trim_start_matches('#')
        .trim_matches('/');
    if clean.is_empty() || !clean.chars().all(|c| c.is_ascii_digit()) {
        bail!("ID galeri nhentai tidak valid: '{raw}'");
    }
    Ok(clean.to_string())
}

fn join_cdn_path(cdn_base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        cdn_base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn pick_non_empty(candidates: &[Option<&str>]) -> Option<String> {
    candidates
        .iter()
        .flatten()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(str::to_string)
}

/// Converts Unix epoch seconds into `YYYY-MM-DD` without external crate overhead.
fn format_unix_date(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let days = ts.div_euclid(86_400) + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_source(cookie: &str) -> NhentaiSource {
        NhentaiSource::new(
            "nhentai".into(),
            "nhentai".into(),
            "en".into(),
            "https://nhentai.net".into(),
            None,
            String::new(),
            cookie.into(),
            false,
            NetClient::new().unwrap(),
        )
    }

    #[test]
    fn normalizes_gallery_ids_and_auth_header() {
        assert_eq!(normalize_gallery_id("227910").unwrap(), "227910");
        assert_eq!(normalize_gallery_id("/g/227910/").unwrap(), "227910");
        assert_eq!(
            normalize_gallery_id("https://nhentai.net/g/227910/").unwrap(),
            "227910"
        );
        assert!(normalize_gallery_id("not-numeric").is_err());

        let s_key = sample_source("Key abc123");
        let (cookie_opt, headers) = s_key.auth_parts();
        assert!(cookie_opt.is_none());
        assert!(headers
            .iter()
            .any(|(k, v)| *k == "Authorization" && *v == "Key abc123"));

        let s_cookie = sample_source("cf_clearance=xyz");
        let (cookie_opt2, _) = s_cookie.auth_parts();
        assert_eq!(cookie_opt2, Some("cf_clearance=xyz"));
    }

    #[test]
    fn parses_v2_list_detail_and_pages_json() {
        let src = sample_source("");

        let list_json = r#"{
            "result": [
                {
                    "id": 123456,
                    "english_title": "Demo Comic Title",
                    "japanese_title": null,
                    "thumbnail": "galleries/999001/thumb.webp",
                    "num_pages": 24
                }
            ],
            "num_pages": 10
        }"#;
        let list_dto: PaginatedGalleriesDto = serde_json::from_str(list_json).unwrap();
        let manga = src.map_list_item(&list_dto.result[0], DEFAULT_THUMB_CDN);
        assert_eq!(manga.manga_id, "123456");
        assert_eq!(
            manga.cover_url.as_deref(),
            Some("https://t1.nhentai.net/galleries/999001/thumb.webp")
        );

        let detail_json = r#"{
            "id": 123456,
            "title": {
                "english": "Demo Comic Title",
                "japanese": "デモ",
                "pretty": "Demo"
            },
            "cover": { "path": "galleries/999001/cover.png" },
            "scanlator": "SampleTeam",
            "upload_date": 1521545085,
            "tags": [
                { "type": "artist", "name": "Demo Artist" },
                { "type": "language", "name": "english" },
                { "type": "tag", "name": "full color" }
            ],
            "num_pages": 2,
            "num_favorites": 42,
            "pages": [
                { "number": 2, "path": "galleries/999001/2.png", "width": 1200, "height": 1700 },
                { "number": 1, "path": "galleries/999001/1.png", "width": 1200, "height": 1680 }
            ]
        }"#;
        let detail_dto: GalleryDetailDto = serde_json::from_str(detail_json).unwrap();
        let (detail, chapters) = src.map_detail_dto(&detail_dto, DEFAULT_THUMB_CDN);
        assert_eq!(
            detail.manga.cover_url.as_deref(),
            Some("https://t1.nhentai.net/galleries/999001/cover.png")
        );
        assert_eq!(detail.author.as_deref(), Some("Demo Artist"));
        assert_eq!(detail.genres, vec!["english", "full color"]);
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].published_at.as_deref(), Some("2018-03-20"));

        let pages = src.map_pages_dto("123456", &detail_dto, DEFAULT_IMG_CDN);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].index, 0);
        assert_eq!(
            pages[0].image_url,
            "https://i1.nhentai.net/galleries/999001/1.png"
        );
        assert_eq!(pages[0].dims, Some((1200, 1680)));
    }
}

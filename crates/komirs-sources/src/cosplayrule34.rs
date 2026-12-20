use std::collections::HashSet;

use anyhow::Result;
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, NetClient, Page, SourceInfo,
    SourceKind,
};
use scraper::{Html, Selector};
use serde::Deserialize;

pub struct CosplayRule34Source {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub base_url: String,
    pub user_agent: String,
    pub cookie: String,
    pub enabled: bool,
    pub net: NetClient,
}

impl CosplayRule34Source {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        name: String,
        lang: String,
        base_url: String,
        user_agent: String,
        cookie: String,
        enabled: bool,
        net: NetClient,
    ) -> Self {
        Self {
            id,
            name,
            lang,
            base_url,
            user_agent,
            cookie,
            enabled,
            net,
        }
    }

    fn base_trimmed(&self) -> &str {
        self.base_url.trim_end_matches('/')
    }

    fn ua_opt(&self) -> Option<&str> {
        (!self.user_agent.trim().is_empty()).then_some(self.user_agent.as_str())
    }

    fn cookie_opt(&self) -> Option<&str> {
        (!self.cookie.trim().is_empty()).then_some(self.cookie.as_str())
    }

    fn referer(&self) -> String {
        format!("{}/", self.base_trimmed())
    }

    fn abs_url(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else if trimmed.starts_with("//") {
            format!("https:{trimmed}")
        } else if trimmed.starts_with('/') {
            format!("{}{}", self.base_trimmed(), trimmed)
        } else {
            format!("{}/{}", self.base_trimmed(), trimmed)
        }
    }

    async fn fetch_html(&self, url: &str, page: Option<u32>) -> Result<String> {
        let ref_hdr = self.referer();
        match self
            .net
            .get_text(url, self.ua_opt(), Some(&ref_hdr), self.cookie_opt(), &[])
            .await
        {
            Ok(html) => {
                if html.contains("Just a moment...") || html.contains("cf-turnstile") {
                    let page_note = page.map(|p| format!(" pada halaman {p}")).unwrap_or_default();
                    anyhow::bail!(
                        "Situs CosplayRule34 memberlakukan verifikasi anti-bot (Cloudflare){page_note}; coba halaman 1."
                    );
                }
                Ok(html)
            }
            Err(err) => {
                let msg = err.to_string();
                if msg.contains("HTTP 403") || msg.contains("Just a moment") {
                    let page_note = page.map(|p| format!(" pada halaman {p}")).unwrap_or_default();
                    anyhow::bail!(
                        "Situs CosplayRule34 menolak akses (HTTP 403 / anti-bot){page_note}; coba halaman 1."
                    );
                }
                Err(err)
            }
        }
    }

    pub fn parse_list_html(&self, html: &str) -> MangaPage {
        let doc = Html::parse_document(html);
        let Ok(item_sel) = Selector::parse("div.grid-item") else {
            return MangaPage {
                items: Vec::new(),
                has_next: false,
            };
        };
        let post_link_sel = Selector::parse("a[href*='/post/']").ok();
        let badge_sel = Selector::parse("span.badge.bg-dark").ok();

        let mut items = Vec::new();
        let mut seen_ids = HashSet::new();
        for el in doc.select(&item_sel) {
            let href = post_link_sel
                .as_ref()
                .and_then(|sel| el.select(sel).next())
                .and_then(|a| a.value().attr("href"))
                .map(str::to_string)
                .or_else(|| {
                    el.value()
                        .attr("onclick")
                        .and_then(extract_onclick_post_path)
                });
            let Some(raw_url) = href else {
                continue;
            };
            let abs = self.abs_url(&raw_url);
            if !seen_ids.insert(abs.clone()) {
                continue;
            }

            let title = post_link_sel
                .as_ref()
                .and_then(|sel| el.select(sel).next())
                .map(|a| collapse_ws(&a.text().collect::<String>()))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| abs.clone());

            let cover_url = el
                .value()
                .attr("style")
                .and_then(extract_css_bg_url)
                .map(|u| self.abs_url(&u));

            let photo_count = badge_sel
                .as_ref()
                .and_then(|sel| el.select(sel).next())
                .and_then(|b| extract_first_u32(&b.text().collect::<String>()))
                .map(|n| format!("{n} foto"));

            items.push(Manga {
                source_id: self.id.clone(),
                manga_id: abs.clone(),
                title,
                cover_url,
                latest_chapter: photo_count,
                web_url: abs,
            });
        }

        let has_next = !items.is_empty();
        MangaPage { items, has_next }
    }

    pub fn parse_detail_html(&self, manga_id: &str, html: &str) -> (MangaDetail, Vec<Chapter>) {
        let doc = Html::parse_document(html);
        let abs_manga = self.abs_url(manga_id);

        let title = Selector::parse("h1")
            .ok()
            .and_then(|sel| doc.select(&sel).next())
            .map(|h| collapse_ws(&h.text().collect::<String>()))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| manga_id.to_string());

        let description = Selector::parse("div.container.mb-1")
            .ok()
            .and_then(|sel| doc.select(&sel).next())
            .map(|d| collapse_ws(&d.text().collect::<String>()))
            .filter(|t| !t.is_empty());

        let author = Selector::parse("a[href^='/model/']")
            .ok()
            .and_then(|sel| doc.select(&sel).next())
            .map(|a| collapse_ws(&a.text().collect::<String>()))
            .filter(|t| !t.is_empty());

        let mut genres = Vec::new();
        let mut seen_genres = HashSet::new();
        if let Ok(tag_sel) = Selector::parse("a[href^='/model/'], a[href^='/cosplay/']") {
            for el in doc.select(&tag_sel) {
                let tag = collapse_ws(&el.text().collect::<String>());
                if !tag.is_empty() && seen_genres.insert(tag.clone()) {
                    genres.push(tag);
                }
            }
        }

        let cover_url = extract_attr(&doc, "meta[property='og:image']", "content")
            .or_else(|| extract_attr(&doc, "#photo-container a[href*='/images/a/']", "href"))
            .or_else(|| extract_attr(&doc, "#photo-container img", "src"))
            .map(|u| self.abs_url(&u));

        let meta = extract_album_meta(html, &title);
        let total_photos = meta
            .as_ref()
            .map(|m| m.total_photos)
            .filter(|&n| n > 0);
        let ch_name = match total_photos {
            Some(n) => format!("Galeri Lengkap ({n} foto)"),
            None => "Galeri Lengkap".to_string(),
        };

        let chapter = Chapter {
            source_id: self.id.clone(),
            manga_id: manga_id.to_string(),
            chapter_id: abs_manga.clone(),
            number: 1.0,
            name: ch_name,
            published_at: None,
            web_url: abs_manga.clone(),
        };

        let detail = MangaDetail {
            manga: Manga {
                source_id: self.id.clone(),
                manga_id: manga_id.to_string(),
                title,
                cover_url,
                latest_chapter: total_photos.map(|n| format!("{n} foto")),
                web_url: abs_manga,
            },
            author,
            artist: None,
            status: MangaStatus::Completed,
            description,
            genres,
            rating: None,
        };

        (detail, vec![chapter])
    }

    pub fn extract_initial_page_urls(&self, html: &str) -> Vec<String> {
        let doc = Html::parse_document(html);
        let mut urls = Vec::new();
        let mut seen = HashSet::new();
        if let Ok(sel) = Selector::parse("#photo-container a[href*='/images/a/']") {
            for a in doc.select(&sel) {
                if let Some(href) = a.value().attr("href").map(str::trim).filter(|s| !s.is_empty()) {
                    let abs = self.abs_url(href);
                    if seen.insert(abs.clone()) {
                        urls.push(abs);
                    }
                }
            }
        }
        if urls.is_empty() {
            if let Ok(sel) = Selector::parse("#photo-container img") {
                for img in doc.select(&sel) {
                    if let Some(src) = img.value().attr("src").map(str::trim).filter(|s| !s.is_empty()) {
                        let abs = self.abs_url(src);
                        if seen.insert(abs.clone()) {
                            urls.push(abs);
                        }
                    }
                }
            }
        }
        urls
    }

    pub fn extract_fragment_page_urls(&self, fragment_html: &str) -> Vec<String> {
        let frag = Html::parse_fragment(fragment_html);
        let mut urls = Vec::new();
        if let Ok(sel) = Selector::parse("a[href*='/images/a/']") {
            for a in frag.select(&sel) {
                if let Some(href) = a.value().attr("href").map(str::trim).filter(|s| !s.is_empty()) {
                    urls.push(self.abs_url(href));
                }
            }
        }
        if urls.is_empty() {
            if let Ok(sel) = Selector::parse("img") {
                for img in frag.select(&sel) {
                    if let Some(src) = img.value().attr("src").map(str::trim).filter(|s| !s.is_empty()) {
                        urls.push(self.abs_url(src));
                    }
                }
            }
        }
        urls
    }
}

#[async_trait]
impl ComicSource for CosplayRule34Source {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            lang: self.lang.clone(),
            kind: SourceKind::CosplayRule34,
            base_url: self.base_url.clone(),
            api_url: None,
            enabled: self.enabled,
        }
    }

    async fn popular(&self, page: u32) -> Result<MangaPage> {
        let url = if page <= 1 {
            format!("{}/top", self.base_trimmed())
        } else {
            format!("{}/top?page={page}", self.base_trimmed())
        };
        let html = self.fetch_html(&url, Some(page)).await?;
        Ok(self.parse_list_html(&html))
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        let url = if page <= 1 {
            format!("{}/", self.base_trimmed())
        } else {
            format!("{}/?page={page}", self.base_trimmed())
        };
        let html = self.fetch_html(&url, Some(page)).await?;
        Ok(self.parse_list_html(&html))
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.latest(page).await;
        }
        let encoded: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes()).collect();
        let url = if page <= 1 {
            format!("{}/search/{encoded}", self.base_trimmed())
        } else {
            format!("{}/search/{encoded}?page={page}", self.base_trimmed())
        };
        let html = self.fetch_html(&url, Some(page)).await?;
        Ok(self.parse_list_html(&html))
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let url = self.abs_url(manga_id);
        let html = self.fetch_html(&url, None).await?;
        Ok(self.parse_detail_html(manga_id, &html))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let chapter_url = self.abs_url(chapter_id);
        let html = self.fetch_html(&chapter_url, None).await?;

        let mut page_urls = self.extract_initial_page_urls(&html);
        let mut seen: HashSet<String> = page_urls.iter().cloned().collect();

        let fallback_title = chapter_url.clone();
        if let Some(meta) = extract_album_meta(&html, &fallback_title) {
            let load_more_url = format!("{}/cms/load-more-photos.php", self.base_trimmed());
            let mut loaded = page_urls.len();
            let mut counter = meta.counter.max(loaded as i64 + 1);

            for _ in 0..32 {
                if loaded >= meta.total_photos {
                    break;
                }
                let batch_limit = (meta.total_photos - loaded).min(50);
                if batch_limit == 0 {
                    break;
                }
                let payload = serde_json::json!({
                    "album_id": meta.album_id,
                    "owner_id": meta.owner_id,
                    "download": meta.download,
                    "download_id": meta.download_id,
                    "offset": loaded,
                    "limit": batch_limit,
                    "title": meta.title,
                    "counter": counter,
                });
                let resp_text = self
                    .net
                    .post_json_text(
                        &load_more_url,
                        &payload.to_string(),
                        self.ua_opt(),
                        Some(&chapter_url),
                        self.cookie_opt(),
                        &[],
                    )
                    .await?;
                let parsed: LoadMoreResponse = serde_json::from_str(&resp_text)?;
                if parsed.photos.is_empty() {
                    break;
                }
                let batch_len = parsed.photos.len();
                for photo in parsed.photos {
                    for u in self.extract_fragment_page_urls(&photo.html) {
                        if seen.insert(u.clone()) {
                            page_urls.push(u);
                        }
                    }
                    if let Some(c) = photo.counter {
                        counter = c;
                    }
                }
                loaded += batch_len;
                if batch_len < batch_limit {
                    break;
                }
            }
        }

        let pages = page_urls
            .into_iter()
            .enumerate()
            .map(|(idx, image_url)| Page {
                index: idx,
                image_url,
                referer: Some(chapter_url.clone()),
                dims: None,
            })
            .collect();
        Ok(pages)
    }
}

#[derive(Debug, Deserialize)]
struct LoadMoreResponse {
    #[serde(default)]
    photos: Vec<LoadMorePhoto>,
}

#[derive(Debug, Deserialize)]
struct LoadMorePhoto {
    html: String,
    #[serde(default)]
    counter: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
struct AlbumScriptMeta {
    total_photos: usize,
    album_id: String,
    owner_id: String,
    download: i64,
    download_id: i64,
    title: String,
    counter: i64,
}

fn extract_album_meta(html: &str, fallback_title: &str) -> Option<AlbumScriptMeta> {
    let total_photos = extract_js_i64(html, "const totalPhotos")?.max(0) as usize;
    let album_id = extract_js_string(html, "const albumId")?;
    let owner_id = extract_js_string(html, "const ownerId")?;
    let download = extract_js_i64(html, "const download").unwrap_or(1);
    let download_id = extract_js_i64(html, "const downloadId").unwrap_or(0);
    let title = extract_js_string(html, "const title")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_title.to_string());
    let counter = extract_js_i64(html, "let counter").unwrap_or(3);
    Some(AlbumScriptMeta {
        total_photos,
        album_id,
        owner_id,
        download,
        download_id,
        title,
        counter,
    })
}

fn extract_js_i64(html: &str, prefix: &str) -> Option<i64> {
    let pos = html.find(prefix)?;
    let after = &html[pos + prefix.len()..];
    let eq = after.find('=')?;
    let rhs = after[eq + 1..].trim_start();
    let end = rhs.find(';').unwrap_or(rhs.len()).min(32);
    rhs[..end].trim().trim_matches(|c| c == '"' || c == '\'').parse::<i64>().ok()
}

fn extract_js_string(html: &str, prefix: &str) -> Option<String> {
    let pos = html.find(prefix)?;
    let after = &html[pos + prefix.len()..];
    let eq = after.find('=')?;
    let rhs = after[eq + 1..].trim_start();
    let quote = rhs.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let mut out = String::new();
    let mut escaped = false;
    for ch in rhs[1..].chars() {
        if escaped {
            match ch {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                _ => out.push(ch),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn extract_css_bg_url(style: &str) -> Option<String> {
    let idx = style.to_ascii_lowercase().find("url(")?;
    let rest = &style[idx + 4..];
    let close = rest.find(')')?;
    let raw = rest[..close].trim().trim_matches(|c| c == '"' || c == '\'').trim();
    (!raw.is_empty()).then(|| raw.to_string())
}

fn extract_onclick_post_path(onclick: &str) -> Option<String> {
    let idx = onclick.find("/post/")?;
    let rest = &onclick[idx..];
    let end = rest
        .find(|c: char| c == '\'' || c == '"' || c == ';' || c.is_whitespace())
        .unwrap_or(rest.len());
    Some(rest[..end].to_string())
}

fn extract_attr(doc: &Html, selector: &str, attr: &str) -> Option<String> {
    let sel = Selector::parse(selector).ok()?;
    doc.select(&sel)
        .next()
        .and_then(|el| el.value().attr(attr))
        .map(|s| collapse_ws(s))
        .filter(|s| !s.is_empty())
}

fn extract_first_u32(text: &str) -> Option<u32> {
    let mut digits = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            digits.push(ch);
        } else if !digits.is_empty() {
            break;
        }
    }
    digits.parse::<u32>().ok()
}

fn collapse_ws(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_source() -> CosplayRule34Source {
        CosplayRule34Source::new(
            "cosplayrule34".into(),
            "CosplayRule34".into(),
            "en".into(),
            "https://cosplayrule34.com".into(),
            String::new(),
            String::new(),
            true,
            NetClient::new().unwrap(),
        )
    }

    #[test]
    fn parses_list_cards_and_background_cover() {
        let src = sample_source();
        let html = r#"
            <div onclick="location.href='/post/104008';" class="grid-item p-0 m-0" style="
                aspect-ratio:1/1.6;
                background-image: url(https://cosplayrule34.com/images/albums/-10000001/10016834.webp);
                cursor: pointer;">
                <div class="position-absolute top-0 start-0 p-2">
                    <a href="/post/104008" class="text-white">  Carry Key - Gwen Stacy  </a>
                </div>
                <div class="position-absolute bottom-0 end-0 p-2">
                    <span class="badge bg-dark d-flex align-items-center"><svg></svg> 67</span>
                </div>
            </div>
        "#;
        let list = src.parse_list_html(html);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].title, "Carry Key - Gwen Stacy");
        assert_eq!(
            list.items[0].cover_url.as_deref(),
            Some("https://cosplayrule34.com/images/albums/-10000001/10016834.webp")
        );
        assert_eq!(list.items[0].latest_chapter.as_deref(), Some("67 foto"));
        assert_eq!(list.items[0].manga_id, "https://cosplayrule34.com/post/104008");
    }

    #[test]
    fn parses_detail_js_meta_and_load_more_fragment() {
        let src = sample_source();
        let html = r#"
            <h1 class="container">Model Carry Key - 67 leaked photos</h1>
            <div class="container mb-1">Set deskripsi uji.</div>
            <a href="/model/Carry-Key">Carry Key</a>
            <a href="/cosplay/Gwen-Stacy">Gwen Stacy</a>
            <div id="photo-container">
                <a href="https://cosplayrule34.com/images/a/1280/-10000001/10016834/1.webp">
                    <img src="https://cosplayrule34.com/images/a/604/-10000001/10016834/1.webp">
                </a>
            </div>
            <script>
                const totalPhotos = 67;
                const albumId = "10016834";
                const ownerId = "-10000001";
                const download = 1;
                const downloadId = 0;
                const title = "Carry Key - Gwen Stacy";
                let counter = 3;
            </script>
        "#;
        let (detail, chapters) = src.parse_detail_html("/post/104008", html);
        assert_eq!(detail.manga.title, "Model Carry Key - 67 leaked photos");
        assert_eq!(detail.author.as_deref(), Some("Carry Key"));
        assert_eq!(detail.genres, vec!["Carry Key", "Gwen Stacy"]);
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].name, "Galeri Lengkap (67 foto)");

        let initial = src.extract_initial_page_urls(html);
        assert_eq!(
            initial,
            vec!["https://cosplayrule34.com/images/a/1280/-10000001/10016834/1.webp"]
        );

        let meta = extract_album_meta(html, "fallback").unwrap();
        assert_eq!(meta.total_photos, 67);
        assert_eq!(meta.album_id, "10016834");
        assert_eq!(meta.owner_id, "-10000001");
        assert_eq!(meta.counter, 3);

        let json = r#"{"photos":[{"html":"<div><a href=\"https://cosplayrule34.com/images/a/1280/-10000001/10016834/3.webp\"><img src=\"/thumb.webp\"></a></div>","counter":4}]}"#;
        let parsed: LoadMoreResponse = serde_json::from_str(json).unwrap();
        let more = src.extract_fragment_page_urls(&parsed.photos[0].html);
        assert_eq!(
            more,
            vec!["https://cosplayrule34.com/images/a/1280/-10000001/10016834/3.webp"]
        );
    }
}

use anyhow::{Context, Result};
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, NetClient, Page, SourceInfo,
    SourceKind,
};
use scraper::{Html, Selector};
use serde::Deserialize;
use serde_json::Value;

pub struct VoraToonSource {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub base_url: String,
    pub user_agent: String,
    pub cookie: String,
    pub enabled: bool,
    pub net: NetClient,
}

#[derive(Debug, Deserialize)]
struct BrowseDto {
    series: Vec<SeriesItem>,
    #[serde(rename = "seriesMeta")]
    series_meta: Option<MetaDto>,
}

#[derive(Debug, Deserialize)]
struct MetaDto {
    page: Option<u32>,
    #[serde(rename = "lastPage")]
    last_page: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SeriesDetailsDto {
    series: Vec<SeriesItem>,
    chapters: Vec<ChapterItem>,
}

#[derive(Debug, Deserialize)]
struct ChapterPageDto {
    chapter: ChapterItem,
}

#[derive(Debug, Deserialize)]
struct SeriesItem {
    id: i64,
    data: SeriesData,
}

#[derive(Debug, Deserialize)]
struct SeriesData {
    slug: Option<String>,
    title: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    synopsis: Option<String>,
    #[serde(rename = "coverImage", default)]
    cover_image: Option<String>,
    #[serde(default)]
    genres: Option<Vec<GenreWrapper>>,
}

#[derive(Debug, Deserialize)]
struct GenreWrapper {
    data: GenreInfo,
}

#[derive(Debug, Deserialize)]
struct GenreInfo {
    name: String,
}

#[derive(Debug, Deserialize)]
struct ChapterItem {
    data: ChapterData,
    #[serde(rename = "createdAt", default)]
    created_at: Option<String>,
    #[serde(rename = "updatedAt", default)]
    updated_at: Option<String>,
    #[serde(rename = "chapterIndex", default)]
    chapter_index: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct ChapterData {
    #[serde(default)]
    index: Option<f32>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    images: Option<Vec<String>>,
}

impl VoraToonSource {
    fn ua_opt(&self) -> Option<&str> {
        (!self.user_agent.trim().is_empty()).then_some(self.user_agent.as_str())
    }

    fn cookie_opt(&self) -> Option<&str> {
        (!self.cookie.trim().is_empty()).then_some(self.cookie.as_str())
    }

    fn referer_str(&self) -> String {
        format!("{}/", self.base_url.trim_end_matches('/'))
    }

    fn map_manga(&self, item: &SeriesItem) -> Manga {
        let slug = item
            .data
            .slug
            .clone()
            .unwrap_or_else(|| item.id.to_string());
        let base = self.base_url.trim_end_matches('/');
        Manga {
            source_id: self.id.clone(),
            manga_id: slug.clone(),
            title: item.data.title.clone(),
            cover_url: item.data.cover_image.clone(),
            latest_chapter: None,
            web_url: format!("{base}/series/{slug}"),
        }
    }

    fn map_detail(&self, item: &SeriesItem) -> MangaDetail {
        let manga = self.map_manga(item);
        let status = match item.data.status.as_deref().map(str::to_lowercase).as_deref() {
            Some("ongoing" | "on going") => MangaStatus::Ongoing,
            Some("completed" | "complete") => MangaStatus::Completed,
            Some("hiatus") => MangaStatus::Hiatus,
            Some("cancelled" | "canceled") => MangaStatus::Cancelled,
            _ => MangaStatus::Unknown,
        };
        let genres = item
            .data
            .genres
            .as_ref()
            .map(|list| list.iter().map(|g| g.data.name.clone()).collect())
            .unwrap_or_default();

        MangaDetail {
            manga,
            author: item.data.author.clone(),
            artist: None,
            status,
            description: item.data.synopsis.clone(),
            genres,
            rating: None,
        }
    }

    async fn fetch_browse(&self, url: &str) -> Result<MangaPage> {
        let referer = self.referer_str();
        let body = self
            .net
            .get_text(
                url,
                self.ua_opt(),
                Some(&referer),
                self.cookie_opt(),
                &[("RSC", "1")],
            )
            .await?;

        let payload = extract_rsc_json(&body, |obj| {
            obj.contains_key("series") && obj.contains_key("seriesMeta")
        })
        .context("gagal menemukan payload RSC daftar komik VoraToon (periksa domain/cookie di tab Sumber)")?;

        let dto: BrowseDto =
            serde_json::from_value(payload).context("gagal mem-parsing BrowseDto VoraToon")?;
        let items = dto.series.iter().map(|s| self.map_manga(s)).collect();
        let has_next = dto
            .series_meta
            .map(|m| m.page.unwrap_or(0) < m.last_page.unwrap_or(0))
            .unwrap_or(false);

        Ok(MangaPage { items, has_next })
    }
}

#[async_trait]
impl ComicSource for VoraToonSource {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            lang: self.lang.clone(),
            kind: SourceKind::VoratoonRsc,
            base_url: self.base_url.clone(),
            api_url: None,
            enabled: self.enabled,
        }
    }

    async fn popular(&self, page: u32) -> Result<MangaPage> {
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{base}/browse?page={page}&sort=popular");
        self.fetch_browse(&url).await
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{base}/browse?page={page}&sort=new");
        self.fetch_browse(&url).await
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        let base = self.base_url.trim_end_matches('/');
        let mut parsed = url::Url::parse(&format!("{base}/browse"))?;
        {
            let mut pairs = parsed.query_pairs_mut();
            pairs.append_pair("page", &page.to_string());
            if !query.trim().is_empty() {
                pairs.append_pair("q", query.trim());
            }
        }
        self.fetch_browse(parsed.as_str()).await
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let slug = manga_id
            .trim_start_matches("/series/")
            .trim_matches('/');
        let base = self.base_url.trim_end_matches('/');
        let url = format!("{base}/series/{slug}");
        let referer = self.referer_str();

        let body = self
            .net
            .get_text(
                &url,
                self.ua_opt(),
                Some(&referer),
                self.cookie_opt(),
                &[("RSC", "1")],
            )
            .await?;

        let payload = extract_rsc_json(&body, |obj| {
            obj.contains_key("series") && obj.contains_key("chapters")
        })
        .context("gagal menemukan detail seri VoraToon pada respons RSC")?;

        let dto: SeriesDetailsDto =
            serde_json::from_value(payload).context("gagal mem-parsing SeriesDetailsDto VoraToon")?;
        let first_series = dto
            .series
            .first()
            .context("data seri VoraToon kosong")?;
        let detail = self.map_detail(first_series);

        let chapters = dto
            .chapters
            .into_iter()
            .map(|ch| {
                let idx = ch.data.index.or(ch.chapter_index).unwrap_or(0.0);
                let formatted = format_index(idx);
                let title = ch
                    .data
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let name = match title {
                    Some(t) => format!("Chapter {formatted}: {t}"),
                    None => format!("Chapter {formatted}"),
                };
                Chapter {
                    source_id: self.id.clone(),
                    manga_id: slug.to_string(),
                    chapter_id: format!("{slug}/chapter/{formatted}"),
                    number: idx,
                    name,
                    published_at: ch.created_at.or(ch.updated_at),
                    web_url: format!("{base}/series/{slug}/chapter/{formatted}"),
                }
            })
            .collect();

        Ok((detail, chapters))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let base = self.base_url.trim_end_matches('/');
        let chapter_path = chapter_id.trim_start_matches('/');
        let chapter_url = if chapter_path.starts_with("series/") {
            format!("{base}/{chapter_path}")
        } else {
            format!("{base}/series/{chapter_path}")
        };

        let body = self
            .net
            .get_text(
                &chapter_url,
                self.ua_opt(),
                Some(&self.referer_str()),
                self.cookie_opt(),
                &[("RSC", "1")],
            )
            .await?;

        if let Some(payload) = extract_rsc_json(&body, |obj| obj.contains_key("chapter")) {
            if let Ok(dto) = serde_json::from_value::<ChapterPageDto>(payload) {
                if let Some(images) = dto.chapter.data.images {
                    if !images.is_empty() {
                        return Ok(images
                            .into_iter()
                            .enumerate()
                            .map(|(idx, img)| Page {
                                index: idx,
                                image_url: img,
                                referer: Some(chapter_url.clone()),
                                dims: None,
                            })
                            .collect());
                    }
                }
            }
        }

        // Fallback: fetch regular HTML if RSC omitted inline images.
        let html_body = self
            .net
            .get_text(
                &chapter_url,
                self.ua_opt(),
                Some(&self.referer_str()),
                self.cookie_opt(),
                &[],
            )
            .await?;

        let html_images = extract_html_chapter_images(&html_body);
        if !html_images.is_empty() {
            return Ok(html_images
                .into_iter()
                .enumerate()
                .map(|(idx, img)| Page {
                    index: idx,
                    image_url: img,
                    referer: Some(chapter_url.clone()),
                    dims: None,
                })
                .collect());
        }

        anyhow::bail!(
            "Halaman chapter VoraToon tidak ditemukan. Situs mungkin meminta verifikasi browser atau ganti domain; perbarui Cookie/Base URL di tab Sumber."
        )
    }
}

fn format_index(idx: f32) -> String {
    if idx.fract().abs() < 1e-4 {
        format!("{}", idx.round() as i64)
    } else {
        let s = format!("{idx:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn extract_html_chapter_images(html: &str) -> Vec<String> {
    let doc = Html::parse_document(html);
    let Ok(sel) = Selector::parse("img[data-chapter-page], [data-reader-chapter-id] img") else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for el in doc.select(&sel) {
        let candidate = el
            .value()
            .attr("data-chapter-page")
            .or_else(|| el.value().attr("src"))
            .map(str::trim);
        if let Some(u) = candidate {
            if (u.starts_with("http://") || u.starts_with("https://"))
                && !urls.iter().any(|existing| existing == u)
            {
                urls.push(u.to_string());
            }
        }
    }
    urls
}

/// Parses Next.js RSC flight chunks, handling inline `id:T<hex_len>,<bytes>` text frames
/// that do not end in a newline, and locates the first JSON object matching `predicate`.
pub fn extract_rsc_json<F>(body: &str, predicate: F) -> Option<Value>
where
    F: Fn(&serde_json::Map<String, Value>) -> bool + Copy,
{
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;

    while pos < len {
        // Find colon before next newline to read record id.
        let mut scan = pos;
        let mut colon_pos = None;
        while scan < len && bytes[scan] != b'\n' {
            if bytes[scan] == b':' {
                colon_pos = Some(scan);
                break;
            }
            scan += 1;
        }

        let Some(cpos) = colon_pos else {
            // No colon on this line, advance past newline.
            while pos < len && bytes[pos] != b'\n' {
                pos += 1;
            }
            if pos < len {
                pos += 1;
            }
            continue;
        };

        let val_start = cpos + 1;
        if val_start >= len {
            break;
        }

        let tag = bytes[val_start];
        if tag == b'T' {
            // Format: `<id>:T<hex_byte_len>,<payload_bytes>`
            let mut comma = val_start + 1;
            while comma < len && bytes[comma] != b',' && bytes[comma] != b'\n' {
                comma += 1;
            }
            if comma < len && bytes[comma] == b',' {
                let hex_str = std::str::from_utf8(&bytes[val_start + 1..comma]).unwrap_or("");
                if let Ok(payload_len) = usize::from_str_radix(hex_str.trim(), 16) {
                    let after = (comma + 1).saturating_add(payload_len).min(len);
                    pos = after;
                    if pos < len && bytes[pos] == b'\n' {
                        pos += 1;
                    }
                    continue;
                }
            }
        }

        // Find line end for regular line-delimited RSC entries.
        let mut line_end = val_start;
        while line_end < len && bytes[line_end] != b'\n' {
            line_end += 1;
        }

        if matches!(tag, b'{' | b'[') {
            if let Ok(slice) = std::str::from_utf8(&bytes[val_start..line_end]) {
                if let Ok(val) = serde_json::from_str::<Value>(slice) {
                    if let Some(hit) = find_matching_object(&val, predicate) {
                        return Some(hit);
                    }
                } else {
                    // Fallback: try streaming one JSON value if multiple records sit without newline.
                    let mut stream = serde_json::Deserializer::from_str(slice).into_iter::<Value>();
                    if let Some(Ok(val)) = stream.next() {
                        if let Some(hit) = find_matching_object(&val, predicate) {
                            return Some(hit);
                        }
                    }
                }
            }
        }

        pos = if line_end < len { line_end + 1 } else { len };
    }

    None
}

fn find_matching_object<F>(value: &Value, predicate: F) -> Option<Value>
where
    F: Fn(&serde_json::Map<String, Value>) -> bool + Copy,
{
    match value {
        Value::Object(map) => {
            if predicate(map) {
                return Some(Value::Object(map.clone()));
            }
            for child in map.values() {
                if let Some(found) = find_matching_object(child, predicate) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_matching_object(child, predicate) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_after_length_prefixed_rsc_text_chunk() {
        let text_payload = r#"{"hello":"world"}"#;
        let hex_len = format!("{:x}", text_payload.len());
        let body = format!(
            "1:I[57121,[],\"Root\"]\n27:T{hex_len},{text_payload}15:[[\"$\",\"$L2c\",null,{{\"initialData\":{{\"series\":[{{\"id\":4718,\"data\":{{\"slug\":\"magic-emperor\",\"title\":\"Magic Emperor\",\"coverImage\":\"https://cvr.voratoon.id/cover.webp\"}}}}],\"seriesMeta\":{{\"page\":1,\"lastPage\":10}}}}}}]]\n"
        );

        let found = extract_rsc_json(&body, |obj| {
            obj.contains_key("series") && obj.contains_key("seriesMeta")
        })
        .expect("must locate series/seriesMeta payload");

        let dto: BrowseDto = serde_json::from_value(found).unwrap();
        assert_eq!(dto.series.len(), 1);
        assert_eq!(dto.series[0].data.title, "Magic Emperor");
        assert_eq!(dto.series_meta.unwrap().last_page, Some(10));
    }
}

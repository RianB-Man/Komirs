use anyhow::{Context, Result};
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, NetClient, Page, SourceInfo,
    SourceKind,
};
use serde::Deserialize;

pub struct ShinigamiSource {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub base_url: String,
    pub api_url: String,
    pub user_agent: String,
    pub cookie: String,
    pub enabled: bool,
    pub net: NetClient,
}

#[derive(Debug, Deserialize)]
struct BrowseResponse {
    #[serde(default)]
    meta: BrowseMeta,
    #[serde(default)]
    data: Vec<MangaDto>,
}

#[derive(Debug, Default, Deserialize)]
struct BrowseMeta {
    #[serde(default)]
    has_next: bool,
}

#[derive(Debug, Deserialize)]
struct DetailResponse {
    data: MangaDto,
}

#[derive(Debug, Deserialize)]
struct MangaDto {
    manga_id: String,
    title: String,
    #[serde(default)]
    cover_image_url: Option<String>,
    #[serde(default)]
    cover_portrait_url: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    status: i32,
    #[serde(default)]
    latest_chapter_number: Option<f64>,
    #[serde(default)]
    user_rate: Option<f32>,
    #[serde(default)]
    taxonomy: std::collections::HashMap<String, Vec<TaxTerm>>,
}

#[derive(Debug, Deserialize)]
struct TaxTerm {
    name: String,
}

#[derive(Debug, Deserialize)]
struct ChapterListResponse {
    #[serde(default)]
    meta: ChapterMeta,
    #[serde(default)]
    data: Vec<ChapterDto>,
}

#[derive(Debug, Default, Deserialize)]
struct ChapterMeta {
    #[serde(default)]
    has_next: bool,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChapterDto {
    chapter_id: String,
    chapter_number: f64,
    #[serde(default)]
    chapter_title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChapterDetailResponse {
    data: ChapterDetailData,
}

#[derive(Debug, Deserialize)]
struct ChapterDetailData {
    base_url: String,
    chapter: ChapterPagesData,
}

#[derive(Debug, Deserialize)]
struct ChapterPagesData {
    path: String,
    #[serde(default)]
    data: Vec<String>,
    #[serde(default)]
    dims: Vec<[u32; 2]>,
}

impl ShinigamiSource {
    fn api_headers(&self) -> [(&str, &str); 3] {
        [
            ("Accept", "application/json"),
            ("DNT", "1"),
            ("Sec-GPC", "1"),
        ]
    }

    fn ua_opt(&self) -> Option<&str> {
        (!self.user_agent.trim().is_empty()).then_some(self.user_agent.as_str())
    }

    fn cookie_opt(&self) -> Option<&str> {
        (!self.cookie.trim().is_empty()).then_some(self.cookie.as_str())
    }

    fn referer_str(&self) -> String {
        format!("{}/", self.base_url.trim_end_matches('/'))
    }

    fn map_manga(&self, dto: &MangaDto) -> Manga {
        let cover = dto
            .cover_portrait_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                dto.cover_image_url
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
            .map(str::to_string);

        let latest = dto.latest_chapter_number.map(format_chapter_num);
        let base = self.base_url.trim_end_matches('/');

        Manga {
            source_id: self.id.clone(),
            manga_id: dto.manga_id.clone(),
            title: dto.title.clone(),
            cover_url: cover,
            latest_chapter: latest,
            web_url: format!("{base}/series/{}", dto.manga_id),
        }
    }

    fn map_detail(&self, dto: MangaDto) -> MangaDetail {
        let manga = self.map_manga(&dto);
        let join_tax = |key: &str| -> Option<String> {
            dto.taxonomy.get(key).and_then(|list| {
                let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
                if names.is_empty() {
                    None
                } else {
                    Some(names.join(", "))
                }
            })
        };

        let mut genres = Vec::new();
        if let Some(list) = dto.taxonomy.get("Genre") {
            genres.extend(list.iter().map(|t| t.name.clone()));
        }
        if let Some(list) = dto.taxonomy.get("Format") {
            for item in list {
                if !genres.contains(&item.name) {
                    genres.push(item.name.clone());
                }
            }
        }

        let status = match dto.status {
            1 => MangaStatus::Ongoing,
            2 => MangaStatus::Completed,
            3 => MangaStatus::Hiatus,
            _ => MangaStatus::Unknown,
        };

        MangaDetail {
            manga,
            author: join_tax("Author"),
            artist: join_tax("Artist"),
            status,
            description: dto.description,
            genres,
            rating: dto.user_rate,
        }
    }

    async fn fetch_list(&self, url: &str) -> Result<MangaPage> {
        let referer = self.referer_str();
        let raw = self
            .net
            .get_text(
                url,
                self.ua_opt(),
                Some(&referer),
                self.cookie_opt(),
                &self.api_headers(),
            )
            .await?;

        let parsed: BrowseResponse =
            serde_json::from_str(&raw).context("gagal mem-parsing daftar manga Shinigami")?;
        let items = parsed.data.iter().map(|m| self.map_manga(m)).collect();
        Ok(MangaPage {
            items,
            has_next: parsed.meta.has_next,
        })
    }
}

fn format_chapter_num(val: f64) -> String {
    if (val.fract()).abs() < 1e-4 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[async_trait]
impl ComicSource for ShinigamiSource {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            lang: self.lang.clone(),
            kind: SourceKind::ShinigamiApi,
            base_url: self.base_url.clone(),
            api_url: Some(self.api_url.clone()),
            enabled: self.enabled,
        }
    }

    async fn popular(&self, page: u32) -> Result<MangaPage> {
        let offset = (page.saturating_sub(1)) * 30;
        let url = format!(
            "{}/v1/manga/list?offset={offset}&limit=30&sort=popularity",
            self.api_url.trim_end_matches('/')
        );
        self.fetch_list(&url).await
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        let offset = (page.saturating_sub(1)) * 30;
        let url = format!(
            "{}/v1/manga/list?offset={offset}&limit=30&sort=latest",
            self.api_url.trim_end_matches('/')
        );
        self.fetch_list(&url).await
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        let offset = (page.saturating_sub(1)) * 30;
        let mut parsed = url::Url::parse(&format!(
            "{}/v1/manga/list",
            self.api_url.trim_end_matches('/')
        ))?;
        {
            let mut pairs = parsed.query_pairs_mut();
            pairs.append_pair("offset", &offset.to_string());
            pairs.append_pair("limit", "30");
            if !query.trim().is_empty() {
                pairs.append_pair("q", query.trim());
            }
        }
        self.fetch_list(parsed.as_str()).await
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let api = self.api_url.trim_end_matches('/');
        let base = self.base_url.trim_end_matches('/');
        let referer = self.referer_str();

        let detail_url = format!("{api}/v1/manga/detail/{manga_id}");
        let detail_raw = self
            .net
            .get_text(
                &detail_url,
                self.ua_opt(),
                Some(&referer),
                self.cookie_opt(),
                &self.api_headers(),
            )
            .await?;
        let detail_resp: DetailResponse =
            serde_json::from_str(&detail_raw).context("gagal mem-parsing detail Shinigami")?;
        let detail = self.map_detail(detail_resp.data);

        let mut chapters = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let mut list_url = url::Url::parse(&format!("{api}/v1/chapter/{manga_id}/list"))?;
            {
                let mut pairs = list_url.query_pairs_mut();
                pairs.append_pair("limit", "100");
                if let Some(c) = cursor.as_deref() {
                    pairs.append_pair("cursor", c);
                }
            }
            let raw = self
                .net
                .get_text(
                    list_url.as_str(),
                    self.ua_opt(),
                    Some(&referer),
                    self.cookie_opt(),
                    &self.api_headers(),
                )
                .await?;
            let ch_resp: ChapterListResponse =
                serde_json::from_str(&raw).context("gagal mem-parsing daftar chapter Shinigami")?;

            for ch in ch_resp.data {
                let num_str = format_chapter_num(ch.chapter_number);
                let title_part = ch
                    .chapter_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let name = match title_part {
                    Some(t) => format!("Chapter {num_str}: {t}"),
                    None => format!("Chapter {num_str}"),
                };
                chapters.push(Chapter {
                    source_id: self.id.clone(),
                    manga_id: manga_id.to_string(),
                    chapter_id: ch.chapter_id.clone(),
                    number: ch.chapter_number as f32,
                    name,
                    published_at: ch.release_date,
                    web_url: format!("{base}/chapter/{}", ch.chapter_id),
                });
            }

            let next = ch_resp
                .meta
                .next_cursor
                .filter(|c| !c.trim().is_empty());
            if !ch_resp.meta.has_next || next.is_none() {
                break;
            }
            cursor = next;
        }

        Ok((detail, chapters))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let api = self.api_url.trim_end_matches('/');
        let referer = self.referer_str();
        let url = format!("{api}/v1/chapter/detail/{chapter_id}");
        let raw = self
            .net
            .get_text(
                &url,
                self.ua_opt(),
                Some(&referer),
                self.cookie_opt(),
                &self.api_headers(),
            )
            .await?;

        let parsed: ChapterDetailResponse =
            serde_json::from_str(&raw).context("gagal mem-parsing halaman chapter Shinigami")?;

        let base_cdn = parsed.data.base_url.trim_end_matches('/');
        let path = parsed.data.chapter.path;
        let dims = parsed.data.chapter.dims;

        let pages = parsed
            .data
            .chapter
            .data
            .into_iter()
            .enumerate()
            .map(|(idx, filename)| {
                let image_url = format!("{base_cdn}{path}{filename}");
                let dim = dims.get(idx).map(|pair| (pair[0], pair[1]));
                Page {
                    index: idx,
                    image_url,
                    referer: Some(referer.clone()),
                    dims: dim,
                }
            })
            .collect();

        Ok(pages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shinigami_page_response_with_dims() {
        let sample = r#"{
            "retcode": 0,
            "message": "success",
            "data": {
                "base_url": "https://cdn.shinigami.gg",
                "chapter": {
                    "path": "/chapter/manga_1/chapter_1/",
                    "data": ["page-0001.jpg", "page-0002.jpg"],
                    "dims": [[800, 600], [800, 9934]]
                }
            }
        }"#;

        let parsed: ChapterDetailResponse = serde_json::from_str(sample).unwrap();
        assert_eq!(parsed.data.base_url, "https://cdn.shinigami.gg");
        assert_eq!(parsed.data.chapter.data.len(), 2);
        assert_eq!(parsed.data.chapter.dims[1], [800, 9934]);
    }
}

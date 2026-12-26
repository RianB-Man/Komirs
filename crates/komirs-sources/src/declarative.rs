use anyhow::{Context, Result};
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, NetClient, Page,
    SourceConfig, SourceInfo, SourceKind,
};
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;

pub struct DeclarativeHtmlSource {
    pub config: SourceConfig,
    pub cookie_override: String,
    pub user_agent_override: String,
    pub net: NetClient,
}

impl DeclarativeHtmlSource {
    fn ua_opt(&self) -> Option<&str> {
        let candidate = if !self.user_agent_override.trim().is_empty() {
            self.user_agent_override.as_str()
        } else {
            self.config.headers.user_agent.as_deref().unwrap_or("")
        };
        (!candidate.trim().is_empty()).then_some(candidate.trim())
    }

    fn cookie_opt(&self) -> Option<&str> {
        let candidate = if !self.cookie_override.trim().is_empty() {
            self.cookie_override.as_str()
        } else {
            self.config.headers.cookie.as_deref().unwrap_or("")
        };
        (!candidate.trim().is_empty()).then_some(candidate.trim())
    }

    fn referer(&self) -> String {
        self.config
            .headers
            .referer
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{}/", self.config.source.base_url.trim_end_matches('/')))
    }

    fn abs_url(&self, raw: &str) -> String {
        let base = self.config.source.base_url.trim_end_matches('/');
        if raw.starts_with("http://") || raw.starts_with("https://") {
            raw.to_string()
        } else if raw.starts_with("//") {
            format!("https:{raw}")
        } else if raw.starts_with('/') {
            format!("{base}{raw}")
        } else {
            format!("{base}/{raw}")
        }
    }

    fn proxied_image_url(&self, raw: &str) -> String {
        let abs = self.abs_url(raw);
        let Some(prefix) = self
            .config
            .headers
            .image_proxy_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return abs;
        };
        if abs.starts_with(prefix) {
            return abs;
        }
        let stripped = abs
            .strip_prefix("https://")
            .or_else(|| abs.strip_prefix("http://"))
            .unwrap_or(&abs);
        format!("{}{}", prefix.trim_end_matches('/'), format!("/{stripped}"))
    }

    async fn fetch_list_page(&self, endpoint_tmpl: &str, page: u32, query: &str) -> Result<MangaPage> {
        let encoded_query: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let offset20 = (page.saturating_sub(1) * 20).to_string();
        let page_path = if page <= 1 {
            String::new()
        } else {
            format!("/page/{page}")
        };
        let path = endpoint_tmpl
            .replace("{offset20}", &offset20)
            .replace("{page_path}", &page_path)
            .replace("{page}", &page.to_string())
            .replace("{query}", &encoded_query);
        let url = self.abs_url(&path);
        let ref_header = self.referer();
        let html = self
            .net
            .get_text(&url, self.ua_opt(), Some(&ref_header), self.cookie_opt(), &[])
            .await?;

        Ok(self.parse_list_html(&html))
    }

    pub fn parse_list_html(&self, html: &str) -> MangaPage {
        let doc = Html::parse_document(html);
        let item_sel_str = self
            .config
            .selectors
            .list_item
            .as_deref()
            .unwrap_or("div.bsx");
        let Ok(item_sel) = Selector::parse(item_sel_str) else {
            return MangaPage {
                items: Vec::new(),
                has_next: false,
            };
        };

        let title_expr = self.config.selectors.title.as_deref().unwrap_or("a::attr(title)");
        let url_expr = self.config.selectors.url.as_deref().unwrap_or("a::attr(href)");
        let cover_expr = self.config.selectors.cover.as_deref().unwrap_or("img::attr(src)");

        let mut items = Vec::new();
        let mut seen_ids = HashSet::new();
        for el in doc.select(&item_sel) {
            let Some(raw_url) = extract_from_element(&el, url_expr) else {
                continue;
            };
            let abs = self.abs_url(&raw_url);
            if !seen_ids.insert(abs.clone()) {
                continue;
            }
            let title = extract_from_element(&el, title_expr)
                .or_else(|| extract_from_element(&el, "a::attr(title)"))
                .unwrap_or_else(|| "Tanpa Judul".into());
            let cover_url = extract_from_element(&el, cover_expr)
                .filter(|u| !u.to_ascii_lowercase().starts_with("data:image"))
                .or_else(|| extract_from_element(&el, "img::attr(data-lazy-src)"))
                .or_else(|| extract_from_element(&el, "img::attr(data-src)"))
                .map(|u| self.proxied_image_url(&u));
            items.push(Manga {
                source_id: self.config.source.id.clone(),
                manga_id: abs.clone(),
                title,
                cover_url,
                latest_chapter: None,
                web_url: abs,
            });
        }

        let has_next = !items.is_empty();
        MangaPage { items, has_next }
    }

    pub fn parse_detail_html(&self, manga_id: &str, html: &str) -> (MangaDetail, Vec<Chapter>) {
        let doc = Html::parse_document(html);
        let title = self
            .config
            .selectors
            .detail_title
            .as_deref()
            .and_then(|s| extract_from_doc(&doc, s))
            .unwrap_or_else(|| manga_id.to_string());
        let description = self
            .config
            .selectors
            .detail_description
            .as_deref()
            .and_then(|s| extract_from_doc(&doc, s));
        let author = self
            .config
            .selectors
            .detail_author
            .as_deref()
            .and_then(|s| extract_from_doc(&doc, s));
        let status_raw = self
            .config
            .selectors
            .detail_status
            .as_deref()
            .and_then(|s| extract_from_doc(&doc, s))
            .unwrap_or_default()
            .to_lowercase();
        let status = if status_raw.contains("ongoing") || status_raw.contains("berlanjut") {
            MangaStatus::Ongoing
        } else if status_raw.contains("completed") || status_raw.contains("tamat") {
            MangaStatus::Completed
        } else if status_raw.contains("hiatus") {
            MangaStatus::Hiatus
        } else {
            MangaStatus::Unknown
        };

        let mut genres = Vec::new();
        if let Some(gsel) = self
            .config
            .selectors
            .detail_genres
            .as_deref()
            .and_then(|s| Selector::parse(s).ok())
        {
            for el in doc.select(&gsel) {
                let text = el.text().collect::<String>().trim().to_string();
                if !text.is_empty() {
                    genres.push(text);
                }
            }
        }

        let cover_url = self
            .config
            .selectors
            .cover
            .as_deref()
            .and_then(|s| extract_from_doc(&doc, s))
            .or_else(|| extract_from_doc(&doc, "meta[property='og:image']::attr(content)"))
            .or_else(|| extract_from_doc(&doc, "meta[name='twitter:image']::attr(content)"))
            .map(|u| self.proxied_image_url(&u));

        let mut chapters = Vec::new();
        let mut seen_chapter_urls = HashSet::new();
        let ch_item_str = self
            .config
            .selectors
            .chapter_item
            .as_deref()
            .unwrap_or("#chapterlist li");
        let ch_title_expr = self
            .config
            .selectors
            .chapter_title
            .as_deref()
            .unwrap_or("a");
        let ch_url_expr = self
            .config
            .selectors
            .chapter_url
            .as_deref()
            .unwrap_or("a::attr(href)");

        if ch_item_str != "self" {
            if let Ok(ch_sel) = Selector::parse(ch_item_str) {
                for (idx, el) in doc.select(&ch_sel).enumerate() {
                    let Some(raw_url) = extract_from_element(&el, ch_url_expr) else {
                        continue;
                    };
                    let abs = self.abs_url(&raw_url);
                    if !seen_chapter_urls.insert(abs.clone()) {
                        continue;
                    }
                    let raw_cname = extract_from_element(&el, ch_title_expr)
                        .unwrap_or_else(|| format!("Chapter {}", idx + 1));
                    let cname = if !raw_cname.is_empty()
                        && raw_cname.chars().all(|c| c.is_ascii_digit())
                    {
                        format!("Bagian {raw_cname}")
                    } else {
                        raw_cname
                    };
                    let num = extract_number(&cname).unwrap_or((chapters.len() + 1) as f32);
                    chapters.push(Chapter {
                        source_id: self.config.source.id.clone(),
                        manga_id: manga_id.to_string(),
                        chapter_id: abs.clone(),
                        number: num,
                        name: cname,
                        published_at: None,
                        web_url: abs,
                    });
                }
            }
        }

        if chapters.is_empty() {
            let abs_manga = self.abs_url(manga_id);
            if ch_item_str == "self" || !self.parse_pages_html(&abs_manga, html).is_empty() {
                chapters.push(Chapter {
                    source_id: self.config.source.id.clone(),
                    manga_id: manga_id.to_string(),
                    chapter_id: abs_manga.clone(),
                    number: 1.0,
                    name: "Galeri Lengkap".to_string(),
                    published_at: None,
                    web_url: abs_manga,
                });
            }
        }

        let detail = MangaDetail {
            manga: Manga {
                source_id: self.config.source.id.clone(),
                manga_id: manga_id.to_string(),
                title,
                cover_url,
                latest_chapter: chapters.first().map(|c| c.name.clone()),
                web_url: self.abs_url(manga_id),
            },
            author,
            artist: None,
            status,
            description,
            genres,
            rating: None,
        };

        (detail, chapters)
    }

    pub fn parse_pages_html(&self, chapter_url: &str, html: &str) -> Vec<Page> {
        let doc = Html::parse_document(html);
        let expr = self
            .config
            .selectors
            .page_image
            .as_deref()
            .unwrap_or("#readerarea img::attr(src)");
        let (sel_part, attr_part) = split_attr_expr(expr);
        let Ok(sel) = Selector::parse(sel_part) else {
            return Vec::new();
        };

        let mut pages = Vec::new();
        let mut seen_urls = HashSet::new();
        for el in doc.select(&sel) {
            let val = match attr_part {
                Some(attr) => {
                    let direct = el
                        .value()
                        .attr(attr)
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("data:image"));
                    direct.or_else(|| {
                        el.value()
                            .attr("data-lazy-src")
                            .or_else(|| el.value().attr("data-src"))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                }
                None => el
                    .value()
                    .attr("data-lazy-src")
                    .or_else(|| el.value().attr("data-src"))
                    .or_else(|| el.value().attr("src"))
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            };
            if let Some(raw) = val {
                let lower = raw.to_ascii_lowercase();
                if lower.starts_with("data:image")
                    || lower.contains("opening.webp")
                    || lower.contains("promoindo")
                {
                    continue;
                }
                let abs = self.proxied_image_url(raw);
                if !seen_urls.insert(abs.clone()) {
                    continue;
                }
                pages.push(Page {
                    index: pages.len(),
                    image_url: abs,
                    referer: Some(chapter_url.to_string()),
                    dims: None,
                });
            }
        }
        pages
    }
}

#[async_trait]
impl ComicSource for DeclarativeHtmlSource {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.config.source.id.clone(),
            name: self.config.source.name.clone(),
            lang: self.config.source.lang.clone(),
            kind: SourceKind::HtmlSelector,
            base_url: self.config.source.base_url.clone(),
            api_url: self.config.source.api_url.clone(),
            enabled: self.config.source.enabled,
        }
    }

    async fn popular(&self, page: u32) -> Result<MangaPage> {
        let tmpl = self
            .config
            .endpoints
            .popular
            .as_deref()
            .context("endpoint popular tidak didefinisikan pada ekstensi TOML")?;
        self.fetch_list_page(tmpl, page, "").await
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        let tmpl = self
            .config
            .endpoints
            .latest
            .as_deref()
            .or(self.config.endpoints.popular.as_deref())
            .context("endpoint latest tidak didefinisikan pada ekstensi TOML")?;
        self.fetch_list_page(tmpl, page, "").await
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let tmpl = self
                .config
                .endpoints
                .latest
                .as_deref()
                .or(self.config.endpoints.popular.as_deref())
                .context("endpoint list tidak didefinisikan pada ekstensi TOML")?;
            return self.fetch_list_page(tmpl, page, "").await;
        }
        let tmpl = self
            .config
            .endpoints
            .search
            .as_deref()
            .context("Situs ini tidak menyediakan pencarian server; jelajahi tab Populer / Terbaru")?;
        self.fetch_list_page(tmpl, page, trimmed).await
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let url = self.abs_url(manga_id);
        let ref_header = self.referer();
        let html = self
            .net
            .get_text(&url, self.ua_opt(), Some(&ref_header), self.cookie_opt(), &[])
            .await?;
        Ok(self.parse_detail_html(manga_id, &html))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let url = self.abs_url(chapter_id);
        let ref_header = self.referer();
        let html = self
            .net
            .get_text(&url, self.ua_opt(), Some(&ref_header), self.cookie_opt(), &[])
            .await?;
        Ok(self.parse_pages_html(&url, &html))
    }
}

fn split_attr_expr(expr: &str) -> (&str, Option<&str>) {
    if let Some((sel, rest)) = expr.split_once("::attr(") {
        let attr = rest.trim_end_matches(')').trim();
        (sel.trim(), Some(attr))
    } else {
        (expr.trim(), None)
    }
}

fn collapse_ws(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_from_element(root: &ElementRef<'_>, expr: &str) -> Option<String> {
    let (sel_str, attr) = split_attr_expr(expr);
    let sel = Selector::parse(sel_str).ok()?;
    let el = root.select(&sel).next()?;
    let val = match attr {
        Some(a) => el.value().attr(a).map(|s| collapse_ws(s)),
        None => Some(collapse_ws(&el.text().collect::<String>())),
    }?;
    (!val.is_empty()).then_some(val)
}

fn extract_from_doc(doc: &Html, expr: &str) -> Option<String> {
    let (sel_str, attr) = split_attr_expr(expr);
    let sel = Selector::parse(sel_str).ok()?;
    let el = doc.select(&sel).next()?;
    let val = match attr {
        Some(a) => el.value().attr(a).map(|s| collapse_ws(s)),
        None => Some(collapse_ws(&el.text().collect::<String>())),
    }?;
    (!val.is_empty()).then_some(val)
}

fn extract_number(text: &str) -> Option<f32> {
    let mut buf = String::new();
    let mut started = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() || (ch == '.' && started) {
            started = true;
            buf.push(ch);
        } else if started {
            break;
        }
    }
    buf.parse::<f32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use komirs_core::{SourceConfigMeta, SourceEndpoints, SourceHeaders, SourceSelectors};

    #[test]
    fn declarative_html_parser_extracts_manga_chapters_and_pages() {
        let cfg = SourceConfig {
            source: SourceConfigMeta {
                id: "demo-html".into(),
                name: "Demo".into(),
                kind: SourceKind::HtmlSelector,
                lang: "id".into(),
                enabled: true,
                base_url: "https://demo.id".into(),
                api_url: None,
            },
            headers: SourceHeaders::default(),
            endpoints: SourceEndpoints::default(),
            selectors: SourceSelectors {
                list_item: Some("div.bsx".into()),
                title: Some("div.tt".into()),
                url: Some("a::attr(href)".into()),
                cover: Some("img::attr(src)".into()),
                detail_title: Some("h1".into()),
                detail_description: None,
                detail_author: None,
                detail_status: None,
                detail_genres: None,
                chapter_item: Some("#chapterlist li".into()),
                chapter_title: Some("span.num".into()),
                chapter_url: Some("a::attr(href)".into()),
                page_image: Some("#readerarea img::attr(src)".into()),
            },
        };
        let src = DeclarativeHtmlSource {
            config: cfg,
            cookie_override: String::new(),
            user_agent_override: String::new(),
            net: NetClient::new().unwrap(),
        };

        let list_html = r#"<div class="bsx"><a href="/manga/solo"><div class="tt">  Solo
          Leveling  </div><img src="/c.jpg"></a></div>"#;
        let list = src.parse_list_html(list_html);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].title, "Solo Leveling");
        assert_eq!(list.items[0].cover_url.as_deref(), Some("https://demo.id/c.jpg"));

        let reader_html = r#"<div id="readerarea"><img src="/opening.webp"><img src="/p1.webp"><img src="/p1.webp"><img src="/p2.webp"></div>"#;
        let pages = src.parse_pages_html("https://demo.id/ch1", reader_html);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].index, 0);
        assert_eq!(pages[1].index, 1);
        assert_eq!(pages[1].image_url, "https://demo.id/p2.webp");
    }

    #[test]
    fn declarative_html_dedups_pagination_and_supports_single_page_albums() {
        let mut cfg = SourceConfig {
            source: SourceConfigMeta {
                id: "buondua".into(),
                name: "BuonDua".into(),
                kind: SourceKind::HtmlSelector,
                lang: "en".into(),
                enabled: true,
                base_url: "https://buondua.com".into(),
                api_url: None,
            },
            headers: SourceHeaders::default(),
            endpoints: SourceEndpoints::default(),
            selectors: SourceSelectors {
                list_item: Some("div.items-row".into()),
                title: Some("h2 a".into()),
                url: Some("div.item-thumb a::attr(href)".into()),
                cover: Some("div.item-thumb img::attr(src)".into()),
                detail_title: Some("h1".into()),
                detail_description: None,
                detail_author: None,
                detail_status: None,
                detail_genres: Some("div.article-tags a.tag".into()),
                chapter_item: Some("ul.pagination-list li".into()),
                chapter_title: Some("a".into()),
                chapter_url: Some("a::attr(href)".into()),
                page_image: Some("div.article-fulltext img::attr(src)".into()),
            },
        };
        let net = NetClient::new().unwrap();
        let src = DeclarativeHtmlSource {
            config: cfg.clone(),
            cookie_override: String::new(),
            user_agent_override: String::new(),
            net: net.clone(),
        };

        let multi_html = r#"
            <h1>Album A</h1>
            <div class="article-tags"><a class="tag" href="/tag/1">Cosplay</a></div>
            <ul class="pagination-list">
                <li><a href="/album-1?page=1">1</a></li>
                <li><a href="/album-1?page=2">2</a></li>
            </ul>
            <ul class="pagination-list">
                <li><a href="/album-1?page=1">1</a></li>
                <li><a href="/album-1?page=2">2</a></li>
            </ul>
            <div class="article-fulltext"><img src="https://i2.buondua.com/1.jpg"></div>
        "#;
        let (detail, chapters) = src.parse_detail_html("/album-1", multi_html);
        assert_eq!(detail.genres, vec!["Cosplay"]);
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].name, "Bagian 1");
        assert_eq!(chapters[1].name, "Bagian 2");

        cfg.selectors.chapter_item = Some("self".into());
        let single_src = DeclarativeHtmlSource {
            config: cfg,
            cookie_override: String::new(),
            user_agent_override: String::new(),
            net: net.clone(),
        };
        let single_html = r#"<h1>Album B</h1><div class="article-fulltext"><img src="https://i2.buondua.com/solo.jpg"></div>"#;
        let (_, solo_chapters) = single_src.parse_detail_html("/album-b", single_html);
        assert_eq!(solo_chapters.len(), 1);
        assert_eq!(solo_chapters[0].name, "Galeri Lengkap");
        assert_eq!(solo_chapters[0].chapter_id, "https://buondua.com/album-b");

        let mut proxy_cfg = single_src.config.clone();
        proxy_cfg.headers.image_proxy_prefix = Some("https://i0.wp.com/".into());
        let proxy_src = DeclarativeHtmlSource {
            config: proxy_cfg,
            cookie_override: String::new(),
            user_agent_override: String::new(),
            net,
        };
        let pages = proxy_src.parse_pages_html(
            "https://www.manhwaindo.my/ch-1/",
            r#"<div class="article-fulltext"><img src="http://imgx-id.gmbr.pro/uploads/1.jpg"></div>"#,
        );
        assert_eq!(pages.len(), 1);
        assert_eq!(
            pages[0].image_url,
            "https://i0.wp.com/imgx-id.gmbr.pro/uploads/1.jpg"
        );
    }
}

use anyhow::{bail, Context, Result};
use flate2::read::GzDecoder;
use komirs_core::{Manga, MangaDetail, MangaStatus};
use std::collections::{BTreeSet, HashMap};
use std::io::Read;

#[derive(Debug, Clone)]
pub struct TachibkImportReport {
    pub manga_imported: usize,
    pub categories_found: Vec<String>,
    pub history_imported: usize,
    pub matched_builtin_sources: usize,
    pub total_sources: usize,
}

#[derive(Debug, Clone)]
pub struct ImportedLastRead {
    pub chapter_id: String,
    pub chapter_name: String,
    pub page_index: usize,
    pub last_read_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ImportedManga {
    pub detail: MangaDetail,
    pub categories: Vec<String>,
    pub last_read: Option<ImportedLastRead>,
    pub in_library: bool,
}

#[derive(Debug, Clone)]
pub struct ParsedTachibk {
    pub categories: Vec<String>,
    pub entries: Vec<ImportedManga>,
    pub matched_builtin_sources: usize,
    pub total_sources: usize,
}

/// Decompresses a `.tachibk` (Gzip + Protobuf) payload and parses library, categories, and read history.
pub fn parse_tachibk_bytes(raw_bytes: &[u8]) -> Result<ParsedTachibk> {
    let proto_bytes = if raw_bytes.len() >= 2 && raw_bytes[0] == 0x1F && raw_bytes[1] == 0x8B {
        let mut decoder = GzDecoder::new(raw_bytes);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .context("gagal mendekompresi file backup Gzip .tachibk")?;
        out
    } else {
        raw_bytes.to_vec()
    };

    let mut raw_sources: HashMap<i64, String> = HashMap::new();
    let mut raw_categories: HashMap<i64, String> = HashMap::new();
    let mut category_order_list: Vec<(i64, String)> = Vec::new();
    let mut manga_blobs: Vec<&[u8]> = Vec::new();

    for (field_num, val) in iter_fields(&proto_bytes)? {
        match (field_num, val) {
            (1, WireValue::Bytes(b)) => manga_blobs.push(b),
            (2, WireValue::Bytes(b)) => {
                if let Some((order, name)) = parse_category(b)? {
                    raw_categories.insert(order, name.clone());
                    category_order_list.push((order, name));
                }
            }
            (101, WireValue::Bytes(b)) => {
                if let Some((sid, sname)) = parse_source(b)? {
                    raw_sources.insert(sid, sname);
                }
            }
            _ => {}
        }
    }

    category_order_list.sort_by_key(|(ord, _)| *ord);
    let categories: Vec<String> = category_order_list.into_iter().map(|(_, n)| n).collect();

    let mut entries = Vec::with_capacity(manga_blobs.len());
    let mut matched_builtin_sources = 0usize;
    let mut seen_sources = BTreeSet::new();

    for blob in manga_blobs {
        if let Some(entry) = parse_manga(blob, &raw_sources, &raw_categories)? {
            seen_sources.insert(entry.detail.manga.source_id.clone());
            if entry.in_library
                && matches!(
                    entry.detail.manga.source_id.as_str(),
                    "shinigami"
                        | "voratoon"
                        | "bacakomik"
                        | "kiryuu"
                        | "komiku"
                        | "komikindo"
                        | "nhentai"
                )
            {
                matched_builtin_sources += 1;
            }
            entries.push(entry);
        }
    }

    Ok(ParsedTachibk {
        categories,
        entries,
        matched_builtin_sources,
        total_sources: seen_sources.len(),
    })
}

fn parse_source(bytes: &[u8]) -> Result<Option<(i64, String)>> {
    let mut name: Option<String> = None;
    let mut id: Option<i64> = None;
    for (field_num, val) in iter_fields(bytes)? {
        match (field_num, val) {
            (1, WireValue::Bytes(b)) => name = Some(String::from_utf8_lossy(b).into_owned()),
            (2, WireValue::Varint(v)) => id = Some(v as i64),
            _ => {}
        }
    }
    match (id, name) {
        (Some(sid), Some(sname)) if !sname.trim().is_empty() => Ok(Some((sid, sname))),
        _ => Ok(None),
    }
}

fn parse_category(bytes: &[u8]) -> Result<Option<(i64, String)>> {
    let mut name: Option<String> = None;
    let mut order: i64 = 0;
    for (field_num, val) in iter_fields(bytes)? {
        match (field_num, val) {
            (1, WireValue::Bytes(b)) => name = Some(String::from_utf8_lossy(b).into_owned()),
            (2, WireValue::Varint(v)) => order = v as i64,
            _ => {}
        }
    }
    match name {
        Some(n) if !n.trim().is_empty() => Ok(Some((order, n.trim().to_string()))),
        _ => Ok(None),
    }
}

struct ParsedChapter {
    url: String,
    name: String,
    read: bool,
    last_page_read: usize,
    chapter_number: f32,
}

fn parse_chapter(bytes: &[u8]) -> Result<ParsedChapter> {
    let mut ch = ParsedChapter {
        url: String::new(),
        name: String::new(),
        read: false,
        last_page_read: 0,
        chapter_number: -1.0,
    };
    for (field_num, val) in iter_fields(bytes)? {
        match (field_num, val) {
            (1, WireValue::Bytes(b)) => ch.url = String::from_utf8_lossy(b).into_owned(),
            (2, WireValue::Bytes(b)) => ch.name = String::from_utf8_lossy(b).into_owned(),
            (4, WireValue::Varint(v)) => ch.read = v != 0,
            (6, WireValue::Varint(v)) => ch.last_page_read = (v as i64).max(0) as usize,
            (9, WireValue::Fixed32(b)) => ch.chapter_number = f32::from_le_bytes(b),
            _ => {}
        }
    }
    Ok(ch)
}

fn parse_history(bytes: &[u8]) -> Result<Option<(String, i64)>> {
    let mut url: Option<String> = None;
    let mut last_read: i64 = 0;
    for (field_num, val) in iter_fields(bytes)? {
        match (field_num, val) {
            (1, WireValue::Bytes(b)) => url = Some(String::from_utf8_lossy(b).into_owned()),
            (2, WireValue::Varint(v)) => last_read = v as i64,
            _ => {}
        }
    }
    Ok(url.filter(|u| !u.is_empty()).map(|u| (u, last_read)))
}

fn parse_manga(
    bytes: &[u8],
    raw_sources: &HashMap<i64, String>,
    raw_categories: &HashMap<i64, String>,
) -> Result<Option<ImportedManga>> {
    let mut raw_source_id: i64 = 0;
    let mut url = String::new();
    let mut title = String::new();
    let mut artist: Option<String> = None;
    let mut author: Option<String> = None;
    let mut description: Option<String> = None;
    let mut genres: Vec<String> = Vec::new();
    let mut status = MangaStatus::Unknown;
    let mut thumbnail_url: Option<String> = None;
    let mut chapters: Vec<ParsedChapter> = Vec::new();
    let mut category_orders: Vec<i64> = Vec::new();
    let mut histories: Vec<(String, i64)> = Vec::new();
    let mut favorite = true;

    for (field_num, val) in iter_fields(bytes)? {
        match (field_num, val) {
            (1, WireValue::Varint(v)) => raw_source_id = v as i64,
            (2, WireValue::Bytes(b)) => url = String::from_utf8_lossy(b).into_owned(),
            (3, WireValue::Bytes(b)) => title = String::from_utf8_lossy(b).into_owned(),
            (4, WireValue::Bytes(b)) => {
                let s = String::from_utf8_lossy(b).trim().to_string();
                if !s.is_empty() {
                    artist = Some(s);
                }
            }
            (5, WireValue::Bytes(b)) => {
                let s = String::from_utf8_lossy(b).trim().to_string();
                if !s.is_empty() {
                    author = Some(s);
                }
            }
            (6, WireValue::Bytes(b)) => {
                let s = String::from_utf8_lossy(b).trim().to_string();
                if !s.is_empty() {
                    description = Some(s);
                }
            }
            (7, WireValue::Bytes(b)) => {
                let g = String::from_utf8_lossy(b).trim().to_string();
                if !g.is_empty() {
                    genres.push(g);
                }
            }
            (8, WireValue::Varint(v)) => {
                status = match v {
                    1 => MangaStatus::Ongoing,
                    2 | 4 => MangaStatus::Completed,
                    5 => MangaStatus::Cancelled,
                    6 => MangaStatus::Hiatus,
                    _ => MangaStatus::Unknown,
                };
            }
            (9, WireValue::Bytes(b)) => {
                let u = String::from_utf8_lossy(b).trim().to_string();
                if !u.is_empty() {
                    thumbnail_url = Some(u);
                }
            }
            (16, WireValue::Bytes(b)) => chapters.push(parse_chapter(b)?),
            (17, WireValue::Varint(v)) => category_orders.push(v as i64),
            (17, WireValue::Bytes(b)) => read_packed_varints(b, &mut category_orders)?,
            (100, WireValue::Varint(v)) => favorite = v != 0,
            (104, WireValue::Bytes(b)) => {
                if let Some(h) = parse_history(b)? {
                    histories.push(h);
                }
            }
            _ => {}
        }
    }

    if title.trim().is_empty() || url.trim().is_empty() {
        return Ok(None);
    }

    let source_name = raw_sources.get(&raw_source_id).map(String::as_str);
    let (source_id, manga_id, web_url) = normalize_source_and_id(source_name, raw_source_id, &url);

    let mut categories = Vec::new();
    for ord in category_orders {
        if let Some(name) = raw_categories.get(&ord) {
            if !categories.contains(name) {
                categories.push(name.clone());
            }
        }
    }

    // Latest chapter label by highest chapter_number (or last chapter name).
    let latest_chapter = chapters
        .iter()
        .max_by(|a, b| {
            a.chapter_number
                .partial_cmp(&b.chapter_number)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .and_then(|c| {
            if c.chapter_number >= 0.0 {
                if (c.chapter_number.fract()).abs() < 1e-4 {
                    Some(format!("{}", c.chapter_number as i64))
                } else {
                    Some(format!("{}", c.chapter_number))
                }
            } else if !c.name.trim().is_empty() {
                Some(c.name.trim().to_string())
            } else {
                None
            }
        });

    let last_read = resolve_last_read(&source_id, &chapters, &histories);

    let detail = MangaDetail {
        manga: Manga {
            source_id,
            manga_id,
            title: title.trim().to_string(),
            cover_url: thumbnail_url,
            latest_chapter,
            web_url,
        },
        author,
        artist,
        status,
        description,
        genres,
        rating: None,
    };

    Ok(Some(ImportedManga {
        detail,
        categories,
        last_read,
        in_library: favorite,
    }))
}

fn resolve_last_read(
    source_id: &str,
    chapters: &[ParsedChapter],
    histories: &[(String, i64)],
) -> Option<ImportedLastRead> {
    if let Some((hist_url, ts_ms)) = histories.iter().max_by_key(|(_, ts)| *ts) {
        let matched = chapters.iter().find(|c| c.url == *hist_url);
        let ch_id = normalize_chapter_id(source_id, hist_url);
        let (ch_name, page_idx) = match matched {
            Some(c) => (
                if c.name.trim().is_empty() {
                    ch_id.clone()
                } else {
                    c.name.trim().to_string()
                },
                c.last_page_read,
            ),
            None => (fallback_chapter_name(hist_url), 0),
        };
        return Some(ImportedLastRead {
            chapter_id: ch_id,
            chapter_name: ch_name,
            page_index: page_idx,
            last_read_ms: *ts_ms,
        });
    }

    chapters
        .iter()
        .filter(|c| c.read || c.last_page_read > 0)
        .max_by(|a, b| {
            a.chapter_number
                .partial_cmp(&b.chapter_number)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| ImportedLastRead {
            chapter_id: normalize_chapter_id(source_id, &c.url),
            chapter_name: if c.name.trim().is_empty() {
                fallback_chapter_name(&c.url)
            } else {
                c.name.trim().to_string()
            },
            page_index: c.last_page_read,
            last_read_ms: 0,
        })
}

fn fallback_chapter_name(url: &str) -> String {
    url.trim_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("Chapter")
        .to_string()
}

fn normalize_chapter_id(source_id: &str, raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    match source_id {
        "shinigami" => trimmed
            .trim_matches('/')
            .trim_start_matches("chapter/")
            .to_string(),
        "voratoon" => {
            if let Some(after_series) = trimmed.split("/series/").nth(1) {
                format!("/series/{}", after_series.trim_start_matches('/'))
            } else {
                trimmed.to_string()
            }
        }
        "nhentai" => trimmed
            .trim_start_matches("https://nhentai.net")
            .trim_start_matches("http://nhentai.net")
            .trim_start_matches("/g/")
            .trim_matches('/')
            .to_string(),
        _ => trimmed.to_string(),
    }
}

fn ensure_leading_slash(raw: &str) -> String {
    let t = raw.trim();
    if let Some(rest) = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
    {
        return match rest.find('/') {
            Some(idx) => rest[idx..].to_string(),
            None => "/".to_string(),
        };
    }
    if t.starts_with('/') {
        t.to_string()
    } else {
        format!("/{t}")
    }
}

/// Normalizes Mihon source name/id and manga URL into KomiRs `(source_id, manga_id, web_url)`.
pub fn normalize_source_and_id(
    source_name: Option<&str>,
    raw_source_id: i64,
    raw_url: &str,
) -> (String, String, String) {
    let name_lower = source_name.unwrap_or("").to_ascii_lowercase();
    let trimmed_url = raw_url.trim();

    if name_lower.contains("shinigami") {
        let mid = trimmed_url
            .trim_matches('/')
            .trim_start_matches("series/")
            .to_string();
        let web = format!("https://app.shinigami.asia/series/{mid}");
        return ("shinigami".to_string(), mid, web);
    }

    if name_lower.contains("voratoon") {
        let mid = trimmed_url
            .trim_start_matches("/series/")
            .trim_start_matches("/komik/")
            .trim_matches('/')
            .to_string();
        let web = format!("https://voratoon.co/series/{mid}");
        return ("voratoon".to_string(), mid, web);
    }

    if name_lower.contains("bacakomik") {
        let path = ensure_leading_slash(trimmed_url);
        let web = format!("https://bacakomik.cx{path}");
        return ("bacakomik".to_string(), path, web);
    }

    if name_lower.contains("kiryuu") {
        let path = if trimmed_url.starts_with('{') {
            serde_json::from_str::<serde_json::Value>(trimmed_url)
                .ok()
                .and_then(|v| v.get("slug").and_then(|s| s.as_str()).map(str::to_string))
                .map(|slug| format!("/manga/{}/", slug.trim_matches('/')))
                .unwrap_or_else(|| trimmed_url.to_string())
        } else {
            ensure_leading_slash(trimmed_url)
        };
        let web = format!("https://v8.kiryuu.to{path}");
        return ("kiryuu".to_string(), path, web);
    }

    if name_lower.contains("komiku") {
        let path = ensure_leading_slash(trimmed_url);
        let web = format!("https://komiku.org{path}");
        return ("komiku".to_string(), path, web);
    }

    if name_lower.contains("komikindo") {
        let mut path = ensure_leading_slash(trimmed_url);
        if let Some(rest) = path.strip_prefix("/manga/") {
            path = format!("/komik/{rest}");
        }
        let web = format!("https://komikindo.sh{path}");
        return ("komikindo".to_string(), path, web);
    }

    if name_lower.contains("nhentai") {
        let path = ensure_leading_slash(trimmed_url);
        let gid = path
            .trim_start_matches("/g/")
            .trim_matches('/')
            .to_string();
        let web = format!("https://nhentai.net/g/{gid}/");
        return ("nhentai".to_string(), gid, web);
    }

    let source_id = match source_name {
        Some(n) if !n.trim().is_empty() => slugify_source_name(n),
        _ => format!("mihon-{raw_source_id}"),
    };
    (source_id, trimmed_url.to_string(), trimmed_url.to_string())
}

fn slugify_source_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_dash = true;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "mihon-unknown".to_string()
    } else {
        trimmed
    }
}

#[derive(Debug, Clone, Copy)]
enum WireValue<'a> {
    Varint(u64),
    Fixed32([u8; 4]),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
}

fn iter_fields(data: &[u8]) -> Result<Vec<(u32, WireValue<'_>)>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let tag = read_varint(data, &mut pos)?;
        let field_num = (tag >> 3) as u32;
        let wire_type = (tag & 0x07) as u8;
        if field_num == 0 {
            bail!("protobuf field number 0 tidak valid");
        }
        let val = match wire_type {
            0 => WireValue::Varint(read_varint(data, &mut pos)?),
            1 => {
                if pos + 8 > data.len() {
                    bail!("protobuf wire fixed64 terpotong");
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&data[pos..pos + 8]);
                pos += 8;
                WireValue::Fixed64(arr)
            }
            2 => {
                let len = read_varint(data, &mut pos)? as usize;
                if pos + len > data.len() {
                    bail!("protobuf wire length-delimited terpotong");
                }
                let slice = &data[pos..pos + len];
                pos += len;
                WireValue::Bytes(slice)
            }
            5 => {
                if pos + 4 > data.len() {
                    bail!("protobuf wire fixed32 terpotong");
                }
                let mut arr = [0u8; 4];
                arr.copy_from_slice(&data[pos..pos + 4]);
                pos += 4;
                WireValue::Fixed32(arr)
            }
            other => bail!("protobuf wire type tidak didukung: {other}"),
        };
        let _ = match val {
            WireValue::Fixed64(ref a) => a.len(),
            _ => 0,
        };
        out.push((field_num, val));
    }
    Ok(out)
}

fn read_packed_varints(data: &[u8], out: &mut Vec<i64>) -> Result<()> {
    let mut pos = 0usize;
    while pos < data.len() {
        out.push(read_varint(data, &mut pos)? as i64);
    }
    Ok(())
}

fn read_varint(data: &[u8], pos: &mut usize) -> Result<u64> {
    let mut res = 0u64;
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() {
            bail!("protobuf varint terpotong");
        }
        let b = data[*pos];
        *pos += 1;
        res |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Ok(res);
        }
        shift += 7;
        if shift >= 64 {
            bail!("protobuf varint melebihi 64 bit");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn encode_bytes(field: u32, payload: &[u8], out: &mut Vec<u8>) {
        encode_varint(((field as u64) << 3) | 2, out);
        encode_varint(payload.len() as u64, out);
        out.extend_from_slice(payload);
    }

    fn encode_int(field: u32, val: i64, out: &mut Vec<u8>) {
        encode_varint((field as u64) << 3, out);
        encode_varint(val as u64, out);
    }

    fn encode_f32(field: u32, val: f32, out: &mut Vec<u8>) {
        encode_varint(((field as u64) << 3) | 5, out);
        out.extend_from_slice(&val.to_le_bytes());
    }

    pub(crate) fn build_sample_tachibk_gz() -> Vec<u8> {
        let mut root = Vec::new();

        // Sources
        for (sid, name) in [(101i64, "Shinigami"), (102, "VoraToon"), (103, "BacaKomik")] {
            let mut sb = Vec::new();
            encode_bytes(1, name.as_bytes(), &mut sb);
            encode_int(2, sid, &mut sb);
            encode_bytes(101, &sb, &mut root);
        }

        // Categories
        for (ord, name) in [(0i64, "Hiatus"), (1, "End")] {
            let mut cb = Vec::new();
            encode_bytes(1, name.as_bytes(), &mut cb);
            encode_int(2, ord, &mut cb);
            encode_bytes(2, &cb, &mut root);
        }

        // Manga 1: Shinigami
        let mut m1 = Vec::new();
        encode_int(1, 101, &mut m1);
        encode_bytes(2, b"d67e49b4-1bec-4e55-8e9e-26e2d6cc9f7c", &mut m1);
        encode_bytes(3, b"Updater", &mut m1);
        encode_int(8, 1, &mut m1);
        encode_bytes(9, b"https://example.com/updater.jpg", &mut m1);
        encode_int(17, 0, &mut m1);
        let mut ch1 = Vec::new();
        encode_bytes(1, b"ch-uuid-12", &mut ch1);
        encode_bytes(2, b"Chapter 12", &mut ch1);
        encode_int(4, 1, &mut ch1);
        encode_int(6, 4, &mut ch1);
        encode_f32(9, 12.0, &mut ch1);
        encode_bytes(16, &ch1, &mut m1);
        let mut h1 = Vec::new();
        encode_bytes(1, b"ch-uuid-12", &mut h1);
        encode_int(2, 1_760_000_000_000, &mut h1);
        encode_bytes(104, &h1, &mut m1);
        encode_bytes(1, &m1, &mut root);

        // Manga 2: VoraToon
        let mut m2 = Vec::new();
        encode_int(1, 102, &mut m2);
        encode_bytes(2, b"/komik/artefact-hunter/", &mut m2);
        encode_bytes(3, b"Artefact Hunter", &mut m2);
        encode_int(8, 6, &mut m2);
        encode_int(17, 1, &mut m2);
        let mut ch2 = Vec::new();
        encode_bytes(1, b"/series/artefact-hunter/chapter-50", &mut ch2);
        encode_bytes(2, b"Chapter 50", &mut ch2);
        encode_f32(9, 50.0, &mut ch2);
        encode_bytes(16, &ch2, &mut m2);
        encode_bytes(1, &m2, &mut root);

        // Manga 3: BacaKomik
        let mut m3 = Vec::new();
        encode_int(1, 103, &mut m3);
        encode_bytes(2, b"/komik/shuumatsu-no-valkyrie/", &mut m3);
        encode_bytes(3, b"Komik Shuumatsu no Valkyrie", &mut m3);
        encode_bytes(1, &m3, &mut root);

        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&root).unwrap();
        enc.finish().unwrap()
    }

    #[test]
    fn decodes_gzip_tachibk_and_normalizes_sources() {
        let gz = build_sample_tachibk_gz();
        let parsed = parse_tachibk_bytes(&gz).unwrap();
        assert_eq!(parsed.categories, vec!["Hiatus", "End"]);
        assert_eq!(parsed.entries.len(), 3);
        assert_eq!(parsed.matched_builtin_sources, 3);

        let sh = &parsed.entries[0];
        assert_eq!(sh.detail.manga.source_id, "shinigami");
        assert_eq!(
            sh.detail.manga.manga_id,
            "d67e49b4-1bec-4e55-8e9e-26e2d6cc9f7c"
        );
        assert_eq!(sh.categories, vec!["Hiatus"]);
        assert_eq!(sh.detail.manga.latest_chapter.as_deref(), Some("12"));
        let lr = sh.last_read.as_ref().unwrap();
        assert_eq!(lr.chapter_id, "ch-uuid-12");
        assert_eq!(lr.page_index, 4);

        let vt = &parsed.entries[1];
        assert_eq!(vt.detail.manga.source_id, "voratoon");
        assert_eq!(vt.detail.manga.manga_id, "artefact-hunter");
        assert_eq!(vt.detail.status, MangaStatus::Hiatus);
        assert_eq!(vt.categories, vec!["End"]);

        let bk = &parsed.entries[2];
        assert_eq!(bk.detail.manga.source_id, "bacakomik");
        assert_eq!(bk.detail.manga.manga_id, "/komik/shuumatsu-no-valkyrie/");

        let (k_src, k_mid, k_web) =
            normalize_source_and_id(Some("Kiryuu"), 999, r#"{"id":73968,"slug":"super-system"}"#);
        assert_eq!(k_src, "kiryuu");
        assert_eq!(k_mid, "/manga/super-system/");
        assert_eq!(k_web, "https://v8.kiryuu.to/manga/super-system/");

        let (ki_src, ki_mid, _) =
            normalize_source_and_id(Some("KomikIndo.co"), 888, "/manga/shuumatsu-no-valkyrie/");
        assert_eq!(ki_src, "komikindo");
        assert_eq!(ki_mid, "/komik/shuumatsu-no-valkyrie/");

        let (nh_src, nh_mid, nh_web) =
            normalize_source_and_id(Some("nhentai"), 777, "/g/227910/");
        assert_eq!(nh_src, "nhentai");
        assert_eq!(nh_mid, "227910");
        assert_eq!(nh_web, "https://nhentai.net/g/227910/");
    }
}

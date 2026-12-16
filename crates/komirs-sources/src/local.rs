use anyhow::{Context, Result};
use async_trait::async_trait;
use komirs_core::{
    Chapter, ComicSource, Manga, MangaDetail, MangaPage, MangaStatus, Page, SourceInfo, SourceKind,
};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

pub struct LocalFolderSource {
    pub id: String,
    pub name: String,
    pub root_dir: PathBuf,
    pub enabled: bool,
}

impl LocalFolderSource {
    pub fn new(root_dir: PathBuf) -> Self {
        Self {
            id: "local".to_string(),
            name: "Komik Lokal (.cbz / Folder)".to_string(),
            root_dir,
            enabled: true,
        }
    }

    fn scan_manga_dirs(&self) -> Vec<Manga> {
        let Ok(entries) = std::fs::read_dir(&self.root_dir) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let title = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Komik Lokal")
                .to_string();
            let cover = find_cover_in_dir(&path);
            let id_str = path.to_string_lossy().to_string();
            items.push(Manga {
                source_id: self.id.clone(),
                manga_id: id_str.clone(),
                title,
                cover_url: cover,
                latest_chapter: None,
                web_url: id_str,
            });
        }
        items.sort_by(|a, b| natural_cmp(&a.title, &b.title));
        items
    }
}

#[async_trait]
impl ComicSource for LocalFolderSource {
    fn info(&self) -> SourceInfo {
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            lang: "lokal".to_string(),
            kind: SourceKind::LocalFolder,
            base_url: self.root_dir.to_string_lossy().to_string(),
            api_url: None,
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
        Ok(MangaPage {
            items: self.scan_manga_dirs(),
            has_next: false,
        })
    }

    async fn latest(&self, page: u32) -> Result<MangaPage> {
        self.popular(page).await
    }

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage> {
        if page > 1 {
            return Ok(MangaPage {
                items: Vec::new(),
                has_next: false,
            });
        }
        let q = query.trim().to_lowercase();
        let items = self
            .scan_manga_dirs()
            .into_iter()
            .filter(|m| q.is_empty() || m.title.to_lowercase().contains(&q))
            .collect();
        Ok(MangaPage {
            items,
            has_next: false,
        })
    }

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)> {
        let dir = PathBuf::from(manga_id);
        let title = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Komik Lokal")
            .to_string();

        let mut chapters = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort_by(|a, b| {
                let na = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let nb = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
                natural_cmp(nb, na)
            });

            for (idx, p) in paths.into_iter().enumerate() {
                let is_cbz = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("cbz") || e.eq_ignore_ascii_case("zip"))
                    .unwrap_or(false);
                if p.is_dir() || is_cbz {
                    let cname = p
                        .file_stem()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Chapter")
                        .to_string();
                    let cid = p.to_string_lossy().to_string();
                    chapters.push(Chapter {
                        source_id: self.id.clone(),
                        manga_id: manga_id.to_string(),
                        chapter_id: cid.clone(),
                        number: (idx + 1) as f32,
                        name: cname,
                        published_at: None,
                        web_url: cid,
                    });
                }
            }
        }

        let detail = MangaDetail {
            manga: Manga {
                source_id: self.id.clone(),
                manga_id: manga_id.to_string(),
                title,
                cover_url: find_cover_in_dir(&dir),
                latest_chapter: chapters.first().map(|c| c.name.clone()),
                web_url: manga_id.to_string(),
            },
            author: None,
            artist: None,
            status: MangaStatus::Unknown,
            description: Some(format!("Folder lokal: {}", dir.display())),
            genres: vec!["Lokal".to_string()],
            rating: None,
        };

        Ok((detail, chapters))
    }

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>> {
        let path = PathBuf::from(chapter_id);
        if path.is_dir() {
            let mut imgs = Vec::new();
            for entry in std::fs::read_dir(&path)
                .with_context(|| format!("gagal membaca folder chapter {}", path.display()))?
                .flatten()
            {
                let p = entry.path();
                if p.is_file() && is_image_path(&p) {
                    imgs.push(p);
                }
            }
            imgs.sort_by(|a, b| {
                let na = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let nb = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
                natural_cmp(na, nb)
            });

            return Ok(imgs
                .into_iter()
                .enumerate()
                .map(|(idx, p)| Page {
                    index: idx,
                    image_url: format!("localfile://{}", p.to_string_lossy()),
                    referer: None,
                    dims: None,
                })
                .collect());
        }

        // Handle .cbz / .zip archive.
        let file = File::open(&path)
            .with_context(|| format!("gagal membuka arsip {}", path.display()))?;
        let archive = ZipArchive::new(file)?;
        let mut names = Vec::new();
        for i in 0..archive.len() {
            if let Ok(entry) = archive.name_for_index(i).ok_or(()) {
                if is_image_name(entry) {
                    names.push(entry.to_string());
                }
            }
        }
        names.sort_by(|a, b| natural_cmp(a, b));

        Ok(names
            .into_iter()
            .enumerate()
            .map(|(idx, name)| Page {
                index: idx,
                image_url: format!("localzip://{}#{}", path.to_string_lossy(), name),
                referer: None,
                dims: None,
            })
            .collect())
    }

    async fn read_local_image(&self, image_url: &str) -> Result<Option<Vec<u8>>> {
        if let Some(rest) = image_url.strip_prefix("localfile://") {
            let bytes = std::fs::read(rest)
                .with_context(|| format!("gagal membaca file gambar lokal {rest}"))?;
            return Ok(Some(bytes));
        }
        if let Some(rest) = image_url.strip_prefix("localzip://") {
            let (zip_path, entry_name) = rest
                .split_once('#')
                .context("format URI localzip tidak valid")?;
            let file = File::open(zip_path)?;
            let mut archive = ZipArchive::new(file)?;
            let mut entry = archive.by_name(entry_name)?;
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            return Ok(Some(buf));
        }
        Ok(None)
    }
}

fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(is_image_ext)
        .unwrap_or(false)
}

fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(is_image_ext)
        .unwrap_or(false)
}

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp"
    )
}

fn find_cover_in_dir(dir: &Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && is_image_path(&p) {
            return Some(format!("localfile://{}", p.to_string_lossy()));
        }
    }
    None
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = 0u64;
                while let Some(&d) = ia.peek() {
                    if d.is_ascii_digit() {
                        na = na.saturating_mul(10).saturating_add(d as u64 - '0' as u64);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = 0u64;
                while let Some(&d) = ib.peek() {
                    if d.is_ascii_digit() {
                        nb = nb.saturating_mul(10).saturating_add(d as u64 - '0' as u64);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let ord = na.cmp(&nb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(&ca), Some(&cb)) => {
                let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
                ia.next();
                ib.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn reads_cbz_archive_pages_in_natural_order() {
        let tmp = std::env::temp_dir().join(format!("komirs_cbz_test_{}", std::process::id()));
        let manga_dir = tmp.join("Komik Uji");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&manga_dir).unwrap();

        let cbz_path = manga_dir.join("Chapter 1.cbz");
        {
            let f = File::create(&cbz_path).unwrap();
            let mut zip = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("10.jpg", opts).unwrap();
            zip.write_all(b"page10").unwrap();
            zip.start_file("2.jpg", opts).unwrap();
            zip.write_all(b"page2").unwrap();
            zip.finish().unwrap();
        }

        let src = LocalFolderSource::new(tmp.clone());
        let list = src.popular(1).await.unwrap();
        assert_eq!(list.items.len(), 1);
        let (_, chapters) = src.detail_and_chapters(&list.items[0].manga_id).await.unwrap();
        assert_eq!(chapters.len(), 1);
        let pages = src.pages(&chapters[0].chapter_id).await.unwrap();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].image_url.ends_with("#2.jpg"));
        assert!(pages[1].image_url.ends_with("#10.jpg"));

        let data = src.read_local_image(&pages[0].image_url).await.unwrap().unwrap();
        assert_eq!(data, b"page2");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

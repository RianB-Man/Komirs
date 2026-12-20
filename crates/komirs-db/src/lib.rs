pub mod tachibk;
pub use tachibk::TachibkImportReport;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use komirs_core::{
    Chapter, Manga, MangaDetail, MangaStatus, ReadingMode, SourceOverride,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub manga: Manga,
    pub author: Option<String>,
    pub artist: Option<String>,
    pub status: MangaStatus,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub categories: Vec<String>,
    pub last_chapter_id: Option<String>,
    pub last_chapter_name: Option<String>,
    pub last_page_index: usize,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub source_id: String,
    pub manga_id: String,
    pub manga_title: String,
    pub cover_url: Option<String>,
    pub chapter_id: String,
    pub chapter_name: String,
    pub page_index: usize,
    pub read_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub dark_mode: bool,
    pub reading_mode: ReadingMode,
    pub ram_tile_budget_mb: usize,
    pub local_comics_dir: String,
    #[serde(default)]
    pub incognito_mode: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dark_mode: false,
            reading_mode: ReadingMode::VerticalWebtoon,
            ram_tile_budget_mb: 36,
            local_comics_dir: String::new(),
            incognito_mode: false,
        }
    }
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("gagal membuat direktori database {}", parent.display()))?;
        }
        let conn = Connection::open(path)
            .with_context(|| format!("gagal membuka SQLite di {}", path.display()))?;
        Self::init_conn(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(conn)
    }

    fn init_conn(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS library (
                source_id TEXT NOT NULL,
                manga_id TEXT NOT NULL,
                title TEXT NOT NULL,
                cover_url TEXT,
                latest_chapter TEXT,
                web_url TEXT NOT NULL,
                author TEXT,
                artist TEXT,
                status TEXT NOT NULL DEFAULT 'Unknown',
                description TEXT,
                genres_json TEXT NOT NULL DEFAULT '[]',
                categories_json TEXT NOT NULL DEFAULT '[]',
                added_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (source_id, manga_id)
            );

            CREATE TABLE IF NOT EXISTS chapters_cache (
                source_id TEXT NOT NULL,
                manga_id TEXT NOT NULL,
                chapter_id TEXT NOT NULL,
                number REAL NOT NULL,
                name TEXT NOT NULL,
                published_at TEXT,
                web_url TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                PRIMARY KEY (source_id, manga_id, chapter_id)
            );

            CREATE TABLE IF NOT EXISTS reading_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL,
                manga_id TEXT NOT NULL,
                manga_title TEXT NOT NULL,
                cover_url TEXT,
                chapter_id TEXT NOT NULL,
                chapter_name TEXT NOT NULL,
                page_index INTEGER NOT NULL DEFAULT 0,
                read_at TEXT NOT NULL,
                UNIQUE (source_id, manga_id, chapter_id)
            );

            CREATE TABLE IF NOT EXISTS source_overrides (
                source_id TEXT PRIMARY KEY,
                base_url TEXT NOT NULL,
                api_url TEXT,
                cookie TEXT NOT NULL DEFAULT '',
                user_agent TEXT NOT NULL DEFAULT '',
                enabled INTEGER NOT NULL DEFAULT 1
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;

        // Migrate existing databases created before categories_json existed.
        let has_categories_col = {
            let mut stmt = conn.prepare("PRAGMA table_info(library)")?;
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            let mut found = false;
            for col in cols {
                if col? == "categories_json" {
                    found = true;
                    break;
                }
            }
            found
        };
        if !has_categories_col {
            conn.execute(
                "ALTER TABLE library ADD COLUMN categories_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn is_in_library(&self, source_id: &str, manga_id: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM library WHERE source_id = ?1 AND manga_id = ?2",
                params![source_id, manga_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn upsert_library(&self, detail: &MangaDetail) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let genres_json = serde_json::to_string(&detail.genres)?;
        let status_str = status_to_str(detail.status);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "
            INSERT INTO library (
                source_id, manga_id, title, cover_url, latest_chapter, web_url,
                author, artist, status, description, genres_json, added_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)
            ON CONFLICT(source_id, manga_id) DO UPDATE SET
                title = excluded.title,
                cover_url = COALESCE(excluded.cover_url, library.cover_url),
                latest_chapter = COALESCE(excluded.latest_chapter, library.latest_chapter),
                web_url = excluded.web_url,
                author = COALESCE(excluded.author, library.author),
                artist = COALESCE(excluded.artist, library.artist),
                status = excluded.status,
                description = COALESCE(excluded.description, library.description),
                genres_json = excluded.genres_json,
                updated_at = excluded.updated_at
            ",
            params![
                detail.manga.source_id,
                detail.manga.manga_id,
                detail.manga.title,
                detail.manga.cover_url,
                detail.manga.latest_chapter,
                detail.manga.web_url,
                detail.author,
                detail.artist,
                status_str,
                detail.description,
                genres_json,
                now
            ],
        )?;
        Ok(())
    }

    pub fn remove_from_library(&self, source_id: &str, manga_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM library WHERE source_id = ?1 AND manga_id = ?2",
            params![source_id, manga_id],
        )?;
        Ok(())
    }

    pub fn list_library(&self) -> Result<Vec<LibraryEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "
            SELECT
                l.source_id, l.manga_id, l.title, l.cover_url, l.latest_chapter, l.web_url,
                l.author, l.artist, l.status, l.description, l.genres_json, l.categories_json,
                l.updated_at, h.chapter_id, h.chapter_name, COALESCE(h.page_index, 0)
            FROM library l
            LEFT JOIN (
                SELECT h1.source_id, h1.manga_id, h1.chapter_id, h1.chapter_name, h1.page_index
                FROM reading_history h1
                WHERE h1.id = (
                    SELECT h2.id FROM reading_history h2
                    WHERE h2.source_id = h1.source_id AND h2.manga_id = h1.manga_id
                    ORDER BY h2.read_at DESC, h2.id DESC
                    LIMIT 1
                )
            ) h ON h.source_id = l.source_id AND h.manga_id = l.manga_id
            ORDER BY COALESCE(h.chapter_id, '') != '' DESC, l.updated_at DESC
            ",
        )?;

        let rows = stmt.query_map([], |row| {
            let genres_raw: String = row.get(10)?;
            let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
            let cats_raw: String = row.get(11)?;
            let categories: Vec<String> = serde_json::from_str(&cats_raw).unwrap_or_default();
            let status_raw: String = row.get(8)?;
            let page_idx: i64 = row.get(15)?;
            Ok(LibraryEntry {
                manga: Manga {
                    source_id: row.get(0)?,
                    manga_id: row.get(1)?,
                    title: row.get(2)?,
                    cover_url: row.get(3)?,
                    latest_chapter: row.get(4)?,
                    web_url: row.get(5)?,
                },
                author: row.get(6)?,
                artist: row.get(7)?,
                status: str_to_status(&status_raw),
                description: row.get(9)?,
                genres,
                categories,
                updated_at: row.get(12)?,
                last_chapter_id: row.get(13)?,
                last_chapter_name: row.get(14)?,
                last_page_index: page_idx.max(0) as usize,
            })
        })?;

        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn cache_chapters(&self, source_id: &str, manga_id: &str, chapters: &[Chapter]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM chapters_cache WHERE source_id = ?1 AND manga_id = ?2",
            params![source_id, manga_id],
        )?;
        {
            let mut stmt = tx.prepare(
                "
                INSERT INTO chapters_cache (
                    source_id, manga_id, chapter_id, number, name, published_at, web_url, sort_order
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ",
            )?;
            for (idx, ch) in chapters.iter().enumerate() {
                stmt.execute(params![
                    source_id,
                    manga_id,
                    ch.chapter_id,
                    ch.number as f64,
                    ch.name,
                    ch.published_at,
                    ch.web_url,
                    idx as i64
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_cached_chapters(&self, source_id: &str, manga_id: &str) -> Result<Vec<Chapter>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "
            SELECT source_id, manga_id, chapter_id, number, name, published_at, web_url
            FROM chapters_cache
            WHERE source_id = ?1 AND manga_id = ?2
            ORDER BY sort_order ASC
            ",
        )?;
        let rows = stmt.query_map(params![source_id, manga_id], |row| {
            let num: f64 = row.get(3)?;
            Ok(Chapter {
                source_id: row.get(0)?,
                manga_id: row.get(1)?,
                chapter_id: row.get(2)?,
                number: num as f32,
                name: row.get(4)?,
                published_at: row.get(5)?,
                web_url: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn record_history(
        &self,
        manga: &Manga,
        chapter: &Chapter,
        page_index: usize,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "
            INSERT INTO reading_history (
                source_id, manga_id, manga_title, cover_url, chapter_id, chapter_name, page_index, read_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(source_id, manga_id, chapter_id) DO UPDATE SET
                manga_title = excluded.manga_title,
                cover_url = COALESCE(excluded.cover_url, reading_history.cover_url),
                chapter_name = excluded.chapter_name,
                page_index = excluded.page_index,
                read_at = excluded.read_at
            ",
            params![
                manga.source_id,
                manga.manga_id,
                manga.title,
                manga.cover_url,
                chapter.chapter_id,
                chapter.name,
                page_index as i64,
                now
            ],
        )?;
        Ok(())
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "
            SELECT id, source_id, manga_id, manga_title, cover_url, chapter_id, chapter_name, page_index, read_at
            FROM reading_history
            ORDER BY read_at DESC, id DESC
            LIMIT ?1
            ",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let page_idx: i64 = row.get(7)?;
            Ok(HistoryEntry {
                id: row.get(0)?,
                source_id: row.get(1)?,
                manga_id: row.get(2)?,
                manga_title: row.get(3)?,
                cover_url: row.get(4)?,
                chapter_id: row.get(5)?,
                chapter_name: row.get(6)?,
                page_index: page_idx.max(0) as usize,
                read_at: row.get(8)?,
            })
        })?;
        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn last_read_chapter(&self, source_id: &str, manga_id: &str) -> Result<Option<(String, usize)>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "
                SELECT chapter_id, page_index
                FROM reading_history
                WHERE source_id = ?1 AND manga_id = ?2
                ORDER BY read_at DESC, id DESC
                LIMIT 1
                ",
                params![source_id, manga_id],
                |r| {
                    let page_idx: i64 = r.get(1)?;
                    Ok((r.get::<_, String>(0)?, page_idx.max(0) as usize))
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM reading_history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM reading_history", [])?;
        Ok(())
    }

    pub fn save_source_override(&self, ov: &SourceOverride) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "
            INSERT INTO source_overrides (source_id, base_url, api_url, cookie, user_agent, enabled)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(source_id) DO UPDATE SET
                base_url = excluded.base_url,
                api_url = excluded.api_url,
                cookie = excluded.cookie,
                user_agent = excluded.user_agent,
                enabled = excluded.enabled
            ",
            params![
                ov.source_id,
                ov.base_url,
                ov.api_url,
                ov.cookie,
                ov.user_agent,
                if ov.enabled { 1 } else { 0 }
            ],
        )?;
        Ok(())
    }

    pub fn list_source_overrides(&self) -> Result<Vec<SourceOverride>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT source_id, base_url, api_url, cookie, user_agent, enabled FROM source_overrides",
        )?;
        let rows = stmt.query_map([], |row| {
            let enabled: i64 = row.get(5)?;
            Ok(SourceOverride {
                source_id: row.get(0)?,
                base_url: row.get(1)?,
                api_url: row.get(2)?,
                cookie: row.get(3)?,
                user_agent: row.get(4)?,
                enabled: enabled != 0,
            })
        })?;
        let mut list = Vec::new();
        for item in rows {
            list.push(item?);
        }
        Ok(list)
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key, value FROM app_settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut raw_pairs = Vec::new();
        for row in rows {
            raw_pairs.push(row?);
        }
        let has_novaglass_profile = raw_pairs
            .iter()
            .any(|(k, v)| k == "theme_profile" && v == "novaglass");
        for (k, v) in raw_pairs {
            match k.as_str() {
                "dark_mode" if has_novaglass_profile => settings.dark_mode = v == "true",
                "reading_mode" => settings.reading_mode = ReadingMode::from_str(&v),
                "ram_tile_budget_mb" => {
                    if let Ok(mb) = v.parse::<usize>() {
                        settings.ram_tile_budget_mb = mb.clamp(16, 128);
                    }
                }
                "local_comics_dir" => settings.local_comics_dir = v,
                "incognito_mode" => settings.incognito_mode = v == "true",
                _ => {}
            }
        }
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let pairs = [
            ("dark_mode", if settings.dark_mode { "true" } else { "false" }.to_string()),
            ("theme_profile", "novaglass".to_string()),
            ("reading_mode", settings.reading_mode.as_str().to_string()),
            ("ram_tile_budget_mb", settings.ram_tile_budget_mb.clamp(16, 128).to_string()),
            ("local_comics_dir", settings.local_comics_dir.clone()),
            ("incognito_mode", if settings.incognito_mode { "true" } else { "false" }.to_string()),
        ];
        for (k, v) in pairs {
            tx.execute(
                "INSERT INTO app_settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn import_tachibk_file(&self, path: &Path) -> Result<TachibkImportReport> {
        let raw_bytes = std::fs::read(path)
            .with_context(|| format!("gagal membaca file backup {}", path.display()))?;
        let parsed = tachibk::parse_tachibk_bytes(&raw_bytes)?;
        drop(raw_bytes);
        self.apply_parsed_tachibk(parsed)
    }

    pub fn import_tachibk_bytes(&self, bytes: &[u8]) -> Result<TachibkImportReport> {
        let parsed = tachibk::parse_tachibk_bytes(bytes)?;
        self.apply_parsed_tachibk(parsed)
    }

    fn apply_parsed_tachibk(&self, parsed: tachibk::ParsedTachibk) -> Result<TachibkImportReport> {
        let now = Utc::now().to_rfc3339();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let mut manga_imported = 0usize;
        let mut history_imported = 0usize;

        {
            let mut lib_stmt = tx.prepare(
                "
                INSERT INTO library (
                    source_id, manga_id, title, cover_url, latest_chapter, web_url,
                    author, artist, status, description, genres_json, categories_json,
                    added_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
                ON CONFLICT(source_id, manga_id) DO UPDATE SET
                    title = excluded.title,
                    cover_url = COALESCE(excluded.cover_url, library.cover_url),
                    latest_chapter = COALESCE(excluded.latest_chapter, library.latest_chapter),
                    web_url = excluded.web_url,
                    author = COALESCE(excluded.author, library.author),
                    artist = COALESCE(excluded.artist, library.artist),
                    status = excluded.status,
                    description = COALESCE(excluded.description, library.description),
                    genres_json = excluded.genres_json,
                    categories_json = CASE
                        WHEN excluded.categories_json != '[]' THEN excluded.categories_json
                        ELSE library.categories_json
                    END,
                    updated_at = excluded.updated_at
                ",
            )?;

            let mut hist_stmt = tx.prepare(
                "
                INSERT INTO reading_history (
                    source_id, manga_id, manga_title, cover_url, chapter_id, chapter_name, page_index, read_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(source_id, manga_id, chapter_id) DO UPDATE SET
                    manga_title = excluded.manga_title,
                    cover_url = COALESCE(excluded.cover_url, reading_history.cover_url),
                    chapter_name = excluded.chapter_name,
                    page_index = excluded.page_index,
                    read_at = CASE
                        WHEN excluded.read_at > reading_history.read_at THEN excluded.read_at
                        ELSE reading_history.read_at
                    END
                ",
            )?;

            for entry in &parsed.entries {
                if entry.in_library {
                    let genres_json = serde_json::to_string(&entry.detail.genres)?;
                    let cats_json = serde_json::to_string(&entry.categories)?;
                    let status_str = status_to_str(entry.detail.status);
                    lib_stmt.execute(params![
                        entry.detail.manga.source_id,
                        entry.detail.manga.manga_id,
                        entry.detail.manga.title,
                        entry.detail.manga.cover_url,
                        entry.detail.manga.latest_chapter,
                        entry.detail.manga.web_url,
                        entry.author_or_none(),
                        entry.detail.artist,
                        status_str,
                        entry.detail.description,
                        genres_json,
                        cats_json,
                        now,
                    ])?;
                    manga_imported += 1;
                }

                if let Some(lr) = &entry.last_read {
                    let read_at = if lr.last_read_ms > 0 {
                        DateTime::<Utc>::from_timestamp_millis(lr.last_read_ms)
                            .map(|dt| dt.to_rfc3339())
                            .unwrap_or_else(|| now.clone())
                    } else {
                        now.clone()
                    };
                    hist_stmt.execute(params![
                        entry.detail.manga.source_id,
                        entry.detail.manga.manga_id,
                        entry.detail.manga.title,
                        entry.detail.manga.cover_url,
                        lr.chapter_id,
                        lr.chapter_name,
                        lr.page_index as i64,
                        read_at,
                    ])?;
                    history_imported += 1;
                }
            }
        }

        tx.commit()?;
        Ok(TachibkImportReport {
            manga_imported,
            categories_found: parsed.categories,
            history_imported,
            matched_builtin_sources: parsed.matched_builtin_sources,
            total_sources: parsed.total_sources,
        })
    }
}

trait ImportedAuthorExt {
    fn author_or_none(&self) -> Option<&str>;
}

impl ImportedAuthorExt for tachibk::ImportedManga {
    fn author_or_none(&self) -> Option<&str> {
        self.detail.author.as_deref()
    }
}

fn status_to_str(status: MangaStatus) -> &'static str {
    match status {
        MangaStatus::Unknown => "Unknown",
        MangaStatus::Ongoing => "Ongoing",
        MangaStatus::Completed => "Completed",
        MangaStatus::Hiatus => "Hiatus",
        MangaStatus::Cancelled => "Cancelled",
    }
}

fn str_to_status(value: &str) -> MangaStatus {
    match value {
        "Ongoing" => MangaStatus::Ongoing,
        "Completed" => MangaStatus::Completed,
        "Hiatus" => MangaStatus::Hiatus,
        "Cancelled" => MangaStatus::Cancelled,
        _ => MangaStatus::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_history_and_settings_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let manga = Manga {
            source_id: "shinigami".into(),
            manga_id: "m-1".into(),
            title: "Demonic Emperor".into(),
            cover_url: Some("https://example.com/c.jpg".into()),
            latest_chapter: Some("947".into()),
            web_url: "https://app.shinigami.asia/series/m-1".into(),
        };
        let detail = MangaDetail {
            manga: manga.clone(),
            author: Some("Wuer".into()),
            artist: None,
            status: MangaStatus::Ongoing,
            description: Some("Deskripsi uji".into()),
            genres: vec!["Action".into(), "Fantasy".into()],
            rating: Some(8.6),
        };

        assert!(!db.is_in_library("shinigami", "m-1").unwrap());
        db.upsert_library(&detail).unwrap();
        assert!(db.is_in_library("shinigami", "m-1").unwrap());

        let chapter = Chapter {
            source_id: "shinigami".into(),
            manga_id: "m-1".into(),
            chapter_id: "ch-1".into(),
            number: 1.0,
            name: "Chapter 1".into(),
            published_at: None,
            web_url: "https://app.shinigami.asia/chapter/ch-1".into(),
        };
        db.cache_chapters("shinigami", "m-1", &[chapter.clone()]).unwrap();
        let cached = db.get_cached_chapters("shinigami", "m-1").unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].name, "Chapter 1");

        db.record_history(&manga, &chapter, 3).unwrap();
        let lib = db.list_library().unwrap();
        assert_eq!(lib.len(), 1);
        assert_eq!(lib[0].last_chapter_id.as_deref(), Some("ch-1"));
        assert_eq!(lib[0].last_page_index, 3);

        assert!(!AppSettings::default().dark_mode);
        assert!(!AppSettings::default().incognito_mode);
        let settings = AppSettings {
            dark_mode: false,
            reading_mode: ReadingMode::SinglePage,
            ram_tile_budget_mb: 64,
            local_comics_dir: "C:\\Comics".into(),
            incognito_mode: true,
        };
        db.save_settings(&settings).unwrap();
        let loaded = db.load_settings().unwrap();
        assert!(!loaded.dark_mode);
        assert!(loaded.incognito_mode);
        assert_eq!(loaded.reading_mode, ReadingMode::SinglePage);
        assert_eq!(loaded.ram_tile_budget_mb, 64);
        assert_eq!(loaded.local_comics_dir, "C:\\Comics");

        let dark_settings = AppSettings {
            dark_mode: true,
            incognito_mode: false,
            ..loaded
        };
        db.save_settings(&dark_settings).unwrap();
        let reloaded = db.load_settings().unwrap();
        assert!(reloaded.dark_mode);
        assert!(!reloaded.incognito_mode);

        let chapter2 = Chapter {
            source_id: "shinigami".into(),
            manga_id: "m-1".into(),
            chapter_id: "ch-2".into(),
            number: 2.0,
            name: "Chapter 2".into(),
            published_at: None,
            web_url: "https://app.shinigami.asia/chapter/ch-2".into(),
        };
        db.record_history(&manga, &chapter2, 1).unwrap();
        let hist = db.list_history(10).unwrap();
        assert_eq!(hist.len(), 2);
        db.delete_history_entry(hist[0].id).unwrap();
        let hist_after = db.list_history(10).unwrap();
        assert_eq!(hist_after.len(), 1);
        assert_eq!(hist_after[0].chapter_id, "ch-1");
        db.clear_history().unwrap();
        assert!(db.list_history(10).unwrap().is_empty());
    }

    #[test]
    fn imports_tachibk_into_library_and_history() {
        let db = Database::open_in_memory().unwrap();
        let gz = tachibk::tests::build_sample_tachibk_gz();
        let report = db.import_tachibk_bytes(&gz).unwrap();
        assert_eq!(report.manga_imported, 3);
        assert_eq!(report.history_imported, 1);
        assert_eq!(report.matched_builtin_sources, 3);
        assert_eq!(report.categories_found, vec!["Hiatus", "End"]);

        let lib = db.list_library().unwrap();
        assert_eq!(lib.len(), 3);
        let sh = lib.iter().find(|e| e.manga.source_id == "shinigami").unwrap();
        assert_eq!(sh.categories, vec!["Hiatus"]);
        assert_eq!(sh.last_chapter_id.as_deref(), Some("ch-uuid-12"));
        assert_eq!(sh.last_page_index, 4);
    }
}

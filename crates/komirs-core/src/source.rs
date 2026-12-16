use crate::model::{Chapter, MangaDetail, MangaPage, Page, SourceInfo};
use anyhow::Result;
use async_trait::async_trait;

#[async_trait]
pub trait ComicSource: Send + Sync {
    fn info(&self) -> SourceInfo;

    async fn popular(&self, page: u32) -> Result<MangaPage>;

    async fn latest(&self, page: u32) -> Result<MangaPage>;

    async fn search(&self, query: &str, page: u32) -> Result<MangaPage>;

    async fn detail_and_chapters(&self, manga_id: &str) -> Result<(MangaDetail, Vec<Chapter>)>;

    async fn pages(&self, chapter_id: &str) -> Result<Vec<Page>>;

    /// Reads an image directly (used by local .cbz / folder sources; HTTP sources return None).
    async fn read_local_image(&self, _image_url: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

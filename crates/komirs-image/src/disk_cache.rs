use crate::tile_engine::PageTileManifest;
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct DiskImageCache {
    root: PathBuf,
}

impl DiskImageCache {
    pub fn new(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("gagal membuat folder disk cache {}", root.display()))?;
        Ok(Self { root })
    }

    pub fn url_hash(&self, url: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(url.as_bytes());
        let hash = hex::encode(hasher.finalize());
        hash[..32].to_string()
    }

    pub fn key_path(&self, url: &str) -> PathBuf {
        self.root.join(format!("{}.bin", self.url_hash(url)))
    }

    pub fn tile_manifest_path(&self, url: &str) -> PathBuf {
        self.root.join(format!("{}_v2_manifest.json", self.url_hash(url)))
    }

    pub fn tile_image_path(&self, url: &str, tile_index: usize) -> PathBuf {
        self.root
            .join(format!("{}_v2_t{}.png", self.url_hash(url), tile_index))
    }

    pub fn read(&self, url: &str) -> Option<Vec<u8>> {
        std::fs::read(self.key_path(url)).ok()
    }

    pub fn write(&self, url: &str, bytes: &[u8]) -> Result<()> {
        self.atomic_write(&self.key_path(url), bytes)
    }

    pub fn read_tile_manifest(&self, url: &str) -> Option<PageTileManifest> {
        let raw = std::fs::read(self.tile_manifest_path(url)).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    pub fn write_tile_manifest(&self, url: &str, manifest: &PageTileManifest) -> Result<()> {
        let raw = serde_json::to_vec(manifest)?;
        self.atomic_write(&self.tile_manifest_path(url), &raw)
    }

    pub fn read_tile_bytes(&self, url: &str, tile_index: usize) -> Option<Vec<u8>> {
        std::fs::read(self.tile_image_path(url, tile_index)).ok()
    }

    pub fn write_tile_bytes(&self, url: &str, tile_index: usize, bytes: &[u8]) -> Result<()> {
        self.atomic_write(&self.tile_image_path(url, tile_index), bytes)
    }

    fn atomic_write(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let tmp_name = format!(
            "{}.{}.tmp",
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cache"),
            std::process::id()
        );
        let tmp_path = self.root.join(tmp_name);
        std::fs::write(&tmp_path, bytes)?;
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn stats(&self) -> (usize, u64) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return (0, 0);
        };
        let mut count = 0usize;
        let mut total = 0u64;
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    count += 1;
                    total += meta.len();
                }
            }
        }
        (count, total)
    }

    pub fn clear(&self) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_cache_write_read_and_clear() {
        let dir = std::env::temp_dir().join(format!("komirs_disk_cache_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = DiskImageCache::new(dir.clone()).unwrap();
        cache.write("https://example.com/a.jpg", b"abc123").unwrap();
        assert_eq!(
            cache.read("https://example.com/a.jpg").as_deref(),
            Some(b"abc123".as_slice())
        );
        let (count, bytes) = cache.stats();
        assert_eq!(count, 1);
        assert_eq!(bytes, 6);
        cache.clear().unwrap();
        assert_eq!(cache.stats(), (0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

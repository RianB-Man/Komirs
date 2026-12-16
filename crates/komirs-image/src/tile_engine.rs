use crate::disk_cache::DiskImageCache;
use anyhow::{Context, Result};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::FilterType;
use image::{ExtendedColorType, GenericImageView, ImageEncoder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::Hash;

pub const TILE_HEIGHT: u32 = 1024;
pub const MAX_DECODE_WIDTH: u32 = 1600;
pub const COVER_MAX_WIDTH: u32 = 240;

#[derive(Debug, Clone)]
pub struct DecodedTile {
    pub tile_index: usize,
    pub total_tiles: usize,
    pub width: u32,
    pub height: u32,
    pub total_width: u32,
    pub total_height: u32,
    pub rgba: Vec<u8>,
}

impl DecodedTile {
    pub fn byte_size(&self) -> usize {
        self.rgba.len()
    }
}

#[derive(Debug, Clone)]
pub struct RgbTile {
    pub tile_index: usize,
    pub total_tiles: usize,
    pub width: u32,
    pub height: u32,
    pub total_width: u32,
    pub total_height: u32,
    pub rgb: Vec<u8>,
}

impl RgbTile {
    pub fn byte_size(&self) -> usize {
        self.rgb.len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageTileManifest {
    pub total_width: u32,
    pub total_height: u32,
    pub tile_heights: Vec<u32>,
    #[serde(default)]
    pub passthrough: bool,
}

/// Decodes raw image once. If short (`<= TILE_HEIGHT`) and within `max_width`, keeps original
/// bytes with zero re-encoding (`passthrough: true`). Otherwise downscales with `Lanczos3` only
/// if wider than `max_width` and slices into lossless PNG tiles on disk.
pub fn prepare_page_tiles(
    cache: &DiskImageCache,
    url: &str,
    raw_bytes: &[u8],
    max_width: u32,
) -> Result<PageTileManifest> {
    if let Some(existing) = cache.read_tile_manifest(url) {
        if !existing.tile_heights.is_empty()
            && ((existing.passthrough && cache.key_path(url).exists())
                || cache.tile_image_path(url, 0).exists())
        {
            return Ok(existing);
        }
    }

    let mut img = image::load_from_memory(raw_bytes).context("gagal mendekode gambar")?;
    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        anyhow::bail!("dimensi gambar kosong");
    }

    if orig_h <= TILE_HEIGHT && (max_width == 0 || orig_w <= max_width) {
        drop(img);
        if !cache.key_path(url).exists() {
            cache.write(url, raw_bytes)?;
        }
        let manifest = PageTileManifest {
            total_width: orig_w,
            total_height: orig_h,
            tile_heights: vec![orig_h],
            passthrough: true,
        };
        cache.write_tile_manifest(url, &manifest)?;
        return Ok(manifest);
    }

    if orig_w > max_width && max_width > 0 {
        let new_h = ((orig_h as f64) * (max_width as f64 / orig_w as f64))
            .round()
            .max(1.0) as u32;
        img = img.resize_exact(max_width, new_h, FilterType::Lanczos3);
    }

    let rgb_img = img.to_rgb8();
    drop(img);

    let total_w = rgb_img.width();
    let total_h = rgb_img.height();
    let raw = rgb_img.into_raw();

    let stride = (total_w as usize) * 3;
    let total_tiles = ((total_h + TILE_HEIGHT - 1) / TILE_HEIGHT).max(1) as usize;
    let mut tile_heights = Vec::with_capacity(total_tiles);

    for idx in 0..total_tiles {
        let y_start = (idx as u32) * TILE_HEIGHT;
        let tile_h = (total_h - y_start).min(TILE_HEIGHT);
        let byte_start = (y_start as usize) * stride;
        let byte_end = byte_start + (tile_h as usize) * stride;
        let slice = &raw[byte_start..byte_end];

        let mut png_buf = Vec::new();
        let encoder = PngEncoder::new_with_quality(
            &mut png_buf,
            CompressionType::Fast,
            PngFilterType::Sub,
        );
        encoder.write_image(slice, total_w, tile_h, ExtendedColorType::Rgb8)?;
        cache.write_tile_bytes(url, idx, &png_buf)?;
        tile_heights.push(tile_h);
    }

    drop(raw);

    let manifest = PageTileManifest {
        total_width: total_w,
        total_height: total_h,
        tile_heights,
        passthrough: false,
    };
    cache.write_tile_manifest(url, &manifest)?;
    Ok(manifest)
}

/// Loads ONLY one specific tile from disk into RGB8 memory (lossless passthrough or PNG tile).
pub fn load_single_tile(
    cache: &DiskImageCache,
    url: &str,
    manifest: &PageTileManifest,
    tile_index: usize,
) -> Result<RgbTile> {
    let bytes = if manifest.passthrough && tile_index == 0 {
        cache
            .read(url)
            .context("file gambar asli tidak ditemukan di cache disk")?
    } else {
        cache
            .read_tile_bytes(url, tile_index)
            .with_context(|| format!("tile {tile_index} tidak ditemukan di cache disk"))?
    };

    let img = image::load_from_memory(&bytes).context("gagal mendekode tile gambar")?;
    let rgb_img = img.to_rgb8();
    drop(img);

    let w = rgb_img.width();
    let h = rgb_img.height();
    Ok(RgbTile {
        tile_index,
        total_tiles: manifest.tile_heights.len(),
        width: w,
        height: h,
        total_width: manifest.total_width,
        total_height: manifest.total_height,
        rgb: rgb_img.into_raw(),
    })
}

/// Decodes a cover thumbnail downscaled to `max_width` in compact RGB8 (3 bytes/px).
pub fn decode_thumbnail_rgb(bytes: &[u8], max_width: u32) -> Result<RgbTile> {
    let mut img = image::load_from_memory(bytes).context("gagal mendekode thumbnail")?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        anyhow::bail!("dimensi thumbnail kosong");
    }
    if w > max_width && max_width > 0 {
        let new_h = ((h as f64) * (max_width as f64 / w as f64))
            .round()
            .max(1.0) as u32;
        img = img.resize_exact(max_width, new_h, FilterType::CatmullRom);
    }
    let rgb_img = img.to_rgb8();
    drop(img);
    let tw = rgb_img.width();
    let th = rgb_img.height();
    Ok(RgbTile {
        tile_index: 0,
        total_tiles: 1,
        width: tw,
        height: th,
        total_width: tw,
        total_height: th,
        rgb: rgb_img.into_raw(),
    })
}

/// Decodes an image from compressed bytes, downscales if wider than `max_width`,
/// and slices tall vertical comic strips into `TILE_HEIGHT`-tall RGBA8 tiles.
pub fn decode_and_slice_tiles(bytes: &[u8], max_width: u32) -> Result<Vec<DecodedTile>> {
    let mut img = image::load_from_memory(bytes).context("gagal mendekode gambar")?;
    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        anyhow::bail!("dimensi gambar kosong");
    }

    if orig_w > max_width && max_width > 0 {
        let new_h = ((orig_h as f64) * (max_width as f64 / orig_w as f64))
            .round()
            .max(1.0) as u32;
        img = img.resize_exact(max_width, new_h, FilterType::Lanczos3);
    }

    let rgba_img = img.to_rgba8();
    drop(img);

    let total_w = rgba_img.width();
    let total_h = rgba_img.height();
    let raw = rgba_img.into_raw();

    let stride = (total_w as usize) * 4;
    let total_tiles = ((total_h + TILE_HEIGHT - 1) / TILE_HEIGHT).max(1) as usize;
    let mut tiles = Vec::with_capacity(total_tiles);

    for idx in 0..total_tiles {
        let y_start = (idx as u32) * TILE_HEIGHT;
        let tile_h = (total_h - y_start).min(TILE_HEIGHT);
        let byte_start = (y_start as usize) * stride;
        let byte_end = byte_start + (tile_h as usize) * stride;
        tiles.push(DecodedTile {
            tile_index: idx,
            total_tiles,
            width: total_w,
            height: tile_h,
            total_width: total_w,
            total_height: total_h,
            rgba: raw[byte_start..byte_end].to_vec(),
        });
    }

    Ok(tiles)
}

/// Decodes a cover thumbnail downscaled to `max_width`.
pub fn decode_thumbnail(bytes: &[u8], max_width: u32) -> Result<DecodedTile> {
    let mut img = image::load_from_memory(bytes).context("gagal mendekode thumbnail")?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        anyhow::bail!("dimensi thumbnail kosong");
    }
    if w > max_width && max_width > 0 {
        let new_h = ((h as f64) * (max_width as f64 / w as f64))
            .round()
            .max(1.0) as u32;
        img = img.resize_exact(max_width, new_h, FilterType::CatmullRom);
    }
    let rgba_img = img.to_rgba8();
    drop(img);
    let tw = rgba_img.width();
    let th = rgba_img.height();
    Ok(DecodedTile {
        tile_index: 0,
        total_tiles: 1,
        width: tw,
        height: th,
        total_width: tw,
        total_height: th,
        rgba: rgba_img.into_raw(),
    })
}

/// Generic byte-bounded LRU cache so image buffers never exceed `max_bytes`.
pub struct ByteBoundedCache<K, V> {
    entries: HashMap<K, CacheSlot<V>>,
    total_bytes: usize,
    max_bytes: usize,
    tick: u64,
}

struct CacheSlot<V> {
    value: V,
    bytes: usize,
    last_used: u64,
}

impl<K: Eq + Hash + Clone, V> ByteBoundedCache<K, V> {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            max_bytes: max_bytes.max(1024),
            tick: 0,
        }
    }

    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes.max(1024);
        self.evict_until_within_budget();
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.tick += 1;
        let t = self.tick;
        self.entries.get_mut(key).map(|slot| {
            slot.last_used = t;
            &slot.value
        })
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize) {
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.tick += 1;
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CacheSlot {
                value,
                bytes,
                last_used: self.tick,
            },
        );
        self.evict_until_within_budget();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    fn evict_until_within_budget(&mut self) {
        while self.total_bytes > self.max_bytes && !self.entries.is_empty() {
            let oldest_key = self
                .entries
                .iter()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(k, _)| k.clone());

            if let Some(k) = oldest_key {
                if let Some(removed) = self.entries.remove(&k) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
                }
            } else {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn tall_image_is_downscaled_and_sliced_into_1024px_tiles() {
        let img = RgbaImage::new(2000, 3000);
        let mut encoded = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
            .unwrap();

        let tiles = decode_and_slice_tiles(&encoded, 1000).unwrap();
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].width, 1000);
        assert_eq!(tiles[0].height, 1024);
        assert_eq!(tiles[1].height, 476);
        assert_eq!(tiles[0].total_height, 1500);
    }

    #[test]
    fn short_page_uses_lossless_passthrough_without_reencode() {
        let dir = std::env::temp_dir().join(format!("komirs_passthrough_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = DiskImageCache::new(dir.clone()).unwrap();

        let img = RgbaImage::new(800, 600);
        let mut encoded = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
            .unwrap();

        let url = "https://example.com/short_page.png";
        let manifest = prepare_page_tiles(&cache, url, &encoded, MAX_DECODE_WIDTH).unwrap();
        assert!(manifest.passthrough);
        assert_eq!(manifest.total_width, 800);
        assert_eq!(manifest.total_height, 600);
        assert_eq!(manifest.tile_heights, vec![600]);

        let tile0 = load_single_tile(&cache, url, &manifest, 0).unwrap();
        assert_eq!(tile0.width, 800);
        assert_eq!(tile0.height, 600);
        assert_eq!(tile0.byte_size(), 800 * 600 * 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prepare_and_load_single_tile_on_disk_uses_lossless_png_rgb8() {
        let dir = std::env::temp_dir().join(format!("komirs_tile_disk_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = DiskImageCache::new(dir.clone()).unwrap();

        let img = RgbaImage::new(1800, 3200);
        let mut encoded = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut encoded), ImageFormat::Png)
            .unwrap();

        let url = "https://example.com/tall_page.png";
        let manifest = prepare_page_tiles(&cache, url, &encoded, 900).unwrap();
        assert!(!manifest.passthrough);
        assert_eq!(manifest.total_width, 900);
        assert_eq!(manifest.total_height, 1600);
        assert_eq!(manifest.tile_heights, vec![1024, 576]);

        let tile0 = load_single_tile(&cache, url, &manifest, 0).unwrap();
        assert_eq!(tile0.width, 900);
        assert_eq!(tile0.height, 1024);
        assert_eq!(tile0.byte_size(), 900 * 1024 * 3);

        let tile1 = load_single_tile(&cache, url, &manifest, 1).unwrap();
        assert_eq!(tile1.height, 576);
        assert_eq!(tile1.byte_size(), 900 * 576 * 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn byte_bounded_cache_evicts_oldest_entries_strictly() {
        let mut cache = ByteBoundedCache::new(4096);
        cache.insert("a", vec![1u8; 2000], 2000);
        cache.insert("b", vec![2u8; 2000], 2000);
        assert_eq!(cache.total_bytes(), 4000);
        assert!(cache.get(&"a").is_some());
        cache.insert("c", vec![3u8; 2000], 2000);
        assert!(cache.total_bytes() <= 4096);
        assert!(cache.contains(&"a"));
        assert!(!cache.contains(&"b"));
        assert!(cache.contains(&"c"));
    }
}

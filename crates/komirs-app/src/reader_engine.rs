use komirs_core::{Page, ReadingMode};
use komirs_image::{PageTileManifest, TILE_HEIGHT};
use std::collections::{HashMap, HashSet};

pub const LOAD_ABOVE_PX: f32 = 700.0;
pub const LOAD_BELOW_PX: f32 = 1200.0;
pub const KEEP_MARGIN_PX: f32 = 2200.0;
pub const PIN_MARGIN_PX: f32 = 100.0;

#[derive(Debug, Clone)]
pub struct TileSlot {
    pub page_index: usize,
    pub tile_index: usize,
    pub y_offset: f32,
    pub width: f32,
    pub height: f32,
    pub loaded: bool,
    pub loading: bool,
    pub error_text: String,
    pub byte_size: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileRequest {
    PreparePageAndTile {
        page_index: usize,
        tile_index: usize,
    },
    LoadCachedTile {
        page_index: usize,
        tile_index: usize,
    },
}

/// Manages flat tile slots with viewport hysteresis and pinned-viewport budget eviction.
/// Visible tiles are NEVER evicted, preventing ping-pong flickering even under tight RAM budgets.
pub struct ReaderEngine {
    pub chapter_id: String,
    pub pages: Vec<Page>,
    pub manifests: HashMap<usize, PageTileManifest>,
    pub page_errors: HashMap<usize, String>,
    pub slots: Vec<TileSlot>,
    pub in_flight_pages: HashSet<usize>,
    pub in_flight_tiles: HashSet<(usize, usize)>,
    pub total_loaded_bytes: usize,
    pub budget_bytes: usize,
    pub content_width: f32,
    pub total_height: f32,
    pub current_page: usize,
    pub reading_mode: ReadingMode,
    pub fit_width: bool,
    pub zoom: f32,
    pub last_scroll_y: f32,
    pub last_view_h: f32,
}

impl ReaderEngine {
    pub fn new(chapter_id: String, pages: Vec<Page>, reading_mode: ReadingMode, budget_mb: usize) -> Self {
        let mut eng = Self {
            chapter_id,
            pages,
            manifests: HashMap::new(),
            page_errors: HashMap::new(),
            slots: Vec::new(),
            in_flight_pages: HashSet::new(),
            in_flight_tiles: HashSet::new(),
            total_loaded_bytes: 0,
            budget_bytes: budget_mb.clamp(16, 128) * 1024 * 1024,
            content_width: 800.0,
            total_height: 400.0,
            current_page: 0,
            reading_mode,
            fit_width: false,
            zoom: 1.0,
            last_scroll_y: 0.0,
            last_view_h: 700.0,
        };
        eng.rebuild_layout(980.0);
        eng
    }

    pub fn set_budget_mb(&mut self, budget_mb: usize) {
        self.budget_bytes = budget_mb.clamp(16, 128) * 1024 * 1024;
    }

    /// Recomputes `slots` y_offset & height while preserving `loaded` state for unchanged tiles.
    pub fn rebuild_layout(&mut self, avail_width: f32) {
        let prev_state: HashMap<(usize, usize), (bool, bool, String, usize)> = self
            .slots
            .iter()
            .map(|s| {
                (
                    (s.page_index, s.tile_index),
                    (s.loaded, s.loading, s.error_text.clone(), s.byte_size),
                )
            })
            .collect();

        let max_avail = avail_width.max(320.0);
        let fit_w = ((avail_width * 0.90).clamp(320.0, 1100.0) * self.zoom).min(max_avail);
        self.content_width = fit_w;

        let mut new_slots = Vec::new();
        let mut y_cursor = 0.0_f32;
        let mut loaded_sum = 0usize;

        let active_pages: Vec<&Page> = match self.reading_mode {
            ReadingMode::VerticalWebtoon => self.pages.iter().collect(),
            ReadingMode::SinglePage => self
                .pages
                .get(self.current_page)
                .into_iter()
                .collect(),
        };

        for page in active_pages {
            let err = self.page_errors.get(&page.index).cloned().unwrap_or_default();

            if let Some(manifest) = self.manifests.get(&page.index) {
                let natural_w = manifest.total_width.max(1) as f32;
                let page_w = if self.fit_width {
                    fit_w
                } else {
                    (natural_w.min((avail_width - 24.0).max(320.0)) * self.zoom).min(max_avail)
                };
                let scale = page_w / natural_w;
                for (t_idx, &th) in manifest.tile_heights.iter().enumerate() {
                    let h = (th as f32 * scale).max(20.0);
                    let (loaded, loading, prev_err, byte_size) = prev_state
                        .get(&(page.index, t_idx))
                        .cloned()
                        .unwrap_or((false, false, String::new(), 0));
                    if loaded {
                        loaded_sum += byte_size;
                    }
                    new_slots.push(TileSlot {
                        page_index: page.index,
                        tile_index: t_idx,
                        y_offset: y_cursor,
                        width: page_w,
                        height: h,
                        loaded,
                        loading,
                        error_text: if !err.is_empty() { err.clone() } else { prev_err },
                        byte_size,
                    });
                    y_cursor += h;
                }
                y_cursor += 6.0;
            } else {
                let natural_w = page
                    .dims
                    .map(|(dw, _)| dw.max(1) as f32)
                    .unwrap_or(800.0);
                let page_w = if self.fit_width {
                    fit_w
                } else {
                    (natural_w.min((avail_width - 24.0).max(320.0)) * self.zoom).min(max_avail)
                };
                let est_h = if let Some((dw, dh)) = page.dims {
                    page_w * (dh as f32 / dw.max(1) as f32)
                } else {
                    page_w * 1.4
                };
                // Estimate tile count from dims if available, else 1 placeholder slot until manifest loads.
                let est_tiles = if let Some((dw, dh)) = page.dims {
                    let scaled_h = (dh as f64 * (natural_w.min(1600.0) as f64 / dw.max(1) as f64)).round() as u32;
                    ((scaled_h + TILE_HEIGHT - 1) / TILE_HEIGHT).max(1) as usize
                } else {
                    1
                };
                let tile_h = (est_h / est_tiles as f32).max(40.0);
                for t_idx in 0..est_tiles {
                    let (loaded, loading, prev_err, byte_size) = prev_state
                        .get(&(page.index, t_idx))
                        .cloned()
                        .unwrap_or((false, false, String::new(), 0));
                    if loaded {
                        loaded_sum += byte_size;
                    }
                    new_slots.push(TileSlot {
                        page_index: page.index,
                        tile_index: t_idx,
                        y_offset: y_cursor,
                        width: page_w,
                        height: tile_h,
                        loaded,
                        loading,
                        error_text: if !err.is_empty() { err.clone() } else { prev_err },
                        byte_size,
                    });
                    y_cursor += tile_h;
                }
                y_cursor += 6.0;
            }
        }

        self.slots = new_slots;
        self.total_height = y_cursor.max(200.0);
        self.total_loaded_bytes = loaded_sum;
    }

    /// Evaluates viewport scroll position:
    /// 1. Updates `current_page`
    /// 2. Returns new tile load requests for `[scroll_y - LOAD_ABOVE_PX, scroll_y + view_h + LOAD_BELOW_PX]`
    /// 3. Evicts tiles outside `KEEP_MARGIN_PX` OR farthest off-screen tiles if over budget.
    ///    NEVER evicts any tile touching `[scroll_y - PIN_MARGIN_PX, scroll_y + view_h + PIN_MARGIN_PX]`.
    pub fn update_viewport(&mut self, scroll_y: f32, view_h: f32) -> (Vec<TileRequest>, Vec<usize>) {
        self.last_scroll_y = scroll_y.max(0.0);
        self.last_view_h = view_h.max(100.0);

        let load_top = (self.last_scroll_y - LOAD_ABOVE_PX).max(0.0);
        let load_bot = self.last_scroll_y + self.last_view_h + LOAD_BELOW_PX;

        let pin_top = (self.last_scroll_y - PIN_MARGIN_PX).max(0.0);
        let pin_bot = self.last_scroll_y + self.last_view_h + PIN_MARGIN_PX;

        let keep_top = (self.last_scroll_y - KEEP_MARGIN_PX).max(0.0);
        let keep_bot = self.last_scroll_y + self.last_view_h + KEEP_MARGIN_PX;

        let view_mid = self.last_scroll_y + self.last_view_h * 0.5;
        let mut requests = Vec::new();
        let mut evicted_indices = Vec::new();

        if self.reading_mode == ReadingMode::VerticalWebtoon {
            for slot in &self.slots {
                let top = slot.y_offset;
                let bot = top + slot.height;
                if view_mid >= top && view_mid <= bot {
                    self.current_page = slot.page_index;
                    break;
                }
            }
        }

        // 1. Identify tiles to request inside the load window
        for slot in &mut self.slots {
            let top = slot.y_offset;
            let bot = top + slot.height;
            if bot < load_top || top > load_bot {
                continue;
            }
            if slot.loaded || slot.loading || !slot.error_text.is_empty() {
                continue;
            }
            let key = (slot.page_index, slot.tile_index);
            if self.in_flight_tiles.contains(&key) {
                continue;
            }

            if self.manifests.contains_key(&slot.page_index) {
                self.in_flight_tiles.insert(key);
                slot.loading = true;
                requests.push(TileRequest::LoadCachedTile {
                    page_index: slot.page_index,
                    tile_index: slot.tile_index,
                });
            } else if !self.in_flight_pages.contains(&slot.page_index) {
                self.in_flight_pages.insert(slot.page_index);
                self.in_flight_tiles.insert(key);
                slot.loading = true;
                requests.push(TileRequest::PreparePageAndTile {
                    page_index: slot.page_index,
                    tile_index: slot.tile_index,
                });
            }
        }

        // 2. Hysteresis eviction: drop tiles well outside KEEP_MARGIN_PX
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if !slot.loaded {
                continue;
            }
            let top = slot.y_offset;
            let bot = top + slot.height;
            if bot < keep_top || top > keep_bot {
                self.total_loaded_bytes = self.total_loaded_bytes.saturating_sub(slot.byte_size);
                slot.loaded = false;
                slot.loading = false;
                slot.byte_size = 0;
                evicted_indices.push(idx);
            }
        }

        // 3. Budget eviction: if still over budget, evict farthest tiles strictly outside PIN zone
        if self.total_loaded_bytes > self.budget_bytes {
            let mut candidates: Vec<(usize, f32)> = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    if !s.loaded {
                        return false;
                    }
                    let top = s.y_offset;
                    let bot = top + s.height;
                    // Strictly outside PIN zone! Never evict active viewport tiles.
                    bot < pin_top || top > pin_bot
                })
                .map(|(idx, s)| {
                    let mid = s.y_offset + s.height * 0.5;
                    (idx, (mid - view_mid).abs())
                })
                .collect();

            candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

            for (idx, _) in candidates {
                if self.total_loaded_bytes <= self.budget_bytes {
                    break;
                }
                let slot = &mut self.slots[idx];
                if slot.loaded {
                    self.total_loaded_bytes = self.total_loaded_bytes.saturating_sub(slot.byte_size);
                    slot.loaded = false;
                    slot.loading = false;
                    slot.byte_size = 0;
                    evicted_indices.push(idx);
                }
            }
        }

        (requests, evicted_indices)
    }

    pub fn mark_tile_loaded(&mut self, page_index: usize, tile_index: usize, byte_size: usize) -> Option<usize> {
        self.in_flight_pages.remove(&page_index);
        self.in_flight_tiles.remove(&(page_index, tile_index));
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.page_index == page_index && slot.tile_index == tile_index {
                if slot.loaded {
                    self.total_loaded_bytes = self.total_loaded_bytes.saturating_sub(slot.byte_size);
                }
                slot.loaded = true;
                slot.loading = false;
                slot.error_text.clear();
                slot.byte_size = byte_size;
                self.total_loaded_bytes = self.total_loaded_bytes.saturating_add(byte_size);
                return Some(idx);
            }
        }
        None
    }

    pub fn mark_tile_error(&mut self, page_index: usize, tile_index: usize, err: String) -> Option<usize> {
        self.in_flight_pages.remove(&page_index);
        self.in_flight_tiles.remove(&(page_index, tile_index));
        self.page_errors.insert(page_index, err.clone());
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.page_index == page_index && slot.tile_index == tile_index {
                slot.loaded = false;
                slot.loading = false;
                slot.error_text = err;
                return Some(idx);
            }
        }
        None
    }

    pub fn page_start_y(&self, page_index: usize) -> Option<f32> {
        self.slots
            .iter()
            .find(|s| s.page_index == page_index && s.tile_index == 0)
            .map(|s| s.y_offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tall_pages(count: usize) -> Vec<Page> {
        (0..count)
            .map(|i| Page {
                index: i,
                image_url: format!("https://example.com/p{i}.jpg"),
                referer: None,
                dims: Some((800, 10000)),
            })
            .collect()
    }

    #[test]
    fn viewport_requests_only_nearby_tiles_not_entire_chapter() {
        let pages = make_tall_pages(4);
        let mut eng = ReaderEngine::new("ch1".into(), pages, ReadingMode::VerticalWebtoon, 36);
        // Simulate manifests loaded for page 0 and page 1 (each ~10 tiles)
        for p in 0..4 {
            eng.manifests.insert(
                p,
                PageTileManifest {
                    total_width: 800,
                    total_height: 10000,
                    tile_heights: vec![1024; 10],
                    passthrough: false,
                },
            );
        }
        eng.rebuild_layout(900.0);
        assert_eq!(eng.slots.len(), 40);

        let (reqs, _) = eng.update_viewport(0.0, 700.0);
        // Should request only the top few tiles within 700 + 1200 = 1900px, NOT all 40 tiles!
        assert!(reqs.len() >= 2 && reqs.len() <= 4, "got {} requests", reqs.len());
    }

    #[test]
    fn pinned_viewport_tiles_are_never_evicted_even_under_tight_budget() {
        let pages = make_tall_pages(2);
        // Set very tight 8 MB budget in unit test
        let mut eng = ReaderEngine::new("ch1".into(), pages, ReadingMode::VerticalWebtoon, 16);
        eng.budget_bytes = 8 * 1024 * 1024;
        for p in 0..2 {
            eng.manifests.insert(
                p,
                PageTileManifest {
                    total_width: 800,
                    total_height: 10000,
                    tile_heights: vec![1024; 10],
                    passthrough: false,
                },
            );
        }
        eng.rebuild_layout(900.0);

        // Load 6 tiles (~18 MB total) across top and middle
        for idx in 0..6 {
            eng.mark_tile_loaded(0, idx, 3 * 1024 * 1024);
        }

        // Scroll to tile 0..2 visible at y=0..700 -> tiles 0 & 1 are inside PIN zone!
        let (_, evicted) = eng.update_viewport(0.0, 700.0);
        assert!(!evicted.is_empty());
        // Visible tiles 0 and 1 MUST stay loaded (never evicted -> zero flicker!).
        assert!(eng.slots[0].loaded);
        assert!(eng.slots[1].loaded);
        assert!(eng.total_loaded_bytes <= eng.budget_bytes);
    }

    #[test]
    fn native_width_mode_preserves_800px_width_without_stretching() {
        let pages = make_tall_pages(1);
        let mut eng = ReaderEngine::new("ch1".into(), pages, ReadingMode::VerticalWebtoon, 36);
        eng.manifests.insert(
            0,
            PageTileManifest {
                total_width: 800,
                total_height: 1024,
                tile_heights: vec![1024],
                passthrough: true,
            },
        );
        eng.fit_width = false;
        eng.rebuild_layout(1200.0);
        assert_eq!(eng.slots[0].width, 800.0);
        assert_eq!(eng.slots[0].height, 1024.0);

        eng.fit_width = true;
        eng.rebuild_layout(1200.0);
        assert!(eng.slots[0].width > 800.0);
    }
}

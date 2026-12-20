use komirs_core::{Chapter, MangaDetail, MangaPage, NetClient, Page, SourceOverride};
use komirs_image::{
    decode_thumbnail_rgb, load_single_tile, prepare_page_tiles, DiskImageCache, PageTileManifest,
    RgbTile, COVER_MAX_WIDTH, MAX_DECODE_WIDTH,
};
use komirs_sources::SourceRegistry;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Instant;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowseMode {
    Popular,
    Latest,
    Search,
}

#[derive(Debug)]
pub enum WorkerCommand {
    Browse {
        request_id: u64,
        source_id: String,
        mode: BrowseMode,
        query: String,
        page: u32,
    },
    LoadDetail {
        request_id: u64,
        source_id: String,
        manga_id: String,
    },
    LoadPages {
        request_id: u64,
        source_id: String,
        chapter_id: String,
    },
    FetchCover {
        key: String,
        source_id: String,
        url: String,
        incognito: bool,
    },
    PreparePageAndTile {
        chapter_id: String,
        page_index: usize,
        tile_index: usize,
        source_id: String,
        url: String,
        referer: Option<String>,
        incognito: bool,
    },
    LoadCachedTile {
        chapter_id: String,
        page_index: usize,
        tile_index: usize,
        url: String,
        manifest: PageTileManifest,
        incognito: bool,
    },
    TestSource {
        source_id: String,
    },
    ReloadSources {
        overrides: Vec<SourceOverride>,
        local_dir: PathBuf,
    },
}

#[derive(Debug)]
pub enum WorkerEvent {
    BrowseResult {
        request_id: u64,
        result: Result<MangaPage, String>,
    },
    DetailResult {
        request_id: u64,
        result: Result<(MangaDetail, Vec<Chapter>), String>,
    },
    PagesResult {
        request_id: u64,
        chapter_id: String,
        result: Result<Vec<Page>, String>,
    },
    CoverResult {
        key: String,
        result: Result<RgbTile, String>,
    },
    PageManifestAndTileResult {
        chapter_id: String,
        page_index: usize,
        tile_index: usize,
        result: Result<(PageTileManifest, RgbTile), String>,
    },
    SingleTileResult {
        chapter_id: String,
        page_index: usize,
        tile_index: usize,
        result: Result<RgbTile, String>,
    },
    SourceTestResult {
        source_id: String,
        result: Result<(usize, u128), String>,
    },
}

pub struct WorkerHandle {
    cmd_tx: UnboundedSender<WorkerCommand>,
    pub registry: Arc<RwLock<SourceRegistry>>,
}

impl WorkerHandle {
    pub fn spawn<F>(
        registry: SourceRegistry,
        disk_cache: DiskImageCache,
        incognito_cache: DiskImageCache,
        net: NetClient,
        on_event: F,
    ) -> Self
    where
        F: Fn(WorkerEvent) + Send + Sync + 'static,
    {
        let (cmd_tx, mut cmd_rx) = unbounded_channel::<WorkerCommand>();
        let shared_reg = Arc::new(RwLock::new(registry));
        let worker_reg = Arc::clone(&shared_reg);
        let cb = Arc::new(on_event);

        std::thread::Builder::new()
            .name("komirs-runtime".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .thread_name("komirs-net")
                    .build()
                    .expect("gagal membuat Tokio runtime 2-thread");

                rt.block_on(async move {
                    while let Some(cmd) = cmd_rx.recv().await {
                        if let WorkerCommand::ReloadSources {
                            overrides,
                            local_dir,
                        } = cmd
                        {
                            if let Ok(mut guard) = worker_reg.write() {
                                guard.set_local_dir(local_dir, &overrides);
                            }
                            continue;
                        }

                        let reg = Arc::clone(&worker_reg);
                        let cache = disk_cache.clone();
                        let incog = incognito_cache.clone();
                        let http = net.clone();
                        let notify = Arc::clone(&cb);

                        tokio::spawn(async move {
                            let ev = handle_command(cmd, &reg, &cache, &incog, &http).await;
                            notify(ev);
                        });
                    }
                });
            })
            .expect("gagal menjalankan thread background worker");

        Self {
            cmd_tx,
            registry: shared_reg,
        }
    }

    pub fn send(&self, cmd: WorkerCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

async fn handle_command(
    cmd: WorkerCommand,
    reg: &Arc<RwLock<SourceRegistry>>,
    cache: &DiskImageCache,
    incognito_cache: &DiskImageCache,
    net: &NetClient,
) -> WorkerEvent {
    match cmd {
        WorkerCommand::Browse {
            request_id,
            source_id,
            mode,
            query,
            page,
        } => {
            let src = reg.read().ok().and_then(|g| g.get(&source_id));
            let res = match src {
                Some(s) => match mode {
                    BrowseMode::Popular => s.popular(page).await,
                    BrowseMode::Latest => s.latest(page).await,
                    BrowseMode::Search => s.search(&query, page).await,
                }
                .map_err(|e| format!("{e:#}")),
                None => Err(format!("Sumber '{source_id}' tidak ditemukan")),
            };
            WorkerEvent::BrowseResult {
                request_id,
                result: res,
            }
        }
        WorkerCommand::LoadDetail {
            request_id,
            source_id,
            manga_id,
        } => {
            let src = reg.read().ok().and_then(|g| g.get(&source_id));
            let res = match src {
                Some(s) => s
                    .detail_and_chapters(&manga_id)
                    .await
                    .map_err(|e| format!("{e:#}")),
                None => Err(format!("Sumber '{source_id}' tidak ditemukan")),
            };
            WorkerEvent::DetailResult {
                request_id,
                result: res,
            }
        }
        WorkerCommand::LoadPages {
            request_id,
            source_id,
            chapter_id,
        } => {
            let src = reg.read().ok().and_then(|g| g.get(&source_id));
            let res = match src {
                Some(s) => s.pages(&chapter_id).await.map_err(|e| format!("{e:#}")),
                None => Err(format!("Sumber '{source_id}' tidak ditemukan")),
            };
            WorkerEvent::PagesResult {
                request_id,
                chapter_id,
                result: res,
            }
        }
        WorkerCommand::FetchCover {
            key,
            source_id,
            url,
            incognito,
        } => {
            let active_cache = if incognito { incognito_cache } else { cache };
            let res = fetch_image_bytes(&source_id, &url, None, reg, active_cache, net)
                .await
                .and_then(|bytes| decode_thumbnail_rgb(&bytes, COVER_MAX_WIDTH))
                .map_err(|e| format!("{e:#}"));
            WorkerEvent::CoverResult { key, result: res }
        }
        WorkerCommand::PreparePageAndTile {
            chapter_id,
            page_index,
            tile_index,
            source_id,
            url,
            referer,
            incognito,
        } => {
            let active_cache = if incognito { incognito_cache } else { cache };
            let res = prepare_and_load_one(
                &source_id,
                &url,
                referer.as_deref(),
                tile_index,
                reg,
                active_cache,
                net,
            )
            .await
            .map_err(|e| format!("{e:#}"));
            WorkerEvent::PageManifestAndTileResult {
                chapter_id,
                page_index,
                tile_index,
                result: res,
            }
        }
        WorkerCommand::LoadCachedTile {
            chapter_id,
            page_index,
            tile_index,
            url,
            manifest,
            incognito,
        } => {
            let cache_clone = if incognito {
                incognito_cache.clone()
            } else {
                cache.clone()
            };
            let res = tokio::task::spawn_blocking(move || {
                load_single_tile(&cache_clone, &url, &manifest, tile_index)
            })
            .await
            .map_err(|e| format!("{e}"))
            .and_then(|r| r.map_err(|e| format!("{e:#}")));
            WorkerEvent::SingleTileResult {
                chapter_id,
                page_index,
                tile_index,
                result: res,
            }
        }
        WorkerCommand::TestSource { source_id } => {
            let src = reg.read().ok().and_then(|g| g.get(&source_id));
            let start = Instant::now();
            let res = match src {
                Some(s) => s
                    .popular(1)
                    .await
                    .map(|p| (p.items.len(), start.elapsed().as_millis()))
                    .map_err(|e| format!("{e:#}")),
                None => Err(format!("Sumber '{source_id}' tidak ditemukan")),
            };
            WorkerEvent::SourceTestResult {
                source_id,
                result: res,
            }
        }
        WorkerCommand::ReloadSources { .. } => {
            unreachable!("ReloadSources ditangani sinkron di loop")
        }
    }
}

async fn prepare_and_load_one(
    source_id: &str,
    url: &str,
    referer: Option<&str>,
    tile_index: usize,
    reg: &Arc<RwLock<SourceRegistry>>,
    cache: &DiskImageCache,
    net: &NetClient,
) -> anyhow::Result<(PageTileManifest, RgbTile)> {
    // Fast path: already sliced (or passthrough) on disk.
    if let Some(manifest) = cache.read_tile_manifest(url) {
        if !manifest.tile_heights.is_empty()
            && ((manifest.passthrough && cache.key_path(url).exists())
                || cache.tile_image_path(url, 0).exists())
        {
            let idx = tile_index.min(manifest.tile_heights.len().saturating_sub(1));
            let cache_clone = cache.clone();
            let url_owned = url.to_string();
            let manifest_clone = manifest.clone();
            let tile = tokio::task::spawn_blocking(move || {
                load_single_tile(&cache_clone, &url_owned, &manifest_clone, idx)
            })
            .await??;
            return Ok((manifest, tile));
        }
    }

    let raw_bytes = fetch_image_bytes(source_id, url, referer, reg, cache, net).await?;
    let cache_clone = cache.clone();
    let url_owned = url.to_string();

    tokio::task::spawn_blocking(move || {
        let manifest = prepare_page_tiles(&cache_clone, &url_owned, &raw_bytes, MAX_DECODE_WIDTH)?;
        let idx = tile_index.min(manifest.tile_heights.len().saturating_sub(1));
        let tile = load_single_tile(&cache_clone, &url_owned, &manifest, idx)?;
        Ok((manifest, tile))
    })
    .await?
}

async fn fetch_image_bytes(
    source_id: &str,
    url: &str,
    referer: Option<&str>,
    reg: &Arc<RwLock<SourceRegistry>>,
    cache: &DiskImageCache,
    net: &NetClient,
) -> anyhow::Result<Vec<u8>> {
    if url.starts_with("localfile://") || url.starts_with("localzip://") {
        let src = reg
            .read()
            .ok()
            .and_then(|g| g.get(source_id))
            .ok_or_else(|| anyhow::anyhow!("Sumber lokal tidak tersedia"))?;
        if let Some(bytes) = src.read_local_image(url).await? {
            return Ok(bytes);
        }
    }

    if let Some(cached) = cache.read(url) {
        return Ok(cached);
    }

    let source_ref = reg
        .read()
        .ok()
        .and_then(|g| g.get(source_id))
        .map(|s| s.info().base_url);
    let effective_ref = referer
        .map(str::to_string)
        .or_else(|| source_ref.map(|b| format!("{}/", b.trim_end_matches('/'))));

    let bytes = net
        .get_bytes(url, None, effective_ref.as_deref(), None, &[])
        .await?;
    let _ = cache.write(url, &bytes);
    Ok(bytes)
}

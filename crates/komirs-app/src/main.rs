#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod controller;
mod reader_engine;
mod worker;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

slint::include_modules!();

use anyhow::Result;
use komirs_core::{process_memory_mb, process_private_memory_mb, NetClient};
use komirs_db::Database;
use komirs_image::{
    load_single_tile, prepare_page_tiles, DiskImageCache, MAX_DECODE_WIDTH,
};
use komirs_sources::SourceRegistry;
use slint::ComponentHandle;
use std::path::PathBuf;

fn data_root() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("KomiRs")
}

fn extensions_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let beside_exe = parent.join("extensions");
            if beside_exe.exists() {
                return beside_exe;
            }
        }
    }
    let cwd_ext = PathBuf::from("extensions");
    if cwd_ext.exists() {
        return cwd_ext;
    }
    data_root().join("extensions")
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        return run_self_test();
    }
    if let Some(pos) = args.iter().position(|a| a == "--verify-tachibk") {
        if let Some(path) = args.get(pos + 1) {
            return verify_tachibk_cli(std::path::Path::new(path));
        }
    }
    if let Some(pos) = args.iter().position(|a| a == "--import-tachibk") {
        if let Some(path) = args.get(pos + 1) {
            return import_tachibk_cli(std::path::Path::new(path));
        }
    }
    if args.iter().any(|a| a == "--test-extensions") {
        return test_extensions_cli();
    }
    if args.iter().any(|a| a == "--test-nhentai") {
        return test_nhentai_cli();
    }
    if args.iter().any(|a| a == "--test-cosplay") {
        return test_cosplay_cli();
    }
    if args.iter().any(|a| a == "--test-batch2") {
        return test_batch2_cli();
    }

    // Force Slint pure-CPU software renderer via winit so Windows never loads GPU/OpenGL DLLs.
    std::env::set_var("SLINT_BACKEND", "winit-software");

    let root = data_root();
    let db = Database::open(&root.join("komirs.db"))?;
    let settings = db.load_settings()?;
    let overrides = db.list_source_overrides()?;
    let disk_cache = DiskImageCache::new(root.join("cache").join("images"))?;
    let incognito_cache = DiskImageCache::new(root.join("cache").join("incognito"))?;
    let _ = incognito_cache.clear();

    let local_dir = if settings.local_comics_dir.trim().is_empty() {
        let def = root.join("local");
        let _ = std::fs::create_dir_all(&def);
        def
    } else {
        PathBuf::from(&settings.local_comics_dir)
    };

    let net = NetClient::new()?;
    let registry = SourceRegistry::load(extensions_dir(), local_dir.clone(), &overrides, net.clone());

    let app = AppWindow::new().map_err(|e| anyhow::anyhow!("gagal membuat jendela Slint: {e}"))?;
    controller::mount(
        &app,
        db,
        disk_cache,
        incognito_cache.clone(),
        settings,
        local_dir,
        registry,
        net,
    );
    app.run()
        .map_err(|e| anyhow::anyhow!("gagal menjalankan aplikasi Slint: {e}"))?;
    let _ = incognito_cache.clear();

    Ok(())
}

fn run_self_test() -> Result<()> {
    println!("=== KomiRs Live Self-Test (Slint Software + Per-Tile Disk Engine) ===");
    println!(
        "Initial RAM: WorkingSet={:.2} MB | Private={:.2} MB",
        process_memory_mb(),
        process_private_memory_mb()
    );

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;

    let net = NetClient::new()?;
    let root = data_root();
    let disk_cache = DiskImageCache::new(root.join("cache").join("images"))?;
    let reg = SourceRegistry::load(extensions_dir(), root.join("local"), &[], net.clone());

    rt.block_on(async {
        // 1. Shinigami live test
        let sh = reg.get("shinigami").expect("shinigami source missing");
        let sh_pop = sh.popular(1).await?;
        assert!(!sh_pop.items.is_empty(), "Shinigami popular returned 0 items");
        println!(
            "[PASS] Shinigami popular: {} items (first: {})",
            sh_pop.items.len(),
            sh_pop.items[0].title
        );

        let (sh_detail, sh_chapters) = sh.detail_and_chapters(&sh_pop.items[0].manga_id).await?;
        assert!(!sh_chapters.is_empty(), "Shinigami chapters empty");
        println!(
            "[PASS] Shinigami detail+chapters: {} -> {} chapters (latest: {})",
            sh_detail.manga.title,
            sh_chapters.len(),
            sh_chapters[0].name
        );

        let sh_pages = sh.pages(&sh_chapters[0].chapter_id).await?;
        assert!(!sh_pages.is_empty(), "Shinigami pages empty");
        println!(
            "[PASS] Shinigami pages: {} pages (page 1 dims: {:?})",
            sh_pages.len(),
            sh_pages[0].dims
        );

        let img_bytes = net
            .get_bytes(
                &sh_pages[0].image_url,
                None,
                sh_pages[0].referer.as_deref(),
                None,
                &[],
            )
            .await?;
        let manifest = prepare_page_tiles(
            &disk_cache,
            &sh_pages[0].image_url,
            &img_bytes,
            MAX_DECODE_WIDTH,
        )?;
        let tile0 = load_single_tile(&disk_cache, &sh_pages[0].image_url, &manifest, 0)?;
        println!(
            "[PASS] Per-tile disk engine: {} bytes -> {} tiles ({}x{}), tile0 RGB8={} KB",
            img_bytes.len(),
            manifest.tile_heights.len(),
            manifest.total_width,
            manifest.total_height,
            tile0.byte_size() / 1024
        );

        // 2. VoraToon live test
        let vt = reg.get("voratoon").expect("voratoon source missing");
        let vt_pop = vt.popular(1).await?;
        assert!(!vt_pop.items.is_empty(), "VoraToon popular returned 0 items");
        println!(
            "[PASS] VoraToon popular: {} items (first: {})",
            vt_pop.items.len(),
            vt_pop.items[0].title
        );

        let (vt_detail, vt_chapters) = vt.detail_and_chapters(&vt_pop.items[0].manga_id).await?;
        assert!(!vt_chapters.is_empty(), "VoraToon chapters empty");
        println!(
            "[PASS] VoraToon detail+chapters: {} -> {} chapters (first listed: {})",
            vt_detail.manga.title,
            vt_chapters.len(),
            vt_chapters[0].name
        );

        let last_ch = vt_chapters.last().unwrap();
        let vt_pages = vt.pages(&last_ch.chapter_id).await?;
        assert!(!vt_pages.is_empty(), "VoraToon pages empty");
        println!(
            "[PASS] VoraToon pages ({}): {} pages (first URL: {})",
            last_ch.name,
            vt_pages.len(),
            vt_pages[0].image_url
        );

        println!(
            "Post-test RAM: WorkingSet={:.2} MB | Private={:.2} MB",
            process_memory_mb(),
            process_private_memory_mb()
        );
        Ok::<(), anyhow::Error>(())
    })
}

fn verify_tachibk_cli(path: &std::path::Path) -> Result<()> {
    println!(
        "Before Import RAM: WorkingSet={:.2} MB | Private={:.2} MB",
        process_memory_mb(),
        process_private_memory_mb()
    );
    let db = Database::open_in_memory()?;
    let report = db.import_tachibk_file(path)?;
    let lib = db.list_library()?;
    let hist = db.list_history(500)?;
    println!(
        "[PASS] Imported manga={} | library_rows={} | history_rows={} | categories={:?} | builtin_matched={} | total_sources={}",
        report.manga_imported,
        lib.len(),
        hist.len(),
        report.categories_found,
        report.matched_builtin_sources,
        report.total_sources
    );
    println!(
        "After Import RAM: WorkingSet={:.2} MB | Private={:.2} MB",
        process_memory_mb(),
        process_private_memory_mb()
    );
    Ok(())
}

fn import_tachibk_cli(path: &std::path::Path) -> Result<()> {
    let root = data_root();
    let db = Database::open(&root.join("komirs.db"))?;
    let report = db.import_tachibk_file(path)?;
    let lib = db.list_library()?;
    let hist = db.list_history(500)?;
    println!(
        "[PASS] Live DB imported manga={} | library_rows={} | history_rows={} | categories={:?} | active_sources_matched={} | total_sources={}",
        report.manga_imported,
        lib.len(),
        hist.len(),
        report.categories_found,
        report.matched_builtin_sources,
        report.total_sources
    );
    Ok(())
}

fn test_extensions_cli() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let net = NetClient::new()?;
    let root = data_root();
    let reg = SourceRegistry::load(extensions_dir(), root.join("local"), &[], net);

    rt.block_on(async {
        for (sid, imported_sample) in [
            ("bacakomik", "/komik/shuumatsu-no-valkyrie/"),
            ("kiryuu", "/manga/super-system/"),
            ("komiku", "/manga/poison-eating-healer/"),
            ("komikindo", "/komik/i-am-the-sorcerer-king/"),
        ] {
            let src = reg
                .get(sid)
                .ok_or_else(|| anyhow::anyhow!("ekstensi {sid} tidak ditemukan di {}", extensions_dir().display()))?;
            let pop = src.popular(1).await?;
            assert!(!pop.items.is_empty(), "{sid} popular returned 0 items");
            let (detail, chapters) = src.detail_and_chapters(imported_sample).await?;
            assert!(!chapters.is_empty(), "{sid} chapters empty for {imported_sample}");
            let first_ch = chapters.last().unwrap();
            let pages = src.pages(&first_ch.chapter_id).await?;
            assert!(!pages.is_empty(), "{sid} pages empty for {}", first_ch.chapter_id);
            println!(
                "[PASS] {sid}: popular={} ({}) | imported={} -> {} chapters | {} pages (first: {})",
                pop.items.len(),
                pop.items[0].title,
                detail.manga.title,
                chapters.len(),
                pages.len(),
                pages[0].image_url
            );
        }
        Ok::<(), anyhow::Error>(())
    })
}

fn test_nhentai_cli() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let net = NetClient::new()?;
    let root = data_root();
    let reg = SourceRegistry::load(extensions_dir(), root.join("local"), &[], net);
    let src = reg
        .get("nhentai")
        .ok_or_else(|| anyhow::anyhow!("ekstensi nhentai tidak ditemukan di {}", extensions_dir().display()))?;

    rt.block_on(async {
        let pop = src.popular(1).await?;
        assert!(!pop.items.is_empty(), "nhentai popular returned 0 items");
        let latest = src.latest(1).await?;
        assert!(!latest.items.is_empty(), "nhentai latest returned 0 items");
        let searched = src.search("language:english", 1).await?;
        assert!(!searched.items.is_empty(), "nhentai search returned 0 items");

        let sample_id = &searched.items[0].manga_id;
        let (detail, chapters) = src.detail_and_chapters(sample_id).await?;
        assert_eq!(chapters.len(), 1);
        let pages = src.pages(&chapters[0].chapter_id).await?;
        assert!(!pages.is_empty(), "nhentai pages returned 0 items");

        println!(
            "[PASS] nhentai v2: popular={} | latest={} (has_next={}) | search={} | sample_id=#{} -> {} chapters, {} pages (first_dims={:?}, cover_ok={})",
            pop.items.len(),
            latest.items.len(),
            latest.has_next,
            searched.items.len(),
            detail.manga.manga_id,
            chapters.len(),
            pages.len(),
            pages[0].dims,
            detail.manga.cover_url.is_some()
        );
        Ok::<(), anyhow::Error>(())
    })
}

fn test_cosplay_cli() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let net = NetClient::new()?;
    let root = data_root();
    let reg = SourceRegistry::load(extensions_dir(), root.join("local"), &[], net);

    rt.block_on(async {
        for id in ["buondua", "cosplaytele", "cosplayrule34"] {
            let src = reg
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("ekstensi {id} tidak ditemukan"))?;
            let pop = src.popular(1).await?;
            assert!(!pop.items.is_empty(), "{id} popular returned 0 items");
            let first = &pop.items[0];
            let (detail, chapters) = src.detail_and_chapters(&first.manga_id).await?;
            assert!(!chapters.is_empty(), "{id} detail returned 0 chapters");
            let pages = src.pages(&chapters[0].chapter_id).await?;
            assert!(!pages.is_empty(), "{id} pages returned 0 images");
            println!(
                "[PASS] {id}: list={} | title='{}' (cover={}) | chapters={} | pages={} (p0={})",
                pop.items.len(),
                detail.manga.title.chars().take(48).collect::<String>(),
                first.cover_url.is_some(),
                chapters.len(),
                pages.len(),
                pages[0].image_url.chars().take(70).collect::<String>(),
            );
        }
        println!(
            "RAM after cosplay test: WorkingSet={:.2} MB | Private={:.2} MB",
            process_memory_mb(),
            process_private_memory_mb()
        );
        Ok::<(), anyhow::Error>(())
    })
}

fn test_batch2_cli() -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let net = NetClient::new()?;
    let root = data_root();
    let reg = SourceRegistry::load(extensions_dir(), root.join("local"), &[], net.clone());

    rt.block_on(async {
        for id in ["jjcos", "manhwa18", "manhwaindo"] {
            let src = reg
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("ekstensi {id} tidak ditemukan"))?;
            let pop = src.popular(1).await?;
            assert!(!pop.items.is_empty(), "{id} popular returned 0 items");
            let first = pop
                .items
                .iter()
                .find(|m| !m.title.contains("ssrf"))
                .unwrap_or(&pop.items[0]);
            let (detail, chapters) = src.detail_and_chapters(&first.manga_id).await?;
            assert!(!chapters.is_empty(), "{id} detail returned 0 chapters");
            let pages = src.pages(&chapters[0].chapter_id).await?;
            assert!(!pages.is_empty(), "{id} pages returned 0 images");
            let img_bytes = net
                .get_bytes(
                    &pages[0].image_url,
                    None,
                    pages[0].referer.as_deref(),
                    None,
                    &[],
                )
                .await?;
            assert!(!img_bytes.is_empty(), "{id} page 0 image empty");
            println!(
                "[PASS] {id}: list={} | title='{}' (cover={}) | chapters={} | pages={} | img0_bytes={}",
                pop.items.len(),
                detail.manga.title.chars().take(48).collect::<String>(),
                first.cover_url.is_some(),
                chapters.len(),
                pages.len(),
                img_bytes.len(),
            );
        }
        println!(
            "RAM after batch2 test: WorkingSet={:.2} MB | Private={:.2} MB",
            process_memory_mb(),
            process_private_memory_mb()
        );
        Ok::<(), anyhow::Error>(())
    })
}

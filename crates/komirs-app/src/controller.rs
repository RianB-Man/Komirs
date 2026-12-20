use crate::reader_engine::{ReaderEngine, TileRequest};
use crate::worker::{BrowseMode, WorkerCommand, WorkerEvent, WorkerHandle};
use crate::{
    AppWindow, ChapterItem, HistoryRowItem, MangaCardItem, Palette as SlintPalette, SourceRowItem,
    TileItem,
};
use komirs_core::{
    apply_windows_titlebar_theme, process_memory_mb, process_private_memory_mb, Chapter, Manga,
    MangaDetail, MangaPage, ReadingMode, SourceInfo, SourceKind, SourceOverride,
};
use komirs_db::{AppSettings, Database, HistoryEntry, LibraryEntry};
use komirs_image::{ByteBoundedCache, DiskImageCache, RgbTile};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

const LIBRARY_PAGE_SIZE: usize = 24;

#[derive(Clone)]
struct SourceFormData {
    info: SourceInfo,
    base_url: String,
    api_url: String,
    cookie: String,
    user_agent: String,
    enabled: bool,
}

struct ActiveReader {
    manga: Manga,
    chapters: Vec<Chapter>,
    chapter_idx: usize,
    engine: ReaderEngine,
    tile_images: HashMap<(usize, usize), Image>,
    tile_model: Rc<VecModel<TileItem>>,
    avail_width: f32,
    pending_scroll_page: Option<usize>,
    last_saved_page: Option<usize>,
}

pub struct AppController {
    ui: slint::Weak<AppWindow>,
    db: Database,
    disk_cache: DiskImageCache,
    incognito_cache: DiskImageCache,
    worker: WorkerHandle,
    settings: AppSettings,
    local_dir: PathBuf,

    prev_view: i32,
    library_entries: Vec<LibraryEntry>,
    library_model: Rc<VecModel<MangaCardItem>>,
    library_categories_model: Rc<VecModel<SharedString>>,
    library_category: String,
    library_page: usize,

    browse_source_id: String,
    browse_mode: BrowseMode,
    browse_query: String,
    browse_page: u32,
    browse_req_id: u64,
    browse_items_raw: Vec<Manga>,
    browse_model: Rc<VecModel<MangaCardItem>>,

    detail_req_id: u64,
    detail_source_id: String,
    detail_manga_id: String,
    detail_in_library: bool,
    detail_sort_newest: bool,
    detail_last_chapter: Option<(String, usize)>,
    detail_data: Option<(MangaDetail, Vec<Chapter>)>,
    detail_chapters_model: Rc<VecModel<ChapterItem>>,

    history_entries: Vec<HistoryEntry>,
    history_model: Rc<VecModel<HistoryRowItem>>,

    source_forms: Vec<SourceFormData>,
    source_list_model: Rc<VecModel<SourceRowItem>>,
    enabled_sources_model: Rc<VecModel<SourceRowItem>>,
    selected_source_idx: usize,

    reader: Option<ActiveReader>,
    pages_req_id: u64,

    cover_cache: ByteBoundedCache<String, Image>,
    failed_covers: HashSet<String>,
    in_flight_covers: HashSet<String>,
    next_req_id: u64,
}

pub fn mount(
    ui: &AppWindow,
    db: Database,
    disk_cache: DiskImageCache,
    incognito_cache: DiskImageCache,
    settings: AppSettings,
    local_dir: PathBuf,
    registry: komirs_sources::SourceRegistry,
    net: komirs_core::NetClient,
) {
    let event_queue: std::sync::Arc<std::sync::Mutex<Vec<WorkerEvent>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let queue_push = std::sync::Arc::clone(&event_queue);
    let ui_weak_ev = ui.as_weak();

    let ctrl_rc: Rc<RefCell<Option<AppController>>> = Rc::new(RefCell::new(None));
    let ctrl_for_ev = Rc::clone(&ctrl_rc);

    let worker = WorkerHandle::spawn(
        registry,
        disk_cache.clone(),
        incognito_cache.clone(),
        net,
        move |ev| {
        if let Ok(mut q) = queue_push.lock() {
            q.push(ev);
        }
        let ui_w = ui_weak_ev.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(win) = ui_w.upgrade() {
                let _ = win;
                EVENT_DRAIN.with(|cell| {
                    if let Some(f) = cell.borrow().as_ref() {
                        f();
                    }
                });
            }
        });
    });

    let library_model = Rc::new(VecModel::<MangaCardItem>::default());
    let library_categories_model = Rc::new(VecModel::<SharedString>::default());
    let browse_model = Rc::new(VecModel::<MangaCardItem>::default());
    let detail_chapters_model = Rc::new(VecModel::<ChapterItem>::default());
    let history_model = Rc::new(VecModel::<HistoryRowItem>::default());
    let source_list_model = Rc::new(VecModel::<SourceRowItem>::default());
    let enabled_sources_model = Rc::new(VecModel::<SourceRowItem>::default());

    ui.set_library_items(ModelRc::from(library_model.clone()));
    ui.set_library_categories(ModelRc::from(library_categories_model.clone()));
    ui.set_browse_items(ModelRc::from(browse_model.clone()));
    ui.set_detail_chapters(ModelRc::from(detail_chapters_model.clone()));
    ui.set_history_items(ModelRc::from(history_model.clone()));
    ui.set_source_list(ModelRc::from(source_list_model.clone()));
    ui.set_enabled_sources(ModelRc::from(enabled_sources_model.clone()));

    ui.global::<SlintPalette>().set_dark_mode(settings.dark_mode);
    ui.set_incognito_mode(settings.incognito_mode);
    ui.set_settings_ram_budget_mb(settings.ram_tile_budget_mb as i32);
    ui.set_settings_default_single_page(settings.reading_mode == ReadingMode::SinglePage);
    ui.set_source_local_dir(SharedString::from(local_dir.to_string_lossy().as_ref()));

    let ext_path = worker
        .registry
        .read()
        .map(|r| r.extensions_dir().to_string_lossy().to_string())
        .unwrap_or_default();
    ui.set_extensions_dir_path(SharedString::from(ext_path));

    let mut ctrl = AppController {
        ui: ui.as_weak(),
        db,
        disk_cache,
        incognito_cache,
        worker,
        settings,
        local_dir,
        prev_view: 0,
        library_entries: Vec::new(),
        library_model,
        library_categories_model,
        library_category: String::new(),
        library_page: 1,
        browse_source_id: "shinigami".to_string(),
        browse_mode: BrowseMode::Popular,
        browse_query: String::new(),
        browse_page: 1,
        browse_req_id: 0,
        browse_items_raw: Vec::new(),
        browse_model,
        detail_req_id: 0,
        detail_source_id: String::new(),
        detail_manga_id: String::new(),
        detail_in_library: false,
        detail_sort_newest: true,
        detail_last_chapter: None,
        detail_data: None,
        detail_chapters_model,
        history_entries: Vec::new(),
        history_model,
        source_forms: Vec::new(),
        source_list_model,
        enabled_sources_model,
        selected_source_idx: 0,
        reader: None,
        pages_req_id: 0,
        cover_cache: ByteBoundedCache::new(12 * 1024 * 1024),
        failed_covers: HashSet::new(),
        in_flight_covers: HashSet::new(),
        next_req_id: 1,
    };

    ctrl.refresh_library();
    ctrl.refresh_history();
    ctrl.refresh_source_forms();
    if let Some(first_enabled) = ctrl.source_forms.iter().find(|s| s.enabled) {
        ctrl.browse_source_id = first_enabled.info.id.clone();
        ui.set_browse_source_id(SharedString::from(&ctrl.browse_source_id));
    }
    ctrl.update_telemetry();

    *ctrl_rc.borrow_mut() = Some(ctrl);

    // Install thread-local drain callback invoked on the Slint UI thread when worker posts events.
    let queue_drain = std::sync::Arc::clone(&event_queue);
    let ctrl_drain = Rc::clone(&ctrl_for_ev);
    EVENT_DRAIN.with(move |cell| {
        *cell.borrow_mut() = Some(Box::new(move || {
            let events: Vec<WorkerEvent> = {
                let Ok(mut q) = queue_drain.lock() else {
                    return;
                };
                std::mem::take(&mut *q)
            };
            if events.is_empty() {
                return;
            }
            if let Some(ctrl) = ctrl_drain.borrow_mut().as_mut() {
                for ev in events {
                    ctrl.handle_worker_event(ev);
                }
                ctrl.update_telemetry();
            }
        }));
    });

    // Periodic 1.5s telemetry timer for real Win32 RAM & disk cache stats.
    let timer = slint::Timer::default();
    let ctrl_timer = Rc::clone(&ctrl_rc);
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(1500),
        move || {
            if let Some(ctrl) = ctrl_timer.borrow_mut().as_mut() {
                ctrl.update_telemetry();
            }
        },
    );
    // Keep timer alive for the lifetime of the UI thread.
    std::mem::forget(timer);

    // Apply Windows 11 dark/light title bar attribute right after window creation.
    let initial_dark = settings_dark_flag(&ctrl_rc);
    let titlebar_timer = slint::Timer::default();
    titlebar_timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_millis(60),
        move || {
            apply_windows_titlebar_theme(initial_dark);
        },
    );
    std::mem::forget(titlebar_timer);

    wire_callbacks(ui, &ctrl_rc);
}

fn settings_dark_flag(ctrl_rc: &Rc<RefCell<Option<AppController>>>) -> bool {
    ctrl_rc
        .borrow()
        .as_ref()
        .map(|c| c.settings.dark_mode)
        .unwrap_or(false)
}

thread_local! {
    static EVENT_DRAIN: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
}

fn wire_callbacks(ui: &AppWindow, ctrl_rc: &Rc<RefCell<Option<AppController>>>) {
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_nav_selected(move |tab| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.select_nav(tab);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_toggle_theme(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let next = !ctrl.settings.dark_mode;
                ctrl.set_theme(next);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_toggle_incognito(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let next = !ctrl.settings.incognito_mode;
                ctrl.set_incognito(next);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_library_filter_changed(move |text| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.library_page = 1;
                ctrl.rebuild_library_model(text.as_str());
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_library_select_category(move |cat| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.library_category = cat.to_string();
                ctrl.library_page = 1;
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_library_category(cat);
                    let filter = win.get_library_filter().to_string();
                    ctrl.rebuild_library_model(&filter);
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_library_prev_page(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.library_page = ctrl.library_page.saturating_sub(1).max(1);
                if let Some(win) = ctrl.ui.upgrade() {
                    let filter = win.get_library_filter().to_string();
                    ctrl.rebuild_library_model(&filter);
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_library_next_page(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.library_page += 1;
                if let Some(win) = ctrl.ui.upgrade() {
                    let filter = win.get_library_filter().to_string();
                    ctrl.rebuild_library_model(&filter);
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_library_import_tachibk(move || {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Pilih file backup Mihon (.tachibk)")
                .add_filter("Mihon / Tachiyomi Backup", &["tachibk", "gz"])
                .pick_file()
            {
                if let Some(ctrl) = c.borrow_mut().as_mut() {
                    ctrl.import_tachibk(path);
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_open_detail(move |sid, mid| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.open_detail(sid.to_string(), mid.to_string());
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_select_source(move |sid| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.browse_source_id = sid.to_string();
                ctrl.browse_page = 1;
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_browse_source_id(sid);
                }
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_set_mode(move |m| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.browse_mode = match m {
                    1 => BrowseMode::Latest,
                    2 => BrowseMode::Search,
                    _ => BrowseMode::Popular,
                };
                ctrl.browse_page = 1;
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_browse_mode(m);
                }
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_search(move |q| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.browse_query = q.to_string();
                ctrl.browse_mode = if ctrl.browse_query.trim().is_empty() {
                    BrowseMode::Popular
                } else {
                    BrowseMode::Search
                };
                ctrl.browse_page = 1;
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_browse_mode(match ctrl.browse_mode {
                        BrowseMode::Popular => 0,
                        BrowseMode::Latest => 1,
                        BrowseMode::Search => 2,
                    });
                }
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_prev_page(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.browse_page = ctrl.browse_page.saturating_sub(1).max(1);
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_next_page(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.browse_page += 1;
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_browse_retry(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.trigger_browse();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_back(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let target = if ctrl.prev_view >= 5 { 1 } else { ctrl.prev_view };
                ctrl.select_nav(target);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_refresh(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let sid = ctrl.detail_source_id.clone();
                let mid = ctrl.detail_manga_id.clone();
                ctrl.open_detail(sid, mid);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_toggle_library(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.toggle_detail_library();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_toggle_sort(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.detail_sort_newest = !ctrl.detail_sort_newest;
                ctrl.sync_detail_chapters_model();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_start_cta(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.start_detail_cta();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_detail_open_chapter(move |idx| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.open_reader_from_detail(idx as usize);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_back(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                // Free decoded reader tile images immediately when leaving reader!
                ctrl.reader = None;
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_reader_tiles(ModelRc::from(Rc::new(VecModel::<TileItem>::default())));
                    win.set_active_view(5);
                }
                ctrl.detail_last_chapter = ctrl
                    .db
                    .last_read_chapter(&ctrl.detail_source_id, &ctrl.detail_manga_id)
                    .unwrap_or(None);
                ctrl.sync_detail_chapters_model();
                ctrl.update_telemetry();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_toggle_mode(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_toggle_mode();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_toggle_fit(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_toggle_fit();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_zoom_delta(move |delta| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_set_zoom_delta(delta as f32 / 100.0);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_zoom_reset(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_reset_zoom();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_prev_chapter(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_switch_chapter(false);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_next_chapter(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_switch_chapter(true);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_page_step(move |delta| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_step_page(delta);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_scrolled(move |scroll_y, view_h, view_w| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.on_reader_viewport_changed(scroll_y, view_h, view_w);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_reader_retry(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.reader_retry();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_history_clear(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let _ = ctrl.db.clear_history();
                ctrl.detail_last_chapter = None;
                ctrl.refresh_history();
                ctrl.refresh_library();
                ctrl.sync_detail_chapters_model();
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_detail_cta_label("Mulai Baca Chapter Awal".into());
                    win.set_settings_status_msg("Semua riwayat baca berhasil dihapus.".into());
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_history_delete_item(move |id| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let _ = ctrl.db.delete_history_entry(id as i64);
                if !ctrl.detail_source_id.is_empty() && !ctrl.detail_manga_id.is_empty() {
                    ctrl.detail_last_chapter = ctrl
                        .db
                        .last_read_chapter(&ctrl.detail_source_id, &ctrl.detail_manga_id)
                        .ok()
                        .flatten();
                }
                ctrl.refresh_history();
                ctrl.refresh_library();
                ctrl.sync_detail_chapters_model();
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_detail_cta_label(SharedString::from(
                        if ctrl.detail_last_chapter.is_some() {
                            "Lanjut Baca"
                        } else {
                            "Mulai Baca Chapter Awal"
                        },
                    ));
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_source_select(move |idx| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.pull_selected_source_fields();
                ctrl.selected_source_idx = idx.max(0) as usize;
                ctrl.push_selected_source_fields();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_source_save(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.save_sources();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_source_test(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.test_selected_source();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_source_reload_folder(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let overrides = ctrl.db.list_source_overrides().unwrap_or_default();
                ctrl.worker.send(WorkerCommand::ReloadSources {
                    overrides,
                    local_dir: ctrl.local_dir.clone(),
                });
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_source_banner_msg("Konfigurasi ekstensi dimuat ulang.".into());
                }
                ctrl.refresh_source_forms();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_source_pick_local(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    ctrl.local_dir = folder.clone();
                    ctrl.settings.local_comics_dir = folder.to_string_lossy().to_string();
                    let _ = ctrl.db.save_settings(&ctrl.settings);
                    let overrides = ctrl.db.list_source_overrides().unwrap_or_default();
                    ctrl.worker.send(WorkerCommand::ReloadSources {
                        overrides,
                        local_dir: ctrl.local_dir.clone(),
                    });
                    if let Some(win) = ctrl.ui.upgrade() {
                        win.set_source_local_dir(SharedString::from(
                            ctrl.local_dir.to_string_lossy().as_ref(),
                        ));
                        win.set_source_banner_msg(SharedString::from(format!(
                            "Folder lokal diperbarui ke: {}",
                            ctrl.local_dir.display()
                        )));
                    }
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_settings_set_theme(move |dark| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.set_theme(dark);
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_settings_set_default_mode(move |single| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.settings.reading_mode = if single {
                    ReadingMode::SinglePage
                } else {
                    ReadingMode::VerticalWebtoon
                };
                let _ = ctrl.db.save_settings(&ctrl.settings);
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_settings_default_single_page(single);
                }
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_settings_set_ram_budget(move |mb| {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let clamped = (mb as usize).clamp(16, 128);
                ctrl.settings.ram_tile_budget_mb = clamped;
                let _ = ctrl.db.save_settings(&ctrl.settings);
                if let Some(r) = ctrl.reader.as_mut() {
                    r.engine.set_budget_mb(clamped);
                }
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_settings_ram_budget_mb(clamped as i32);
                }
                ctrl.update_telemetry();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_settings_clear_gpu(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                ctrl.cover_cache.clear();
                if let Some(r) = ctrl.reader.as_mut() {
                    r.tile_images.clear();
                    for idx in 0..r.engine.slots.len() {
                        r.engine.slots[idx].loaded = false;
                        r.engine.slots[idx].loading = false;
                        r.engine.slots[idx].byte_size = 0;
                        let item = slot_to_item(&r.engine.slots[idx], None);
                        r.tile_model.set_row_data(idx, item);
                    }
                    r.engine.total_loaded_bytes = 0;
                }
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_settings_status_msg("Cache gambar di RAM dibebaskan.".into());
                }
                ctrl.update_telemetry();
            }
        });
    }
    {
        let c = Rc::clone(ctrl_rc);
        ui.on_settings_clear_disk(move || {
            if let Some(ctrl) = c.borrow_mut().as_mut() {
                let _ = ctrl.disk_cache.clear();
                let _ = ctrl.incognito_cache.clear();
                if let Some(win) = ctrl.ui.upgrade() {
                    win.set_settings_status_msg("Cache disk gambar dikosongkan.".into());
                }
                ctrl.update_telemetry();
            }
        });
    }
}

impl AppController {
    fn alloc_req_id(&mut self) -> u64 {
        let id = self.next_req_id;
        self.next_req_id += 1;
        id
    }

    fn update_telemetry(&self) {
        let Some(win) = self.ui.upgrade() else {
            return;
        };
        let ws_mb = process_memory_mb();
        let priv_mb = process_private_memory_mb();
        let tile_bytes = self
            .reader
            .as_ref()
            .map(|r| r.engine.total_loaded_bytes)
            .unwrap_or(0);
        let tile_mb = tile_bytes as f64 / (1024.0 * 1024.0);
        let budget_mb = self.settings.ram_tile_budget_mb;
        let cover_mb = self.cover_cache.total_bytes() as f64 / (1024.0 * 1024.0);
        let (disk_files, disk_bytes) = self.disk_cache.stats();
        let (incog_files, incog_bytes) = self.incognito_cache.stats();
        let disk_mb = disk_bytes as f64 / (1024.0 * 1024.0);
        let incog_mb = incog_bytes as f64 / (1024.0 * 1024.0);

        win.set_ram_ws_text(SharedString::from(format!("RAM: {ws_mb:.1} MB")));
        win.set_ram_priv_text(SharedString::from(format!("Private: {priv_mb:.1} MB")));
        win.set_tile_cache_text(SharedString::from(format!(
            "Tile: {tile_mb:.1} / {budget_mb} MB"
        )));
        win.set_cover_cache_text(SharedString::from(format!(
            "Sampul: {cover_mb:.1} MB ({} item)",
            self.cover_cache.len()
        )));
        let disk_summary = if incog_files > 0 {
            format!(
                "Disk: {disk_mb:.2} MB ({disk_files} file) + {incog_mb:.2} MB samaran ({incog_files} file) di {}",
                self.disk_cache.root().display()
            )
        } else {
            format!(
                "Disk: {disk_mb:.2} MB ({disk_files} file di {})",
                self.disk_cache.root().display()
            )
        };
        win.set_disk_cache_text(SharedString::from(disk_summary));
    }

    fn set_theme(&mut self, dark: bool) {
        self.settings.dark_mode = dark;
        let _ = self.db.save_settings(&self.settings);
        if let Some(win) = self.ui.upgrade() {
            win.global::<SlintPalette>().set_dark_mode(dark);
        }
        apply_windows_titlebar_theme(dark);
    }

    fn set_incognito(&mut self, enabled: bool) {
        self.settings.incognito_mode = enabled;
        let _ = self.db.save_settings(&self.settings);
        if !enabled {
            self.cover_cache.clear();
            self.failed_covers.clear();
            self.in_flight_covers.clear();
            let _ = self.incognito_cache.clear();
        }
        if let Some(win) = self.ui.upgrade() {
            win.set_incognito_mode(enabled);
            win.set_settings_status_msg(SharedString::from(if enabled {
                "Mode Samaran aktif: riwayat baca tidak dicatat dan cache bersifat sementara."
            } else {
                "Mode Samaran dimatikan & cache samaran sementara dibersihkan."
            }));
        }
        if !enabled {
            self.refresh_history();
            self.refresh_library();
        }
        self.update_telemetry();
    }

    fn select_nav(&mut self, tab: i32) {
        if let Some(win) = self.ui.upgrade() {
            win.set_active_view(tab);
            if tab != 6 {
                // Free reader pixel buffers when navigating away from reader
                self.reader = None;
                win.set_reader_tiles(ModelRc::from(Rc::new(VecModel::<TileItem>::default())));
            }
            match tab {
                0 => self.refresh_library(),
                1 => {
                    if win.get_browse_status() == 0 {
                        self.trigger_browse();
                    }
                }
                2 => self.refresh_history(),
                3 => self.refresh_source_forms(),
                _ => {}
            }
        }
        self.update_telemetry();
    }

    fn refresh_library(&mut self) {
        if let Ok(items) = self.db.list_library() {
            self.library_entries = items;
        }
        let mut cats = BTreeSet::new();
        for e in &self.library_entries {
            for c in &e.categories {
                cats.insert(c.clone());
            }
        }
        let cat_vec: Vec<SharedString> = cats.iter().map(SharedString::from).collect();
        self.library_categories_model.set_vec(cat_vec);
        if !self.library_category.is_empty() && !cats.contains(&self.library_category) {
            self.library_category.clear();
        }
        if let Some(win) = self.ui.upgrade() {
            win.set_library_total_count(self.library_entries.len() as i32);
            win.set_library_category(SharedString::from(&self.library_category));
            let filter = win.get_library_filter().to_string();
            self.rebuild_library_model(&filter);
        }
    }

    fn import_tachibk(&mut self, path: PathBuf) {
        match self.db.import_tachibk_file(&path) {
            Ok(rep) => {
                self.library_category.clear();
                self.library_page = 1;
                self.refresh_library();
                self.refresh_history();
                self.update_telemetry();
                let msg = format!(
                    "Impor selesai: {} komik, {} kategori, {} riwayat baca ({} judul siap baca di ekstensi aktif).",
                    rep.manga_imported,
                    rep.categories_found.len(),
                    rep.history_imported,
                    rep.matched_builtin_sources
                );
                if let Some(win) = self.ui.upgrade() {
                    win.set_library_import_msg(SharedString::from(&msg));
                    win.set_settings_status_msg(SharedString::from(&msg));
                }
            }
            Err(e) => {
                let err = format!("Gagal mengimpor .tachibk: {e}");
                if let Some(win) = self.ui.upgrade() {
                    win.set_library_import_msg(SharedString::from(&err));
                    win.set_settings_status_msg(SharedString::from(&err));
                }
            }
        }
    }

    fn rebuild_library_model(&mut self, filter_raw: &str) {
        let filter = filter_raw.trim().to_lowercase();
        let active_cat = self.library_category.as_str();
        let filtered: Vec<LibraryEntry> = self
            .library_entries
            .iter()
            .filter(|e| {
                let cat_ok =
                    active_cat.is_empty() || e.categories.iter().any(|c| c == active_cat);
                let title_ok =
                    filter.is_empty() || e.manga.title.to_lowercase().contains(&filter);
                cat_ok && title_ok
            })
            .cloned()
            .collect();

        let total_filtered = filtered.len();
        let total_pages = ((total_filtered + LIBRARY_PAGE_SIZE - 1) / LIBRARY_PAGE_SIZE).max(1);
        self.library_page = self.library_page.clamp(1, total_pages);
        let start = (self.library_page - 1) * LIBRARY_PAGE_SIZE;
        let end = (start + LIBRARY_PAGE_SIZE).min(total_filtered);

        let mut rows = Vec::with_capacity(end.saturating_sub(start));
        for entry in &filtered[start..end] {
            let cover = entry
                .manga
                .cover_url
                .as_deref()
                .and_then(|u| self.request_cover(&entry.manga.source_id, u));
            let has_cover = cover.is_some();
            let sub = match &entry.last_chapter_name {
                Some(ch) => format!("Terakhir: {ch}"),
                None => format!("Sumber: {}", entry.manga.source_id),
            };
            let badge = entry
                .manga
                .latest_chapter
                .as_deref()
                .map(|c| format!("Ch. {c}"))
                .unwrap_or_default();
            rows.push(MangaCardItem {
                source_id: SharedString::from(&entry.manga.source_id),
                manga_id: SharedString::from(&entry.manga.manga_id),
                title: SharedString::from(&entry.manga.title),
                subtitle: SharedString::from(sub),
                badge_text: SharedString::from(badge),
                cover: cover.unwrap_or_default(),
                has_cover,
            });
        }
        self.library_model.set_vec(rows);

        if let Some(win) = self.ui.upgrade() {
            win.set_library_filtered_count(total_filtered as i32);
            win.set_library_page(self.library_page as i32);
            win.set_library_total_pages(total_pages as i32);
        }
    }

    fn refresh_history(&mut self) {
        if let Ok(items) = self.db.list_history(100) {
            self.history_entries = items;
        }
        let rows: Vec<HistoryRowItem> = self
            .history_entries
            .iter()
            .map(|h| {
                let short_time: String = h.read_at.chars().take(19).collect();
                HistoryRowItem {
                    id: h.id as i32,
                    source_id: SharedString::from(&h.source_id),
                    manga_id: SharedString::from(&h.manga_id),
                    manga_title: SharedString::from(&h.manga_title),
                    chapter_name: SharedString::from(&h.chapter_name),
                    page_number: (h.page_index + 1) as i32,
                    read_at: SharedString::from(short_time.replace('T', " ")),
                }
            })
            .collect();
        self.history_model.set_vec(rows);

        let spotlight_meta = self
            .history_entries
            .first()
            .and_then(|h| h.cover_url.clone().map(|u| (h.source_id.clone(), u)));
        let spotlight_cover = spotlight_meta
            .as_ref()
            .and_then(|(sid, url)| self.request_cover(sid, url));

        if let Some(win) = self.ui.upgrade() {
            if let Some(latest) = self.history_entries.first() {
                win.set_has_spotlight(true);
                win.set_spotlight_source_id(SharedString::from(&latest.source_id));
                win.set_spotlight_manga_id(SharedString::from(&latest.manga_id));
                win.set_spotlight_title(SharedString::from(&latest.manga_title));
                win.set_spotlight_chapter(SharedString::from(&latest.chapter_name));
                win.set_spotlight_page((latest.page_index + 1) as i32);
                win.set_spotlight_has_cover(spotlight_cover.is_some());
                if let Some(img) = spotlight_cover {
                    win.set_spotlight_cover(img);
                }
            } else {
                win.set_has_spotlight(false);
            }
        }
    }

    fn refresh_source_forms(&mut self) {
        let overrides = self.db.list_source_overrides().unwrap_or_default();
        let ov_map: HashMap<String, SourceOverride> = overrides
            .into_iter()
            .map(|o| (o.source_id.clone(), o))
            .collect();
        let infos = self
            .worker
            .registry
            .read()
            .map(|r| r.list_infos())
            .unwrap_or_default();

        self.source_forms = infos
            .into_iter()
            .map(|info| {
                let ov = ov_map.get(&info.id);
                SourceFormData {
                    base_url: ov
                        .map(|o| o.base_url.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| info.base_url.clone()),
                    api_url: ov
                        .and_then(|o| o.api_url.clone())
                        .or_else(|| info.api_url.clone())
                        .unwrap_or_default(),
                    cookie: ov.map(|o| o.cookie.clone()).unwrap_or_default(),
                    user_agent: ov.map(|o| o.user_agent.clone()).unwrap_or_default(),
                    enabled: ov.map(|o| o.enabled).unwrap_or(info.enabled),
                    info,
                }
            })
            .collect();

        let all_rows: Vec<SourceRowItem> = self
            .source_forms
            .iter()
            .map(|s| SourceRowItem {
                id: SharedString::from(&s.info.id),
                name: SharedString::from(&s.info.name),
                kind_label: SharedString::from(s.info.kind.label()),
                lang: SharedString::from(&s.info.lang),
                enabled: s.enabled,
            })
            .collect();
        let enabled_rows: Vec<SourceRowItem> = all_rows.iter().filter(|r| r.enabled).cloned().collect();

        self.source_list_model.set_vec(all_rows);
        self.enabled_sources_model.set_vec(enabled_rows);
        if self.selected_source_idx >= self.source_forms.len() {
            self.selected_source_idx = 0;
        }
        self.push_selected_source_fields();
    }

    fn pull_selected_source_fields(&mut self) {
        let Some(win) = self.ui.upgrade() else {
            return;
        };
        if let Some(form) = self.source_forms.get_mut(self.selected_source_idx) {
            form.enabled = win.get_source_form_enabled();
            if form.info.kind != SourceKind::LocalFolder {
                form.base_url = win.get_source_form_base_url().to_string();
                form.api_url = win.get_source_form_api_url().to_string();
                form.cookie = win.get_source_form_cookie().to_string();
                form.user_agent = win.get_source_form_user_agent().to_string();
            }
        }
    }

    fn push_selected_source_fields(&self) {
        let Some(win) = self.ui.upgrade() else {
            return;
        };
        if let Some(form) = self.source_forms.get(self.selected_source_idx) {
            win.set_selected_source_idx(self.selected_source_idx as i32);
            win.set_source_form_id(SharedString::from(&form.info.id));
            win.set_source_form_name(SharedString::from(&form.info.name));
            win.set_source_form_kind(SharedString::from(form.info.kind.label()));
            win.set_source_form_is_local(form.info.kind == SourceKind::LocalFolder);
            win.set_source_form_is_shinigami(matches!(
                form.info.kind,
                SourceKind::ShinigamiApi | SourceKind::NhentaiApi
            ));
            win.set_source_form_enabled(form.enabled);
            win.set_source_form_base_url(SharedString::from(&form.base_url));
            win.set_source_form_api_url(SharedString::from(&form.api_url));
            win.set_source_form_cookie(SharedString::from(&form.cookie));
            win.set_source_form_user_agent(SharedString::from(&form.user_agent));
            win.set_source_test_status(SharedString::default());
        }
    }

    fn save_sources(&mut self) {
        self.pull_selected_source_fields();
        let mut overrides = Vec::new();
        for form in &self.source_forms {
            let ov = SourceOverride {
                source_id: form.info.id.clone(),
                base_url: form.base_url.trim().to_string(),
                api_url: if form.api_url.trim().is_empty() {
                    None
                } else {
                    Some(form.api_url.trim().to_string())
                },
                cookie: form.cookie.trim().to_string(),
                user_agent: form.user_agent.trim().to_string(),
                enabled: form.enabled,
            };
            let _ = self.db.save_source_override(&ov);
            overrides.push(ov);
        }
        self.worker.send(WorkerCommand::ReloadSources {
            overrides,
            local_dir: self.local_dir.clone(),
        });
        if let Some(win) = self.ui.upgrade() {
            win.set_source_banner_msg("Konfigurasi sumber disimpan dan diterapkan.".into());
        }
        self.refresh_source_forms();
    }

    fn test_selected_source(&mut self) {
        self.save_sources();
        if let Some(form) = self.source_forms.get(self.selected_source_idx) {
            if let Some(win) = self.ui.upgrade() {
                win.set_source_testing(true);
                win.set_source_test_status(SharedString::default());
            }
            self.worker.send(WorkerCommand::TestSource {
                source_id: form.info.id.clone(),
            });
        }
    }

    fn trigger_browse(&mut self) {
        let req_id = self.alloc_req_id();
        self.browse_req_id = req_id;
        if let Some(win) = self.ui.upgrade() {
            win.set_browse_status(1);
            win.set_browse_page(self.browse_page as i32);
        }
        self.worker.send(WorkerCommand::Browse {
            request_id: req_id,
            source_id: self.browse_source_id.clone(),
            mode: self.browse_mode,
            query: self.browse_query.clone(),
            page: self.browse_page,
        });
    }

    fn open_detail(&mut self, source_id: String, manga_id: String) {
        if let Some(win) = self.ui.upgrade() {
            let cur = win.get_active_view();
            if cur < 5 {
                self.prev_view = cur;
            }
            win.set_active_view(5);
            win.set_detail_status(1);
        }
        self.detail_source_id = source_id.clone();
        self.detail_manga_id = manga_id.clone();
        self.detail_in_library = self
            .db
            .is_in_library(&source_id, &manga_id)
            .unwrap_or(false);
        self.detail_last_chapter = self
            .db
            .last_read_chapter(&source_id, &manga_id)
            .unwrap_or(None);

        let req_id = self.alloc_req_id();
        self.detail_req_id = req_id;
        self.worker.send(WorkerCommand::LoadDetail {
            request_id: req_id,
            source_id,
            manga_id,
        });
    }

    fn sync_detail_view(&mut self) {
        let Some((detail, _chapters)) = self.detail_data.clone() else {
            return;
        };
        let cover = detail
            .manga
            .cover_url
            .as_deref()
            .and_then(|u| self.request_cover(&detail.manga.source_id, u));

        if let Some(win) = self.ui.upgrade() {
            win.set_detail_status(2);
            win.set_detail_title(SharedString::from(&detail.manga.title));
            let mut parts = vec![format!("Status: {}", detail.status.label())];
            if let Some(a) = &detail.author {
                if !a.trim().is_empty() {
                    parts.push(format!("Penulis: {a}"));
                }
            }
            if let Some(r) = detail.rating {
                parts.push(format!("Skor: {r:.1}"));
            }
            win.set_detail_meta(SharedString::from(parts.join("  |  ")));
            win.set_detail_genres(SharedString::from(detail.genres.join(", ")));
            win.set_detail_description(SharedString::from(
                detail.description.as_deref().unwrap_or(""),
            ));
            win.set_detail_in_library(self.detail_in_library);
            win.set_detail_has_cover(cover.is_some());
            if let Some(img) = cover {
                win.set_detail_cover(img);
            }
            win.set_detail_cta_label(SharedString::from(if self.detail_last_chapter.is_some() {
                "Lanjut Baca"
            } else {
                "Mulai Baca Chapter Awal"
            }));
        }
        self.sync_detail_chapters_model();
    }

    fn sync_detail_chapters_model(&mut self) {
        let Some((_, chapters)) = &self.detail_data else {
            return;
        };
        let mut indices: Vec<usize> = (0..chapters.len()).collect();
        if !self.detail_sort_newest {
            indices.reverse();
        }
        let last_cid = self
            .detail_last_chapter
            .as_ref()
            .map(|(cid, _)| cid.as_str());

        let rows: Vec<ChapterItem> = indices
            .into_iter()
            .map(|idx| {
                let ch = &chapters[idx];
                let short_date: String = ch
                    .published_at
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect();
                ChapterItem {
                    chapter_index: idx as i32,
                    name: SharedString::from(&ch.name),
                    published_at: SharedString::from(short_date),
                    is_last_read: last_cid == Some(ch.chapter_id.as_str()),
                }
            })
            .collect();
        self.detail_chapters_model.set_vec(rows);

        if let Some(win) = self.ui.upgrade() {
            win.set_detail_sort_newest(self.detail_sort_newest);
            win.set_detail_has_cta(!chapters.is_empty());
        }
    }

    fn toggle_detail_library(&mut self) {
        let Some((detail, chapters)) = &self.detail_data else {
            return;
        };
        if self.detail_in_library {
            let _ = self
                .db
                .remove_from_library(&detail.manga.source_id, &detail.manga.manga_id);
            self.detail_in_library = false;
        } else {
            let _ = self.db.upsert_library(detail);
            let _ = self
                .db
                .cache_chapters(&detail.manga.source_id, &detail.manga.manga_id, chapters);
            self.detail_in_library = true;
        }
        if let Some(win) = self.ui.upgrade() {
            win.set_detail_in_library(self.detail_in_library);
        }
        self.refresh_library();
    }

    fn start_detail_cta(&mut self) {
        let Some((detail, chapters)) = self.detail_data.clone() else {
            return;
        };
        if chapters.is_empty() {
            return;
        }
        let target = self
            .detail_last_chapter
            .as_ref()
            .and_then(|(cid, page_idx)| {
                chapters
                    .iter()
                    .position(|c| &c.chapter_id == cid)
                    .map(|idx| (idx, *page_idx))
            })
            .unwrap_or((chapters.len() - 1, 0));

        self.open_reader(detail.manga, chapters, target.0, target.1);
    }

    fn open_reader_from_detail(&mut self, chapter_idx: usize) {
        let Some((detail, chapters)) = self.detail_data.clone() else {
            return;
        };
        let start_page = self
            .detail_last_chapter
            .as_ref()
            .and_then(|(cid, p)| {
                (chapters.get(chapter_idx).map(|c| c.chapter_id.as_str()) == Some(cid.as_str()))
                    .then_some(*p)
            })
            .unwrap_or(0);
        self.open_reader(detail.manga, chapters, chapter_idx, start_page);
    }

    fn open_reader(
        &mut self,
        manga: Manga,
        chapters: Vec<Chapter>,
        chapter_idx: usize,
        start_page: usize,
    ) {
        if chapters.is_empty() || chapter_idx >= chapters.len() {
            return;
        }
        let ch = &chapters[chapter_idx];
        let req_id = self.alloc_req_id();
        self.pages_req_id = req_id;

        if !self.settings.incognito_mode {
            let _ = self.db.record_history(&manga, ch, start_page);
            self.refresh_history();
            self.refresh_library();
        }

        let is_desc =
            chapters.len() >= 2 && chapters[0].number > chapters[chapters.len() - 1].number;
        let has_prev = if is_desc {
            chapter_idx + 1 < chapters.len()
        } else {
            chapter_idx > 0
        };
        let has_next = if is_desc {
            chapter_idx > 0
        } else {
            chapter_idx + 1 < chapters.len()
        };

        let tile_model = Rc::new(VecModel::<TileItem>::default());
        let engine = ReaderEngine::new(
            ch.chapter_id.clone(),
            Vec::new(),
            self.settings.reading_mode,
            self.settings.ram_tile_budget_mb,
        );

        self.reader = Some(ActiveReader {
            manga: manga.clone(),
            chapters: chapters.clone(),
            chapter_idx,
            engine,
            tile_images: HashMap::new(),
            tile_model: tile_model.clone(),
            avail_width: 940.0,
            pending_scroll_page: (start_page > 0).then_some(start_page),
            last_saved_page: Some(start_page),
        });

        if let Some(win) = self.ui.upgrade() {
            win.set_active_view(6);
            win.set_reader_status(1);
            win.set_reader_header(SharedString::from(format!("{}  /  {}", manga.title, ch.name)));
            win.set_reader_single_page(self.settings.reading_mode == ReadingMode::SinglePage);
            win.set_reader_fit_width(false);
            win.set_reader_hud_visible(true);
            win.set_reader_zoom_pct(100);
            win.set_reader_has_prev_ch(has_prev);
            win.set_reader_has_next_ch(has_next);
            win.set_reader_current_page(start_page as i32);
            win.set_reader_total_pages(0);
            win.set_reader_tiles(ModelRc::from(tile_model));
        }

        self.worker.send(WorkerCommand::LoadPages {
            request_id: req_id,
            source_id: manga.source_id,
            chapter_id: ch.chapter_id.clone(),
        });
        self.update_telemetry();
    }

    fn reader_switch_chapter(&mut self, next: bool) {
        let Some(r) = &self.reader else {
            return;
        };
        let is_desc = r.chapters.len() >= 2
            && r.chapters[0].number > r.chapters[r.chapters.len() - 1].number;
        let target = if next {
            if is_desc {
                r.chapter_idx.checked_sub(1)
            } else {
                (r.chapter_idx + 1 < r.chapters.len()).then_some(r.chapter_idx + 1)
            }
        } else if is_desc {
            (r.chapter_idx + 1 < r.chapters.len()).then_some(r.chapter_idx + 1)
        } else {
            r.chapter_idx.checked_sub(1)
        };
        if let Some(idx) = target {
            let manga = r.manga.clone();
            let chapters = r.chapters.clone();
            self.open_reader(manga, chapters, idx, 0);
        }
    }

    fn reader_retry(&mut self) {
        if let Some(r) = &self.reader {
            let manga = r.manga.clone();
            let chapters = r.chapters.clone();
            let idx = r.chapter_idx;
            self.open_reader(manga, chapters, idx, 0);
        }
    }

    fn reader_toggle_mode(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        r.engine.reading_mode = match r.engine.reading_mode {
            ReadingMode::VerticalWebtoon => ReadingMode::SinglePage,
            ReadingMode::SinglePage => ReadingMode::VerticalWebtoon,
        };
        let is_single = r.engine.reading_mode == ReadingMode::SinglePage;
        r.engine.rebuild_layout(r.avail_width);
        self.sync_reader_model_full();
        if let Some(win) = self.ui.upgrade() {
            win.set_reader_single_page(is_single);
            win.set_reader_scroll_request(0.0);
        }
        self.dispatch_viewport_requests();
    }

    fn reader_toggle_fit(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        r.engine.fit_width = !r.engine.fit_width;
        let is_fit = r.engine.fit_width;
        r.engine.rebuild_layout(r.avail_width);
        self.sync_reader_model_full();
        if let Some(win) = self.ui.upgrade() {
            win.set_reader_fit_width(is_fit);
        }
        self.dispatch_viewport_requests();
    }

    fn reader_set_zoom_delta(&mut self, delta: f32) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        r.engine.zoom = (r.engine.zoom + delta).clamp(0.5, 2.2);
        let pct = (r.engine.zoom * 100.0).round() as i32;
        r.engine.rebuild_layout(r.avail_width);
        self.sync_reader_model_full();
        if let Some(win) = self.ui.upgrade() {
            win.set_reader_zoom_pct(pct);
        }
        self.dispatch_viewport_requests();
    }

    fn reader_reset_zoom(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        r.engine.zoom = 1.0;
        r.engine.rebuild_layout(r.avail_width);
        self.sync_reader_model_full();
        if let Some(win) = self.ui.upgrade() {
            win.set_reader_zoom_pct(100);
        }
        self.dispatch_viewport_requests();
    }

    fn reader_step_page(&mut self, delta: i32) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.engine.pages.is_empty() {
            return;
        }
        let total = r.engine.pages.len();
        let next = (r.engine.current_page as i32 + delta).clamp(0, (total - 1) as i32) as usize;
        r.engine.current_page = next;
        if r.engine.reading_mode == ReadingMode::SinglePage {
            r.engine.rebuild_layout(r.avail_width);
            self.sync_reader_model_full();
            if let Some(win) = self.ui.upgrade() {
                win.set_reader_scroll_request(0.0);
                win.set_reader_current_page(next as i32);
            }
        } else if let Some(y) = r.engine.page_start_y(next) {
            if let Some(win) = self.ui.upgrade() {
                win.set_reader_scroll_request(y);
            }
        }
        self.persist_reader_page();
        self.dispatch_viewport_requests();
    }

    fn on_reader_viewport_changed(&mut self, scroll_y: f32, view_h: f32, view_w: f32) {
        let width_changed = {
            let Some(r) = self.reader.as_mut() else {
                return;
            };
            r.engine.last_scroll_y = (scroll_y - 74.0).max(0.0);
            r.engine.last_view_h = view_h.max(100.0);
            let changed = (view_w - r.avail_width).abs() > 8.0 && view_w > 100.0;
            if changed {
                r.avail_width = view_w;
                r.engine.rebuild_layout(view_w);
            }
            changed
        };
        if width_changed {
            self.sync_reader_model_full();
        }
        self.dispatch_viewport_requests();
    }

    fn sync_reader_model_full(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let items: Vec<TileItem> = r
            .engine
            .slots
            .iter()
            .map(|slot| {
                let img = r
                    .tile_images
                    .get(&(slot.page_index, slot.tile_index))
                    .cloned();
                slot_to_item(slot, img)
            })
            .collect();
        r.tile_model.set_vec(items);
        if let Some(win) = self.ui.upgrade() {
            win.set_reader_total_height(r.engine.total_height);
            win.set_reader_content_width(r.engine.content_width);
            win.set_reader_total_pages(r.engine.pages.len() as i32);
            win.set_reader_current_page(r.engine.current_page as i32);
        }
    }

    fn dispatch_viewport_requests(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.engine.pages.is_empty() {
            return;
        }
        let scroll_y = r.engine.last_scroll_y;
        let view_h = r.engine.last_view_h;
        let (requests, evicted) = r.engine.update_viewport(scroll_y, view_h);

        // Apply evictions to tile_images + VecModel rows (only off-screen tiles!)
        for idx in evicted {
            if let Some(slot) = r.engine.slots.get(idx) {
                r.tile_images.remove(&(slot.page_index, slot.tile_index));
                r.tile_model.set_row_data(idx, slot_to_item(slot, None));
            }
        }

        let source_id = r.manga.source_id.clone();
        let chapter_id = r.engine.chapter_id.clone();
        let cur_page = r.engine.current_page;
        let incognito = self.settings.incognito_mode;

        for req in requests {
            match req {
                TileRequest::PreparePageAndTile {
                    page_index,
                    tile_index,
                } => {
                    if let Some(page) = r.engine.pages.get(page_index) {
                        // Mark matching row loading visually
                        if let Some(idx) = r
                            .engine
                            .slots
                            .iter()
                            .position(|s| s.page_index == page_index && s.tile_index == tile_index)
                        {
                            r.tile_model
                                .set_row_data(idx, slot_to_item(&r.engine.slots[idx], None));
                        }
                        self.worker.send(WorkerCommand::PreparePageAndTile {
                            chapter_id: chapter_id.clone(),
                            page_index,
                            tile_index,
                            source_id: source_id.clone(),
                            url: page.image_url.clone(),
                            referer: page.referer.clone(),
                            incognito,
                        });
                    }
                }
                TileRequest::LoadCachedTile {
                    page_index,
                    tile_index,
                } => {
                    if let (Some(page), Some(manifest)) = (
                        r.engine.pages.get(page_index),
                        r.engine.manifests.get(&page_index).cloned(),
                    ) {
                        if let Some(idx) = r
                            .engine
                            .slots
                            .iter()
                            .position(|s| s.page_index == page_index && s.tile_index == tile_index)
                        {
                            r.tile_model
                                .set_row_data(idx, slot_to_item(&r.engine.slots[idx], None));
                        }
                        self.worker.send(WorkerCommand::LoadCachedTile {
                            chapter_id: chapter_id.clone(),
                            page_index,
                            tile_index,
                            url: page.image_url.clone(),
                            manifest,
                            incognito,
                        });
                    }
                }
            }
        }

        if let Some(win) = self.ui.upgrade() {
            win.set_reader_current_page(cur_page as i32);
        }
        self.persist_reader_page();
    }

    fn persist_reader_page(&mut self) {
        if self.settings.incognito_mode {
            return;
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let cur = r.engine.current_page;
        if r.last_saved_page != Some(cur) {
            if let Some(ch) = r.chapters.get(r.chapter_idx) {
                let _ = self.db.record_history(&r.manga, ch, cur);
                r.last_saved_page = Some(cur);
            }
        }
    }

    fn request_cover(&mut self, source_id: &str, url: &str) -> Option<Image> {
        let key = format!("{source_id}::{url}");
        if let Some(img) = self.cover_cache.get(&key) {
            return Some(img.clone());
        }
        if !self.failed_covers.contains(&key)
            && !self.in_flight_covers.contains(&key)
            && self.in_flight_covers.len() < 6
        {
            self.in_flight_covers.insert(key.clone());
            self.worker.send(WorkerCommand::FetchCover {
                key,
                source_id: source_id.to_string(),
                url: url.to_string(),
                incognito: self.settings.incognito_mode,
            });
        }
        None
    }

    fn handle_worker_event(&mut self, ev: WorkerEvent) {
        match ev {
            WorkerEvent::BrowseResult { request_id, result } => {
                if request_id != self.browse_req_id {
                    return;
                }
                let Some(win) = self.ui.upgrade() else {
                    return;
                };
                match result {
                    Ok(MangaPage { items, has_next }) => {
                        self.browse_items_raw = items.clone();
                        let mut cards = Vec::with_capacity(items.len());
                        for m in &items {
                            let cover = m
                                .cover_url
                                .as_deref()
                                .and_then(|u| self.request_cover(&m.source_id, u));
                            let has_cover = cover.is_some();
                            let badge = m
                                .latest_chapter
                                .as_deref()
                                .map(|c| format!("Ch. {c}"))
                                .unwrap_or_default();
                            cards.push(MangaCardItem {
                                source_id: SharedString::from(&m.source_id),
                                manga_id: SharedString::from(&m.manga_id),
                                title: SharedString::from(&m.title),
                                subtitle: SharedString::from(&m.source_id),
                                badge_text: SharedString::from(badge),
                                cover: cover.unwrap_or_default(),
                                has_cover,
                            });
                        }
                        self.browse_model.set_vec(cards);
                        win.set_browse_has_next(has_next);
                        win.set_browse_status(2);
                    }
                    Err(err) => {
                        win.set_browse_error(SharedString::from(err));
                        win.set_browse_status(3);
                    }
                }
            }
            WorkerEvent::DetailResult { request_id, result } => {
                if request_id != self.detail_req_id {
                    return;
                }
                match result {
                    Ok((detail, chapters)) => {
                        if !self.settings.incognito_mode || self.detail_in_library {
                            let _ = self.db.cache_chapters(
                                &detail.manga.source_id,
                                &detail.manga.manga_id,
                                &chapters,
                            );
                        }
                        if self.detail_in_library {
                            let _ = self.db.upsert_library(&detail);
                            self.refresh_library();
                        }
                        self.detail_data = Some((detail, chapters));
                        self.sync_detail_view();
                    }
                    Err(err) => {
                        let cached = self
                            .db
                            .get_cached_chapters(&self.detail_source_id, &self.detail_manga_id)
                            .unwrap_or_default();
                        if let Some(lib) = self.library_entries.iter().find(|l| {
                            l.manga.source_id == self.detail_source_id
                                && l.manga.manga_id == self.detail_manga_id
                        }) {
                            if !cached.is_empty() {
                                let detail = MangaDetail {
                                    manga: lib.manga.clone(),
                                    author: lib.author.clone(),
                                    artist: lib.artist.clone(),
                                    status: lib.status,
                                    description: lib.description.clone(),
                                    genres: lib.genres.clone(),
                                    rating: None,
                                };
                                self.detail_data = Some((detail, cached));
                                self.sync_detail_view();
                                return;
                            }
                        }
                        if let Some(win) = self.ui.upgrade() {
                            win.set_detail_error(SharedString::from(err));
                            win.set_detail_status(3);
                        }
                    }
                }
            }
            WorkerEvent::PagesResult {
                request_id,
                chapter_id,
                result,
            } => {
                if request_id != self.pages_req_id {
                    return;
                }
                let Some(r) = self.reader.as_mut() else {
                    return;
                };
                if r.engine.chapter_id != chapter_id {
                    return;
                }
                match result {
                    Ok(pages) => {
                        let prev_fit = r.engine.fit_width;
                        r.engine = ReaderEngine::new(
                            chapter_id,
                            pages,
                            r.engine.reading_mode,
                            self.settings.ram_tile_budget_mb,
                        );
                        r.engine.fit_width = prev_fit;
                        r.engine.zoom = 1.0;
                        r.engine.rebuild_layout(r.avail_width);
                        let jump_y = r
                            .pending_scroll_page
                            .take()
                            .and_then(|p| {
                                r.engine.current_page = p.min(r.engine.pages.len().saturating_sub(1));
                                r.engine.page_start_y(r.engine.current_page)
                            })
                            .unwrap_or(0.0);
                        self.sync_reader_model_full();
                        if let Some(win) = self.ui.upgrade() {
                            win.set_reader_status(2);
                            win.set_reader_scroll_request(jump_y);
                        }
                        self.dispatch_viewport_requests();
                    }
                    Err(err) => {
                        if let Some(win) = self.ui.upgrade() {
                            win.set_reader_error(SharedString::from(err));
                            win.set_reader_status(3);
                        }
                    }
                }
            }
            WorkerEvent::CoverResult { key, result } => {
                self.in_flight_covers.remove(&key);
                match result {
                    Ok(tile) => {
                        let byte_size = tile.byte_size();
                        let img = rgb_tile_to_slint_image(&tile);
                        self.cover_cache.insert(key.clone(), img.clone(), byte_size);
                        self.patch_matching_covers(&key, img);
                    }
                    Err(_) => {
                        self.failed_covers.insert(key);
                    }
                }
            }
            WorkerEvent::PageManifestAndTileResult {
                chapter_id,
                page_index,
                tile_index,
                result,
            } => {
                let Some(r) = self.reader.as_mut() else {
                    return;
                };
                if r.engine.chapter_id != chapter_id {
                    return;
                }
                match result {
                    Ok((manifest, tile)) => {
                        let img = rgb_tile_to_slint_image(&tile);
                        let byte_size = tile.byte_size();
                        let need_rebuild = !r.engine.manifests.contains_key(&page_index);
                        r.engine.manifests.insert(page_index, manifest);
                        r.tile_images.insert((page_index, tile.tile_index), img);

                        if need_rebuild {
                            r.engine.rebuild_layout(r.avail_width);
                            r.engine.mark_tile_loaded(page_index, tile.tile_index, byte_size);
                            self.sync_reader_model_full();
                        } else if let Some(row_idx) =
                            r.engine.mark_tile_loaded(page_index, tile.tile_index, byte_size)
                        {
                            let slot = &r.engine.slots[row_idx];
                            let img_ref = r.tile_images.get(&(page_index, tile.tile_index)).cloned();
                            r.tile_model.set_row_data(row_idx, slot_to_item(slot, img_ref));
                        }
                        // Request any remaining visible tiles of this newly-manifested page!
                        self.dispatch_viewport_requests();
                    }
                    Err(err) => {
                        if let Some(row_idx) = r.engine.mark_tile_error(page_index, tile_index, err) {
                            let slot = &r.engine.slots[row_idx];
                            r.tile_model.set_row_data(row_idx, slot_to_item(slot, None));
                        }
                    }
                }
            }
            WorkerEvent::SingleTileResult {
                chapter_id,
                page_index,
                tile_index,
                result,
            } => {
                let Some(r) = self.reader.as_mut() else {
                    return;
                };
                if r.engine.chapter_id != chapter_id {
                    return;
                }
                match result {
                    Ok(tile) => {
                        let img = rgb_tile_to_slint_image(&tile);
                        let byte_size = tile.byte_size();
                        r.tile_images.insert((page_index, tile_index), img.clone());
                        if let Some(row_idx) = r.engine.mark_tile_loaded(page_index, tile_index, byte_size)
                        {
                            let slot = &r.engine.slots[row_idx];
                            r.tile_model.set_row_data(row_idx, slot_to_item(slot, Some(img)));
                        }
                    }
                    Err(err) => {
                        if let Some(row_idx) = r.engine.mark_tile_error(page_index, tile_index, err) {
                            let slot = &r.engine.slots[row_idx];
                            r.tile_model.set_row_data(row_idx, slot_to_item(slot, None));
                        }
                    }
                }
            }
            WorkerEvent::SourceTestResult { source_id, result } => {
                let is_selected = self
                    .source_forms
                    .get(self.selected_source_idx)
                    .map(|f| f.info.id == source_id)
                    .unwrap_or(false);
                if is_selected {
                    if let Some(win) = self.ui.upgrade() {
                        win.set_source_testing(false);
                        match result {
                            Ok((count, ms)) => {
                                win.set_source_test_is_error(false);
                                win.set_source_test_status(SharedString::from(format!(
                                    "Terhubung: {count} komik ditemukan ({ms} ms)"
                                )));
                            }
                            Err(err) => {
                                win.set_source_test_is_error(true);
                                win.set_source_test_status(SharedString::from(err));
                            }
                        }
                    }
                }
            }
        }
    }

    fn patch_matching_covers(&mut self, key: &str, img: Image) {
        // Patch Browse grid rows
        for (idx, m) in self.browse_items_raw.iter().enumerate() {
            if let Some(u) = &m.cover_url {
                if format!("{}::{}", m.source_id, u) == key {
                    if let Some(mut row) = self.browse_model.row_data(idx) {
                        row.cover = img.clone();
                        row.has_cover = true;
                        self.browse_model.set_row_data(idx, row);
                    }
                }
            }
        }
        // Patch Library grid rows
        for idx in 0..self.library_model.row_count() {
            if let Some(mut row) = self.library_model.row_data(idx) {
                if let Some(entry) = self.library_entries.iter().find(|e| {
                    e.manga.source_id == row.source_id.as_str()
                        && e.manga.manga_id == row.manga_id.as_str()
                }) {
                    if let Some(u) = &entry.manga.cover_url {
                        if format!("{}::{}", entry.manga.source_id, u) == key {
                            row.cover = img.clone();
                            row.has_cover = true;
                            self.library_model.set_row_data(idx, row);
                        }
                    }
                }
            }
        }
        // Patch Detail cover if open
        if let Some((detail, _)) = &self.detail_data {
            if let Some(u) = &detail.manga.cover_url {
                if format!("{}::{}", detail.manga.source_id, u) == key {
                    if let Some(win) = self.ui.upgrade() {
                        win.set_detail_cover(img.clone());
                        win.set_detail_has_cover(true);
                    }
                }
            }
        }
        // Patch Spotlight cover if matching latest history item
        if let Some(latest) = self.history_entries.first() {
            if let Some(u) = &latest.cover_url {
                if format!("{}::{}", latest.source_id, u) == key {
                    if let Some(win) = self.ui.upgrade() {
                        win.set_spotlight_cover(img);
                        win.set_spotlight_has_cover(true);
                    }
                }
            }
        }
    }
}

fn slot_to_item(slot: &crate::reader_engine::TileSlot, img: Option<Image>) -> TileItem {
    TileItem {
        page_index: slot.page_index as i32,
        tile_index: slot.tile_index as i32,
        y_offset: slot.y_offset,
        width: slot.width,
        height: slot.height,
        loaded: slot.loaded && img.is_some(),
        loading: slot.loading,
        error_text: SharedString::from(&slot.error_text),
        image: img.unwrap_or_default(),
    }
}

fn rgb_tile_to_slint_image(tile: &RgbTile) -> Image {
    let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(tile.width, tile.height);
    let dst = buf.make_mut_bytes();
    let copy_len = dst.len().min(tile.rgb.len());
    dst[..copy_len].copy_from_slice(&tile.rgb[..copy_len]);
    Image::from_rgb8(buf)
}

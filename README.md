# Komirs

Aplikasi pembaca komik desktop Windows 11 yang ditulis sepenuhnya dalam bahasa Rust (`Slint` software renderer), terinspirasi oleh Mihon dengan fokus pada efisiensi RAM rendah (~50-65 MB) dan tampilan NOVA GLASS.

## Fitur Utama

- **9 Sumber Komik Aktif + Ekstensi Opsional + Komik Lokal:**
  - **Shinigami** (`api.shinigami.io`), **VoraToon** (`voratoon.co`), **BacaKomik**, **Kiryuu**, **Komiku**, **KomikIndo**, **BuonDua**, **CosplayTele**, dan **CosplayRule34** melalui folder `extensions/`.
  - Tersedia pula ekstensi opsional **nhentai** (`extensions/nhentai.toml`, nonaktif secara *default* karena konten 18+, menggunakan REST JSON API v2 resmi; dapat diaktifkan lewat tab **Sumber**).
  - Mendukung pembacaan arsip `.cbz` dan folder gambar lokal.
- **Mode Samaran & Hapus Riwayat:**
  - **Mode Samaran** dapat diaktifkan lewat **Sidebar** atau **Pengaturan**: tidak merekam riwayat baca dan memakai cache sementara `cache/incognito` yang dibersihkan saat dimatikan, mulai, maupun keluar aplikasi.
  - **Hapus Riwayat** mendukung penghapusan per item maupun hapus semua riwayat sekaligus dari tab **Riwayat** dan **Pengaturan**.
- **Impor Backup Mihon / Tachiyomi (`.tachibk`):**
  - Parser Gzip + Protobuf murni Rust tanpa dependensi eksternal berat.
  - Mengimpor koleksi Pustaka, kategori, dan riwayat baca terakhir dalam satu transaksi SQLite dengan normalisasi sumber otomatis.
- **Sangat Hemat RAM:**
  - Memakai Slint `winit-software` renderer (0 GPU driver ICD DLL), allocator `mimalloc`, dan Tokio 2-thread runtime.
  - Mesin pembaca per-tile `1024px` lossless (`RGB8`) dengan *pinned viewport eviction* dan paginasi Pustaka (24 komik/halaman) sehingga koleksi ratusan judul tetap ringan.
- **UI NOVA GLASS & Floating Reader HUD:**
  - Mode Terang NOVA GLASS sebagai default (dilengkapi tombol toggle ke Dark Frost).
  - Mode baca Vertikal (Webtoon) dan Halaman Tunggal, zoom, navigasi keyboard (`H` untuk menyembunyikan HUD, `Esc`, `J`/`K`/panah, `+`/`-`/`0`).

## Struktur Workspace

- `crates/komirs-core`: Model data, trait `ComicSource`, HTTP client `reqwest`, dan pemantau memori Win32.
- `crates/komirs-db`: Penyimpanan SQLite WAL (`library`, `reading_history`, `chapters_cache`, `source_overrides`, `app_settings`) dan decoder `.tachibk`.
- `crates/komirs-sources`: Implementasi sumber Shinigami API, VoraToon RSC, nhentai API v2, CosplayRule34 API/HTML, parser HTML deklaratif TOML, dan sumber lokal `.cbz`/folder.
- `crates/komirs-image`: Cache disk terkompresi dan pemotong tile `1024px` lossless dengan batas memori ketat.
- `crates/komirs-app`: Aplikasi GUI Slint (`Komirs.exe`), controller, background worker, dan `ReaderEngine`.
- `extensions/`: Definisi sumber komik `.toml` yang dapat ditambah atau disesuaikan langsung.

## Cara Build & Menjalankan (Windows 11)

Pastikan Rust MSVC (`stable-x86_64-pc-windows-msvc`) dan Windows SDK / Visual Studio Build Tools (`link.exe`, `rc.exe`) tersedia:

```powershell
# Jalankan seluruh unit test
cargo test --workspace

# Build binary release
cargo build --release

# Jalankan aplikasi
.\target\release\Komirs.exe
```

Opsi CLI tambahan:

```powershell
# Uji live koneksi Shinigami, VoraToon, dan decoder gambar
.\target\release\Komirs.exe --self-test

# Uji live 4 ekstensi HTML deklaratif (BacaKomik, Kiryuu, Komiku, KomikIndo)
.\target\release\Komirs.exe --test-extensions

# Uji live ekstensi nhentai API v2
.\target\release\Komirs.exe --test-nhentai

# Uji live ekstensi BuonDua, CosplayTele, dan CosplayRule34
.\target\release\Komirs.exe --test-cosplay

# Impor backup .tachibk langsung lewat CLI
.\target\release\Komirs.exe --import-tachibk path\ke\backup.tachibk
```

## Menambah Ekstensi Sumber

Tambahkan file `.toml` baru di folder `extensions/` (lihat [mangastream_example.toml](extensions/mangastream_example.toml) sebagai templat) atau ubah domain/cookie/user-agent langsung dari tab **Sumber** di dalam aplikasi.

## Lisensi & Hak Cipta

Hak Cipta By Rian Baga. Dirilis di bawah lisensi [MIT](LICENSE).

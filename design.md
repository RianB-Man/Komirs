# NOVA GLASS Design Specification (Extracted via antislop-pixel)

## 1. Metadata & Preflight

| Field | Value |
|---|---|
| Source | Uploaded reference screenshot (`media_1797404513111_b894b10b.png`, NOVA GLASS) |
| Preflight | `PASS` (no scrollbar trimmed, `576x1024px`) |
| Canvas | `576x1024px` |
| Machine DSF | `1.0` (`AppliedDPI / 96.0`) |
| Measurement Data | `.antislop-pixel/spec_data.json` |
| Deviations | `scipy`, `playwright`, `pytesseract`, and `winrt` are not installed; block/color sampling and WCAG contrast ratios were measured directly via Pillow + NumPy from `.antislop-pixel/ref.png`, and typography scale ratios are visually observed proportionally from the `576x1024px` canvas without automated OCR. |
| Visual Direction | Icy cool frosted-glass aesthetic on pale periwinkle-white canvas (`#f6f9ff` to `#f0f4fe`), deep slate ink (`#2d3a44` to `#5a6370`), specular rim highlights (`#f7faff`), soft blue-grey ambient elevation (`#e1e8f2`), and violet-blue-to-cyan gradient accents (`#89a4f7` -> `#72b6f0` -> `#84d0f6`). |

---

## 2. Measured CSS Custom Properties (`:root`)

Only tokens directly measured in `.antislop-pixel/spec_data.json` are emitted below:

```css
:root {
  /* Measured Canvas & Frosted Surfaces */
  --color-bg-top: #f6f9ff;
  --color-bg-mid: #f2f7fd;
  --color-bg-bottom: #f0f4fe;
  --color-glass-hero: #f4f7fd;
  --color-glass-tray: #ebf4fc;
  --color-glass-card: #ebf3fc;
  --color-glass-stats: #eaf0fb;
  --color-glass-bento: #ebf3fd;
  --color-glass-footer: #f1f7fd;
  --color-surface-contact: #eef6fe;
  --color-surface-tile: #f1feff;
  --color-surface-pill: #eef4fb;
  --color-surface-secondary-btn: #eff4fc;
  --color-surface-chip: #eef5fd;
  --color-media-dark-frame: #0a213b;

  /* Measured Borders, Catchlights & Elevation Shadow */
  --color-glass-highlight-rim: #f7faff;
  --color-glass-top-sheen: #f6fafd;
  --color-divider-hairline: #dadee9;
  --color-ambient-shadow-cool: #e1e8f2;

  /* Measured Text & Ink Tokens */
  --color-ink-heading-strong: #2d3a44;
  --color-ink-kpi: #344452;
  --color-ink-title: #5a6370;
  --color-ink-secondary-cta: #5e697b;
  --color-ink-pill: #626a75;
  --color-ink-subtitle: #6a727c;
  --color-ink-body: #7d858f;
  --color-ink-label: #86929e;
  --color-ink-eyebrow: #878e97;
  --color-ink-contact-muted: #8f9aa3;
  --color-ink-desc: #9098a0;
  --color-ink-chip: #a8b0b8;
  --color-ink-copyright: #b7bec9;

  /* Measured Accent & Gradient Tokens */
  --color-accent-left: #89a4f7;
  --color-accent-mid: #72b6f0;
  --color-accent-right: #84d0f6;
  --color-accent-cta-fg: #bbefff;
  --color-accent-bar-left: #9cc5e0;
  --color-accent-bar-right: #98c5dd;
  --color-accent-bar-track: #e1eaf1;
  --color-accent-status-dot: #a3c7d3;
  --color-accent-star: #8a97a7;

  /* Measured Geometry (576x1024px reference proportions) */
  --radius-pill-hero: 13px;
  --radius-pill-footer: 10px;
}
```

---

## 3. Color Palette & WCAG 2.1 Contrast Verification

Measured directly against the sampled element patches in `.antislop-pixel/spec_data.json`:

| Pair | Foreground | Background | Ratio | WCAG Status (Normal Text 4.5:1) |
|---|---|---|---|---|
| Footer heading on footer tray | `#2d3a44` | `#f1f7fd` | `10.81:1` | PASS (AAA) |
| Stats KPI on stats card | `#344452` | `#eaf0fb` | `8.76:1` | PASS (AAA) |
| Case study title on card | `#5a6370` | `#ebf3fc` | `5.43:1` | PASS (AA) |
| Secondary CTA label on frosted fill | `#5e697b` | `#eff4fc` | `5.03:1` | PASS (AA) |
| Hero subtitle on hero glass | `#6a727c` | `#f4f7fd` | `4.54:1` | PASS (AA) |
| Hero body copy on hero glass | `#7d858f` | `#f4f7fd` | `3.48:1` | BELOW AA (needs `#545e6b` or darker when adapted) |
| Stats label on stats card | `#86929e` | `#eaf0fb` | `2.77:1` | BELOW AA (use `#546170` for readable UI labels) |
| Contact details on contact card | `#8f9aa3` | `#eef6fe` | `2.63:1` | BELOW AA |
| Case description on card | `#9098a0` | `#ebf3fc` | `2.61:1` | BELOW AA |
| Tag chip text on tag chip | `#a8b0b8` | `#eef5fd` | `2.00:1` | BELOW AA |
| Primary CTA text on left stop | `#bbefff` | `#89a4f7` | `1.94:1` | BELOW AA (requires dark ink `#142235` or deeper accent fill) |
| Primary CTA text on mid stop | `#bbefff` | `#72b6f0` | `1.75:1` | BELOW AA |
| Primary CTA text on right stop | `#bbefff` | `#84d0f6` | `1.37:1` | BELOW AA |
| Copyright text on bottom canvas | `#b7bec9` | `#f0f4fe` | `1.70:1` | BELOW AA |

Contrast takeaway: Dark headings (`#2d3a44`, `#344452`, `#5a6370`) pass WCAG AA/AAA cleanly on the icy frost surfaces, whereas muted labels (`#86929e` to `#a8b0b8`) and light cyan CTA text (`#bbefff`) on bright `#89a4f7 -> #84d0f6` pills fall below `4.5:1`. When translating into KomiRs desktop UI controls, body/muted metadata and primary CTA foregrounds should be adjusted to preserve `>= 4.5:1` legibility.

---

## 4. Frosted Glass, Borders & Elevation Spec

Observed directly from `ref.png`:

1. **Canvas Backdrop**: Cool vertical atmospheric frost gradient (`#f6f9ff` top -> `#f2f7fd` mid -> `#f0f4fe` bottom).
2. **Translucent Frosted Shells**: Pale icy fills (`#f4f7fd` hero shell, `#eaf0fb` KPI strip, `#ebf4fc` / `#ebf3fc` showcase trays and cards) separated from the canvas primarily by a **bright specular top/edge catchlight** (`#f7faff` to `#f6fafd`) and soft **cool blue-grey ambient lower shadow** (`#e1e8f2`).
3. **Hairline Internal Dividers**: Vertical `1px` cool dividers inside the KPI strip (`#dadee9`) instead of heavy grid boxes.
4. **Slint 1.19 Software Renderer Note**: KomiRs uses `SLINT_BACKEND=winit-software` (zero GPU driver DLLs, ~40-55 MB RAM) which does not implement real-time `backdrop-filter: blur`. In Slint, this NOVA GLASS surface is rendered with layered translucent `@linear-gradient(...)` fills, crisp `1px` specular `@linear-gradient` border catchlights, and selective `drop-shadow-blur` only on elevated floating shells (never on dense scrollable cover grids, keeping CPU scrolling smooth).

---

## 5. Typography, Proportions & Component Patterns

- **Typeface**: Geometric grotesk sans-serif throughout (tall, open apertures, uppercase micro-eyebrows with letter-spacing, tabular figures for KPI counters `5+`, `40+`, `25+`, `18`). Maps cleanly to Windows system UI sans (`software-renderer-systemfonts`) in KomiRs without bundling font files.
- **Measured Button Geometry (`576x1024px`)**:
  - Hero primary CTA (`VIEW WORK`): `101x26px`, pill radius `13px`, horizontal gradient `#89a4f7` -> `#72b6f0` -> `#84d0f6`.
  - Footer primary CTA (`GET IN TOUCH`): `86x20px`, pill radius `10px`, horizontal gradient `#8facf2` -> `#71b5f3` -> `#81d4f2`.
  - Secondary CTA (`DOWNLOAD CV`): frosted surface `#eff4fc`, specular top border `#f7faff`, slate ink `#5e697b`.
- **Measured Progress Bar Geometry (`SKILLS & EXPERTISE`)**:
  - Fill bar (`111px` span in sample), gradient `#9cc5e0` -> `#98c5dd` over cool track `#e1eaf1`.
- **Visual Component Rhythm in Reference**:
  - Section outer glass trays with larger outer corner radius enclosing inner cards (`01`/`02`/`03`), where cover/media thumbnails use deep slate-navy dark frames (`#0a213b`) that anchor artwork contrast against the bright icy UI.
  - Status pill (`AVAILABLE FOR FREELANCE`) using `#eef4fb` fill and muted cyan dot (`#a3c7d3`).
  - Tech grid tiles using bright frosted ice (`#f1feff`) inside `#ebf3fd` bento container.

---

## 6. KomiRs Structure-Preserving Mapping (Redesign Route)

Strict constraint: **Do NOT alter KomiRs's UI structure, views, navigation layout, or `ReaderEngine`.** Only palette tokens, gradients, borders, button styling, and theme properties in `crates/komirs-app/ui/theme.slint`, `ui/widgets.slint`, and styling bindings in `ui/app.slint` map onto the existing hierarchy:

| Existing KomiRs Element | Structure Status | Token / Visual Mapping from NOVA GLASS |
|---|---|---|
| Window & Workspace Canvas | Unchanged | Vertical icy frost canvas `#f6f9ff -> #f2f7fd -> #f0f4fe` (Light) + companion Deep Glacier Frost dark mode (`#0d121c -> #111827`) so existing theme toggle works |
| Left Navigation Rail (`Pustaka`, `Jelajah`, `Riwayat`, `Sumber`, `Pengaturan`) | Unchanged | Frosted glass gradient using `#f4f7fd` / `#eef4fb` with specular top/right rim `#f7faff` and cool elevation shadow `#e1e8f2` |
| Pustaka Spotlight & Comic Cards | Unchanged | Clean cards (`#ebf3fc` / `#ffffff`) with specular borders `#f7faff` / `#dadee9` and crisp dark artwork inset `#0a213b` behind covers |
| Detail Header, Chapter Rows, Search Inputs | Unchanged | `#eef6fe` / `#eef5fd` frosted surface tokens with `#dadee9` hairlines and `#2d3a44` / `#5a6370` slate ink |
| Primary Actions (`Lanjut Baca`, `Baca`, `Tambahkan`, `Simpan`) | Unchanged | Pending R-37 decision below: either NOVA GLASS violet-cyan gradient pill OR antislop solid single-hue ice-blue CTA |
| Floating Reader Control HUD & Progress Bar | Unchanged | Frosted glass capsule HUD + `#9cc5e0 -> #98c5dd` progress fill over `#e1eaf1` track |

---

## 7. Anti-Slop Conflict Checklist (R-37)

Applying the uploaded NOVA GLASS reference directly collides with four rules in active `antislop` + `antislop-ui` (`during` mode):

1. **`R-01` (No blue-to-purple / cyan gradient accents)**: Primary CTA buttons (`VIEW WORK`, `GET IN TOUCH`) use a multi-stop `#89a4f7 -> #72b6f0 -> #84d0f6` periwinkle-violet-to-cyan gradient.
2. **`R-10` (Glassmorphism dose cap of 1-2 elements)**: NOVA GLASS wraps nearly every section tray, card, badge, and contact tile in frosted glass (`~8+` glass zones), exceeding the strict 1-2 element cap (currently Sidebar + Floating Reader HUD in KomiRs).
3. **`R-11` (No pill buttons `9999px`)**: Hero and Footer CTAs and status badges use full pill radii (`h / 2`).
4. **`R-04` & `R-08` (No sparkle icons or directional button arrows)**: Section eyebrows lead with 4-point star/sparkle icons (`#8a97a7`), and primary CTA labels include trailing arrows (`->` / download icon).

Additionally, per Section 3 WCAG measurements, primary white/cyan CTA text (`#bbefff`) on bright `#89a4f7 -> #84d0f6` and ultra-muted secondary text (`#9098a0`, `#a8b0b8`) fall below `4.5:1` contrast and should be darkened to `#15243b` (CTA text) and `#556170` (body/secondary labels) for comfortable reading in KomiRs.

**User Decision Recorded (R-37):** User confirmed **Opsi 1 (Setia Referensi NOVA GLASS)** with **Mode Terang NOVA GLASS** as the default startup theme (companion Dark Frost toggle retained). All 4 stylistic deviations above (`R-01`, `R-10`, `R-11`, `R-04`/`R-08`) are explicitly user-approved while keeping WCAG AA contrast (`#102038` on bright gradient CTAs, `#2D3A44` / `#556170` on frost surfaces) and KomiRs's unchanged UI structure.

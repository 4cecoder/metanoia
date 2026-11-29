# Metanoia 2027 design system — "Tokyo Night Glass"

A modified Tokyo Night theme: deeper navy base, cyan/teal accents, warm gold for scripture emphasis, and real liquid-glass surfaces over a live fluid field. One source of truth: `rust/apps/metanoia-ui/src/tokens.rs`. Android Compose mirrors these values in `ui/theme/` (generated later from the same table).

## Color tokens

| Token | Dark (default) | Light ("Day") | Use |
| --- | --- | --- | --- |
| `bg.deep` | `#0b0d1a` | `#e9ecf5` | window background under the fluid field |
| `bg.base` | `#11131f` | `#f4f6fb` | non-glass surfaces |
| `glass.fill` | `rgba(26,28,44,0.55)` | `rgba(255,255,255,0.55)` | glass panel tint |
| `glass.edge` | `rgba(125,207,255,0.28)` | `rgba(42,96,160,0.22)` | 1px rim light |
| `glass.shadow` | `rgba(0,0,0,0.45)` | `rgba(30,40,80,0.18)` | soft drop shadow |
| `fg.primary` | `#c8d3f5` | `#1f2335` | body text |
| `fg.scripture` | `#e4e8ff` | `#14182a` | verse text (higher contrast) |
| `fg.muted` | `#7a83b0` | `#5a6283` | secondary text, verse numbers |
| `accent` | `#7dcfff` | `#1d7fbf` | primary actions, focus ring |
| `accent.teal` | `#4fd6be` | `#118c7e` | success, playing/narration |
| `accent.blue` | `#82aaff` | `#3a64c8` | links, selection |
| `gold` | `#e0af68` | `#a8741a` | highlights, Strong's numbers, emphasis |
| `danger` | `#ff757f` | `#c53b49` | errors, destructive |
| `selection` | `rgba(130,170,255,0.18)` | `rgba(58,100,200,0.14)` | selected verse |

Highlight palette (user highlights): gold, teal, blue, rose `#ff9e9e`, sage `#a9dc76`. Keep purple out of chrome.

## Type

- UI: **Inter** (bundled, OFL), sizes 12 / 13 / 15 / 18 / 24 / 32.
- Scripture: **Literata** (bundled, OFL), default 19 px, line height 1.55, max line length 72ch, centered reading column.
- Original languages: **SBL Hebrew**/**Gentium Plus** equivalents under OFL (Noto Serif Hebrew, Noto Serif for Greek polytonic); RTL handled for Hebrew interlinear.
- Numbers: tabular figures for verse numbers and stats.

## Shape, spacing, motion

- Radius 14 (panels), 10 (controls), 999 (pills). Spacing scale 4/8/12/16/24/32.
- Motion 160 ms ease-out for UI; respect `settings.reduce_motion` (disables fluid stirring and transitions, keeps static frosted glass).
- Focus: 2 px `accent` ring, always visible for keyboard focus.

## Liquid glass (`rust/apps/metanoia-glass`)

Rendered in wgpu through an `egui_wgpu` paint callback that draws the full-window background before egui's panels:

1. **Fluid field**: 2-D incompressible Navier–Stokes, the Stam "stable fluids" method, on GPU compute (WGSL) at about 1/4 window resolution (max 384×240), using ping-pong `rgba16float` textures for velocity and dye plus `r32float` for pressure and divergence.
   - Per step: add forces/dye (pointer velocity splat with a Gaussian, plus slow curl-noise ambient drift) → advect velocity (semi-Lagrangian, bilinear) → vorticity confinement (ε≈0.3) → divergence → pressure Jacobi (20 iterations) → subtract gradient → advect dye with dissipation 0.995.
   - Fixed timestep 1/60 s with an accumulator, so it is frame-rate independent.
2. **Background composite**: deep navy gradient plus soft aurora blobs tinted by dye (cyan/teal/blue at low alpha).
3. **Glass panels**: each glass rect is drawn by a fragment shader that samples the background with:
   - Refraction offset = the fluid velocity/height gradient × strength, plus a rounded-rect lens bulge at the edges.
   - A dual-Kawase frosted blur (radius tied to `glass.blur`).
   - Chromatic aberration ±1 px at the edges only.
   - Fresnel rim light (`glass.edge`) and inner shadow.

   egui then draws content on top. Panel rects are registered each frame by `metanoia-ui::glass_panel(ui, …)`.
4. **Budget and quality**:
   - Under 1 ms GPU at 1440p on M-series.
   - Sim pauses after 2 s without input and with no ambient motion (reduce motion), and redraw stops when idle (no busy loop).
   - Quality tiers Off / Static (frosted only) / Fluid, chosen from settings and auto-downgraded if the frame time exceeds 12 ms.
5. **Tests**: CPU reference implementation of the solver steps (`sim_cpu.rs`) with unit tests (divergence-free after projection within 1e-3, energy decays with no forcing, advection of a constant field is identity). GPU-vs-CPU parity test on a small grid when an adapter is available, `#[ignore]` otherwise. Screenshot scenario `glass_hover` in `mh ui`.

## Layout

- **Left rail (glass):** tabs Reader, Search, Study, Notes, Library, Voice, Stats, Settings. Each tab has an icon plus a label, and its accessible label equals the tab name.
- **Top bar (glass):** a passage picker (book → chapter grid popover), a version pill, a search field (full placeholder "Search scripture"), and narration controls.
- **Reading column:** a centered card on glass with verse rows ("Verse N" accessible labels). Hovering a row reveals verse actions (highlight, note, copy, interlinear, play from here).
- **Right inspector (glass, collapsible):** context for the selection (interlinear words, lexicon entry, cross references, notes).
- **Status pill (bottom):** passage, verse count, narration progress, background job spinner.

## Panels v2: sleek, futuristic, not smoke (founder feedback 2026-11-26)

The fluid is **ambient**. It stays low-contrast and is mostly visible at panel edges and behind the rail. The front-facing panels must read as **crisp precision glass**, not haze.

- **Clear-glass core:** panel interiors get a light blur (radius 6–10 px at 1x) and high transparency, with a faint vertical tint gradient (top `rgba(40,46,72,0.62)` to bottom `rgba(18,20,34,0.70)`). Text sits on a near-solid inner surface for contrast (WCAG AA ≥ 4.5:1 for scripture).
- **Edges do the work:**
  - a 1 px **specular top edge**: a linear gradient from `accent` at 0% to transparent at 60%, opacity 0.55
  - a 1 px hairline border `rgba(200,215,255,0.10)`
  - a 1 px **inner glow** `rgba(125,207,255,0.08)`, 12 px inset
  - an outer soft shadow (0 12 32 `rgba(0,0,0,0.45)`) plus a tight contact shadow (0 1 2 `rgba(0,0,0,0.6)`)
- **Refraction only at the bevel:** lens distortion is confined to a 10–14 px rim band (SDF-based), with ±1 px chromatic split there only. The center is undistorted.
- **Light sweep:** a slow 45° specular sheen crosses a panel once on focus or hover, over 900 ms. It is disabled under reduce motion.
- **Depth levels:** rail (z1) < top bar (z2) < reading card (z3) < inspector/popovers (z4). Each level adds +4% tint opacity and a longer shadow.
- **Accent lines:** the active rail tab gets a 2 px cyan→teal gradient bar with a soft glow (blur 8, opacity 0.35). The focused input gets a 1.5 px accent ring with an outer glow. Selected verses get a left 3 px gold bar, not a full fill.
- **Typography polish:**
  - Inter 600 with letter-spacing −0.01em for headings
  - 11 px uppercase tracking +0.08em for section labels (`fg.muted`)
  - tabular numerals for verse numbers, set in `fg.muted` at 0.8× size and superscript-aligned
- **Iconography:** a single-weight 1.5 px stroke line icon set (Lucide, ISC license, rendered from SVG to egui shapes at build time). It replaces the unicode glyphs.
- **Micro-interactions (≤160 ms):** buttons scale to 0.98 on press, hover lifts the tint by 4%, tab switches cross-fade the content, and the chapter change slides 12 px with fade.
- **Background:** the deep navy plus fluid dye stays at ≤ 18% luminance contrast, with a subtle 3% film-grain noise to prevent banding.
- **Acceptance:** offscreen snapshots of all 8 tabs reviewed side by side against this checklist, and a `glass_panels` kittest snapshot diff stored as a baseline.

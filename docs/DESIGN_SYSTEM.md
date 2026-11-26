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

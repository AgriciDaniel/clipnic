---
type: "note"
title: "Huashu Art Motion Style Recipes"
created: "2026-12-14"
updated: "2026-12-14"
status: "active"
confidence: "evidence-based"
tags: ["huashu-art-motion", "art-direction", "styles", "src-18"]
---

# Huashu Art Motion Style Recipes

**Answer first:** Lock one art style recipe from the 53 art styles (36 implemented styles: 17 Material Layer plus 19 Era Specimens, plus 17 research prototypes `38..55` under `--film style_studies`) in `references/style-recipes/` and `scripts/engine/scenes/` before writing scene code (`src-18`). Validate brushwork, palette, and contrast via `--solo <id> --stills 0.5,2,4` prior to full rendering.

## Style Catalog by Visual Family (`src-18`)

### 1. Painterly and Fine Art
- **Impasto and Impressionist:** `09_postimp` (Van Gogh impasto, 3-star benchmark), `08_impressionism`, `28_monet` (Monet water ripples), `29_seurat` (pointillism).
- **East Asian and Watercolor:** `17_ink` (ink-wash), `25_ghibli` (watercolor), `35_shinkai`, `20_dunhuang`, plus Ukiyo-e and woodblock print studies.
- **Classical and Expressionist:** `06_renaissance`, `32_rembrandt`, `18_klimt`, `19_munch`, `23_dali`, `24_hopper`, `36_picasso_blue`.
- **Research Prototypes (`--film style_studies`):** 17 experimental style studies spanning `38_giotto` through `55_dunhuang` for fine-art look development before graduating into production scenes.

### 2. Graphic and Modernist
- **Constructive and Geometric:** `12_bauhaus`, `22_constructivism`, `11_cubism`, `30_matisse`, `16_2026` (modern flat).
- **Ornamental and Pop Line:** `10_nouveau` (Mucha), `21_kusama`, `31_haring`.
- **Architectural Surfaces:** `04_roman` (mosaic), `05_gothic` (stained glass).
- **Printmaking Techniques:** Risograph and woodcut texture pipelines assembled via `scripts/engine/lib/medium.js`, `paint.js`, `brush.js`, `post.js`, and `finish.js`.

### 3. Digital, Retro, and Cutout
- **Pixel and Comic:** `14_8bit` (pixel art), `13_pop` (Lichtenstein comic halftone), `27_kirby` (comic).
- **Retro Synthetic and Animation:** `26_vaporwave`, `15_raytrace`, `33_rubberhose`, `34_shadowpuppet` (paper cutout silhouette).
- **Ancient Wall and Ceramic Surfaces:** `01_cave`, `02_egypt`, `03_greek`.
- **Narrow Standalone SVG Cutout Exceptions:** `37_rick_morty` (`scripts/engine/reference_films/rick_morty/`) and `52_south_park`. Treat these strictly as narrow cartoon-cutout exceptions; do not use hand-drawn LLM SVG clipart for ordinary scenes ([[wiki/craft/anti-slop-video-rules]]).

## Rail Track Themes and Finish Presets
When authoring parameterized clips on the Rail Track (`--spec clip.json` -> `clip.html?render=1`), pair layout grammar with an explicit theme and surface finish from `clip_schema.json`:
- **8 Named Themes:** `paper`, `poster`, `ink`, `navy`, `bauhaus`, `snow`, `wood`, `chalk`.
- **4 Finish Presets:** `clean`, `soft`, `film`, `punch`.

## Style-Lock Rules
1. Pick one primary recipe and palette per film or chapter; do not mix clashing brush models within a continuous sequence.
2. Ban bright blue-purple AI slop (`225-300 deg`, `S >= 0.30`) and abstract-only subjects; enforce via `storyboard_lint.py` and `film_gate.py` ([[wiki/huashu-art-motion/anti-slideshow-qa-gates]]).
3. Keep all palette, grain, and typography tokens centralized in the scene config or `palettes.js` overrides so blind `Lens` reviews can trace visual fixes cleanly.
4. Never copy or trace bundled Huashu likeness frames or Clawd showcase GIFs when testing a style recipe ([[wiki/huashu-art-motion/asset-licensing-and-security]]).

See also: [[wiki/huashu-art-motion/huashu-overview]], [[wiki/huashu-art-motion/explainer-grammars]].

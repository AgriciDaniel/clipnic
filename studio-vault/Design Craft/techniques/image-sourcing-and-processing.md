# Image Sourcing and Processing (agent checklist)

Follow this checklist whenever a build uses photography, archival material, cut-outs, or generated imagery. Never hotlink third-party URLs, and never use an image whose exact license you did not read on its own item page.

## 1. Decision Order
1. **User's own assets first**: existing product captures, studio photos, or brand archives supplied by the owner.
2. **Real open-licensed or public domain imagery** when the subject is real (places, architecture, hardware, historical/scientific archives). Download, optimize, and self-host.
3. **AI generation** when the subject is fictional or cannot be photographed, or choose a **type-only** / **real-data** carrier when no honest picture exists.
4. **Never copy** code-drawn ornament as imagery, never scrape unvetted Google Images results, and never use an image without reading its item-level rights statement.

## 2. Free Image Sources (checked 2026-12-08)
Read the item page every time. "Free" stock licenses are custom contracts, **not public domain**.

| Source (license URL) | License terms | Attribution | Commercial / Modify | Known traps |
|---|---|---|---|---|
| **Wikimedia Commons** (https://commons.wikimedia.org/wiki/Commons:Licensing) | Per file (PD, CC0, CC BY, CC BY-SA, etc.); never assume one site license | Per file (required on CC BY / BY-SA; optional on CC0/PD) | Yes (free licenses only; BY-SA requires ShareAlike) | Check underlying subject rights: artwork copyright, country freedom-of-panorama rules, trademarks, personality rights |
| **Openverse** (https://openverse.org/about; license page not verified live on 2026-12-08, returned HTTP 403) | Aggregator; license is per file (CC variants, CC0, PDM) | Per file (copyable credit provided; confirm upstream) | Per file (`NC` forbids commercial; `ND` forbids edits; filter both out) | Metadata can lag upstream; always open and verify the original source page |
| **NASA Images** (https://www.nasa.gov/nasa-brand-center/images-and-media/) | US gov works generally not copyrighted in the US | Acknowledging NASA requested | Editorial OK; commercial ads/merch restricted (no implied endorsement) | Some hosted files are copyrighted third-party works (marked); logos and identifiable current employees/astronauts require clearance for commercial use |
| **Library of Congress Free to Use** (https://www.loc.gov/free-to-use/) | Curated sets the Library describes as free to use and reuse | Not required for PD; cite LOC + item ID as best practice | Allowed where truly PD | "No known restrictions" is not a warranty; check each item's Rights Advisory for privacy, donor, or non-US rights |
| **The Met Open Access** (https://www.metmuseum.org/about-the-met/policies-and-documents/open-access; license page not verified live on 2026-12-08, returned HTTP 429) | CC0 1.0 on items marked with the `OA`/CC0 icon only | Not legally required (credit encouraged) | Yes (OA-marked items only) | Does not cover non-OA catalog items or visitor photos; no implied museum endorsement |
| **Rijksmuseum Open Data** (https://data.rijksmuseum.nl/policy) | Per object: mostly PD/CC0, some CC BY 4.0, some rights-restricted | Requested for PD/CC0; required for CC BY 4.0 | Yes for PD/CC0 and CC BY 4.0; no for restricted items | Always check the copyright notice on the individual object record |
| **Smithsonian Open Access** (https://www.si.edu/openaccess; license page not verified live on 2026-12-08, returned HTTP 403) | CC0 1.0 only on items marked with the CC0 icon | Not legally required (credit encouraged) | Yes (CC0 items only) | CC0 covers Smithsonian copyright only; third-party trademarks, living-person privacy/publicity, donor, and cultural restrictions still apply |
| **Unsplash** (https://unsplash.com/license) | Custom Unsplash License (not PD) | Not required | Yes; no selling unaltered copies or building a competing stock service | The license page does not mention model or property releases, so assume none; read the Unsplash Terms for anything beyond the license page (not verified here); trademarks/logos/art un-cleared; check for AI uploads |
| **Pexels** (https://www.pexels.com/license/) | Custom Pexels License (not PD) | Not required | Yes; no standalone unaltered resale or stock redistribution; read the Pexels Terms for scraping or AI training limits (not verified here) | No guaranteed model/property releases; no implying endorsement or offensive context for people; brands/art un-cleared; check for AI uploads |
| **Pixabay** (https://pixabay.com/service/license-summary/) | Custom Pixabay Content License (not PD) | Not required | Yes; no standalone unaltered resale or use as trademark/logo | No guaranteed model/property releases; brands/buildings/art keep third-party rights; heavy AI-generated upload volume (verify visually and legally) |

**Rights trap on every photo source**: identifiable people, logos, trademarks, copyrighted artworks, and private buildings carry privacy, publicity, trademark, or underlying copyright rights that image licenses do not clear (model and property releases). Crop them out or pick another image for commercial pages.

## 3. Image Generation
- **Free route**: subscription CLI image model such as Antigravity (`agy`) with a Gemini image model (`gemini-4-neon-medium`). Observed limits (2026-12-07/08): shared quota can return HTTP 429 (`RESOURCE_EXHAUSTED`), and real detail tops out near `1376 px` wide (larger requested sizes behave like ~1500 to 2000 px upscales). Size hero containers to real pixel density.
- **Paid API route**: always ask the user with an explicit cost estimate before making any paid API call.
- **Direct like a photographer**: name subject, physical material, lighting direction and color temperature, time of day, lens/aperture, camera angle, framing, and explicit exclusions (no text, no logos, no watermarks, no borders). Reuse one shared style/lighting block across every image in a set so the set coheres.
- **Inspect every output**: open and look at every generated file before shipping. Reject mushy fine detail, edge halos, garbled lettering, physically impossible objects, or repeated textures/cracks across a set.
- **Hard limits**: never generate identifiable real people, real brand logos, or readable fake UI/body text. Disclose AI-generated imagery once (footer line and `ASSETS.md`).

## 4. Processing and Optimization
- **Background removal and cut-outs** (none bundled in Design Brain; installing any tool is the user's decision):
  - `rembg` (https://github.com/danielgatis/rembg, library **MIT**, checked 2026-12-08): **weight-license trap**: its default model (`bria-rmbg`) downloads BRIA RMBG weights that are **non-commercial only** (`briaai/RMBG-2.0` CC BY-NC 4.0; `briaai/RMBG-1.4` non-commercial source-available, checked 2026-12-08). For commercial builds, pass a permissive model explicitly: `-m birefnet-general` (`ZhengPeng7/BiRefNet`, **MIT**), `-m u2net` (`xuebinqin/U-2-Net`, **Apache-2.0**), or `-m isnet-general-use` (`xuebinqin/DIS`, **Apache-2.0**). Pass `-dc` (color decontamination) to remove colored edge halos.
  - `BiRefNet` standalone (https://github.com/ZhengPeng7/BiRefNet, **MIT** code and Hugging Face weights, checked 2026-12-08): high-resolution segmentation for fine hair and object silhouettes.
- **Edge cleanup and grounding**: inspect cut-outs on the actual page ground (light and dark); clean fringe halos (`-dc` or 1 px alpha choke) and ground floating objects with a subtle contact shadow aligned to scene light.
- **Set grading and cropping**: match white balance, contrast, and black floor across a set (lift or match blacks to the page ground so frame edges disappear); crop tightly to remove generation tells, props, or borders.
- **Export, metadata, and alt text**: never upscale past real detail or display an image wider than its pixels; export AVIF or WebP at the exact rendered widths (`srcset`, `sizes`, `width`, `height`, `fetchpriority="high"` on LCP hero); strip EXIF/IPTC/tEXt metadata by re-encoding raw pixels; write concise factual `alt` text (or `alt=""` for purely atmospheric layers).

## 5. `ASSETS.md` Record
Keep an `ASSETS.md` beside every build using images, with one row per shipped file:
`| File | Source or tool | Item URL | License | Author and attribution | Prompt and model (if generated) | Date | Edits made |`

## Verify before done
- [ ] Every image follows the decision order (user assets -> open/PD -> generation) and is self-hosted (zero hotlinks).
- [ ] Every external image's exact license was read on its own item page; commercial, modification, attribution, and model/property-release traps checked.
- [ ] Every generated image was visually inspected (zero halos, garbled text, impossible geometry, or repeated textures) and AI use is disclosed once.
- [ ] Cut-out model weights (if used) match commercial license needs (never default `bria-rmbg` in commercial work).
- [ ] Images are exported as AVIF/WebP at rendered widths (`srcset`, no upscaling), metadata-stripped, with factual `alt` text and complete `ASSETS.md` rows.

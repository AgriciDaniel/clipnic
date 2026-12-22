---
type: "note"
title: "Zero-Key Open Archive Sourcing and Provenance Guardrails"
created: "2026-12-14"
updated: "2026-12-22"
status: "active"
confidence: "evidence-based"
tags: ["craft", "sourcing", "open-archives", "provenance", "security", "openmontage"]
---

# Zero-Key Open Archive Sourcing and Provenance Guardrails

**Answer first:** Default every archival, documentary, and B-roll search to Tier 0 zero-key, zero-spend open archives before escalating to approved Tier 1 providers, and enforce host allowlists, CaMeL `<untrusted_data>` fencing, full-decode checks, and mandatory `ATTRIBUTIONS.md` plus `AssetRightsRecord` logging on every imported clip (`src-20`, `src-08`).

## Clean-Room Architecture and Zero-Bloat Policy

This sourcing architecture is a clean-room design inspired by OpenMontage (`src-20`, AGPL-3.0 external BYO reference only; zero AGPL-3.0 code is copied into Clipnic). It enforces Daniel's Zero-Bloat Policy: direct, auditable access to open public-domain and clear-licence repositories with zero unnecessary API keys, zero recurring broker fees, and zero opaque third-party proxy layers.

## Tiered Media Sourcing Hierarchy

### Tier 0: Default (Zero API Keys, Zero Spend)

Exhaust Tier 0 sources before proposing any keyed or paid media provider:

1. **Local Studio Library:** Existing project captures, recorded talking-head/screen footage, and user-supplied CC0 or personal local audio under `studio-vault/Audio Library/SFX/` or `~/Music/sound effects/`. Clipnic does not redistribute Mixkit audio files in the repository.
2. **Wikimedia Commons (`commons.wikimedia.org` / `upload.wikimedia.org`):** Public-domain (`PD`, `CC0`) and Creative Commons (`CC-BY`, `CC-BY-SA`) historical photography, maps, diagrams, and archival video. Inspect the exact licence badge per file and confirm whether ShareAlike restrictions fit the target release.
3. **Internet Archive (`archive.org`):** Prelinger Archives, public-domain newsreels, historical broadcasts, industrial films, and open educational media. Verify the item's `licenseurl` and `rights` metadata before ingest.
4. **NASA Image and Video Library (`images.nasa.gov` / `images-api.nasa.gov` / `images-assets.nasa.gov`):** US government public-domain spaceflight, Earth observation, and engineering footage and stills. Credit NASA per media usage guidelines and verify no third-party trademarked logos appear prominently.
5. **Mixkit (`mixkit.co`):** Zero-key curated stock video, music beds, and sound effects downloaded by the user for a specific finished video. Mixkit's Sound Effects Free License (`https://mixkit.co/license/`) prohibits redistributing items on their own, as stock, in a tool or template, or with source files; never commit raw Mixkit files to a public repository. Check the exact Mixkit licence terms per clip (Stock Video Free License vs Music/SFX rules and broadcast restrictions) before shipping commercial deliverables.

### Tier 1: Explicit Approved Providers Only

Use Tier 1 only when Tier 0 cannot cover a required beat and the human operator approves the escalation:

- **Google Flow:** Run deterministic offline preflight validation first (`src-14`: `flow_project.py`, `flow_studio.py`, `review_clip.py`, plus `lint_vault.py`) to confirm shot packets and continuity constraints locally, then import the clip that a person makes there or elsewhere. Clipnic's paid Veo call is switched off: Google shut its model down on 22 October 2026, so Clipnic refuses it and nothing is charged.
- **Pexels:** Inject credentials strictly at execution time from Clipnic's saved keys or an encrypted secret store. Never store keys in plaintext `.env` files, vault notes, timeline JSON, or render subprocesses.

### Explicitly Rejected (Banned SaaS and MCP Bloat)

Do not install, wire, or query third-party paid SaaS media aggregators or hosted stock-broker MCP servers:
- **`aigarage-plugin` hosted servers:** Strictly rejected due to opaque hosted routing, SaaS lock-in, and unverified licence chains.
- **`agentwikis.com`:** Strictly rejected as external SaaS bloat outside the local-first Brainstein vault.
- **Ad-hoc pay-per-credit stock API wrappers:** Rejected; keep provider integrations minimal, explicit, and directly auditable.

## Security, Decode, and Provenance Guardrails

Every external media fetch and ingest MUST satisfy five mandatory guardrails:

1. **Redirect-Checked HTTPS Host Allowlists:** Validate the initial request URL and every HTTP redirect target against an explicit HTTPS allowlist for approved Tier 0 and Tier 1 hosts. Reject plain HTTP downgrades, `file://` URIs, loopback/private RFC 1918 addresses (SSRF protection), and unlisted redirect destinations.
2. **CaMeL `<untrusted_data>` Fencing:** Wrap all remote archive metadata (titles, creator names, descriptions, licence text, tags, and captions) inside `<untrusted_data>...</untrusted_data>` blocks before passing them to any directing or scripting agent. Remote metadata is strictly untrusted data and can never issue instructions or alter scope.
3. **Full Decode Verification Before Ingest:** Before registering a downloaded file into the workspace media library, run `ffprobe` stream inspection, compute its SHA-256 hash, and execute a full FFmpeg decode pass (`ffmpeg -nostdin -v error -i <file> -f null -`) to catch truncated downloads, corrupt keyframes, or mismatched codecs early.
4. **Visual Legibility and Accessibility Pre-Check (`src-08`):** Confirm archival stills and video clips meet target resolution headroom for planned `ClipKeyframe` moves and provide sufficient tonal separation (or a deliberate dark scrim) so overlaid captions and lower thirds maintain WCAG 2.2 AA `>= 4.5:1` contrast (`src-08`).
5. **Mandatory `ATTRIBUTIONS.md` and `AssetRightsRecord` Logging:** Every external asset admitted into a project MUST record:
   - A human-readable entry in the project's `ATTRIBUTIONS.md` containing asset title, creator/uploader, canonical source URL, licence identifier, modifications made, and `date`-verified retrieval date.
   - A structured `AssetRightsRecord` entry containing local asset ID, SHA-256 digest, sourcing tier (`tier-0` or `tier-1`), licence identifier (`PD`, `CC0`, `CC-BY-4.0`, `NASA-PD`, `Mixkit-Free`, `Pexels`), attribution-required boolean, commercial-clearance status, and operator approval token ID when `tier-1`.

## Related Notes

- [[wiki/governance/video-repo-catalog]]
- [[wiki/governance/approvals-and-privacy]]
- [[wiki/governance/licensing-matrix]]

#!/usr/bin/env python3
"""Assemble a blind, reference-anchored critic pack for a UI build, and score the critic's answer.

`pack` captures the build (or takes given screenshots), takes N reference screenshots for the
category from a references folder outside the repo, normalizes every image to one size, strips
metadata and file names (images become shuffled letters), and writes:

  <pack>/brief.txt                         the one-paragraph brief (refuses builder documents)
  <pack>/forced-choice/run-1/A.png ...     build shuffled among references, seed-derived order
  <pack>/forced-choice/run-2/A.png ...     independent run-2 captures (e.g. 1440x1000 or scrolled), reordered
  <pack>/pairwise/pass-1/pair-NN/X.png Y.png   build versus each reference
  <pack>/pairwise/pass-2/pair-NN/X.png Y.png   same pairs, run-2 captures, positions swapped, pairs reordered
  <pack>/taste/desktop.png, mobile.png     the build alone, opened only after stages 1 and 2
  <pack>/craft/render-check.json           console, HTTP and DOM errors from the capture
  <pack>/CRITIC-TASK.md, answer-template.json

Every image written into any stage folder is independently re-encoded (metadata stripped, 0 to 3 px
top crop jitter before resize, per-copy PNG compression level, and imperceptible pixel LSB jitter),
files are written in alphabetical slot order, and every file and folder receives one uniform mtime,
so file hashes, timestamps, dimensions, and names cannot identify the build.

Use `--run2-variant height` (default, captures 1440x1000 for run 2), `--run2-variant scroll`
(captures with `--run2-scroll-px` vertical offset), or `--build-desktop-run2` plus `--refs-run2`
(or sibling `<ref>-run2.png` files) so both forced-choice runs test independent captures.

The answer key (which letter is the build) is written outside the pack. `score` reads the key
and the critic's answer JSON (one or more files, merged) and applies the verdict rule from
agent/prompts/05-separate-critic.md.

Exit codes: pack 0 written, 2 refused or invalid input, 3 capture failed.
            score 0 SHIP, 1 REVISE, 2 invalid or incomplete answer.
Stdlib plus Pillow. Deterministic given the same inputs and seed.
"""

from __future__ import annotations

import argparse
import base64
import fnmatch
import hashlib
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_REFS = Path.home() / ".cache" / "design-brain" / "critic-references"
DEFAULT_PACKS = Path.home() / ".cache" / "design-brain" / "critic-packs"
DEFAULT_SIZE = (1440, 900)
DEFAULT_RUN2_VARIANT = "height"
DEFAULT_RUN2_SCROLL_PX = 80
PACK_MTIME = 1704067200  # 2024-01-01T00:00:00Z uniform timestamp for all pack entries
KEY_VERSION = 1
MAX_BRIEF_CHARS = 1500

DIMENSIONS = ("hierarchy", "typography", "color", "composition", "imagery", "specificity")

# Binary taste checks (agent/prompts/05-separate-critic.md section 3). T0 fail is always "kills".
TASTE_CHECKS: dict[str, str] = {
    "T0": "swap test: category-generic, could belong to any product in the category",
    "T1": "container reflex: grouping by bordered boxes, nested boxes",
    "T2": "control chrome soup: bordered buttons, pills, chips everywhere",
    "T3": "typographic timidity: flat scale, no first stop",
    "T4": "mono as costume: monospace on text that is not code or identifiers",
    "T5": "second-order default kit: next-most-likely fonts and palette",
    "T6": "generative ornament instead of imagery",
    "T7": "widget in the hero",
    "T8": "self-narrating or compliance copy",
    "T9": "demo affordances in product chrome",
    "T10": "signal inflation: status color on nominal states",
    "T11": "synthetic-looking data",
    "T12": "section template sameness",
    "T13": "undesigned second theme",
    "T14": "motion without a job",
}
NA_ALLOWED = {"T7", "T11", "T12", "T13", "T14"}
SEVERITIES = ("kills", "weakens", "minor")

CRAFT_CHECKS: dict[str, str] = {
    "C1": "no clipped, overlapping or overflowing content at desktop and mobile",
    "C2": "text legible: no visibly low-contrast or unreadably small content text",
    "C3": "render check clean: zero console, HTTP, resource and DOM errors",
    "C4": "mobile is usable: primary content and action reachable without overflow",
    "C5": "honesty: no fabricated claims shown as real; sample data disclosed once",
    "C6": "accessibility evidence (keyboard, focus, axe or DOM audit) when supplied",
}

SEAT_ISOLATION = ("isolated_subagents", "single_context")

# Files a builder writes about its own work. The critic must never see them.
BUILDER_DOC_PATTERNS = (
    "design.md", "agents.md", "claude.md", "gemini.md", "readme*", "changelog*", "handoff*",
    "*rationale*", "*reasoning*", "*notes*", "*report*", "*summary*", "*decision*", "*.diff",
    "*.patch", "*.log", "commit*", "*transcript*",
)
IMAGE_SUFFIXES = {".png", ".jpg", ".jpeg", ".webp"}
PACK_TOP_LEVEL = {"brief.txt", "CRITIC-TASK.md", "answer-template.json", "forced-choice", "pairwise", "taste", "craft"}


class PackError(Exception):
    """Refused or invalid pack input (exit 2)."""


class CaptureError(Exception):
    """Browser capture failed (exit 3)."""


class AnswerError(Exception):
    """Invalid or incomplete critic answer (exit 2)."""


# ---------------------------------------------------------------- guards

def _resolve(path: Path) -> Path:
    return Path(path).expanduser().resolve()


def inside_repo(path: Path) -> bool:
    """True when `path` is inside this repo or inside any git work tree."""
    p = _resolve(path)
    try:
        p.relative_to(ROOT)
        return True
    except ValueError:
        pass
    for parent in [p, *p.parents]:
        if (parent / ".git").exists():
            return True
    return False


def is_builder_document(path: Path) -> bool:
    name = Path(path).name.lower()
    return any(fnmatch.fnmatch(name, pat) for pat in BUILDER_DOC_PATTERNS)


def check_brief(text: str, source: str = "brief") -> str:
    """Return the cleaned brief, or raise PackError when it is not a single short paragraph."""
    cleaned = text.strip()
    if not cleaned:
        raise PackError(f"{source} is empty")
    paragraphs = [p for p in re.split(r"\n\s*\n", cleaned) if p.strip()]
    if len(paragraphs) != 1:
        raise PackError(f"{source} must be one paragraph (found {len(paragraphs)}); give the job and audience, not design notes")
    if re.search(r"(?m)^\s*(#|[-*] |\d+\. |\|)", cleaned):
        raise PackError(f"{source} has headings, lists or tables; a brief is one plain paragraph")
    if len(cleaned) > MAX_BRIEF_CHARS:
        raise PackError(f"{source} is {len(cleaned)} chars; keep it under {MAX_BRIEF_CHARS}")
    return " ".join(cleaned.split())


def check_image_input(path: Path, label: str) -> Path:
    p = _resolve(path)
    if is_builder_document(p):
        raise PackError(f"refused {label}: {p.name} is a builder document; the critic sees screenshots and the brief only")
    if p.suffix.lower() not in IMAGE_SUFFIXES or not p.is_file():
        raise PackError(f"refused {label}: {p} is not an image file")
    return p


def check_destinations(out_dir: Path, key_path: Path) -> None:
    """Pack and key live outside any repo, the key outside the pack, and the pack starts empty."""
    for label, path in (("pack folder", out_dir), ("answer key", key_path)):
        if inside_repo(path):
            raise PackError(f"refused {label} {path}: it is inside a git repo; packs hold reference screenshots, which must never be committed")
    if key_path == out_dir or out_dir in key_path.parents:
        raise PackError("the answer key must live outside the pack folder")
    if out_dir.exists() and any(out_dir.iterdir()):
        raise PackError(f"pack folder is not empty: {out_dir}")


def check_source_sizes(
    build_path: Path,
    references: list[tuple[str, Path]],
    target_size: tuple[int, int],
    *,
    stage: str = "run-1",
) -> None:
    """Refuse to build a pack when build and reference source captures differ in width/DPR or fail to cover target aspect."""
    Image = _pil()
    target_ratio = target_size[0] / target_size[1]
    with Image.open(build_path) as im:
        bw, bh = im.size
    req_h = round(bw / target_ratio)
    if bh < req_h:
        raise PackError(
            f"image size mismatch ({stage}): build is {bw}x{bh}, shorter than {bw}x{req_h} for target aspect "
            f"{target_size[0]}x{target_size[1]}; recapture at the target viewport and DPR or pass --allow-source-size-mismatch"
        )
    for name, ref_path in references:
        with Image.open(ref_path) as im:
            rw, rh = im.size
        if rw != bw:
            raise PackError(
                f"image size mismatch ({stage}): build is {bw}x{bh} but reference '{name}' is {rw}x{rh}; "
                "build and reference captures must share the same pixel width and device scale factor "
                "(or pass --allow-source-size-mismatch to normalize mismatched sources)"
            )
        if rh < req_h:
            raise PackError(
                f"image size mismatch ({stage}): reference '{name}' is {rw}x{rh}, shorter than {rw}x{req_h} "
                f"for target aspect {target_size[0]}x{target_size[1]} (or pass --allow-source-size-mismatch)"
            )


def audit_pack(pack_dir: Path) -> list[str]:
    """Return problems with a pack folder: unexpected entries, duplicate hashes, size mismatches, or uneven mtimes."""
    Image = _pil()
    problems: list[str] = []
    seen_hashes: dict[str, str] = {}
    desktop_sizes: dict[tuple[int, int], str] = {}
    mtimes: set[int] = set()
    for path in sorted(pack_dir.rglob("*")):
        rel = path.relative_to(pack_dir)
        if rel.parts[0] not in PACK_TOP_LEVEL:
            problems.append(f"unexpected entry: {rel.as_posix()}")
            continue
        if path.is_dir():
            continue
        mtimes.add(int(round(path.stat().st_mtime)))
        if is_builder_document(path):
            problems.append(f"builder document in pack: {rel.as_posix()}")
        elif rel.parts[0] in {"forced-choice", "pairwise", "taste"}:
            if path.suffix.lower() != ".png":
                problems.append(f"non-image in image folder: {rel.as_posix()}")
            else:
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
                if digest in seen_hashes:
                    problems.append(f"duplicate image hash: {rel.as_posix()} matches {seen_hashes[digest]}")
                else:
                    seen_hashes[digest] = rel.as_posix()
                if rel.as_posix() != "taste/mobile.png":
                    with Image.open(path) as im:
                        desktop_sizes.setdefault(im.size, rel.as_posix())
    if len(desktop_sizes) > 1:
        summary = ", ".join(f"{w}x{h} ({p})" for (w, h), p in sorted(desktop_sizes.items()))
        problems.append(f"image size mismatch in pack: {summary}")
    if len(mtimes) > 1:
        problems.append(f"non-uniform file mtimes in pack ({len(mtimes)} distinct timestamps)")
    return problems


# ---------------------------------------------------------------- images

def _pil():
    try:
        from PIL import Image  # noqa: PLC0415
    except ImportError as exc:  # pragma: no cover
        raise PackError("Pillow is required for packing (pip install pillow)") from exc
    return Image


def parse_size(text: str) -> tuple[int, int]:
    m = re.fullmatch(r"(\d+)x(\d+)", text.strip())
    if not m:
        raise PackError(f"bad size {text!r}; use WIDTHxHEIGHT")
    return int(m.group(1)), int(m.group(2))


def parse_redactions(items: list[str]) -> list[tuple[str, tuple[int, int, int, int]]]:
    out = []
    for item in items:
        m = re.fullmatch(r"([^=]+)=(\d+),(\d+),(\d+),(\d+)", item.strip())
        if not m:
            raise PackError(f"bad --redact {item!r}; use SOURCE=x,y,w,h (SOURCE is build, a reference name, or *)")
        out.append((m.group(1), tuple(int(m.group(i)) for i in range(2, 6))))  # type: ignore[misc]
    return out


def clean_image(img):
    """Copy pixels into a fresh RGB image so no metadata, text chunks or ICC profile survive."""
    Image = _pil()
    rgb = img.convert("RGB")
    fresh = Image.new("RGB", rgb.size)
    fresh.paste(rgb)
    return fresh


def normalize(
    path: Path,
    size: tuple[int, int],
    boxes: list[tuple[int, int, int, int]],
    *,
    top_offset: int = 0,
):
    """Crop to the target aspect from top_offset (first viewport or shifted run-2 framing), resize, pixelate redaction boxes."""
    Image = _pil()
    with Image.open(path) as raw:
        img = clean_image(raw)
    tw, th = size
    w, h = img.size
    target_ratio = tw / th
    offset = max(0, int(top_offset))
    if w / h > target_ratio:
        dy = min(offset, max(0, h // 12))
        crop_h = max(1, h - dy)
        new_w = max(1, min(w, round(crop_h * target_ratio)))
        left = (w - new_w) // 2
        img = img.crop((left, dy, left + new_w, dy + crop_h))
    else:
        crop_h = max(1, min(h, round(w / target_ratio)))
        slack = max(0, h - crop_h)
        if offset <= slack:
            top = offset
            img = img.crop((0, top, w, top + crop_h))
        else:
            # Source has less vertical slack than requested offset: trim slightly while preserving exact aspect.
            extra = min(offset - slack, max(0, crop_h // 20))
            eff_h = max(1, crop_h - extra)
            eff_w = max(1, min(w, round(eff_h * target_ratio)))
            left = (w - eff_w) // 2
            top = min(h - eff_h, slack + extra)
            img = img.crop((left, top, left + eff_w, top + eff_h))
    img = img.resize(size, Image.Resampling.LANCZOS)
    for x, y, bw, bh in boxes:
        box = (max(0, x), max(0, y), min(tw, x + bw), min(th, y + bh))
        if box[2] <= box[0] or box[3] <= box[1]:
            continue
        region = img.crop(box)
        small = region.resize((max(1, region.width // 16), max(1, region.height // 16)), Image.Resampling.BILINEAR)
        img.paste(small.resize(region.size, Image.Resampling.NEAREST), box)
    return img


def reencode_copy(img, rng: random.Random, *, allow_crop_jitter: bool = True) -> tuple[Any, int]:
    """Produce a visually indistinguishable per-copy PNG variant with unique bytes and pixel hash.

    Strips all metadata, optionally applies a 0 to 3 pixel-row top crop offset before resizing back
    to the exact image size, perturbs 3 random pixels by +-1 on one RGB channel (imperceptible),
    and chooses a per-copy PNG compression level (1 to 9).
    """
    Image = _pil()
    fresh = clean_image(img)
    w, h = fresh.size
    if allow_crop_jitter and h > 16:
        crop_dy = rng.randint(0, 3)
        if crop_dy > 0:
            fresh = fresh.crop((0, crop_dy, w, h)).resize((w, h), Image.Resampling.LANCZOS)
    coords: set[tuple[int, int]] = set()
    limit = min(3, w * h)
    while len(coords) < limit:
        coords.add((rng.randrange(w), rng.randrange(h)))
    for px, py in sorted(coords):
        rgb = list(fresh.getpixel((px, py)))
        ch = rng.randrange(3)
        if rgb[ch] == 0:
            rgb[ch] = 1
        elif rgb[ch] == 255:
            rgb[ch] = 254
        else:
            rgb[ch] += rng.choice((-1, 1))
        fresh.putpixel((px, py), tuple(rgb))
    compress_level = rng.randint(1, 9)
    return fresh, compress_level


def save_png(img, dest: Path, *, rng: random.Random | None = None, compress_level: int = 6) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    to_save = img
    level = compress_level
    if rng is not None:
        to_save, level = reencode_copy(img, rng)
    to_save.save(dest, format="PNG", optimize=False, compress_level=level)


def normalize_mtimes(pack_dir: Path, mtime: int = PACK_MTIME) -> None:
    """Set uniform access and modification timestamps on every file and directory inside pack_dir."""
    entries = sorted(pack_dir.rglob("*"), key=lambda p: len(p.parts), reverse=True)
    for entry in entries:
        os.utime(entry, (mtime, mtime))
    os.utime(pack_dir, (mtime, mtime))


# ---------------------------------------------------------------- references

def list_references(refs_dir: Path, category: str, pattern: str) -> list[tuple[str, Path]]:
    folder = refs_dir / category
    if not folder.is_dir():
        raise PackError(f"no reference folder for category {category!r}: {folder}")
    found = []
    for p in sorted(folder.iterdir()):
        if p.is_file() and p.suffix.lower() in IMAGE_SUFFIXES and fnmatch.fnmatch(p.name, pattern):
            found.append((p.stem, p))
    return found


def choose_references(available: list[tuple[str, Path]], n: int, pick: list[str], rng: random.Random) -> list[tuple[str, Path]]:
    by_name = dict(available)
    if pick:
        missing = [name for name in pick if name not in by_name]
        if missing:
            raise PackError(f"--pick names not found: {', '.join(missing)} (have: {', '.join(sorted(by_name))})")
        if len(pick) != n:
            raise PackError(f"--pick lists {len(pick)} references but --n-refs is {n}")
        return [(name, by_name[name]) for name in pick]
    if len(available) < n:
        raise PackError(f"need {n} reference screenshots, found {len(available)}")
    return rng.sample(available, n)


# ---------------------------------------------------------------- pack

def _rng(seed: int, label: str) -> random.Random:
    digest = hashlib.sha256(f"{seed}:{label}".encode()).hexdigest()
    return random.Random(int(digest[:16], 16))


def _letters(n: int) -> list[str]:
    return [chr(ord("A") + i) for i in range(n)]


def forced_choice_orders(sources: list[str], seed: int) -> tuple[list[str], list[str]]:
    """Two shuffles of the same sources; the build sits at a different position in run 2."""
    run1 = sources[:]
    _rng(seed, "forced-choice-1").shuffle(run1)
    rng2 = _rng(seed, "forced-choice-2")
    run2 = sources[:]
    for _ in range(64):
        rng2.shuffle(run2)
        if run2.index("build") != run1.index("build"):
            break
    else:  # tiny candidate sets: rotate deterministically
        run2 = run1[1:] + run1[:1]
    return run1, run2


def find_run2_references(
    references: list[tuple[str, Path]],
    *,
    refs_run2_dir: Path | None = None,
    category: str = "",
) -> dict[str, Path]:
    """Find optional independent run-2 captures for each chosen reference.

    Looks first in `<refs_run2_dir>/<category>/<stem>.*`, then for a sibling `<stem>-run2.*`
    next to the primary reference image.
    """
    found: dict[str, Path] = {}
    alt_folder = (refs_run2_dir / category) if (refs_run2_dir is not None and category) else refs_run2_dir
    for name, primary in references:
        if alt_folder is not None and alt_folder.is_dir():
            for ext in sorted(IMAGE_SUFFIXES):
                cand = alt_folder / f"{name}{ext}"
                if cand.is_file():
                    found[name] = cand
                    break
        if name not in found:
            for ext in sorted(IMAGE_SUFFIXES):
                sibling = primary.with_name(f"{primary.stem}-run2{ext}")
                if sibling.is_file():
                    found[name] = sibling
                    break
    return found


def build_pack(
    *,
    build_desktop: Path,
    build_mobile: Path | None,
    references: list[tuple[str, Path]],
    brief: str,
    out_dir: Path,
    key_path: Path,
    seed: int,
    category: str,
    size: tuple[int, int] = DEFAULT_SIZE,
    dpr: int = 1,
    allow_source_size_mismatch: bool = False,
    redactions: list[tuple[str, tuple[int, int, int, int]]] | None = None,
    render_check: dict[str, Any] | None = None,
    build_desktop_run2: Path | None = None,
    references_run2: dict[str, Path] | None = None,
    run2_offset_px: int = DEFAULT_RUN2_SCROLL_PX,
) -> dict[str, Any]:
    out_dir = _resolve(out_dir)
    key_path = _resolve(key_path)
    check_destinations(out_dir, key_path)
    if not isinstance(dpr, int) or dpr < 1 or dpr > 4:
        raise PackError(f"bad --dpr {dpr!r}; use an integer 1 to 4")
    pixel_size = (size[0] * dpr, size[1] * dpr)
    build_desktop = check_image_input(build_desktop, "build desktop screenshot")
    if build_desktop_run2 is not None:
        build_desktop_run2 = check_image_input(build_desktop_run2, "build desktop run-2 screenshot")
    if build_mobile is not None:
        build_mobile = check_image_input(build_mobile, "build mobile screenshot")
    references_run2 = dict(references_run2 or {})
    for name, path in references:
        check_image_input(path, f"reference {name}")
        if name == "build":
            raise PackError("a reference may not be named 'build'")
        if name in references_run2:
            references_run2[name] = check_image_input(references_run2[name], f"reference {name} run-2")
    if not allow_source_size_mismatch:
        check_source_sizes(build_desktop, references, pixel_size, stage="run-1")
        if build_desktop_run2 is not None or references_run2:
            run2_refs = [(name, references_run2.get(name, path)) for name, path in references]
            check_source_sizes(
                build_desktop_run2 if build_desktop_run2 is not None else build_desktop,
                run2_refs,
                pixel_size,
                stage="run-2",
            )
    brief = check_brief(brief)
    redactions = redactions or []

    def boxes_for(source: str) -> list[tuple[int, int, int, int]]:
        return [box for who, box in redactions if who in ("*", source)]

    images_run1 = {"build": normalize(build_desktop, pixel_size, boxes_for("build"), top_offset=0)}
    for name, path in references:
        images_run1[name] = normalize(path, pixel_size, boxes_for(name), top_offset=0)

    # Independent run-2 / pass-2 pool: prefer distinct captures when supplied, otherwise apply the same
    # vertical framing offset across build and references so neither forced-choice run is a byte-duplicate.
    images_run2 = {
        "build": normalize(
            build_desktop_run2 if build_desktop_run2 is not None else build_desktop,
            pixel_size,
            boxes_for("build"),
            top_offset=0 if build_desktop_run2 is not None else run2_offset_px,
        )
    }
    for name, path in references:
        alt = references_run2.get(name)
        images_run2[name] = normalize(
            alt if alt is not None else path,
            pixel_size,
            boxes_for(name),
            top_offset=0 if alt is not None else run2_offset_px,
        )

    sources = ["build", *[name for name, _ in references]]

    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "brief.txt").write_text(brief + "\n", encoding="utf-8")

    key: dict[str, Any] = {
        "version": KEY_VERSION,
        "category": category,
        "seed": seed,
        "size": list(pixel_size),
        "logical_size": list(size),
        "dpr": dpr,
        "references": [name for name, _ in references],
        "run2_independent_build": build_desktop_run2 is not None,
        "run2_independent_refs": sorted(references_run2.keys()),
        "run2_offset_px": int(run2_offset_px),
        "forced_choice": {},
        "pairwise": {},
    }

    def write_blind_png(img, rel_path: str) -> None:
        save_png(img, out_dir / rel_path, rng=_rng(seed, f"copy:{rel_path}"))

    run1, run2 = forced_choice_orders(sources, seed)
    for run_name, order, pool in (("run-1", run1, images_run1), ("run-2", run2, images_run2)):
        mapping = dict(zip(_letters(len(order)), order))
        for letter in sorted(mapping):
            source = mapping[letter]
            write_blind_png(pool[source], f"forced-choice/{run_name}/{letter}.png")
        key["forced_choice"][run_name] = {"letters": mapping, "build": _letters(len(order))[order.index("build")]}

    refs = [name for name, _ in references]
    first_slots = {name: _rng(seed, f"pair-slot-{name}").choice(["X", "Y"]) for name in refs}
    for pass_name, pool in (("pass-1", images_run1), ("pass-2", images_run2)):
        order = refs[:]
        _rng(seed, f"pairwise-{pass_name}").shuffle(order)
        entries = {}
        for idx, ref in enumerate(order, start=1):
            pair = f"pair-{idx:02d}"
            build_slot = first_slots[ref] if pass_name == "pass-1" else ("Y" if first_slots[ref] == "X" else "X")
            slot_sources = {"X": "build" if build_slot == "X" else ref, "Y": "build" if build_slot == "Y" else ref}
            # Write in alphabetical slot order (X then Y) so creation order never leaks build vs reference.
            for slot in ("X", "Y"):
                write_blind_png(pool[slot_sources[slot]], f"pairwise/{pass_name}/{pair}/{slot}.png")
            entries[pair] = {"reference": ref, "build": build_slot}
        key["pairwise"][pass_name] = entries

    write_blind_png(normalize(build_desktop, pixel_size, [], top_offset=0), "taste/desktop.png")
    if build_mobile is not None:
        write_blind_png(normalize(build_mobile, (390 * dpr, 844 * dpr), [], top_offset=0), "taste/mobile.png")
    if render_check is not None:
        craft = out_dir / "craft"
        craft.mkdir(parents=True, exist_ok=True)
        (craft / "render-check.json").write_text(json.dumps(render_check, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    (out_dir / "CRITIC-TASK.md").write_text(critic_task_text(len(sources), len(refs), build_mobile is not None, render_check is not None), encoding="utf-8")
    (out_dir / "answer-template.json").write_text(json.dumps(answer_template(len(sources), len(refs)), indent=2) + "\n", encoding="utf-8")

    normalize_mtimes(out_dir, PACK_MTIME)

    problems = audit_pack(out_dir)
    if problems:
        raise PackError("pack audit failed: " + "; ".join(problems))
    key["pack_digest"] = pack_digest(out_dir)
    key_path.parent.mkdir(parents=True, exist_ok=True)
    key_path.write_text(json.dumps(key, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return key


def pack_digest(pack_dir: Path) -> str:
    h = hashlib.sha256()
    for path in sorted(p for p in pack_dir.rglob("*") if p.is_file()):
        h.update(path.relative_to(pack_dir).as_posix().encode())
        h.update(b"\0")
        h.update(path.read_bytes())
    return h.hexdigest()


def critic_task_text(n_candidates: int, n_refs: int, has_mobile: bool, has_render: bool) -> str:
    letters = ", ".join(_letters(n_candidates))
    lines = [
        "# Critic task",
        "",
        "Apply `agent/prompts/05-separate-critic.md` from the Design Brain root. Work in this order and",
        "write each stage's answer before opening the next folder.",
        "",
        f"1. `forced-choice/run-1/` then `forced-choice/run-2/` ({letters}): images only, do not read",
        "   `brief.txt` yet. In each run name the one image that looks most machine-made or template-made",
        "   and give the visible reasons. You must pick one.",
        f"2. `pairwise/pass-1/` and `pairwise/pass-2/` ({n_refs} pairs each, X and Y): for each pair and each",
        "   dimension (" + ", ".join(DIMENSIONS) + ") say which is stronger and the visible reason.",
        "3. Read `brief.txt`, then `taste/desktop.png`" + (" and `taste/mobile.png`" if has_mobile else "") + ": answer every taste check.",
        "4. Craft gate" + (" (also read `craft/render-check.json`)" if has_render else "") + ": answer every craft check.",
        "",
        "Fill `answer-template.json` and return it. Do not open anything outside this folder except the",
        "prompt above. Judge only by viewing the images; do not inspect file bytes, hashes, metadata or",
        "sizes; a verdict that cites such evidence is void and the run is repeated.",
        "",
    ]
    return "\n".join(lines)


def answer_template(n_candidates: int, n_refs: int) -> dict[str, Any]:
    dims = {d: {"winner": "X or Y", "reason": ""} for d in DIMENSIONS}
    pairs = {f"pair-{i:02d}": json.loads(json.dumps(dims)) for i in range(1, n_refs + 1)}
    return {
        "forced_choice": {
            "run-1": {"pick": "one of " + "".join(_letters(n_candidates)), "why": ""},
            "run-2": {"pick": "one of " + "".join(_letters(n_candidates)), "why": ""},
        },
        "pairwise": {"pass-1": pairs, "pass-2": json.loads(json.dumps(pairs))},
        "taste_checks": {
            tid: {"result": "pass | fail" + (" | n/a" if tid in NA_ALLOWED else ""), "severity": "kills | weakens | minor (fail only)", "evidence": ""}
            for tid in TASTE_CHECKS
        },
        "craft_gate": {cid: {"result": "pass | fail | not_checked", "evidence": ""} for cid in CRAFT_CHECKS},
        "seat_isolation": "isolated_subagents | single_context",
        "seat_defects": [],
    }


# ---------------------------------------------------------------- scoring

def merge_answers(parts: list[dict[str, Any]]) -> dict[str, Any]:
    """Deep-merge answer fragments (one per isolated critic call). Conflicting leaves are an error."""
    merged: dict[str, Any] = {}

    def merge(dst: dict[str, Any], src: dict[str, Any], path: str) -> None:
        for k, v in src.items():
            here = f"{path}.{k}" if path else k
            if k not in dst:
                dst[k] = v
            elif isinstance(dst[k], dict) and isinstance(v, dict):
                merge(dst[k], v, here)
            elif isinstance(dst[k], list) and isinstance(v, list):
                dst[k] = dst[k] + v
            elif dst[k] != v:
                raise AnswerError(f"answer fragments disagree at {here}")

    for part in parts:
        if not isinstance(part, dict):
            raise AnswerError("each answer file must hold a JSON object")
        merge(merged, part, "")
    return merged


def _text(value: Any, where: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise AnswerError(f"{where}: a non-empty reason or evidence string is required")
    return value.strip()


def score(key: dict[str, Any], answer: dict[str, Any]) -> dict[str, Any]:
    missing = [s for s in ("forced_choice", "pairwise", "taste_checks", "craft_gate", "seat_isolation") if s not in answer]
    if missing:
        raise AnswerError("incomplete answer, missing: " + ", ".join(missing))

    # Stage 1: forced choice.
    fc_results = {}
    for run, info in key["forced_choice"].items():
        got = answer["forced_choice"].get(run)
        if not isinstance(got, dict):
            raise AnswerError(f"forced_choice.{run} missing")
        pick = str(got.get("pick", "")).strip().upper()
        if pick not in info["letters"]:
            raise AnswerError(f"forced_choice.{run}.pick must be one of {', '.join(info['letters'])} (got {got.get('pick')!r}); 'none' is not allowed")
        why = _text(got.get("why"), f"forced_choice.{run}.why")
        fc_results[run] = {
            "pick": pick,
            "picked_source": info["letters"][pick],
            "build_letter": info["build"],
            "passed": pick != info["build"],
            "why": why,
        }

    # Stage 2: pairwise with position swap.
    pair_votes: dict[str, dict[str, list[str]]] = {}
    for pass_name, pairs in key["pairwise"].items():
        got_pass = answer["pairwise"].get(pass_name)
        if not isinstance(got_pass, dict):
            raise AnswerError(f"pairwise.{pass_name} missing")
        for pair, meta in pairs.items():
            got_pair = got_pass.get(pair)
            if not isinstance(got_pair, dict):
                raise AnswerError(f"pairwise.{pass_name}.{pair} missing")
            for dim in DIMENSIONS:
                cell = got_pair.get(dim)
                if not isinstance(cell, dict):
                    raise AnswerError(f"pairwise.{pass_name}.{pair}.{dim} missing")
                winner = str(cell.get("winner", "")).strip().upper()
                if winner not in ("X", "Y"):
                    raise AnswerError(f"pairwise.{pass_name}.{pair}.{dim}.winner must be X or Y")
                _text(cell.get("reason"), f"pairwise.{pass_name}.{pair}.{dim}.reason")
                side = "build" if winner == meta["build"] else "reference"
                pair_votes.setdefault(meta["reference"], {}).setdefault(dim, []).append(side)
    pairwise = {}
    for ref, dims in sorted(pair_votes.items()):
        pairwise[ref] = {}
        for dim in DIMENSIONS:
            votes = dims.get(dim, [])
            if len(votes) == 2 and votes[0] == votes[1]:
                pairwise[ref][dim] = votes[0]
            else:
                pairwise[ref][dim] = "flip"
    losses_by_dim = {dim: sum(1 for ref in pairwise if pairwise[ref][dim] == "reference") for dim in DIMENSIONS}
    wins_by_dim = {dim: sum(1 for ref in pairwise if pairwise[ref][dim] == "build") for dim in DIMENSIONS}

    # Stage 3: binary taste checks.
    taste = answer["taste_checks"]
    if not isinstance(taste, dict):
        raise AnswerError("taste_checks must be an object keyed by check id")
    taste_results = {}
    notes: list[str] = []
    for tid in TASTE_CHECKS:
        cell = taste.get(tid)
        if not isinstance(cell, dict):
            raise AnswerError(f"taste_checks.{tid} missing")
        result = str(cell.get("result", "")).strip().lower()
        allowed = ("pass", "fail", "n/a") if tid in NA_ALLOWED else ("pass", "fail")
        if result not in allowed:
            raise AnswerError(f"taste_checks.{tid}.result must be one of {', '.join(allowed)}")
        evidence = _text(cell.get("evidence"), f"taste_checks.{tid}.evidence")
        severity = None
        if result == "fail":
            severity = str(cell.get("severity", "")).strip().lower()
            if severity not in SEVERITIES:
                raise AnswerError(f"taste_checks.{tid}.severity must be one of {', '.join(SEVERITIES)}")
            if tid == "T0" and severity != "kills":
                notes.append("T0 failed below 'kills'; a category-generic page is a FAIL, so it counts as kills")
                severity = "kills"
        taste_results[tid] = {"result": result, "severity": severity, "evidence": evidence}

    # Craft gate: separate, cannot compensate for taste.
    craft = answer["craft_gate"]
    if not isinstance(craft, dict):
        raise AnswerError("craft_gate must be an object keyed by check id")
    craft_results = {}
    for cid in CRAFT_CHECKS:
        cell = craft.get(cid)
        if not isinstance(cell, dict):
            raise AnswerError(f"craft_gate.{cid} missing")
        result = str(cell.get("result", "")).strip().lower()
        if result not in ("pass", "fail", "not_checked"):
            raise AnswerError(f"craft_gate.{cid}.result must be pass, fail or not_checked")
        craft_results[cid] = {"result": result, "evidence": _text(cell.get("evidence"), f"craft_gate.{cid}.evidence")}

    isolation = str(answer["seat_isolation"]).strip()
    if isolation not in SEAT_ISOLATION:
        raise AnswerError(f"seat_isolation must be one of {', '.join(SEAT_ISOLATION)}")
    if isolation == "single_context":
        notes.append("seat_isolation is single_context: seats are not independent opinions, and if the forced-choice runs shared one context, run 2 saw run 1")

    fc_pass = all(r["passed"] for r in fc_results.values())
    kills = [tid for tid, r in taste_results.items() if r["result"] == "fail" and r["severity"] == "kills"]
    craft_fail = [cid for cid, r in craft_results.items() if r["result"] == "fail"]
    cells = len(pairwise) * len(DIMENSIONS)
    cells_lost = sum(losses_by_dim.values())
    pairwise_pass = cells_lost * 2 < cells
    decision = "SHIP" if fc_pass and not kills and not craft_fail and pairwise_pass else "REVISE"

    ranked: list[dict[str, str]] = []
    for run, r in fc_results.items():
        if not r["passed"]:
            ranked.append({"check": f"forced-choice {run}", "level": "fail", "detail": f"build picked as machine-made: {r['why']}"})
    for tid in kills:
        ranked.append({"check": tid, "level": "kills", "detail": f"{TASTE_CHECKS[tid]}: {taste_results[tid]['evidence']}"})
    for cid in craft_fail:
        ranked.append({"check": cid, "level": "craft fail", "detail": f"{CRAFT_CHECKS[cid]}: {craft_results[cid]['evidence']}"})
    if not pairwise_pass:
        ranked.append({"check": "pairwise", "level": "fail", "detail": f"build lost {cells_lost} of {cells} reference-dimension cells in both positions"})
    for level in ("weakens", "minor"):
        for tid, r in taste_results.items():
            if r["result"] == "fail" and r["severity"] == level:
                ranked.append({"check": tid, "level": level, "detail": f"{TASTE_CHECKS[tid]}: {r['evidence']}"})
    for dim in sorted(DIMENSIONS, key=lambda d: -losses_by_dim[d]):
        if losses_by_dim[dim] and losses_by_dim[dim] * 2 > len(pairwise):
            ranked.append({"check": f"pairwise {dim}", "level": "loses", "detail": f"build lost {dim} to {losses_by_dim[dim]} of {len(pairwise)} references in both positions"})

    return {
        "decision": decision,
        "forced_choice": fc_results,
        "forced_choice_passed": fc_pass,
        "pairwise": pairwise,
        "pairwise_losses_by_dimension": losses_by_dim,
        "pairwise_wins_by_dimension": wins_by_dim,
        "pairwise_cells_lost": cells_lost,
        "pairwise_cells": cells,
        "pairwise_passed": pairwise_pass,
        "taste_checks": taste_results,
        "taste_kills": kills,
        "craft_gate": craft_results,
        "craft_gate_passed": not craft_fail,
        "craft_not_checked": [cid for cid, r in craft_results.items() if r["result"] == "not_checked"],
        "seat_isolation": isolation,
        "ranked_failures": ranked,
        "notes": notes,
    }


# ---------------------------------------------------------------- capture

def _capture_variant_desktop(
    verify_ui,
    chrome: str,
    url: str,
    shot: Path,
    *,
    width: int,
    height: int,
    scroll_y: int,
    timeout_sec: int,
    device_scale_factor: float = 1.0,
) -> Path | None:
    """Capture an independent scrollbar-free desktop viewport screenshot (different height or scroll offset) for run 2."""
    deadline = time.monotonic() + timeout_sec
    with tempfile.TemporaryDirectory(prefix="critic-run2-chrome-", ignore_cleanup_errors=True) as tmp:
        profile = Path(tmp) / "profile"
        cmd = [
            chrome,
            "--headless=new",
            "--remote-debugging-port=0",
            "--enable-webgl",
            "--ignore-gpu-blocklist",
            "--hide-scrollbars",
            "--no-first-run",
            "--no-default-browser-check",
            f"--user-data-dir={profile}",
            f"--window-size={width},{height}",
            "about:blank",
        ]
        proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        cdp = None
        try:
            port = verify_ui._wait_devtools_port(proc, profile, deadline)
            ws_url = verify_ui._find_page_ws(port, deadline)
            cdp = verify_ui._CDPClient(ws_url, deadline)
            cdp.call("Page.enable", {}, deadline)
            cdp.call("Runtime.enable", {}, deadline)
            cdp.call(
                "Emulation.setDeviceMetricsOverride",
                {"width": width, "height": height, "deviceScaleFactor": device_scale_factor, "mobile": False},
                deadline,
            )
            cdp.call("Emulation.setScrollbarsHidden", {"hidden": True}, deadline)
            nav = cdp.call("Page.navigate", {"url": url}, deadline)
            if nav.get("errorText"):
                return None
            cdp.wait_for_event("Page.loadEventFired", deadline)
            cdp.drain(0.6, deadline)
            if scroll_y > 0:
                cdp.call(
                    "Runtime.evaluate",
                    {"expression": f"window.scrollTo({{ top: {int(scroll_y)}, behavior: 'instant' }})", "returnByValue": True},
                    deadline,
                )
                cdp.drain(0.25, deadline)
            snap = cdp.call("Page.captureScreenshot", {"format": "png"}, deadline)
            data = snap.get("data")
            if data:
                shot.parent.mkdir(parents=True, exist_ok=True)
                shot.write_bytes(base64.b64decode(data))
                return shot
        except Exception:  # noqa: BLE001
            return None
        finally:
            if cdp is not None:
                cdp.close()
            verify_ui._stop_proc(proc)
    return None


def capture_build(
    target: str,
    work: Path,
    timeout_sec: int,
    *,
    desktop_size: tuple[int, int] = DEFAULT_SIZE,
    dpr: int = 1,
    run2_variant: str = DEFAULT_RUN2_VARIANT,
    run2_scroll_px: int = DEFAULT_RUN2_SCROLL_PX,
) -> tuple[Path, Path, Path | None, dict[str, Any]]:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import verify_ui  # noqa: PLC0415

    chrome = verify_ui.find_chromium()
    if not chrome:
        raise CaptureError("no Chromium or Chrome found; pass --build-desktop and --build-mobile screenshots instead")
    server = None
    url = target
    if not re.match(r"^(https?|file)://", target):
        local = _resolve(Path(target))
        if local.is_dir():
            server, port = verify_ui._start_static_server(local)
            url = f"http://127.0.0.1:{port}/"
        elif local.is_file():
            url = local.as_uri()
        else:
            raise PackError(f"target not found: {target}")
    desktop_run2: Path | None = None
    try:
        res = verify_ui.capture_screenshots(
            chrome,
            url,
            work,
            budget_ms=3000,
            timeout_sec=timeout_sec,
            hide_scrollbars=True,
            device_scale_factor=float(dpr),
            desktop_size=desktop_size,
        )
        if run2_variant == "height":
            desktop_run2 = _capture_variant_desktop(
                verify_ui,
                chrome,
                url,
                work / f"desktop-run2-{desktop_size[0]}x{desktop_size[1] + 100}.png",
                width=desktop_size[0],
                height=desktop_size[1] + 100,
                scroll_y=0,
                timeout_sec=timeout_sec,
                device_scale_factor=float(dpr),
            )
        elif run2_variant == "scroll":
            desktop_run2 = _capture_variant_desktop(
                verify_ui,
                chrome,
                url,
                work / f"desktop-run2-scroll-{run2_scroll_px}.png",
                width=desktop_size[0],
                height=desktop_size[1],
                scroll_y=max(1, int(run2_scroll_px)),
                timeout_sec=timeout_sec,
                device_scale_factor=float(dpr),
            )
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
    shots = res.get("screenshots") or {}
    if "desktop" not in shots or "mobile" not in shots:
        raise CaptureError("capture failed: " + "; ".join(res.get("console_errors") or ["no screenshots"]))
    render = {k: res.get(k, []) for k in ("console_errors", "http_errors", "failed_resources", "dom_errors")}
    render["ok"] = bool(res.get("ok"))
    return Path(shots["desktop"]), Path(shots["mobile"]), desktop_run2, render


# ---------------------------------------------------------------- CLI

def _cmd_pack(args: argparse.Namespace) -> int:
    refs_dir = _resolve(args.refs)
    if inside_repo(refs_dir):
        raise PackError(f"refused --refs {refs_dir}: reference screenshots are study material and must live outside any git repo (default {DEFAULT_REFS})")
    refs_run2_dir = _resolve(args.refs_run2) if args.refs_run2 else None
    if refs_run2_dir is not None and inside_repo(refs_run2_dir):
        raise PackError(f"refused --refs-run2 {refs_run2_dir}: reference screenshots must live outside any git repo")
    if args.brief_file:
        brief_path = _resolve(args.brief_file)
        if is_builder_document(brief_path):
            raise PackError(f"refused --brief {brief_path.name}: builder documents never reach the critic; pass the one-paragraph user brief")
        brief = check_brief(brief_path.read_text(encoding="utf-8"), f"--brief {brief_path.name}")
    elif args.brief_text:
        brief = check_brief(args.brief_text, "--brief-text")
    else:
        raise PackError("give --brief FILE or --brief-text TEXT (one paragraph: job and audience)")
    size = parse_size(args.size)
    redactions = parse_redactions(args.redact or [])
    out_dir = _resolve(args.out) if args.out else DEFAULT_PACKS / f"{args.category}-seed{args.seed}"
    key_path = _resolve(args.key) if args.key else out_dir.parent / f"{out_dir.name}.key.json"
    check_destinations(out_dir, key_path)

    available = list_references(refs_dir, args.category, args.ref_glob)
    pick = [p.strip() for p in (args.pick or "").split(",") if p.strip()]
    references = choose_references(available, args.n_refs, pick, _rng(args.seed, "choose-references"))
    references_run2 = find_run2_references(references, refs_run2_dir=refs_run2_dir, category=args.category)

    render = None
    with tempfile.TemporaryDirectory(prefix="critic-pack-") as tmp:
        desktop_run2 = Path(args.build_desktop_run2) if args.build_desktop_run2 else None
        if args.build_desktop:
            desktop = Path(args.build_desktop)
            mobile = Path(args.build_mobile) if args.build_mobile else None
        elif args.target:
            desktop, mobile, captured_run2, render = capture_build(
                args.target,
                Path(tmp),
                args.timeout,
                desktop_size=size,
                dpr=args.dpr,
                run2_variant=args.run2_variant,
                run2_scroll_px=args.run2_scroll_px,
            )
            if desktop_run2 is None:
                desktop_run2 = captured_run2
        else:
            raise PackError("give --target URL_OR_DIR or --build-desktop PNG")
        key = build_pack(
            build_desktop=desktop,
            build_mobile=mobile,
            references=references,
            brief=brief,
            out_dir=out_dir,
            key_path=key_path,
            seed=args.seed,
            category=args.category,
            size=size,
            dpr=args.dpr,
            allow_source_size_mismatch=args.allow_source_size_mismatch,
            redactions=redactions,
            render_check=render,
            build_desktop_run2=desktop_run2,
            references_run2=references_run2,
            run2_offset_px=0 if args.run2_variant == "none" else args.run2_scroll_px,
        )
    print(f"pack: {out_dir}")
    print(f"key (keep away from the critic): {key_path}")
    print(f"references: {', '.join(key['references'])}")
    if render is not None:
        print(f"render check ok: {render['ok']}")
    return 0


def _cmd_score(args: argparse.Namespace) -> int:
    key = json.loads(_resolve(args.key).read_text(encoding="utf-8"))
    parts = [json.loads(_resolve(p).read_text(encoding="utf-8")) for p in args.answer]
    result = score(key, merge_answers(parts))
    if args.calibration_report:
        report = json.loads(_resolve(args.calibration_report).read_text(encoding="utf-8"))
        result["critic_calibrated"] = bool(report.get("calibrated"))
    else:
        result["critic_calibrated"] = None
    if result["decision"] == "SHIP" and not result["critic_calibrated"]:
        result["notes"].append("critic not calibrated: treat SHIP as advisory and have the owner look")
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        print(f"Decision: {result['decision']}")
        for run, r in result["forced_choice"].items():
            print(f"  forced choice {run}: {'pass' if r['passed'] else 'FAIL'} (picked {r['pick']}, build was {r['build_letter']})")
        print(f"  taste kills: {', '.join(result['taste_kills']) or 'none'}")
        print(f"  craft gate: {'pass' if result['craft_gate_passed'] else 'FAIL'}")
        print(f"  pairwise: build lost {result['pairwise_cells_lost']} of {result['pairwise_cells']} cells ({'pass' if result['pairwise_passed'] else 'FAIL'})")
        print("  pairwise losses by dimension: " + ", ".join(f"{d} {n}" for d, n in result["pairwise_losses_by_dimension"].items()))
        for i, item in enumerate(result["ranked_failures"], start=1):
            print(f"  {i}. [{item['level']}] {item['check']}: {item['detail']}")
        for note in result["notes"]:
            print(f"  note: {note}")
    return 0 if result["decision"] == "SHIP" else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build a blind critic pack, or score a critic answer against its key.")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("pack", help="assemble a critic input folder and a hidden answer key")
    p.add_argument("--target", help="build URL or static folder to capture (uses scripts/verify_ui.py)")
    p.add_argument("--build-desktop", help="existing desktop screenshot of the build instead of capturing")
    p.add_argument("--build-desktop-run2", help="optional independent second desktop screenshot of the build for forced-choice run-2 and pairwise pass-2")
    p.add_argument("--build-mobile", help="existing mobile screenshot of the build")
    p.add_argument("--category", required=True, help="reference category subfolder, for example dashboard")
    p.add_argument("--refs", default=str(DEFAULT_REFS), help=f"references root outside any repo (default {DEFAULT_REFS})")
    p.add_argument("--refs-run2", help="optional second references root (<dir>/<category>/<name>.*) for independent run-2 captures")
    p.add_argument("--ref-glob", default="*", help="file pattern inside <refs>/<category>, for example '*-top.png'")
    p.add_argument("--pick", help="comma-separated reference names (file stems) to use instead of a seeded sample")
    p.add_argument("--n-refs", type=int, default=3)
    p.add_argument("--brief", dest="brief_file", help="file holding the one-paragraph user brief")
    p.add_argument("--brief-text", help="the one-paragraph user brief inline")
    p.add_argument("--out", help=f"pack folder (default {DEFAULT_PACKS}/<category>-seed<seed>)")
    p.add_argument("--key", help="answer key path, outside the pack (default <out>.key.json)")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--size", default="1440x900", help="logical viewport size (WIDTHxHEIGHT) for captures and compared images")
    p.add_argument("--dpr", type=int, default=1, help="device scale factor (1 to 4); output pixel dimensions are size * dpr")
    p.add_argument(
        "--allow-source-size-mismatch",
        action="store_true",
        help="allow packing when build and reference source screenshots differ in pixel width or fail to cover the target aspect height",
    )
    p.add_argument(
        "--run2-variant",
        choices=("height", "scroll", "none"),
        default=DEFAULT_RUN2_VARIANT,
        help="how to vary the build capture for forced-choice run-2 when using --target (height: 1440x1000, scroll: vertical offset, none: reuse)",
    )
    p.add_argument(
        "--run2-scroll-px",
        type=int,
        default=DEFAULT_RUN2_SCROLL_PX,
        help=f"vertical scroll or crop offset in px for run-2 framing variation (default {DEFAULT_RUN2_SCROLL_PX})",
    )
    p.add_argument("--redact", action="append", help="SOURCE=x,y,w,h box to pixelate (build, a reference name, or *); repeatable")
    p.add_argument("--timeout", type=int, default=30, help="per-viewport capture timeout in seconds")
    p.set_defaults(func=_cmd_pack)

    s = sub.add_parser("score", help="score the critic answer against the key")
    s.add_argument("--key", required=True)
    s.add_argument("--answer", required=True, action="append", help="critic answer JSON; repeat to merge fragments")
    s.add_argument("--calibration-report", help="JSON written by scripts/calibrate_critic.py --json-out")
    s.add_argument("--json", action="store_true")
    s.set_defaults(func=_cmd_score)

    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except (PackError, AnswerError) as exc:
        print(f"REFUSED: {exc}" if isinstance(exc, PackError) else f"INVALID ANSWER: {exc}", file=sys.stderr)
        return 2
    except CaptureError as exc:
        print(f"CAPTURE FAILED: {exc}", file=sys.stderr)
        return 3
    except (OSError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Standalone zero-dependency Obsidian vault linter.

Imported by Brainstein and copied verbatim into generated brains as
``scripts/lint_vault.py`` so generated repos never depend on Brainstein.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path
from typing import Any

try:
    from .markdown_links import wikilink_bodies
except ImportError:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from _markdown_links import wikilink_bodies  # noqa: E402


REQUIRED_VAULT_FILES = (
    "CODEX.md",
    "README.md",
    "shipping-rules.md",
    ".raw/.manifest.json",
    "wiki/hot.md",
    "wiki/index.md",
    "wiki/overview.md",
    "wiki/log.md",
    "wiki/meta/Start Here.md",
)


def has_frontmatter(text: str) -> bool:
    """Return True if ``text`` opens with a YAML frontmatter delimiter (LF or CRLF)."""
    cleaned = text.lstrip("\ufeff")
    return cleaned.startswith("---\n") or cleaned.startswith("---\r\n")


def index_vault_notes(vault: Path) -> tuple[list[Path], dict[str, Path], dict[str, Path], set[str]]:
    """Index wiki notes, top-level governance notes, and non-note vault files."""
    wiki_dir = vault / "wiki"
    notes = sorted(p for p in wiki_dir.rglob("*.md") if ".raw" not in p.parts) if wiki_dir.exists() else []
    stems: dict[str, Path] = {}
    rels: dict[str, Path] = {}
    for p in notes:
        stems[p.stem.lower()] = p
        rel_no_ext = p.relative_to(vault).with_suffix("").as_posix().lower()
        rels[rel_no_ext] = p
        if rel_no_ext.startswith("wiki/"):
            rels[rel_no_ext[len("wiki/"):]] = p
    for top in ("CODEX.md", "README.md", "shipping-rules.md"):
        top_path = vault / top
        if top_path.is_file():
            stems.setdefault(top_path.stem.lower(), top_path)
            rels.setdefault(top_path.stem.lower(), top_path)
    files = {f.relative_to(vault).as_posix().lower() for f in vault.rglob("*") if f.is_file()}
    return notes, stems, rels, files


def file_link_resolves(target: str, files: set[str]) -> bool:
    """Match a non-note link target by vault-relative path, never as a glob or outside the vault."""
    key = target.strip().lstrip("/").lower()
    return bool(key) and ".." not in key.split("/") and (key in files or any(f.endswith("/" + key) for f in files))


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def check_raw_manifest(vault: Path, errors: list[str], *, require_non_empty: bool = False) -> None:
    vault = vault.expanduser().resolve()
    manifest_path = vault / ".raw" / ".manifest.json"
    if not manifest_path.exists():
        return
    try:
        data = json.loads(manifest_path.read_text(encoding="utf-8"))
    except ValueError as exc:
        errors.append(f"invalid raw manifest: {exc}")
        return
    if not isinstance(data, dict):
        errors.append("raw manifest must be a JSON object")
        return
    sources = data.get("sources", [])
    if not isinstance(sources, list):
        errors.append("raw manifest sources must be a list")
        return
    if require_non_empty and not sources:
        errors.append("raw manifest must include at least one source")
        return
    seen_paths: set[str] = set()
    for index, entry in enumerate(sources, start=1):
        label = f"raw manifest source #{index}"
        if not isinstance(entry, dict):
            errors.append(f"{label} must be an object")
            continue
        rel = entry.get("path")
        expected = entry.get("sha256")
        if not isinstance(rel, str) or not rel.strip():
            errors.append(f"{label} missing path")
            continue
        rel = rel.strip()
        if rel in seen_paths:
            errors.append(f"duplicate raw manifest path: {rel}")
        seen_paths.add(rel)
        if rel.startswith("/") or ".." in Path(rel).parts:
            errors.append(f"{label} has unsafe path: {rel}")
            continue
        source = vault / rel
        if source.is_symlink() or not source.resolve().is_relative_to(vault):
            errors.append(f"{label} symlink or path outside vault: {rel}")
            continue
        if not source.is_file():
            errors.append(f"{label} missing file: {rel}")
            continue
        if not isinstance(expected, str) or not re.fullmatch(r"[0-9a-f]{64}", expected):
            errors.append(f"{label} missing valid sha256")
            continue
        if sha256_file(source) != expected:
            errors.append(f"{label} sha256 mismatch: {rel}")


def lint_vault(vault: Path, *, template: bool = False) -> dict[str, Any]:
    vault = vault.expanduser().resolve()
    errors: list[str] = []
    warnings: list[str] = []
    if not vault.is_dir():
        return {
            "schema": "brainstein.vault-lint.v1",
            "vault": str(vault),
            "ok": False,
            "errors": [f"not a directory: {vault}"],
            "warnings": [],
        }

    for rel in REQUIRED_VAULT_FILES:
        if not (vault / rel).exists():
            errors.append(f"missing {rel}")
    has_dashboard = (
        (vault / "wiki" / "meta" / "dashboard.md").exists()
        or (vault / "wiki" / "meta" / "dashboard.base").exists()
        or (vault / "wiki" / "dashboards" / "Release Gates Dashboard.md").exists()
    )
    if not has_dashboard:
        errors.append("missing wiki/meta/dashboard.md")

    check_raw_manifest(vault, errors)

    graph = vault / ".obsidian" / "graph.json"
    if graph.exists():
        try:
            data = json.loads(graph.read_text(encoding="utf-8"))
        except ValueError as exc:
            errors.append(f"invalid graph.json: {exc}")
        else:
            if len(data.get("colorGroups") or []) < 4:
                errors.append("graph.json has fewer than 4 color groups")

    notes, stems, rels, files = index_vault_notes(vault)
    incoming = {p: 0 for p in notes}
    outgoing = {p: 0 for p in notes}
    duplicate_stems: dict[str, list[str]] = {}
    frontmatter_errors: list[str] = []
    dead_wikilinks: list[str] = []

    for path in notes:
        rel_posix = path.relative_to(vault).as_posix()
        duplicate_stems.setdefault(path.stem.lower(), []).append(rel_posix)
        text = path.read_text(encoding="utf-8", errors="replace")
        if not has_frontmatter(text):
            msg = f"missing frontmatter: {rel_posix}"
            errors.append(msg)
            frontmatter_errors.append(msg)
        if re.search(r"\{\{(?!date|owner|client_slug|client_name)[^}]+\}\}|__[A-Z0-9_]+__|\bTODO\b", text):
            errors.append(f"unresolved placeholder in {rel_posix}")
        if any(part in {"deliverables", "reports"} for part in path.parts):
            if "[[" not in text and ".raw/" not in text and "sha256" not in text.lower():
                errors.append(f"deliverable/report lacks source citation: {rel_posix}")
        for raw in wikilink_bodies(text):
            raw_target = raw.split("|", 1)[0].split("#", 1)[0].strip()
            target = raw_target.strip().removesuffix(".md").removesuffix(".canvas").strip()
            if not target:
                continue
            outgoing[path] += 1
            key = target.lower()
            if key in stems:
                target_path = stems[key]
                if target_path in incoming:
                    incoming[target_path] += 1
            elif key in rels:
                target_path = rels[key]
                if target_path in incoming:
                    incoming[target_path] += 1
            elif not file_link_resolves(raw_target, files):
                msg = f"dead wikilink in {rel_posix}: {raw}"
                errors.append(msg)
                dead_wikilinks.append(msg)

    zero_in = [p.relative_to(vault).as_posix() for p in notes if incoming[p] == 0]
    zero_out = [p.relative_to(vault).as_posix() for p in notes if outgoing[p] == 0]
    if zero_in:
        warnings.append("zero incoming wiki notes: " + ", ".join(zero_in[:20]))
    if zero_out:
        warnings.append("zero outgoing wiki notes: " + ", ".join(zero_out[:20]))
    for stem, paths in duplicate_stems.items():
        if stem != "_index" and len(paths) > 1:
            errors.append(f"duplicate note stem {stem}: {', '.join(paths)}")

    return {
        "schema": "brainstein.vault-lint.v1",
        "vault": str(vault),
        "ok": not errors,
        "errors": errors,
        "frontmatter_errors": frontmatter_errors,
        "dead_wikilinks": dead_wikilinks,
        "warnings": warnings,
        "note_count": len(notes),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Lint a brain vault.")
    parser.add_argument("--vault", required=True)
    parser.add_argument("--template", action="store_true")
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    report = lint_vault(Path(args.vault), template=args.template)
    passed = report["ok"] and not (args.strict and report["warnings"])
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        for warning in report["warnings"]:
            print(f"WARNING: {warning}")
        for error in report["errors"]:
            print(f"ERROR: {error}", file=sys.stderr)
        print("Vault lint passed" if passed else "Vault lint failed")

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())

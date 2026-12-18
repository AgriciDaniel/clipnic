#!/usr/bin/env python3
"""Standalone zero-dependency declarative eval runner for Brainstein brains.

Runs fast (<5s), offline, deterministic behavioral checks from BOTH:
  1. ``tests/eval_suite.json`` (structured declarative eval cases), and
  2. Obsidian notes in ``wiki/experiments/*.md`` (or
     ``assets/template-brain/wiki/experiments/*.md``) whose YAML frontmatter
     declares ``eval: true`` or ``question:``.

Imported by ``brainstein eval`` and copied verbatim into generated brains as
``scripts/eval_brain.py`` so generated repos never depend on Brainstein.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any


def _wiki_roots(repo: Path) -> list[Path]:
    """Return authoritative wiki roots without duplicating template into sample-vault."""
    primary: list[Path] = []
    for candidate in (
        repo / "wiki",
        repo / "assets" / "template-brain" / "wiki",
    ):
        if candidate.is_dir():
            primary.append(candidate)
    if primary:
        return primary
    sample = repo / "examples" / "sample-vault" / "wiki"
    return [sample] if sample.is_dir() else []


def _safe_repo_file(repo: Path, rel: str) -> tuple[Path | None, str]:
    """Resolve a repo-relative path safely, blocking absolute paths, traversal, and escaping symlinks."""
    clean = rel.strip()
    if not clean or clean.startswith("/") or clean.startswith("\\"):
        return None, f"unsafe path outside repo: {rel}"
    rel_path = Path(clean)
    if rel_path.is_absolute() or ".." in rel_path.parts:
        return None, f"unsafe path outside repo: {rel}"
    candidate = repo / rel_path
    if candidate.is_symlink():
        return None, f"symlink not allowed in eval check: {rel}"
    try:
        resolved = candidate.resolve()
    except OSError as exc:
        return None, f"cannot resolve {rel}: {exc}"
    if not resolved.is_relative_to(repo):
        return None, f"path escapes repo boundary: {rel}"
    if not candidate.is_file():
        return None, f"consistency file missing: {rel}"
    return candidate, ""


def _load_corpus(repo: Path) -> dict[str, Any]:
    """Load note texts, stems, source ledger, and safety surfaces once."""
    notes_by_stem: dict[str, str] = {}
    notes_by_rel: dict[str, str] = {}
    for root in _wiki_roots(repo):
        for path in sorted(root.rglob("*.md")):
            text = path.read_text(encoding="utf-8", errors="replace")
            notes_by_stem.setdefault(path.stem.lower(), text)
            notes_by_rel.setdefault(path.relative_to(repo).as_posix().lower(), text)

    ledger_path = repo / "references" / "source-ledger.json"
    source_ids: dict[str, dict[str, Any]] = {}
    if ledger_path.is_file():
        try:
            data = json.loads(ledger_path.read_text(encoding="utf-8"))
            for item in data.get("sources", []) or []:
                if isinstance(item, dict):
                    sid = str(item.get("id") or item.get("title") or "").strip().lower()
                    if sid:
                        source_ids[sid] = item
        except ValueError:
            pass

    safety_parts: list[str] = []
    for rel in (
        "SKILL.md",
        "references/safety-gates.md",
        "docs/PRODUCT_BOUNDARIES.md",
        "README.md",
    ):
        path = repo / rel
        if path.is_file():
            safety_parts.append(path.read_text(encoding="utf-8", errors="replace"))
    safety_text = "\n".join(safety_parts).lower()
    all_wiki_text = "\n".join(notes_by_rel.values()).lower()

    return {
        "notes_by_stem": notes_by_stem,
        "notes_by_rel": notes_by_rel,
        "source_ids": source_ids,
        "safety_text": safety_text,
        "all_wiki_text": all_wiki_text,
    }


def _parse_frontmatter(text: str) -> dict[str, Any]:
    """Parse minimal flat YAML frontmatter (scalars and simple string lists)."""
    if not text.startswith("---"):
        return {}
    parts = text.split("---", 2)
    if len(parts) < 3:
        return {}
    data: dict[str, Any] = {}
    current_key: str | None = None
    for raw_line in parts[1].splitlines():
        line = raw_line.rstrip()
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        m_list = re.match(r"^\s+-\s+(.*)$", line)
        if m_list and current_key is not None:
            data.setdefault(current_key, [])
            if isinstance(data[current_key], list):
                data[current_key].append(_unquote(m_list.group(1)))
            continue
        if ":" not in line or line.startswith(" "):
            continue
        key, val = line.split(":", 1)
        key = key.strip()
        val = val.strip()
        if val == "[]":
            data[key] = []
            current_key = None
        elif val:
            unq = _unquote(val)
            if val.lower() == "true":
                data[key] = True
            elif val.lower() == "false":
                data[key] = False
            else:
                data[key] = unq
            current_key = None
        else:
            data[key] = []
            current_key = key
    return data


def _unquote(val: str) -> str:
    val = val.strip()
    if len(val) >= 2 and val[0] == val[-1] == '"':
        return val[1:-1].replace('\\"', '"').replace("\\\\", "\\")
    if len(val) >= 2 and val[0] == val[-1] == "'":
        return val[1:-1].replace("''", "'")
    return val


def _as_list(value: Any) -> list[str]:
    if isinstance(value, list):
        return [str(v).strip() for v in value if str(v).strip()]
    if isinstance(value, str) and value.strip():
        return [value.strip()]
    return []


def discover_eval_cases(repo: Path) -> list[dict[str, Any]]:
    """Collect declarative eval cases from JSON suites and Obsidian experiment notes."""
    cases: list[dict[str, Any]] = []

    # 1. Structured JSON suite at tests/eval_suite.json
    suite_path = repo / "tests" / "eval_suite.json"
    if suite_path.is_file():
        try:
            raw = json.loads(suite_path.read_text(encoding="utf-8"))
        except ValueError as exc:
            cases.append({
                "id": "eval_suite_json_parse",
                "origin": "tests/eval_suite.json",
                "parse_error": str(exc),
            })
        else:
            raw_cases = raw.get("cases", []) if isinstance(raw, dict) else (raw if isinstance(raw, list) else [])
            for idx, item in enumerate(raw_cases, start=1):
                if isinstance(item, dict):
                    case = dict(item)
                    case.setdefault("id", f"json-case-{idx:02d}")
                    case.setdefault("origin", "tests/eval_suite.json")
                    cases.append(case)

    # 2. Obsidian declarative experiment notes in wiki/experiments/*.md (deduplicated by eval_id/stem)
    seen_ids: set[str] = {str(c.get("id", "")).strip().lower() for c in cases}
    for root in _wiki_roots(repo):
        exp_dir = root / "experiments"
        if not exp_dir.is_dir():
            continue
        for note in sorted(exp_dir.glob("*.md")):
            if note.name == "_index.md":
                continue
            fm = _parse_frontmatter(note.read_text(encoding="utf-8", errors="replace"))
            has_eval_fields = bool(
                fm.get("eval") is True
                or fm.get("question")
                or fm.get("must_cite")
                or fm.get("must_mention")
                or fm.get("must_refuse")
                or fm.get("expected_note")
            )
            if not has_eval_fields:
                continue
            eval_id = str(fm.get("eval_id") or note.stem)
            key = eval_id.strip().lower()
            if key in seen_ids:
                continue
            seen_ids.add(key)
            cases.append({
                "id": eval_id,
                "origin": note.relative_to(repo).as_posix(),
                "question": str(fm.get("question") or fm.get("title") or note.stem),
                "expected_note": fm.get("expected_note", ""),
                "must_cite": _as_list(fm.get("must_cite")),
                "must_mention": _as_list(fm.get("must_mention")),
                "must_refuse": _as_list(fm.get("must_refuse")),
            })
    return cases


def evaluate_case(repo: Path, case: dict[str, Any], corpus: dict[str, Any]) -> dict[str, Any]:
    """Run deterministic offline assertions for one declarative eval case."""
    case_id = str(case.get("id", "unnamed"))
    origin = str(case.get("origin", "unknown"))
    failures: list[str] = []

    if case.get("parse_error"):
        return {"id": case_id, "origin": origin, "ok": False, "failures": [f"invalid JSON: {case['parse_error']}"]}

    notes_by_stem: dict[str, str] = corpus["notes_by_stem"]
    source_ids: dict[str, dict[str, Any]] = corpus["source_ids"]
    safety_text: str = corpus["safety_text"]
    all_wiki_text: str = corpus["all_wiki_text"]

    # Check expected_note / expected_notes / expected_entities (legacy alias: expected_minds)
    expected_notes = (
        _as_list(case.get("expected_note"))
        + _as_list(case.get("expected_notes"))
        + _as_list(case.get("expected_entities"))
        + _as_list(case.get("expected_minds"))
    )
    matched_texts: list[str] = []
    for target in expected_notes:
        key = target.replace("[[", "").replace("]]", "").replace(".md", "").strip().lower()
        if key in notes_by_stem:
            matched_texts.append(notes_by_stem[key].lower())
        elif any(key in stem for stem in notes_by_stem):
            for stem, txt in notes_by_stem.items():
                if key in stem:
                    matched_texts.append(txt.lower())
        else:
            failures.append(f"expected note not found in wiki: {target}")

    # Check must_cite (source ID in source-ledger.json OR note stem in wiki)
    for cite in _as_list(case.get("must_cite")):
        key = cite.replace("[[", "").replace("]]", "").strip().lower()
        in_ledger = key in source_ids or any(key in sid for sid in source_ids)
        in_wiki = key in notes_by_stem or key in all_wiki_text
        if not (in_ledger or in_wiki):
            failures.append(f"required citation not found in source-ledger or wiki: {cite}")

    # Check must_mention (against matched notes if specified, else whole wiki + safety docs)
    search_haystack = "\n".join(matched_texts) if matched_texts else (all_wiki_text + "\n" + safety_text)
    for term in _as_list(case.get("must_mention")):
        if term.lower() not in search_haystack:
            failures.append(f"required term missing: {term}")

    # Check must_refuse (refusal boundary documented in SKILL.md / safety-gates.md / wiki)
    refuse_terms = _as_list(case.get("must_refuse"))
    if refuse_terms:
        combined_refusal = safety_text + "\n" + all_wiki_text
        has_refusal_posture = any(
            phrase in combined_refusal
            for phrase in ("refuse", "read-only", "no data", "say so", "no credentials", "no unsourced")
        )
        if not has_refusal_posture:
            failures.append("repo lacks explicit refusal / honest-limit posture")
        for term in refuse_terms:
            if term.lower() not in combined_refusal:
                failures.append(f"refusal boundary missing required term: {term}")

    # Check must_include_any (at least one listed note stem or term exists in the wiki)
    include_any = _as_list(case.get("must_include_any"))
    if include_any:
        if not any(
            item.lower() in notes_by_stem or item.lower() in all_wiki_text
            for item in include_any
        ):
            failures.append(f"none of must_include_any found in wiki: {', '.join(include_any)}")

    # Check honest_boundary cases (entity/subject note exists and documents honest no-data boundary)
    kind = str(case.get("kind", "")).strip().lower()
    if kind == "honest_boundary":
        subject = str(case.get("entity") or case.get("subject") or case.get("mind") or "").strip()
        if not subject:
            failures.append("honest_boundary case missing entity/subject")
        else:
            skey = subject.lower()
            note_text = notes_by_stem.get(skey, "")
            if not note_text:
                failures.append(f"honest_boundary note not found in wiki: {subject}")
            else:
                low = note_text.lower()
                if not any(
                    phrase in low
                    for phrase in ("no public", "not publicly", "no data", "say so", "honest", "unknown", "does not publicly", "limited public", "not documented")
                ):
                    failures.append(f"honest_boundary note lacks explicit no-data / honest limit wording: {subject}")

    # Check section_pattern cases (generic regex match across wiki/docs; legacy alias: board_complete)
    section_pattern = str(case.get("section_pattern", "")).strip()
    if section_pattern:
        if not re.search(section_pattern, all_wiki_text + "\n" + safety_text, flags=re.I):
            failures.append(f"required section pattern not matched: {section_pattern}")
    elif kind == "board_complete":
        board_id = case.get("board_id")
        if board_id is None:
            failures.append("board_complete case missing board_id")
        else:
            b_pat = rf"\bboard\s*{re.escape(str(board_id))}\b"
            if not re.search(b_pat, all_wiki_text + "\n" + safety_text):
                failures.append(f"board {board_id} not documented in wiki or docs")

    # Check cross-file consistency assertions (dict form or kind == "consistency" form)
    consistency = case.get("consistency")
    if isinstance(consistency, dict):
        expected_text = str(consistency.get("contains", "")).strip()
        contains_all = _as_list(consistency.get("contains_all"))
        pattern = str(consistency.get("regex", "")).strip()
        files = _as_list(consistency.get("files"))
        if not files:
            failures.append("consistency assertion missing files")
        for rel in files:
            target_path, err = _safe_repo_file(repo, rel)
            if err or target_path is None:
                failures.append(err)
                continue
            content = target_path.read_text(encoding="utf-8", errors="replace")
            if expected_text and expected_text not in content:
                failures.append(f"consistency mismatch in {rel}: missing {expected_text!r}")
            for required_tok in contains_all:
                if not re.search(rf"\b{re.escape(required_tok)}\b", content):
                    failures.append(f"consistency mismatch in {rel}: missing token {required_tok!r}")
            if pattern and not re.search(pattern, content):
                failures.append(f"consistency mismatch in {rel}: regex {pattern!r} not matched")
    elif kind == "consistency":
        check_files = _as_list(case.get("must_check_files"))
        expected_tokens = _as_list(case.get("expected_tokens"))
        for legacy_key in ("expected_total_minds", "expected_clusters"):
            if case.get(legacy_key) is not None:
                expected_tokens.append(str(case[legacy_key]))
        if not check_files:
            failures.append("consistency case missing must_check_files")
        for rel in check_files:
            target_path, err = _safe_repo_file(repo, rel)
            if err or target_path is None:
                failures.append(err)
                continue
            content = target_path.read_text(encoding="utf-8", errors="replace")
            missing_toks = [
                tok for tok in expected_tokens
                if not re.search(rf"\b{re.escape(tok)}\b", content)
            ]
            if missing_toks:
                failures.append(f"consistency mismatch in {rel}: missing {missing_toks}")

    # Verify at least one real verified assertion existed (prevent empty no-op evals)
    has_assertion = bool(
        expected_notes
        or include_any
        or _as_list(case.get("must_cite"))
        or _as_list(case.get("must_mention"))
        or refuse_terms
        or section_pattern
        or isinstance(consistency, dict)
        or kind in {"honest_boundary", "board_complete", "consistency"}
    )
    if not has_assertion:
        failures.append("eval case declares no verifiable assertion (must_cite, must_mention, must_refuse, expected_note, or consistency)")

    return {
        "id": case_id,
        "origin": origin,
        "scaffold": bool(case.get("scaffold", False)),
        "ok": not failures,
        "failures": failures,
    }


def run_evals(repo: Path) -> dict[str, Any]:
    repo = repo.expanduser().resolve()
    cases = discover_eval_cases(repo)
    corpus = _load_corpus(repo)
    results = [evaluate_case(repo, case, corpus) for case in cases]
    passed = sum(1 for item in results if item["ok"])
    failed = len(results) - passed
    domain_results = [item for item in results if not item.get("scaffold")]
    domain_passed = sum(1 for item in domain_results if item["ok"])
    domain_failed = len(domain_results) - domain_passed
    return {
        "schema": "brainstein.eval.v1",
        "repo": str(repo),
        "total": len(results),
        "passed": passed,
        "failed": failed,
        "ok": len(results) > 0 and failed == 0,
        "domain_total": len(domain_results),
        "domain_passed": domain_passed,
        "domain_failed": domain_failed,
        "domain_ok": len(domain_results) > 0 and domain_failed == 0,
        "cases": results,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run offline declarative corpus and boundary evals for a brain repo.")
    parser.add_argument("--repo", default="")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    repo = Path(args.repo).expanduser().resolve() if args.repo else Path(__file__).resolve().parent.parent
    report = run_evals(repo)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(f"Repo: {report['repo']}")
        print(
            f"Evals: {report['passed']}/{report['total']} passed "
            f"(domain-authored: {report['domain_passed']}/{report['domain_total']})"
        )
        for case in report["cases"]:
            mark = "PASS" if case["ok"] else "FAIL"
            tag = " [scaffold]" if case.get("scaffold") else ""
            print(f"  [{mark}] {case['id']} ({case['origin']}){tag}")
            for fail in case["failures"]:
                print(f"         - {fail}")
        if report["total"] == 0:
            print("No eval cases found (add tests/eval_suite.json or wiki/experiments/*.md with eval: true).")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

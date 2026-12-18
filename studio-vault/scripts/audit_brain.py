#!/usr/bin/env python3
"""Standalone zero-dependency maturity and freshness audit engine.

Imported by ``brainstein/audit.py`` and copied verbatim into generated brains
as ``scripts/audit_brain.py`` so generated repos run the exact same maturity
gates with zero Brainstein install dependency.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from datetime import date
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

try:
    from .eval_runner import run_evals as _run_evals
except (ImportError, SyntaxError):
    _HERE = Path(__file__).resolve().parent
    if str(_HERE) not in sys.path:
        sys.path.insert(0, str(_HERE))
    try:
        from eval_brain import run_evals as _run_evals  # type: ignore[import-not-found]
    except (ImportError, SyntaxError):
        _run_evals = None  # type: ignore[assignment]

try:
    from .vault_lint import lint_vault as _lint_vault
except (ImportError, SyntaxError):
    _HERE_VL = Path(__file__).resolve().parent
    if str(_HERE_VL) not in sys.path:
        sys.path.insert(0, str(_HERE_VL))
    try:
        from lint_vault import lint_vault as _lint_vault  # type: ignore[import-not-found]
    except (ImportError, SyntaxError):
        _lint_vault = None  # type: ignore[assignment]


MATURITY_ORDER = ["scaffolded", "researched", "domain-adapted", "demo-verified", "market-ready"]
RESEARCH_FILES = [
    "references/current-requirements.md",
    "references/market-research.md",
    "references/source-map.md",
    "references/safety-gates.md",
]
SOURCE_PACK_FILES = [
    "references/product-spec.md",
    "references/source-map.md",
    "references/current-requirements.md",
    "references/market-research.md",
    "references/safety-gates.md",
    "references/source-manifest-template.md",
    "references/research-plan.md",
    "references/adapter-plan.md",
    "references/source-ledger.json",
    "references/adapter-manifest.json",
]
PLACEHOLDER_PATTERNS = [
    re.compile(r"\bTBD\b", re.I),
    re.compile(r"research required", re.I),
    re.compile(r"release blocked", re.I),
    re.compile(r"add .* before release", re.I),
    re.compile(r"replace this example", re.I),
]
HIGH_STAKES_TERMS = {
    "accounting",
    "tax",
    "legal",
    "medical",
    "health",
    "finance",
    "financial",
    "compliance",
    "payroll",
    "security",
    "insurance",
    "investment",
}
FAST_MOVING_TERMS = {
    "ads",
    "advertising",
    "api",
    "platform",
    "social",
    "youtube",
    "tiktok",
    "meta",
    "google",
    "linkedin",
    "ai",
}
PRIMARY_SOURCE_TYPES = {
    "official",
    "primary",
    "vendor",
    "regulator",
    "government",
    "standards",
    "standards-body",
    "authority",
    "api-docs",
}
DISALLOWED_SOURCE_HOSTS = {
    "example.com",
    "www.example.com",
    "example.org",
    "www.example.org",
    "example.net",
    "www.example.net",
    "localhost",
    "127.0.0.1",
    "0.0.0.0",
}
MATURITY_SCORE_CAP = {
    "scaffolded": 59,
    "researched": 74,
    "domain-adapted": 84,
    "demo-verified": 89,
    "market-ready": 100,
}
GENERIC_SCRIPT_NAMES = {
    "ingest_source.py",
    "synthesize_brain.py",
    "render_brain_report.py",
    "scaffold_vault.py",
    "lint_vault.py",
    "build_demo_vault.py",
    "guide_next_action.py",
    "audit_brain.py",
    "package_release.py",
    "generate_vault_visuals.py",
    "eval_brain.py",
    "_markdown_links.py",
}
KNOWLEDGE_BRAIN_TYPES = {"knowledge", "domain-research", "domain-research-brain", "knowledge-brain"}


def audit_context() -> dict[str, Any]:
    """Describe the real-time audit clock or an explicit fixture replay clock."""
    configured = os.environ.get("BRAINSTEIN_AUDIT_REFERENCE_DATE")
    if not configured:
        return {
            "as_of_date": date.today().isoformat(),
            "historical_replay": False,
            "source": "system-current-date",
        }
    parsed = parse_iso_date(configured)
    if parsed is None:
        raise ValueError("BRAINSTEIN_AUDIT_REFERENCE_DATE must be YYYY-MM-DD")
    return {
        "as_of_date": parsed.isoformat(),
        "historical_replay": True,
        "source": "BRAINSTEIN_AUDIT_REFERENCE_DATE",
    }


def audit_reference_date() -> date:
    return date.fromisoformat(str(audit_context()["as_of_date"]))


def detect_brain_type(repo: Path) -> str:
    """Read brain_type from specs/*.yaml or adapter-manifest.json; defaults to 'adapter'."""
    specs_dir = repo / "specs"
    if specs_dir.is_dir():
        for path in sorted(specs_dir.glob("*.yaml")):
            text = read(path)
            m = re.search(r'(?m)^\s*brain_type\s*:\s*["\']?([A-Za-z0-9_-]+)["\']?', text)
            if m:
                return m.group(1).strip().lower()
    manifest_path = repo / "references" / "adapter-manifest.json"
    if manifest_path.is_file():
        data, errors = load_json_object(manifest_path)
        if not errors:
            mode = clean_string(data.get("mode")).lower()
            if mode in {"knowledge-only", "knowledge"}:
                return "knowledge"
    return "adapter"


def is_evergreen_source(source: dict[str, Any]) -> bool:
    if source.get("evergreen") is True:
        return True
    refresh = source.get("refresh_due")
    if refresh is None:
        return source.get("evergreen") is True or "evergreen" in clean_string(source.get("cadence")).lower()
    if isinstance(refresh, str) and refresh.strip().lower() == "evergreen":
        return True
    return False


def contains_word(text: str, terms: set[str]) -> bool:
    """Word-boundary match so 'ai' never matches 'brain', 'domain', or 'claim'."""
    lowered = text.lower()
    return any(re.search(rf"\b{re.escape(term)}\b", lowered) for term in terms)


def is_high_stakes(text: str) -> bool:
    return contains_word(text, HIGH_STAKES_TERMS)


def is_fast_moving(text: str) -> bool:
    return contains_word(text, FAST_MOVING_TERMS)


def is_placeholder(text: str) -> bool:
    return any(pattern.search(text) for pattern in PLACEHOLDER_PATTERNS)


def load_json_object(path: Path) -> tuple[dict[str, Any], list[str]]:
    if not path.exists():
        return {}, [f"missing {path.name}"]
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        return {}, [str(exc)]
    if not isinstance(data, dict):
        return {}, ["top-level value must be an object"]
    return data, []


def clean_string(value: object) -> str:
    return value.strip() if isinstance(value, str) else ""


def parse_iso_date(value: str) -> date | None:
    try:
        return date.fromisoformat(value)
    except ValueError:
        return None


def is_valid_source_url(value: str) -> bool:
    if not value or "TBD" in value.upper():
        return False
    try:
        parsed = urlparse(value)
        host = (parsed.hostname or "").lower()
    except ValueError:
        return False
    return parsed.scheme in {"http", "https"} and bool(host) and host not in DISALLOWED_SOURCE_HOSTS


def manifest_entry_path(entry: object) -> str:
    if isinstance(entry, str):
        return entry
    if not isinstance(entry, dict):
        return ""
    for key in ("path", "schema_path", "module", "fixture", "test"):
        value = entry.get(key)
        if isinstance(value, str) and value.strip():
            return value.strip()
    return ""


def read(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except FileNotFoundError:
        return ""


def check_source_ledger(
    repo: Path, *, requires_fresh: bool
) -> tuple[bool, int, list[str], list[str], list[str]]:
    """Validate source-ledger.json.

    Returns ``(ok, score, notes, critical, stale_sources)``.
    Stale ``refresh_due`` entries are tracked separately in ``stale_sources``
    rather than erasing structural research maturity back to ``scaffolded``.
    """
    path = repo / "references" / "source-ledger.json"
    notes: list[str] = []
    critical: list[str] = []
    stale_sources: list[str] = []
    if not path.exists():
        notes.append("missing references/source-ledger.json")
        return False, 35, notes, critical, stale_sources

    data, errors = load_json_object(path)
    if errors:
        critical.extend(f"invalid source-ledger.json: {error}" for error in errors)
        return False, 0, notes, critical, stale_sources

    sources = data.get("sources")
    if not isinstance(sources, list) or not sources:
        notes.append("source-ledger.json has no captured sources")
        critical.append("source-ledger has no captured official/primary sources")
        return False, 35, notes, critical, stale_sources

    ref_date = audit_reference_date()
    official_count = 0
    for index, source in enumerate(sources, start=1):
        label = f"source-ledger source #{index}"
        if not isinstance(source, dict):
            critical.append(f"{label} must be an object")
            continue

        title = clean_string(source.get("title"))
        url = clean_string(source.get("url"))
        source_type = clean_string(source.get("source_type")).lower()
        retrieved = clean_string(source.get("retrieved"))
        refresh_raw = source.get("refresh_due")
        refresh_due = clean_string(refresh_raw)
        claims = source.get("claims")

        if not title:
            critical.append(f"{label} missing title")
        if not is_valid_source_url(url):
            critical.append(f"{label} has invalid or placeholder URL")
        if source_type not in PRIMARY_SOURCE_TYPES and source_type not in {"market", "practitioner", "supporting", "fixture"}:
            critical.append(f"{label} has unsupported source_type")
        if source_type in PRIMARY_SOURCE_TYPES:
            official_count += 1

        retrieved_date = parse_iso_date(retrieved)
        if retrieved_date is None:
            critical.append(f"{label} missing valid retrieved date")
        elif retrieved_date > ref_date:
            critical.append(f"{label} has future retrieved date")

        if not isinstance(claims, list) or not any(clean_string(claim) for claim in claims):
            critical.append(f"{label} must list sourced claims")

        if not is_evergreen_source(source):
            refresh_date = parse_iso_date(refresh_due)
            if requires_fresh and refresh_date is None:
                critical.append(f"{label} missing valid refresh_due date")
            elif refresh_date is not None and refresh_date < ref_date:
                sid = clean_string(source.get("id")) or title or label
                stale_sources.append(f"{sid} (refresh_due {refresh_date.isoformat()})")
                notes.append(f"{label} refresh_due is stale ({refresh_date.isoformat()})")

    minimum_official = 2 if requires_fresh else 1
    if official_count < minimum_official:
        critical.append(f"source-ledger needs at least {minimum_official} official/primary sources")

    # Freshness is tracked orthogonally from structural maturity: do not crush
    # structural current_research score to zero purely from stale refresh dates.
    structural_notes = [n for n in notes if "refresh_due is stale" not in n]
    score = 100 - 12 * len(structural_notes) - 18 * len(critical)
    return not critical, max(0, score), notes, critical, stale_sources


def check_research(repo: Path) -> tuple[bool, int, list[str], list[str], list[str]]:
    notes: list[str] = []
    critical: list[str] = []
    score = 100
    research_context = read(repo / "references" / "product-spec.md") + "\n" + read(repo / "README.md")
    high_stakes = is_high_stakes(research_context)
    fast_moving = is_fast_moving(research_context)
    for rel in RESEARCH_FILES:
        path = repo / rel
        if not path.exists():
            notes.append(f"missing {rel}")
            critical.append(f"missing research file: {rel}")
            score -= 25
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        if is_placeholder(text):
            notes.append(f"placeholder research remains in {rel}")
            critical.append(f"placeholder research remains: {rel}")
            score -= 20
        if rel.endswith("current-requirements.md") and not re.search(r"\b20\d\d-\d\d-\d\d\b", text):
            notes.append(f"missing retrieval dates in {rel}")
            score -= 10

    ledger_ok, ledger_score, ledger_notes, ledger_critical, stale_sources = check_source_ledger(
        repo, requires_fresh=high_stakes or fast_moving
    )
    notes.extend(ledger_notes)
    critical.extend(ledger_critical)
    if high_stakes and not (repo / "references" / "current-requirements.md").exists():
        critical.append("high-stakes domain missing current requirements")
    return not critical and ledger_ok, max(0, min(score, ledger_score)), notes, critical, stale_sources


def check_adapter_manifest(repo: Path) -> tuple[bool, int, list[str], list[str]]:
    path = repo / "references" / "adapter-manifest.json"
    notes: list[str] = []
    critical: list[str] = []
    brain_type = detect_brain_type(repo)

    # Pure knowledge brains earn domain-adapted status via offline declarative evals
    # authored for the domain (scaffold starter cases alone do not promote maturity).
    if brain_type in KNOWLEDGE_BRAIN_TYPES:
        if _run_evals is None:
            critical.append("knowledge brain missing eval runner (scripts/eval_brain.py)")
            return False, 40, notes, critical
        eval_report = _run_evals(repo)
        domain_total = int(eval_report.get("domain_total", eval_report["total"]))
        domain_passed = int(eval_report.get("domain_passed", eval_report["passed"]))
        domain_ok = bool(eval_report.get("domain_ok", eval_report["ok"]))
        if domain_total < 3:
            notes.append(
                f"knowledge brain needs >= 3 domain-authored declarative eval cases; "
                f"found {domain_total} (total including scaffold: {eval_report['total']})"
            )
            return False, 55, notes, critical
        if not domain_ok or not eval_report["ok"]:
            critical.append(
                f"declarative eval suite failed: {domain_passed}/{domain_total} domain evals passed"
            )
            return False, 50, notes, critical
        return True, 100, [f"knowledge brain verified via {domain_passed} domain declarative evals"], critical

    if not path.exists():
        notes.append("missing references/adapter-manifest.json")
        return False, 35, notes, critical

    data, errors = load_json_object(path)
    if errors:
        critical.extend(f"invalid adapter-manifest.json: {error}" for error in errors)
        return False, 0, notes, critical

    if data.get("generic_only") is not False:
        notes.append("adapter-manifest declares generic_only=true")
        return False, 55, notes, critical

    required_sections = {
        "input_schemas": "input schema",
        "importers": "importer",
        "synthesis_modules": "synthesis module",
        "report_renderers": "report renderer",
        "fixtures": "fixture",
        "tests": "test",
    }
    for section, label in required_sections.items():
        entries = data.get(section)
        if not isinstance(entries, list) or not entries:
            critical.append(f"adapter-manifest missing {label} entries")
            continue
        for index, entry in enumerate(entries, start=1):
            entry_path = manifest_entry_path(entry)
            if not entry_path:
                critical.append(f"adapter-manifest {section} #{index} missing path")
                continue
            if not (repo / entry_path).exists():
                critical.append(f"adapter-manifest {section} path does not exist: {entry_path}")

    score = 100 - 18 * len(critical) - 8 * len(notes)
    return not critical, max(0, score), notes, critical


def check_citations(repo: Path) -> tuple[bool, int, list[str], list[str]]:
    notes: list[str] = []
    critical: list[str] = []
    checked = 0
    for folder in (
        "wiki/deliverables",
        "wiki/reports",
    ):
        root = repo / folder
        if not root.exists():
            continue
        for path in root.rglob("*.md"):
            checked += 1
            text = path.read_text(encoding="utf-8", errors="replace")
            if "[[" not in text and ".raw/" not in text and "sha256" not in text.lower():
                rel = path.relative_to(repo).as_posix()
                notes.append(f"missing source citation in {rel}")
                critical.append(f"unsourced deliverable/report: {rel}")
    if checked == 0:
        notes.append("no deliverable or report notes found under wiki/deliverables or wiki/reports")
        return False, 50, notes, critical
    return not critical, max(0, 100 - 15 * len(critical)), notes, critical


def check_safety(repo: Path) -> tuple[bool, int, list[str]]:
    text = (
        read(repo / "docs" / "PRODUCT_BOUNDARIES.md")
        + "\n"
        + read(repo / "references" / "safety-gates.md")
        + "\n"
        + read(repo / "SKILL.md")
    ).lower()
    required = ["no credentials", "read-only", "rollback", "source"]
    notes = [f"missing safety phrase: {term}" for term in required if term not in text]
    return not notes, 100 - 20 * len(notes), notes


def check_packaging(repo: Path) -> tuple[bool, int, list[str]]:
    path = repo / "scripts" / "package_release.py"
    if not path.exists():
        return False, 0, ["missing scripts/package_release.py"]
    text = path.read_text(encoding="utf-8", errors="replace")
    notes = [
        f"package script missing {term}"
        for term in ("SHA256SUMS", "RELEASE_MANIFEST", "release-type", "market-ready", "audit_brain.py")
        if term not in text
    ]
    return not notes, 100 - 20 * len(notes), notes


def check_paths(repo: Path, paths: list[str]) -> tuple[bool, int, list[str]]:
    missing = [rel for rel in paths if not (repo / rel).exists()]
    return not missing, 100 - 12 * len(missing), [f"missing {rel}" for rel in missing]


def determine_status(
    categories: dict[str, dict[str, Any]],
    score: int,
    critical: list[str],
    *,
    stale_sources: list[str] | None = None,
) -> str:
    if not categories["current_research"]["ok"]:
        return "scaffolded"
    if not categories["domain_adapters"]["ok"]:
        return "researched"
    if not categories["obsidian_vault_quality"]["ok"] or not categories["tests"]["ok"]:
        return "domain-adapted"
    required_release_cats = [
        name
        for name in ("installability", "docs", "exemplar_parity", "source_citation", "obsidian_vault_quality")
        if name in categories
    ]
    if critical or score < 90 or any(not categories[name]["ok"] for name in required_release_cats):
        return "demo-verified"
    if stale_sources:
        # Stale sources block market-ready promotion without erasing structural maturity.
        return "demo-verified"
    return "market-ready"


_STANDALONE_HASH_SKIP = (
    ".git",
    "__pycache__",
    "dist",
    "node_modules",
    "site/public",
    ".obsidian/workspace.json",
    ".obsidian/workspace-mobile.json",
    ".brainstein-upgrade.json",
    ".DS_Store",
)


def _standalone_hash_tree(root: Path) -> str:
    """Platform-neutral SHA-256 tree hash matching ``brainstein.sample.hash_tree``."""
    digest = hashlib.sha256()
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        if rel.endswith(".pyc"):
            continue
        parts = rel.split("/")
        skip = False
        for item in _STANDALONE_HASH_SKIP:
            item_parts = item.split("/")
            if len(item_parts) == 1 and item in parts:
                skip = True
                break
            for idx in range(0, len(parts) - len(item_parts) + 1):
                if parts[idx : idx + len(item_parts)] == item_parts:
                    skip = True
                    break
            if skip:
                break
        if skip:
            continue
        raw = path.read_bytes()
        if path.suffix.lower() == ".json":
            try:
                norm = (json.dumps(json.loads(raw.decode("utf-8")), indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode("utf-8")
            except (UnicodeDecodeError, ValueError):
                norm = raw
        elif b"\x00" in raw[:8192]:
            norm = raw
        else:
            txt = raw.decode("utf-8", errors="replace").replace("\r\n", "\n").replace("\r", "\n")
            if txt and not txt.endswith("\n"):
                txt += "\n"
            norm = txt.encode("utf-8")
        digest.update(rel.encode("utf-8"))
        digest.update(b"\x00")
        digest.update(norm)
        digest.update(b"\x00")
    return digest.hexdigest()


def verify_sample_vault_hash(repo: Path) -> tuple[bool, str]:
    """Verify ``tests/fixtures/sample-vault.sha256`` against ``examples/sample-vault`` when present."""
    fixture = repo / "tests" / "fixtures" / "sample-vault.sha256"
    sample = repo / "examples" / "sample-vault"
    if not fixture.is_file():
        return True, ""
    if not sample.is_dir():
        return False, "missing examples/sample-vault/"
    tokens = fixture.read_text(encoding="utf-8", errors="replace").strip().split()
    if not tokens or not re.fullmatch(r"[0-9a-f]{64}", tokens[0]):
        return False, "tests/fixtures/sample-vault.sha256 missing valid 64-hex sha256"
    actual = _standalone_hash_tree(sample)
    if actual != tokens[0]:
        return False, f"sample-vault sha256 drift (expected {tokens[0][:12]}, got {actual[:12]})"
    return True, "sample-vault tree hash verified"


def run_repo_test_suite(repo: Path) -> tuple[bool, str]:
    """Execute ``tests/test_pipeline.py`` in a throwaway copy (no repo mutation)."""
    test_path = repo / "tests" / "test_pipeline.py"
    if not test_path.is_file():
        return False, "missing tests/test_pipeline.py"
    if os.environ.get("BRAINSTEIN_IN_TEST_PIPELINE") == "1":
        return True, "inside active test_pipeline run"
    with tempfile.TemporaryDirectory(prefix="brainstein-audit-test-") as tmp:
        copy = Path(tmp) / repo.name
        shutil.copytree(
            repo,
            copy,
            symlinks=True,
            ignore=shutil.ignore_patterns(".git", "__pycache__", ".venv", "venv", "node_modules", "dist"),
        )
        env = {**os.environ, "BRAINSTEIN_IN_TEST_PIPELINE": "1"}
        proc = subprocess.run(
            [sys.executable, str(copy / "tests" / "test_pipeline.py")],
            cwd=copy,
            text=True,
            capture_output=True,
            env=env,
            check=False,
        )
    if proc.returncode != 0:
        tail = (proc.stderr or proc.stdout).strip().splitlines()[-3:]
        return False, "tests/test_pipeline.py failed: " + " | ".join(tail)
    return True, "tests/test_pipeline.py passed"


def audit_standalone(repo: Path, *, run_tests: bool = False) -> dict[str, Any]:
    repo = repo.expanduser().resolve()
    context = audit_context()
    categories: dict[str, dict[str, Any]] = {}
    critical: list[str] = []
    warnings: list[str] = []

    def add(name: str, ok: bool, score: int, notes: list[str]) -> None:
        categories[name] = {"ok": ok, "score": max(0, min(100, score)), "notes": notes}

    text = (read(repo / "README.md") + "\n" + read(repo / "SKILL.md")).lower()
    clarity_notes = [f"missing {t} language" for t in ("buyer", "outputs", "boundaries", "quick start") if t not in text]
    add("product_clarity", not clarity_notes, 100 - 20 * len(clarity_notes), clarity_notes)
    add("source_pack", *check_paths(repo, SOURCE_PACK_FILES))

    res_ok, res_score, res_notes, res_crit, stale_sources = check_research(repo)
    add("current_research", res_ok, res_score, res_notes)
    critical.extend(res_crit)

    ad_ok, ad_score, ad_notes, ad_crit = check_adapter_manifest(repo)
    add("domain_adapters", ad_ok, ad_score, ad_notes)
    critical.extend(ad_crit)

    cit_ok, cit_score, cit_notes, cit_crit = check_citations(repo)
    add("source_citation", cit_ok, cit_score, cit_notes)
    critical.extend(cit_crit)

    add("safety_refusal_rules", *check_safety(repo))

    test_ok, test_score, test_notes = check_paths(
        repo,
        ["tests/eval_suite.json", "scripts/eval_brain.py", "scripts/lint_vault.py"],
    )
    eval_suite_path = repo / "tests" / "eval_suite.json"
    if eval_suite_path.is_file():
        try:
            suite = json.loads(eval_suite_path.read_text(encoding="utf-8"))
            suite_errors = [] if isinstance(suite, (dict, list)) else ["expected an object or list"]
        except ValueError as exc:
            suite_errors = [str(exc)]
        if suite_errors:
            test_ok = False
            test_score = 0
            msg = f"tests/eval_suite.json invalid: {'; '.join(suite_errors)}"
            test_notes.append(msg)
            critical.append(msg)
    for script_rel in ("scripts/eval_brain.py", "scripts/lint_vault.py"):
        script_file = repo / script_rel
        if script_file.is_file():
            try:
                compile(script_file.read_text(encoding="utf-8"), str(script_file), "exec")
            except (SyntaxError, UnicodeDecodeError, ValueError) as exc:
                test_ok = False
                test_score = 0
                msg = f"{script_rel} fails to compile: {exc}"
                test_notes.append(msg)
                critical.append(msg)
    if test_ok and run_tests:
        if _run_evals is None:
            test_ok = False
            test_score = 0
            msg = "eval runner unavailable (scripts/eval_brain.py)"
            test_notes.append(msg)
            critical.append(msg)
        else:
            eval_rep = _run_evals(repo)
            if not eval_rep.get("ok"):
                test_ok = False
                test_score = 0
                msg = f"eval suite failed: {eval_rep.get('passed', 0)}/{eval_rep.get('total', 0)} passed"
                test_notes.append(msg)
                critical.append(msg)
    add("tests", test_ok, test_score, test_notes)

    add("installability", *check_paths(repo, ["AGENTS.md", "CLAUDE.md", "CODEX.md", "GEMINI.md", "SKILL.md"]))
    add("docs", *check_paths(repo, ["README.md", "docs/OPERATOR_KIT.md", "docs/PRODUCT_BOUNDARIES.md", "RELEASE_CHECKLIST.md"]))

    vault_ok, vault_score, vault_notes = check_paths(repo, [
        "CODEX.md",
        ".raw/.manifest.json",
        "wiki/hot.md",
        "wiki/index.md",
        "wiki/overview.md",
        "wiki/log.md",
        "wiki/meta/dashboard.md",
        "wiki/canvases/Onboarding Canvas.canvas",
    ])
    if _lint_vault is not None:
        lint_rep = _lint_vault(repo, template=False)
        if not lint_rep["ok"]:
            vault_ok = False
            vault_notes.extend(lint_rep["errors"][:5])
            vault_score = max(0, vault_score - 10 * len(lint_rep["errors"]))
    add("obsidian_vault_quality", vault_ok, vault_score, vault_notes)

    for name, cat in categories.items():
        if not cat["ok"] and cat["notes"]:
            warnings.append(f"{name}: " + "; ".join(cat["notes"][:3]))
    if stale_sources:
        warnings.append("stale sources block market-ready release: " + ", ".join(stale_sources[:5]))

    raw_score = round(sum(cat["score"] for cat in categories.values()) / len(categories))
    status = determine_status(categories, raw_score, critical, stale_sources=stale_sources)
    score = min(raw_score, MATURITY_SCORE_CAP[status])
    freshness = "stale" if stale_sources else "fresh"

    return {
        "status": status,
        "freshness": freshness,
        "stale_sources": stale_sources,
        "score": score,
        "market_ready": status == "market-ready" and freshness == "fresh",
        "critical_failures": critical,
        "warnings": warnings,
        "categories": categories,
        "audit_context": context,
        "brain_type": detect_brain_type(repo),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Audit brain maturity and freshness gates.")
    parser.add_argument("--repo", default="")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--require", choices=MATURITY_ORDER)
    parser.add_argument("--report-only", action="store_true")
    parser.add_argument("--run-tests", action="store_true", help="execute declarative evals and vault lint checks")
    args = parser.parse_args(argv)

    repo = Path(args.repo).expanduser().resolve() if args.repo else Path(__file__).resolve().parent.parent
    try:
        result = audit_standalone(repo, run_tests=args.run_tests)
    except ValueError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        print(f"Status: {result['status']}")
        print(f"Freshness: {result['freshness']}")
        print(f"Score: {result['score']}")
        ctx = result["audit_context"]
        if ctx.get("historical_replay"):
            print(f"Audit context: historical replay as of {ctx['as_of_date']} via {ctx['source']}")
        else:
            print(f"Audit context: current-date audit as of {ctx['as_of_date']}")
        for failure in result["critical_failures"]:
            print(f"CRITICAL: {failure}")
        for warning in result["warnings"]:
            print(f"WARNING: {warning}")

    if args.require and MATURITY_ORDER.index(result["status"]) < MATURITY_ORDER.index(args.require):
        print(f"ERROR: required maturity {args.require}, got {result['status']}", file=sys.stderr)
        return 1
    if args.require == "market-ready" and result["freshness"] != "fresh":
        print("ERROR: market-ready release blocked by stale sources", file=sys.stderr)
        return 1
    if args.report_only:
        return 0
    return 1 if (result["critical_failures"] or result["freshness"] == "stale") else 0


if __name__ == "__main__":
    raise SystemExit(main())

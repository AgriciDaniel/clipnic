"""Design minds: load critique-seat cards from vault entity dossiers and run board lookups.

The dossiers live in <vault>/wiki/entities/*.md and use the Best Ones section format,
so `ai_minds_mcp_server.py --vault <vault>` from The Best Ones can also serve them.
This module is read-only. It never edits the vault.

Usage:
  python3 -m design_brain.minds --vault <vault> --list
  python3 -m design_brain.minds --vault <vault> --board D1
  python3 -m design_brain.minds --vault <vault> --mind "Emil Kowalski"
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path
from typing import Any

CLUSTER = "Design Craft Systems and AI-Native Product"
BOARDS: dict[str, dict[str, Any]] = {
    "D1": {"name": "Interface Craft and Motion",
           "use_for": "micro-interactions, animation timing, gestures, polish passes",
           "seats": ["Rauno Freiberg", "Emil Kowalski", "Josh Comeau", "Jhey Tompkins", "Karri Saarinen"]},
    "D2": {"name": "Web Platform, Systems and Access",
           "use_for": "CSS architecture, design tokens, design systems, accessibility gates",
           "seats": ["Una Kravets", "Adam Argyle", "Brad Frost", "Nathan Curtis", "Sara Soueidan"]},
    "D3": {"name": "Visual Taste and Product Judgment",
           "use_for": "visual hierarchy, layout, typography, color, whether the product idea is clear",
           "seats": ["Steve Schoger", "Adam Wathan", "Karri Saarinen", "Dieter Rams", "Don Norman"]},
    "D4": {"name": "AI-Native Design and Prompting",
           "use_for": "prompting agents for UI, agent design skills, design with and for AI",
           "seats": ["Ryo Lu", "Jordan Singer", "Jenny Wen", "Paul Bakaus", "Rauno Freiberg"]},
    "D5": {"name": "Dashboards and Data",
           "use_for": "dashboards, charts, tables, data density, honest data display",
           "seats": ["Edward Tufte", "Stephen Few", "Mike Bostock", "Amelia Wattenberger", "Steve Schoger"]},
    "D6": {"name": "Type and Brand",
           "use_for": "typography, type pairing and setting, identity systems, brand voice in UI",
           "seats": ["Erik Spiekermann", "Tobias Frere-Jones", "Rasmus Andersson", "Matthew Butterick", "Michael Bierut"]},
    "D7": {"name": "Apps, Mobile and Product UX",
           "use_for": "app flows, forms, mobile and platform conventions, product quality bar",
           "seats": ["Luke Wroblewski", "Julie Zhuo", "Ken Kocienda", "Liam Spradlin", "Katie Dill"]},
    "D8": {"name": "Creative and Experiential Web",
           "use_for": "award-level sites, WebGL and 3D, playful interaction, generative and data art",
           "seats": ["Bruno Simon", "Jhey Tompkins", "Shu Ding", "Nadieh Bremer", "Josh Comeau"]},
    "D9": {"name": "Designing AI Products",
           "use_for": "AI-native product UX, agent interfaces, trust and control, designing for improving models",
           "seats": ["Joel Lewenstein", "Meaghan Choi", "John Maeda", "Jenny Wen", "Amelia Wattenberger"]},
}
COUNTERWEIGHTS = ("Sara Soueidan", "Don Norman", "Dieter Rams", "Brad Frost", "Edward Tufte", "Luke Wroblewski")
NO_EVIDENCE = "no public primary-source evidence of a personal ai prompting workflow"


def _fm(text: str, key: str) -> str:
    cleaned = text.lstrip("\ufeff")
    head = cleaned.split("\n---", 1)[0] if cleaned.startswith("---") else ""
    m = re.search(rf'^{re.escape(key)}:\s*"?([^"\n]*)"?\s*$', head, re.M)
    return m.group(1).strip() if m else ""


def _section(text: str, heading: str) -> str:
    m = re.search(rf"(?m)^{re.escape(heading)}[ \t]*$", text)
    if not m:
        return ""
    rest = text[m.end():]
    nxt = re.search(r"(?m)^## ", rest)
    return (rest if nxt is None else rest[:nxt.start()]).strip()


def _labeled(section: str, label: str) -> str:
    m = re.search(rf"(?m)^(?:\s*-\s*)?\*\*{re.escape(label)}[^*]*\*\*:?[ \t]*(.*)$", section)
    if not m:
        return ""
    first = m.group(1).strip()
    rest = section[m.end():]
    cont: list[str] = []
    for line in rest.splitlines():
        if not line.strip():
            if cont or first:
                break
            continue
        if re.match(r"^(?:  +|\t)", line):
            cont.append(line.strip())
        else:
            break
    if first and cont:
        return first + "\n" + "\n".join(cont)
    return first or "\n".join(cont)


_QUESTION_PREFIX_RE = re.compile(
    r"^(?:(?:paraphrase|synthesized(?:\s+questions)?(?:\s*\([^)]*\))?)\s*:\s*)+",
    re.I,
)


def _clean_questions_list(raw: str) -> list[str]:
    cleaned = re.sub(r"#confidence/[A-Za-z0-9_/-]+", "", raw)
    cleaned = re.sub(r"https?://\S+", "", cleaned)
    cleaned = re.sub(r"\s+", " ", cleaned).strip()
    cleaned = _QUESTION_PREFIX_RE.sub("", cleaned).strip()
    if not cleaned:
        return []
    if re.search(r"\(\d+\)", cleaned):
        parts = re.split(r"(?:^|\s)\(\d+\)\s*", cleaned)
    elif re.search(r"(?:^|\s)\d+\.\s+", cleaned):
        parts = re.split(r"(?:^|\s)\d+\.\s+", cleaned)
    else:
        parts = [cleaned]
    out: list[str] = []
    for part in parts:
        item = _QUESTION_PREFIX_RE.sub("", part.strip()).strip(" \t\r\n\"'\u201c\u201d")
        if item:
            out.append(item)
    return out


def _resolve_minds_dir(vault: Path) -> Path | None:
    for candidate in (
        vault / "Design Craft" / "minds",
        vault / "minds",
        vault / "wiki" / "entities",
        vault,
    ):
        if candidate.is_dir() and any(candidate.glob("*.md")):
            return candidate
    return None


def load_minds(vault: Path) -> dict[str, dict[str, Any]]:
    entities = _resolve_minds_dir(vault)
    if entities is None:
        return {}
    minds: dict[str, dict[str, Any]] = {}
    for path in sorted(entities.glob("*.md")):
        if path.name.startswith("_") or path.is_symlink():
            continue
        text = path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")
        if _fm(text, "cluster") != CLUSTER:
            continue
        persona = _section(text, "## Persona Voice, Interrogation Questions, and Peer Friction")
        ai = _section(text, "## Coding with AI, Agent Prompting, and Context Management")
        raw_questions = _labeled(persona, "Top 3 Diagnostic Interrogation Questions")
        minds[path.stem] = {
            "name": path.stem,
            "path": path.relative_to(vault).as_posix(),
            "org": _fm(text, "org") or "independent",
            "role": _fm(text, "current_role"),
            "role_verified": _fm(text, "role_verified"),
            "confidence": _fm(text, "confidence") or "practitioner",
            "voice": _labeled(persona, "Observable Voice"),
            "top_3_questions": raw_questions,
            "top_3_questions_list": _clean_questions_list(raw_questions),
            "questions_are_paraphrase": True,
            "anti_caricature": _labeled(persona, "Anti-Caricature Guardrail"),
            "peer_friction": _labeled(persona, "Key Peer Friction Points"),
            "ai_lens": ai[:1500],
            "no_public_ai_workflow": NO_EVIDENCE in ai.lower(),
            "when_not_to_copy": _section(text, "## Failure Modes and When NOT to Copy")[:1200],
        }
    return minds


def org_balance(seats: list[str], minds: dict[str, dict[str, Any]]) -> dict[str, Any]:
    orgs: dict[str, int] = {}
    for s in seats:
        org = minds.get(s, {}).get("org", "unknown")
        orgs[org] = orgs.get(org, 0) + 1
    top_org, top_n = max(orgs.items(), key=lambda kv: kv[1]) if orgs else ("", 0)
    concentrated = bool(seats) and top_org not in ("independent", "unknown") and top_n * 2 > len(seats)
    suggestion = [c for c in COUNTERWEIGHTS if c in minds and c not in seats][:1] if concentrated else []
    return {"orgs": orgs, "concentrated": concentrated, "add_counterweight": suggestion}


def board(board_id: str, minds: dict[str, dict[str, Any]]) -> dict[str, Any]:
    spec = BOARDS[board_id]
    seats = [minds[s] for s in spec["seats"] if s in minds]
    missing = [s for s in spec["seats"] if s not in minds]
    return {"board": board_id, "name": spec["name"], "use_for": spec["use_for"],
            "seats": seats, "missing_seats": missing,
            "org_balance": org_balance(spec["seats"], minds),
            "protocol": ("Run each seat as an isolated critique of the artifact. Each seat fires its "
                         "Top 3 questions first, obeys its Anti-Caricature Guardrail, never invents "
                         "quotes, and never invents prompting habits for seats with "
                         "no_public_ai_workflow true. Synthesize consensus and keep dissent.")}


def default_vault() -> str:
    """Vault path: DESIGN_BRAIN_VAULT if set, else studio-vault Design Craft/minds or bundled vault."""
    env_vault = os.environ.get("DESIGN_BRAIN_VAULT", "").strip()
    if env_vault:
        return env_vault
    repo_root = Path(__file__).resolve().parent.parent
    if (repo_root / "Design Craft" / "minds").is_dir():
        return str(repo_root)
    bundled = repo_root / "vault"
    if (bundled / "wiki" / "entities").is_dir():
        return str(bundled)
    return ""


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Design minds and advisory boards (read-only).")
    parser.add_argument("--vault", default=default_vault())
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--list", action="store_true")
    group.add_argument("--board", choices=sorted(BOARDS))
    group.add_argument("--mind")
    args = parser.parse_args(argv)
    if not args.vault:
        print(
            "ERROR: pass --vault <path-to-vault> or set DESIGN_BRAIN_VAULT. The design-vault ships in the "
            "vault/ folder of the design-brain repo (https://github.com/AI-Marketing-Hub/design-brain).",
            file=sys.stderr,
        )
        return 2
    minds = load_minds(Path(args.vault).expanduser())
    if not minds:
        print(
            f"ERROR: no design mind dossiers found in {Path(args.vault).expanduser() / 'wiki' / 'entities'}. "
            "Point --vault or DESIGN_BRAIN_VAULT at the design-vault in the vault/ folder of the design-brain repo "
            "(https://github.com/AI-Marketing-Hub/design-brain), not the blank template vault.",
            file=sys.stderr,
        )
        return 2
    if args.list:
        out: Any = {"minds": sorted(minds), "boards": {k: v["name"] for k, v in BOARDS.items()}}
    elif args.board:
        out = board(args.board, minds)
    else:
        match = [n for n in minds if n.lower() == args.mind.lower()] or \
                sorted(n for n in minds if args.mind.lower() in n.lower())
        if not match:
            print(f"ERROR: unknown mind: {args.mind}", file=sys.stderr)
            return 2
        if len(match) > 1:
            print(
                f"ERROR: ambiguous mind '{args.mind}'; matches: {', '.join(match)}",
                file=sys.stderr,
            )
            return 2
        out = minds[match[0]]
    print(json.dumps(out, indent=1, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Create and resume local Flow projects. No account or generation operations."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import sys

from flow_studio import load_json, load_registry, validate, render, REGISTRY

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_ARTIFACTS = {
    'brief': 'brief.md',
    'plan': 'production-plan.json',
    'preflight': 'preflight.json',
    'packet': 'production-packet.md',
}


def write_versioned(path, content):
    path = Path(path)
    if path.exists() and path.read_text() != content:
        old = path.read_bytes()
        dest = path.parent / '.history' / path.name / hashlib.sha256(old).hexdigest()
        dest.parent.mkdir(parents=True, exist_ok=True)
        if not dest.exists():
            dest.write_bytes(old)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content)


def create(slug, brief, workspace=None):
    if not re.fullmatch('[a-z0-9]+(?:-[a-z0-9]+)*', slug):
        raise ValueError('Use a lowercase project slug with letters, numbers, and hyphens')
    if not brief.strip():
        raise ValueError('A real brief is required')
    folder = (Path(workspace) if workspace else ROOT / 'Projects' / 'Active') / slug
    if folder.exists():
        raise ValueError('Project already exists; use status to resume')
    folder.mkdir(parents=True)
    template_path = ROOT / 'templates/production/project-artifacts.json'
    artifacts = load_json(template_path)['artifacts'] if template_path.is_file() else dict(DEFAULT_ARTIFACTS)
    data = {'version': 1, 'id': slug, 'stage': 'brief', 'created': datetime.now(timezone.utc).isoformat(),
            'evidence': 'local-project', 'artifacts': artifacts,
            'generation_authorized': False, 'generations_submitted': 0}
    (folder / 'project.json').write_text(json.dumps(data, indent=2) + '\n')
    (folder / 'brief.md').write_text(brief.rstrip() + '\n')
    (folder / 'CONTINUE.md').write_text('# Continue\n\nRead project.json and brief.md. The next step is the treatment and asset plan. No generation or account action is authorized by this local project record.\n')
    return folder


def status(folder):
    folder = Path(folder)
    data = load_json(folder / 'project.json')
    artifacts = data['artifacts']
    return {'project': data['id'], 'stage': data['stage'],
            'present': {key: value for key, value in artifacts.items() if (folder / value).exists()},
            'missing': [key for key, value in artifacts.items() if not (folder / value).exists()],
            'execution_enabled': False, 'approval_inferred': False}


def preflight(folder):
    folder = Path(folder)
    report = validate(load_json(folder / 'production-plan.json'), load_registry(REGISTRY))
    write_versioned(folder / 'preflight.json', json.dumps(report, indent=2) + '\n')
    write_versioned(folder / 'production-packet.md', render(report))
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    init = sub.add_parser('init'); init.add_argument('slug'); init.add_argument('--brief', required=True); init.add_argument('--workspace', type=Path)
    for name in ['status', 'preflight']:
        sub.add_parser(name).add_argument('project', type=Path)
    args = parser.parse_args()
    try:
        result = {'project': str(create(args.slug, args.brief, args.workspace))} if args.command == 'init' else status(args.project) if args.command == 'status' else preflight(args.project)
        print(json.dumps(result, indent=2))
        return 1 if result.get('valid') is False else 0
    except (ValueError, OSError, KeyError) as exc:
        print(json.dumps({'error': str(exc)})); return 1


if __name__ == '__main__':
    sys.exit(main())

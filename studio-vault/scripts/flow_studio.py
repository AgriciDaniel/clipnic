#!/usr/bin/env python3
"""Offline Flow production preflight and prompt packet. Never submits media."""
from __future__ import annotations

import argparse
from datetime import date
import hashlib
import json
import math
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = ROOT / 'references' / 'capabilities.json'
SOURCE_LEDGER = ROOT / 'references' / 'source-ledger.json'
PLANS = {'free', 'plus', 'pro', 'ultra', 'unknown'}
MODES = {'text', 'first-frame', 'first-last', 'references', 'edit', 'extend'}

DEFAULT_CAPABILITIES = {
    'verified': '2026-12-14',
    'refresh_due': '2027-01-13',
    'source': 'fallback-from-source-ledger',
    'models': {
        'omni-flash-1.2': {
            'new_projects': True,
            'modes': ['text', 'first-frame', 'first-last', 'references', 'edit', 'extend'],
            'resolutions': ['360p', '720p'],
            'generation_seconds_free': [3, 8],
            'generation_seconds_subscriber': [3, 15],
            'extend_seconds_subscriber': [3, 8],
            'pricing': {
                '360p_per_second_through_10': 2,
                '360p_per_second_after_10': 2,
                '720p_per_second_through_10': 3,
                '720p_per_second_after_10': 3,
            },
        },
        'veo-3.1-lite': {
            'new_projects': True,
            'modes': ['text', 'first-frame', 'first-last', 'references'],
            'resolutions': ['720p'],
            'generation_seconds': [4, 6, 8],
            'references_seconds': [8],
            'pricing': {
                'ultra': 15,
                'other': 20,
            },
        },
    },
}


class InvalidPlan(ValueError):
    pass


def integer(value, label, minimum=1):
    if type(value) is not int or value < minimum:
        raise InvalidPlan(f'{label} must be an integer >= {minimum}')
    return value


def number(value, label, minimum=0):
    if type(value) not in (float, int) or not math.isfinite(value) or value < minimum:
        raise InvalidPlan(f'{label} must be a finite number >= {minimum}')
    return value


def string(value, label):
    if not isinstance(value, str) or not value.strip():
        raise InvalidPlan(f'{label} must be nonempty text')
    return value.strip()


def load_json(path):
    try:
        value = json.loads(Path(path).read_text(encoding='utf-8'))
    except (OSError, ValueError) as exc:
        raise InvalidPlan(f'Cannot read JSON: {exc}') from exc
    if not isinstance(value, dict):
        raise InvalidPlan('JSON root must be an object')
    return value


def load_registry(path=None):
    target = Path(path) if path is not None else REGISTRY
    if target.is_file():
        return load_json(target)
    if target != REGISTRY:
        raise InvalidPlan(f'Cannot read capability registry: {target}')
    fallback = json.loads(json.dumps(DEFAULT_CAPABILITIES))
    if SOURCE_LEDGER.is_file():
        try:
            ledger = json.loads(SOURCE_LEDGER.read_text(encoding='utf-8'))
            for entry in ledger.get('sources', []):
                if isinstance(entry, dict) and entry.get('id') == 'src-14':
                    if entry.get('retrieved'):
                        fallback['verified'] = entry['retrieved']
                    if entry.get('refresh_due'):
                        fallback['refresh_due'] = entry['refresh_due']
                    break
        except (OSError, ValueError):
            pass
    return fallback


def stable_hash(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(',', ':'),
                                     ensure_ascii=False, allow_nan=False).encode()).hexdigest()


def duration_allowed(model, mode, duration, plan, registry):
    rules = registry['models'][model]
    if mode not in rules.get('modes', []):
        return False
    if model == 'omni-flash-1.2':
        if mode == 'extend':
            limits = rules['extend_seconds_subscriber']
            return plan in {'plus', 'pro', 'ultra'} and limits[0] <= duration <= limits[1]
        limits = rules['generation_seconds_subscriber' if plan in {'plus', 'pro', 'ultra'} else 'generation_seconds_free']
        return limits[0] <= duration <= limits[1]
    if model == 'veo-3.1-lite':
        return duration in rules['references_seconds' if mode == 'references' else 'generation_seconds']
    return False


def estimate(model, mode, seconds, resolution, plan, count, registry):
    # These are dated documentation estimates, never a quote from the account.
    if plan == 'unknown':
        return None
    if model == 'omni-flash-1.2':
        rates = registry['models'][model]['pricing']
        base = min(seconds, 10) * rates[f'{resolution}_per_second_through_10']
        extra = max(seconds - 10, 0) * rates[f'{resolution}_per_second_after_10']
        return (base + extra) * count
    if model == 'veo-3.1-lite':
        rates = registry['models'][model]['pricing']
        return rates['ultra' if plan == 'ultra' else 'other'] * count
    return None


def validate(data, registry, as_of=None):
    today = as_of or date.today()
    errors, warnings = [], []
    try:
        verified, due = date.fromisoformat(registry['verified']), date.fromisoformat(registry['refresh_due'])
        if verified > today or due < today:
            raise InvalidPlan(f'Capability registry is outside its verification window: {verified} through {due}')
        if type(data.get('version')) is not int or data['version'] != 1:
            raise InvalidPlan('version must be 1')
        if 'synthetic' in data and type(data['synthetic']) is not bool:
            raise InvalidPlan('synthetic must be a boolean')
        if data.get('surface') != 'flow-web':
            raise InvalidPlan('This adapter supports flow-web only; API needs its own profile')
        string(data.get('title'), 'title')
        profile = data.get('profile')
        if not isinstance(profile, dict):
            raise InvalidPlan('profile must be an object')
        plan = profile.get('plan', 'unknown')
        if plan not in PLANS:
            raise InvalidPlan('plan must be free, plus, pro, ultra, or unknown')
        profile = {**profile, 'plan': plan}
        if profile.get('aspect') not in {'16:9', '9:16'}:
            raise InvalidPlan('aspect must be 16:9 or 9:16 for this video adapter')
        if profile.get('resolution') not in {'360p', '720p'}:
            raise InvalidPlan('generation resolution must be 360p or 720p; upscale is a separate operation')
        shots = data.get('shots')
        if not isinstance(shots, list) or not shots:
            raise InvalidPlan('shots must be a nonempty list')
        assets = data.get('assets', {})
        if not isinstance(assets, dict):
            raise InvalidPlan('assets must be an object keyed by local asset ID')
        for key, asset in assets.items():
            if not isinstance(asset, dict):
                raise InvalidPlan(f'asset {key} must be an object')
            string(asset.get('description'), f'asset {key}.description')
            if asset.get('status') not in {'planned', 'ready'}:
                raise InvalidPlan(f'asset {key}.status must be planned or ready')
            if asset.get('type') not in {'image', 'video', 'audio'}:
                raise InvalidPlan(f'asset {key}.type must be image, video, or audio')
            if asset.get('type') == 'video':
                number(asset.get('duration'), f'asset {key}.duration', 0.001)
            if asset['status'] == 'ready':
                if not re.fullmatch(r'[0-9a-f]{64}', str(asset.get('sha256', ''))):
                    raise InvalidPlan(f'asset {key} needs a SHA256 digest when ready')
                string(asset.get('file'), f'asset {key}.file')
                # Do not silently read arbitrary paths supplied in manifests.
                warnings.append(f'{key}: ready is operator-declared; verify the file digest and Flow attachment before generation')
            else:
                warnings.append(f'{key}: reference is planned and has not been created or attached')
        seen, states, rows = set(), {}, []
        timeline = 0.0
        for shot in shots:
            if not isinstance(shot, dict):
                raise InvalidPlan('each shot must be an object')
            sid = string(shot.get('id'), 'shot.id')
            if sid in seen:
                raise InvalidPlan(f'duplicate shot ID: {sid}')
            model = shot.get('model', profile.get('model'))
            if model not in registry['models'] or not registry['models'][model]['new_projects']:
                raise InvalidPlan(f'{sid}: unsupported or retiring model {model}; refresh capability registry')
            mode = shot.get('mode', 'text')
            if mode not in MODES:
                raise InvalidPlan(f'{sid}: unknown mode')
            seconds = integer(shot.get('duration'), f'{sid}.duration')
            count = integer(shot.get('outputs', 1), f'{sid}.outputs')
            if not duration_allowed(model, mode, seconds, plan, registry):
                raise InvalidPlan(f'{sid}: {model}/{mode}/{seconds}s is not supported for plan {plan}')
            if profile['resolution'] not in registry['models'][model]['resolutions']:
                raise InvalidPlan(f'{sid}: Veo Lite requires 720p in this profile')
            use = number(shot.get('edit_duration', seconds), f'{sid}.edit_duration', 0.001)
            output_in = number(shot.get('output_in', 0), f'{sid}.output_in')
            if mode != 'extend' and output_in + use > seconds:
                raise InvalidPlan(f'{sid}: edit_duration exceeds the generated duration or selected output range')
            overlap = number(shot.get('overlap', 0), f'{sid}.overlap')
            if (not rows and overlap != 0) or overlap >= use or (rows and overlap >= rows[-1]['edit_duration']):
                raise InvalidPlan(f'{sid}: invalid edit overlap')
            refs = shot.get('references', [])
            if not isinstance(refs, list) or any(not isinstance(x, str) or x not in assets for x in refs):
                raise InvalidPlan(f'{sid}: unresolved references')
            if len(refs) != len(set(refs)):
                raise InvalidPlan(f'{sid}: duplicate references')
            start_frame, end_frame = shot.get('start_frame'), shot.get('end_frame')
            source_video, voice = shot.get('source_video'), shot.get('voice_reference')
            # Legacy ordered frame references are normalized, never silently
            # treated as an arbitrary ingredient set.
            if mode == 'first-frame' and start_frame is None:
                if len(refs) != 1:
                    raise InvalidPlan(f'{sid}: first-frame needs exactly one start frame')
                start_frame, refs = refs[0], []
            if mode == 'first-last' and start_frame is None and end_frame is None:
                if len(refs) < 2:
                    raise InvalidPlan(f'{sid}: first-last needs at least 2 explicit frames')
                if len(refs) != 2:
                    raise InvalidPlan(f'{sid}: first-last needs exactly two frames')
                start_frame, end_frame, refs = refs[0], refs[1], []
            bindings = {'start_frame': start_frame, 'end_frame': end_frame,
                        'source_video': source_video, 'voice_reference': voice,
                        'visual_references': refs}
            def asset_role(key, allowed, role):
                if key is None:
                    raise InvalidPlan(f'{sid}: {role} is required')
                if not isinstance(key, str) or key not in assets:
                    raise InvalidPlan(f'{sid}: unresolved {role}')
                if assets[key]['type'] not in allowed:
                    raise InvalidPlan(f'{sid}: {role} requires {" or ".join(sorted(allowed))}')
            if mode in {'first-frame', 'first-last'}:
                asset_role(start_frame, {'image'}, 'start_frame')
                if mode == 'first-last':
                    asset_role(end_frame, {'image'}, 'end_frame')
                if refs:
                    raise InvalidPlan(f'{sid}: frame modes use explicit frame roles, not extra ingredients')
            elif start_frame is not None or end_frame is not None:
                raise InvalidPlan(f'{sid}: start/end frames require a frame mode')
            if mode in {'edit', 'extend'}:
                asset_role(source_video, {'video'}, 'source_video')
                if mode == 'extend' and len(refs) > 3:
                    raise InvalidPlan(f'{sid}: extend supports at most three image references')
            elif source_video is not None:
                raise InvalidPlan(f'{sid}: source_video requires edit or extend mode')
            output_duration = assets[source_video]['duration'] + seconds if mode == 'extend' else seconds
            if output_in + use > output_duration:
                raise InvalidPlan(f'{sid}: usable output range exceeds the full output duration')
            if mode == 'references' and not refs:
                raise InvalidPlan(f'{sid}: references mode needs at least 1 visual reference')
            if mode == 'text' and refs:
                raise InvalidPlan(f'{sid}: text mode cannot silently attach references; choose references mode')
            for ref in refs:
                asset_role(ref, {'image'} if mode == 'extend' else {'image', 'video'}, 'visual reference')
            if voice is not None:
                if model != 'omni-flash-1.2' or mode != 'references':
                    raise InvalidPlan(f'{sid}: voice_reference requires Omni ingredients mode')
                asset_role(voice, {'audio'}, 'voice_reference')
            if mode == 'first-frame' and end_frame is not None:
                raise InvalidPlan(f'{sid}: use first-last mode for an end frame')
            dependencies = shot.get('depends_on', [])
            if not isinstance(dependencies, list) or any(not isinstance(x, str) for x in dependencies):
                raise InvalidPlan(f'{sid}: depends_on must be a list of shot IDs')
            if len(dependencies) != len(set(dependencies)):
                raise InvalidPlan(f'{sid}: duplicate dependencies')
            for dep in dependencies:
                if dep not in seen:
                    raise InvalidPlan(f'{sid}: dependency {dep} is missing, forward, or cyclic')
            source_in = number(shot.get('source_in', 0), f'{sid}.source_in')
            if mode == 'edit' and source_in + seconds > assets[source_video]['duration']:
                raise InvalidPlan(f'{sid}: edit segment exceeds source video duration')
            prompt = string(shot.get('prompt'), f'{sid}.prompt')
            if '\u2013' in prompt or '\u2014' in prompt:
                raise InvalidPlan(f'{sid}: prompt contains a prohibited dash character')
            if re.search(r'\b(as before|previous shot|previous scene|same as earlier)\b', prompt, re.I):
                raise InvalidPlan(f'{sid}: unresolved backward reference in prompt')
            string(shot.get('audio'), f'{sid}.audio')
            string(shot.get('purpose'), f'{sid}.purpose')
            state_in, state_out = shot.get('state_in', {}), shot.get('state_out', {})
            if not isinstance(state_in, dict) or not isinstance(state_out, dict):
                raise InvalidPlan(f'{sid}: states must be objects')
            transition = shot.get('transition', 'cut')
            if transition not in {'cut', 'match', 'continuous', 'reset'}:
                raise InvalidPlan(f'{sid}: unknown transition')
            for key, value in state_in.items():
                if transition != 'reset' and key in states and states[key] != value:
                    raise InvalidPlan(f'{sid}: continuity mismatch for {key}: {states[key]!r} to {value!r}')
            if transition == 'reset':
                string(shot.get('reset_reason'), f'{sid}.reset_reason')
                states = {}
            states.update(state_in)
            states.update(state_out)
            cost = estimate(model, mode, seconds, profile['resolution'], plan, count, registry)
            start = timeline - overlap
            timeline = start + use
            rows.append({'id': sid, 'model': model, 'mode': mode, 'duration': seconds,
                         'edit_duration': use, 'outputs': count, 'timeline_in': round(start, 3),
                         'timeline_out': round(timeline, 3), 'estimated_credits': cost,
                         'prompt': prompt, 'audio': shot['audio'], 'references': refs,
                         'purpose': shot['purpose'], 'depends_on': dependencies,
                         'bindings': bindings, 'state_in': state_in, 'state_out': state_out,
                         'transition': transition, 'source_in': source_in,
                         'source_out': source_in + seconds if mode == 'edit' else None,
                         'reset_reason': shot.get('reset_reason'),
                         'output_duration': output_duration,
                         'output_in': output_in, 'output_out': output_in + use,
                         'aspect': profile['aspect'], 'resolution': profile['resolution']})
            seen.add(sid)
        total = None if any(r['estimated_credits'] is None for r in rows) else sum(r['estimated_credits'] for r in rows)
        budget = data.get('credit_budget')
        if budget is not None:
            number(budget, 'credit_budget')
            if total is not None and total > budget:
                raise InvalidPlan(f'estimated credits {total} exceed budget {budget}')
        target = data.get('target_runtime')
        if target is not None and abs(number(target, 'target_runtime', 0.001) - timeline) > 0.01:
            raise InvalidPlan(f'edit runtime {timeline:g}s does not match target {target}s')
        if plan == 'unknown':
            warnings.append('Account plan and credit cost are unknown; this cannot be approved for generation')
        retry_limit = integer(data.get('retry_limit', 0), 'retry_limit', minimum=0)
        stops = data.get('stop_conditions', ['unknown submission or charge', 'changed model or quote',
                         'login change', 'unsupported mode', 'rate limit', 'reference mismatch'])
        if not isinstance(stops, list) or not stops or any(not isinstance(x, str) or not x.strip() for x in stops):
            raise InvalidPlan('stop_conditions must be a nonempty list of text')
        warnings.append('Cost is a dated documentation estimate, excluding retries, extra variants, and upscales; verify in Flow')
        used = {key for row in rows for key in [row['bindings']['start_frame'], row['bindings']['end_frame'],
                row['bindings']['source_video'], row['bindings']['voice_reference'], *row['bindings']['visual_references']] if key}
        planned = sorted(key for key in used if assets[key]['status'] == 'planned')
        return {'valid': True, 'title': data['title'], 'surface': data['surface'],
                'profile': dict(profile), 'assets': assets, 'credit_budget': budget,
                'retry_limit': retry_limit, 'stop_conditions': stops,
                'account_quote': {'status': 'unknown', 'credits': None},
                'readiness': {'structure': 'valid', 'assets': 'planned' if planned else 'operator-declared-ready',
                              'planned_asset_ids': planned, 'file_hashes_verified': False,
                              'account_preflight': 'not-observed', 'generation_authorized': False},
                'evidence': 'offline-synthetic' if data.get('synthetic') else 'offline-plan',
                'as_of': today.isoformat(), 'registry_sha256': stable_hash(registry),
                'plan_sha256': stable_hash(data), 'execution_enabled': False,
                'live_account_verified': False, 'approval_required': True,
                'total_estimated_credits': total, 'runtime': round(timeline, 3),
                'generated_seconds_all_outputs': sum(r['duration'] * r['outputs'] for r in rows),
                'shots': rows, 'warnings': warnings, 'errors': errors}
    except (InvalidPlan, KeyError, TypeError, ValueError) as exc:
        return {'valid': False, 'execution_enabled': False, 'errors': [str(exc)], 'warnings': warnings}


def render(report):
    if not report['valid']:
        return '# Flow plan rejected\n\n' + '\n'.join('- ' + x for x in report['errors']) + '\n'
    cost = report['total_estimated_credits']
    profile = report['profile']
    out = ['# Flow production packet: ' + report['title'], '', f"Evidence: {report['evidence']}. No generation has been submitted.",
           '', f"Plan SHA256: `{report['plan_sha256']}`", f"Registry SHA256: `{report['registry_sha256']}`",
           f"Surface: {report['surface']} | Declared plan: {profile['plan']} | Aspect: {profile['aspect']} | Resolution: {profile['resolution']}",
           f"Runtime: {report['runtime']}s. Estimated credits: {cost if cost is not None else 'unknown'}.", '',
           f"Credit budget: {report['credit_budget'] if report['credit_budget'] is not None else 'not set'} | Account quote: unknown | Account preflight: not observed",
           f"Retry limit: {report['retry_limit']} | Stop on: {', '.join(report['stop_conditions'])}",
           'Asset readiness: ' + report['readiness']['assets'] + '. File hashes have not been verified by this offline planner.', '',
           'Approval is still required for the exact assets, prompts, settings, output count, and maximum spend.', '']
    if report.get('historical_replay'):
        out += ['Historical replay of a dated snapshot; this is not a current account preflight.', '']
    out += ['## Asset inventory', '', '| ID | Type | Status | File | SHA256 | Description |', '|---|---|---|---|---|---|']
    for key, asset in report['assets'].items():
        values = [key, asset['type'], asset['status'], asset.get('file', 'not created'), asset.get('sha256', 'unknown'), asset['description']]
        out.append('| ' + ' | '.join(str(v).replace('|', '\\|').replace('\n', ' ') for v in values) + ' |')
    out.append('')
    for shot in report['shots']:
        out += [f"## {shot['id']}: {shot['purpose']}", '',
                f"{shot['model']} | {shot['mode']} | {shot['duration']}s | {shot['outputs']} output(s) | {shot['aspect']} | {shot['resolution']}",
                f"Edit: {shot['timeline_in']}s to {shot['timeline_out']}s.",
                f"Use output segment: {shot['output_in']}s to {shot['output_out']}s.",
                'Bindings: ' + json.dumps(shot['bindings'], ensure_ascii=False),
                'Dependencies: ' + (', '.join(shot['depends_on']) or 'none'),
                'State in: ' + json.dumps(shot['state_in'], ensure_ascii=False),
                'State out: ' + json.dumps(shot['state_out'], ensure_ascii=False),
                f"Transition: {shot['transition']} | Full output duration: {shot['output_duration']}s", '']
        if shot['mode'] == 'edit':
            out += [f"Source segment ({shot['bindings']['source_video']}): {shot['source_in']}s to {shot['source_out']}s.", '']
        if shot.get('reset_reason'):
            out += ['Reset reason: ' + shot['reset_reason'], '']
        out += ['Copy prompt after confirming attachments:', '', shot['prompt'], '',
                'Audio direction: ' + shot['audio'], '']
    out += ['## Preflight notes', ''] + ['- ' + x for x in report['warnings']] + ['']
    return '\n'.join(out)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('manifest', type=Path)
    parser.add_argument('--registry', type=Path, default=REGISTRY)
    parser.add_argument('--as-of', type=date.fromisoformat, help='Explicit historical replay date; never live verification')
    parser.add_argument('--format', choices=['json', 'markdown'], default='json')
    args = parser.parse_args(argv)
    try:
        report = validate(load_json(args.manifest), load_registry(args.registry), args.as_of)
    except InvalidPlan as exc:
        report = {'valid': False, 'execution_enabled': False, 'errors': [str(exc)], 'warnings': []}
    if args.as_of:
        report['historical_replay'] = True
    print(json.dumps(report, indent=2, ensure_ascii=False) if args.format == 'json' else render(report))
    return 0 if report['valid'] else 1


if __name__ == '__main__':
    sys.exit(main())

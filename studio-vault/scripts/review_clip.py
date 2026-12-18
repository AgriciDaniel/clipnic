#!/usr/bin/env python3
"""Summarize an operator's clip review without inventing viewing evidence."""
import argparse
import json
import math
import re
from pathlib import Path
import sys

WEIGHTS = {'story': 20, 'continuity': 20, 'motion': 15, 'image': 15,
           'sound': 15, 'instruction': 10, 'edit': 5}
REQUIRED = {'story': {'video'}, 'continuity': {'video'}, 'motion': {'video'},
            'image': {'frames'}, 'sound': {'audio'}, 'instruction': {'video'}, 'edit': {'video', 'audio'}}


def review(data):
    if not isinstance(data, dict):
        raise ValueError('review root must be an object')
    ratings, observations = data.get('ratings', {}), data.get('observed', [])
    if not isinstance(observations, list) or any(x not in {'frames', 'video', 'audio'} for x in observations):
        raise ValueError('observed must be a list containing frames, video, or audio')
    observed = set(observations)
    blockers = data.get('blockers', [])
    if not isinstance(ratings, dict) or not isinstance(blockers, list) or any(not isinstance(x, str) for x in blockers):
        raise ValueError('ratings must be an object and blockers a list')
    if any(key not in WEIGHTS for key in ratings):
        raise ValueError('unknown rating category')
    for key, value in ratings.items():
        if type(value) not in (int, float) or not 0 <= value <= 5:
            raise ValueError(f'{key}: rating must be between 0 and 5')
    missing = [key for key in WEIGHTS if key not in ratings or not REQUIRED[key] <= observed]
    media = data.get('media', {})
    if not isinstance(media, dict):
        raise ValueError('media must be an object')
    identity_missing = [key for key in ['clip_id', 'take', 'file', 'reviewer']
                        if not isinstance(media.get(key), str) or not media[key].strip()]
    if not re.fullmatch('[0-9a-f]{64}', str(media.get('sha256', ''))):
        identity_missing.append('sha256')
    interval = media.get('observed_range')
    if (not isinstance(interval, list) or len(interval) != 2 or
        any(type(x) not in (int, float) or not math.isfinite(x) for x in interval) or
        not 0 <= interval[0] < interval[1]):
        identity_missing.append('observed_range')
    missing += ['media.' + key for key in identity_missing]
    complete = not missing
    score = round(sum(ratings[key] / 5 * weight for key, weight in WEIGHTS.items()), 2) if complete else None
    return {'score': score, 'complete': complete, 'media': media,
            'identity_complete': not identity_missing, 'observed': observations,
            'missing_evidence_or_ratings': missing,
            'blockers': blockers, 'verdict': 'accept-candidate' if complete and score >= 85 and not blockers else
            'review-incomplete' if not complete else 'revise-candidate',
            'evidence': 'operator-supplied-review', 'independent_verification': False,
            'note': 'A recommendation for this candidate only. Human viewing and listening acceptance remain separate.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('review', type=Path)
    args = parser.parse_args()
    try:
        result = review(json.loads(args.review.read_text()))
    except (ValueError, OSError, TypeError) as exc:
        print(json.dumps({'error': str(exc)}))
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == '__main__':
    sys.exit(main())

# Source src-14: Google Flow Brain Offline Preflight Scripts

- **Origin:** Local Google Flow Brain skill (`google-flow-brain/scripts/`, deterministic non-submitting offline helpers)
- **Retrieved:** `2026-12-14`
- **Refresh due:** `2027-01-13`
- **Confidence:** `practitioner`
- **Immutable local capture:** Ported ONLY the deterministic non-submitting offline helpers into `scripts/flow_project.py`, `scripts/flow_studio.py`, and `scripts/review_clip.py` (paired with `scripts/lint_vault.py` for vault hygiene checks).
- **Key claims:**
  - Offline Flow preflight validates shot schemas, durations, reference roles, continuity state, and credit estimates without making network calls, touching accounts, or submitting media.
  - Browser automation (`gflow-cli`) and reCAPTCHA-minting workflows are strictly excluded; human review and official paid API approval gates remain separate.

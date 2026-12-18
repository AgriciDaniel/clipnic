---
name: db-verify
description: Run the deterministic Design Craft finish gate (headless desktop/mobile screenshots, console/HTTP/DOM error checks, em/en dash hygiene scan, and SVG clipart check) via scripts/verify_ui.py.
category: design-craft
engine: all
---

# Design Craft: Verify (`db-verify`)

Run the local verification script shipped inside `studio-vault/scripts/verify_ui.py` before calling any web UI or Remotion preview done.

## Command

```bash
python3 studio-vault/scripts/verify_ui.py <url-or-dist> --src <src-dir> --json
```

## Exit Codes and Output

- `0` PASS: zero console/HTTP/DOM errors, zero em or en dashes (`U+2013` / `U+2014`), zero unapproved inline SVG clipart.
- `1` FAIL: fix reported file:line or runtime findings and re-run.
- `2` BLOCKED: local Chromium or target path missing (report the exact blocker; never download binaries without approval).

Use `--allow-svg` only when the brief explicitly permits inline SVG illustration (for example, FFrames `svgr!` scenes). Always report exact command, exit code, and what was not checked (such as `axe` if not configured).

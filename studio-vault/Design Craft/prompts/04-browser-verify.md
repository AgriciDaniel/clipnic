# Browser Verification (Gate 4, verify)

Verify `{local_url}` in a real browser before calling it done. Code inspection alone is not verification. Do not install packages, commit, push, or deploy without approval.

## 1. Capture
Run `python3 <skill-or-repo-root>/scripts/verify_ui.py <url-or-dist> --src <src-dir> --out design-proof/04-verify` (1440x900 and 390x844 screenshots, console, HTTP and DOM errors, dash and inline SVG scan). It must exit 0. For interactive states use the driver you have: `chrome-devtools-mcp` (never a personal or logged-in production profile), Playwright MCP or `playwright-cli`, or `agent-browser`. Capture: initial load, the primary action (`{primary_flow_action}`), any modal or drawer, and empty and error states. Tablet `768x1024` is optional.

## 2. Look first
Open the desktop and mobile screenshots beside the chosen preview and two reference screenshots. Write in `design-proof/04-verify.md`, naming the screenshot paths:
- What the eye lands on first, second, third.
- What changed from the preview, and anything that drifted toward the category default named in the brief. Fix it or explain it.

## 3. Mechanical checks
- Console and network: zero uncaught errors, zero unexpected 4xx or 5xx (including `/favicon.ico`).
- Layout: no horizontal scroll, clipped text, or overlap at either width; no layout shift above `{max_cls}` from late images, fonts, or banners.
- Targets: at least 24x24 CSS px, 44 on touch; no focusable element inside `aria-hidden="true"`.
- Reduced motion: emulate `prefers-reduced-motion: reduce`; non-essential motion stops and state changes stay visible.
- Accessibility: if `@axe-core/playwright` is configured, run `wcag2a`, `wcag2aa`, `wcag21a`, `wcag21aa`, `wcag22aa` on initial, modal, and error states with zero violations. If it is not installed, do not install it; check landmarks, heading order, accessible names, focus visibility, and target sizes with your driver and report `axe-core: not installed`.
- Code: report problems in changed files as `file:line - rule - fix`.

## 4. Fix and re-verify
Fix defects inside `{allowed_files}`, re-capture, and end `04-verify.md` with the exact commands run, their exit codes, the screenshots inspected, and any check still pending (keyboard traversal, screen reader).

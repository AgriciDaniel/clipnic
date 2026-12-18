# Recipe: agentic design loop (Claude Code, Codex, Antigravity)

## Setup (once per repo)
1. `AGENTS.md`: build, lint, test, dev-server commands. Keep it short.
2. `DESIGN.md`: references with take and ignore (`../references/`), the first-screen carrier and image sources, tokens (OKLCH + sRGB hex fallbacks), type, spacing, motion jobs, component rules, and a link to `../SLOP-BANLIST.md`. Passing the banlist or slop detectors proves nothing about quality.
3. Skills: Anthropic frontend-design (`anthropics/skills`) for taste and planning; Impeccable (`pbakaus/impeccable`) for deterministic slop checks (one main author: pin it). Install through the Agent Skills format (`agentskills/agentskills`, `vercel-labs/skills` CLI).
4. MCP, only what the task needs (each server costs context tokens):
   - components: shadcn MCP (local registry); optionally 21st.dev MCP (`https://21st.dev/api/mcp`, requires a 21st.dev account + API key; free tier caps at 2 installs/day; Builder $6/mo yearly or Builder+AI $15/mo yearly for unlimited installs/AI generation; checked 2026-12-07 at https://21st.dev/pricing; registry items retain authors' licenses per https://21st.dev/terms). Without 21st MCP, fall back cleanly to local shadcn registry + `../cards/` + read-only visual refs on `https://kombai.com/gallery/web/`.
   - design files: Figma's official MCP server (hosted, proprietary, seat-limited);
   - verification: chrome-devtools-mcp or Playwright MCP, or the `agent-browser` CLI.

## Loop per screen
1. Plan with 4 to 8 references, then 3 rendered directions that differ in carrier, type and palette; a human picks (or the critic, pairwise against the references).
2. Build with existing primitives and verified tokens.
3. Verify in the browser: screenshot at 390px and 1440px, accessibility tree, console errors, reduced-motion emulation, Lighthouse.
4. Run deterministic checks (`@axe-core/playwright` with `wcag22aa`, Impeccable detector, Web Interface Guidelines checklist) where configured.
5. Fix, then run a separate critic pass (`../prompts/05-separate-critic.md`) with the references side by side, and human review of the diff and screenshots. Argos CI guards later PRs.

## Notes
- Gemini CLI personal tiers moved to Antigravity CLI in 2026 (the old CLI returns `UNSUPPORTED_CLIENT` for individual accounts).
- Hosted generators (v0, Lovable, Figma Make, Google Stitch, Claude artifacts) are good for ideation; bring results into the repo and re-apply tokens, licenses, and checks.

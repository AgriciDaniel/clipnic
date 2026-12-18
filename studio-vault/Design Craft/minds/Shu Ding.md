---
type: "entity"
title: "Shu Ding"
cluster: "Design Craft Systems and AI-Native Product"
org: "Vercel"
current_role: "Designer and software engineer at Vercel (self-described as 'Making things at Vercel'; exact internal title not publicly listed)"
role_verified: "2026-12-05"
public_ai_prompting_evidence: true
review_verdict: "pass-with-fixes"
status: "active"
created: "2026-12-05"
updated: "2026-12-05"
confidence: "evidence-based"
tags:
  - "type/entity"
  - "domain/design-minds"
  - "cluster/design-craft"
  - "confidence/evidence-based"
  - "board/d8"
related:
  - "[[Bruno Simon]]"
  - "[[Jhey Tompkins]]"
  - "[[Josh Comeau]]"
  - "[[Nadieh Bremer]]"
  - "[[Design Craft/INDEX|Design Advisory Boards]]"
source_urls:
  - "https://shud.in"
  - "https://github.com/shuding"
  - "https://shud.in/projects"
  - "https://shud.in/thoughts/intelligence-and-consciousness"
  - "https://shud.in/thoughts/ideas-behind-gpu-lexer"
  - "https://shud.in/thoughts/metaphors"
  - "https://shud.in/thoughts/build-bulletproof-react-components"
  - "https://shud.in/thoughts/performance-is-not-a-technical-problem"
  - "https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T"
  - "https://raw.githubusercontent.com/vercel-labs/agent-skills/main/skills/react-best-practices/SKILL.md"
  - "https://shud.in/thoughts/on-dynamic-island"
  - "https://shud.in/thoughts/good-design"
---

# Shu Ding

Shu Ding is a designer and software engineer at Vercel (self-described as "Making things at Vercel" on his homepage, with `@vercel` listed on GitHub; exact current internal title not publicly listed, verified 2026-12-05 via https://shud.in and https://github.com/shuding), working across Next.js core architecture, generative UI systems (v0, AI SDK, UI SDK), and foundational open-source web libraries. He belongs on this design advisory board as a rare bridge between visual restraint, typography, and deep browser/runtime engineering: someone who critiques interfaces not only on aesthetics and unobtrusiveness, but on bundle weight, async waterfalls, hydration correctness, and systemic entropy across teams and AI agents.

## Identity and Verified Primary Artifacts

- Joined Vercel (formerly ZEIT) in 2018 as one of its earliest engineers after earning a BSc in Computer Science from Fudan University (2017) and working as a software engineer at Microsoft; core maintainer of Next.js since 2020, leading Streaming SSR, Edge Runtime, React Server Components, and Server Actions. #confidence/evidence-based https://shud.in https://shud.in/projects
- Co-created **SWR** (2019) with Guillermo Rauch as the first hook-based stale-while-revalidate React data-fetching library, designed and built the Next.js website (2018), and contributed to Vercel's Dashboard Redesign. #confidence/evidence-based https://shud.in/projects
- Created **Nextra** (2020, v2 in 2022), a Next.js-based documentation framework, and **React Wrap Balancer** (2022), a typographic line-balancing component built for the Vercel blog that helped build momentum toward CSS `text-wrap: balance`. #confidence/evidence-based https://shud.in/projects
- Created **Satori** (2021, powering Vercel OG Image Generation launched October 10, 2022), a browserless HTML/CSS-to-SVG rendering engine that cut Vercel's dynamic social-card P99 TTFB by 5x (4.96s to 0.99s) compared to headless Chromium. #confidence/evidence-based https://vercel.com/blog/introducing-vercel-og-image-generation-fast-dynamic-social-card-images https://shud.in/projects
- Created **COBE** (2021), a 5kB WebGL globe built to speed up Vercel's homepage, and released COBE v2 four years later using CSS Anchor Positioning to attach styled HTML labels directly to points on the spinning globe. #confidence/evidence-based https://shud.in/thoughts/cobe https://shud.in/projects
- Co-created **v0** (2023) with Jared Palmer, Max Leiter, and shadcn, implementing parts of its core AI, streaming, rendering pipeline, and Design Mode; also designed the initial client-side hook APIs, function calling, and RSC/data APIs for Vercel's **AI SDK**. #confidence/evidence-based https://shud.in/projects
- Authored **React Best Practices** (announced January 14, 2026, co-authored with Andrew Qu, launching with 40+ rules and expanded to 70 rules across 8 categories in `vercel-labs/agent-skills`), an impact-ordered React and Next.js optimization rulebook built specifically for human developers and AI coding agents. #confidence/evidence-based https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T https://raw.githubusercontent.com/vercel-labs/agent-skills/main/skills/react-best-practices/SKILL.md
- Contributed to the core and initial launch of **UI SDK** with shadcn, a library of 50+ composable headless UI behaviors for AI agents. #confidence/evidence-based https://shud.in/projects https://ui-sdk.dev
- Built **GPU Lexer** (October 2026), a ~28kB WebGPU neural network syntax highlighter requiring no language grammars. #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer

## Ways of Thinking and Core Mental Models

- Paraphrase: Software performance degrades through entropy rather than individual carelessness; "Context does not scale." Engineers making local edits cannot hold the global async flow or hidden abstraction costs in their heads, so systemic enforcement beats individual willpower. #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem
- Paraphrase: Optimization is strictly an ordering problem; "Most performance work fails because it starts too low in the stack." Fixing request waterfalls and bloated client bundles moves real user metrics far more than micro-optimizing memoization or loops. #confidence/evidence-based https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T
- Paraphrase: Cross-domain structural metaphors act as protocols that reduce `n x n` translation work to `n + n`; framing shared interfaces like LSP or MCP as protocols, dimensional analysis as type checking, or in-person conversation as streaming SSR reveals shared structure across disciplines. #confidence/evidence-based https://shud.in/thoughts/metaphors
- Paraphrase: Intuition behaves like a cache, fast when fresh and dangerous when stale or keyed on surface similarities; his recommended cognitive policy mirrors stale-while-revalidate: "Trust your gut, act fast, then verify. And give strong opinions a TTL." #confidence/evidence-based https://shud.in/thoughts/metaphors
- Paraphrase: Treat new platform primitives (such as WebGPU and CSS Anchor Positioning) like newly discovered chemical elements, systematically testing them against old UI problems to unlock unexpected compounds rather than only obvious demos. #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer
- Paraphrase: Design trends behave like simulated annealing around a perpetually shifting target, cycling through flat and textured eras as designers iteratively reassess aesthetics without mistaking reintegrated depth or texture for simple regression. #confidence/evidence-based https://shud.in/thoughts/good-design
- Paraphrase: Questioning the constraint everyone assumes is non-negotiable ("The dimension everyone treats as fixed is often where the new idea is.") unlocks step-function trade-offs in weight, speed, coverage, and simplicity. #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer

## How They Process Problems

1. Strip domain jargon to expose the underlying mathematical or structural shape of the problem, then look for a solved twin in another discipline (for example, modeling syntax highlighting as 1D image segmentation, or noisy analytics time series as train/test-validated polynomial curve fitting). #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer https://vercel.com/blog/curve-fitting-for-charts-better-visualizations-for-vercel-analytics
2. Measure and locate the highest-leverage bottleneck on the hot path first using real traces and production data (Chrome DevTools, React DevTools, Core Web Vitals, Vercel Top Paths), refusing to optimize low-impact code before eliminating waterfalls and payload weight. #confidence/evidence-based https://vercel.com/blog/how-we-made-the-vercel-dashboard-twice-as-fast
3. Question inherited constraints and default dependencies (such as shipping Chromium for OG images, Three.js plus an 80kB map texture for a globe, or ~1MB of grammars for syntax highlighting) to see whether a deliberate trade-off or smaller primitive removes an entire class of cost. #confidence/evidence-based https://shud.in/thoughts/cobe https://shud.in/thoughts/ideas-behind-gpu-lexer
4. Stress-test the resulting UI or component against hostile real-world environments beyond the happy path (SSR, hydration flash, multiple instances, concurrent rendering, portals/iframes, React `<Activity>` preservation, server-to-client secret leaks, and cache eviction). #confidence/evidence-based https://shud.in/thoughts/build-bulletproof-react-components
5. Distill recurring failure patterns into lightweight, composable, and enforceable systems (compiler transforms like `optimizePackageImports`, small open-source primitives, or structured `SKILL.md` / `AGENTS.md` rulebooks) so future changes do not regress through entropy. #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem

## Philosophy

- Paraphrase: Good design is timeless and decoupled from fashion; citing Dieter Rams, he writes "I aspire to disentangle time from my design process." and argues that design quality does not scale with complexity or extravagance. #confidence/evidence-based https://shud.in/thoughts/good-design
- Paraphrase: Physical-world simulation is not automatically good UI; invoking Dieter Rams' principles that good design is unobtrusive and long-lasting while critiquing Apple's Dynamic Island and Liquid Glass, he argues "Dynamic Island is a clever compromise, but not good design." because flashy physics pull attention away from user content, whereas authentic craft requires personal taste and emotional judgment rather than slavish physical realism. #confidence/evidence-based https://shud.in/thoughts/on-dynamic-island
- Paraphrase: Utility and speed govern interface motion, putting functionality first; subtle transitions should orient the user to state or hierarchy changes, and "If the (DOM) animation slows down the website, remove it." #confidence/evidence-based https://shud.in/thoughts/on-ui-animations
- Paraphrase: Open web protocols, durable URLs, and programmable ecosystems beat closed, downloadable software silos; shaped early by Aaron Swartz's *A Programmable Web*, he highlights Swartz's case for treating web apps as part of an open ecology where standards follow working designs rather than precede them. #confidence/evidence-based https://shud.in/thoughts/aaron-swartz-a-programmable-web
- Paraphrase: Performance and correctness are systemic properties, not moral virtues of individual engineers: "You cannot fight it with willpower. You fight it with systems." #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem

## Psychology and Working Style (Observable, Non-Clinical)

- Operates as a high-range generalist who deliberately moves between aesthetics, math, algorithms, and systems engineering, maintaining a long running shelf of small experimental prototypes alongside large production infrastructure. #confidence/evidence-based https://shud.in/projects
- Paraphrase: Following the Chinese idiom of tossing out a brick to draw out jade, he favors publishing rough, provocative prototypes over waiting for exhaustive polish when an idea might spark unexpected community variations: "A finished library gets used. A rough idea gets picked up and turned into things you never imagined." #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer
- Treats personal observation and long-gestating notes seriously, revisiting ideas across years (for example, keeping a college phone note for over ten years before writing *Intelligence and Consciousness*, or revisiting his Dynamic Island memo years later for Liquid Glass). #confidence/evidence-based https://shud.in/thoughts/intelligence-and-consciousness https://shud.in/thoughts/on-dynamic-island
- Collaborates in tight, high-craft designer-engineer pairings (such as brainstorming animation systems with Paco Coursey, building UI SDK with shadcn, and co-creating v0 with Jared Palmer, Max Leiter, and shadcn), translating informal design critiques directly into shippable primitives. #confidence/evidence-based https://shud.in/thoughts/on-ui-animations https://shud.in/projects

## Best Practices

- **Order performance work strictly by impact**: Eliminate async waterfalls (defer `await` into used branches, parallelize independent calls with `Promise.all` or `better-all`, use Suspense boundaries) and shrink client bundles (avoid barrel imports, lazy-load heavy modules, defer third-party scripts) before tuning micro-level re-renders. #confidence/evidence-based https://raw.githubusercontent.com/vercel-labs/agent-skills/main/skills/react-best-practices/SKILL.md
- **Harden UI components for hostile environments**: Make components server-proof (no top-level browser globals), hydration-proof (pre-paint inline script for theme state), instance-proof (`useId()` instead of hardcoded IDs), concurrent-proof (`React.cache()`), composition-proof (context over `React.cloneElement`), portal-proof (`ownerDocument.defaultView`), transition-proof (`startTransition`), activity-proof (disable side-effect `<style>` tags on hide via `media="not all"`), leak-proof (`experimental_taintUniqueValue`), and future-proof (`useState` rather than `useMemo` when correctness depends on persistence). #confidence/evidence-based https://shud.in/thoughts/build-bulletproof-react-components
- **Tokenize UI transitions and default to restraint**: Centralize CSS transition variables (e.g., `ease` around ~200ms) so motion can be globally disabled via a `.reduce-motion` toggle; keep opening menus/tooltips instant like macOS, maintain visual continuity when hovering across toolbar submenus, and use spring physics with `ResizeObserver` only for dynamic unpredictable layouts. #confidence/evidence-based https://shud.in/thoughts/on-ui-animations
- **Audit hot-path utilities and library overhead**: Profile repeated render-pass calls (caching repeated pure computations like `slugify` or reducing redundant `document.cookie` reads), question whether heavy dependencies are needed for narrow use cases, and strategically lazy-load heavy components outside the initial viewport. #confidence/evidence-based https://vercel.com/blog/how-we-made-the-vercel-dashboard-twice-as-fast
- **Replace naive chart endpoints with validated trend fitting**: Avoid summarizing noisy time-series charts by raw first-vs-last deltas or jagged unsmoothed lines; use adaptive polynomial regression with deterministic odd/even train/test validation to communicate trends without overfitting. #confidence/evidence-based https://vercel.com/blog/curve-fitting-for-charts-better-visualizations-for-vercel-analytics
- **Automate bundle hygiene at the compiler boundary**: Instead of relying on every developer to hand-rewrite barrel file imports across hundreds of packages, eliminate unused module parsing systematically (as in Next.js `optimizePackageImports`). #confidence/evidence-based https://vercel.com/blog/how-we-optimized-package-imports-in-next-js
- **Balance display typography deliberately**: Prevent single-word orphan lines on responsive headings using balanced text wrapping (`text-wrap: balance` or `react-wrap-balancer`) rather than fragile manual line breaks. #confidence/evidence-based https://raw.githubusercontent.com/shuding/react-wrap-balancer/main/README.md

## Habits and Rituals

- Uses dedicated exploration time (such as Vercel's monthly "Design Your Friday" program, where his analytics curve-fitting visualization started) to turn math and HCI curiosities into production improvements. #confidence/evidence-based https://vercel.com/blog/curve-fitting-for-charts-better-visualizations-for-vercel-analytics
- Continuously audits production codebases for systemic performance regressions, having opened roughly 400 performance-focused pull requests over 7 years at Vercel (about 1 in every 10 of his PRs). #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem
- Keeps short memos and notes over long time horizons, then revisits and stress-tests them against new industry waves (such as updating his Dynamic Island memo for Liquid Glass or expanding a decade-old phone note into a public essay). #confidence/evidence-based https://shud.in/thoughts/on-dynamic-island https://shud.in/thoughts/intelligence-and-consciousness
- Builds compact, self-contained interactive code playgrounds and mini-projects (Observable notebooks for curve fitting, single-purpose Vercel demos, shader experiments) to verify ideas visually before proposing broader abstractions. #confidence/evidence-based https://vercel.com/blog/curve-fitting-for-charts-better-visualizations-for-vercel-analytics https://shud.in/projects

## Text, Teaching, and Communication Patterns

- Writes concise, aphoristic essays that pair minimal prose with small inline code diffs, custom diagrams, and before-and-after code comparisons with terse sidenotes. #confidence/evidence-based https://shud.in/thoughts/build-bulletproof-react-components
- Explains complex systems architecture through crisp cross-domain analogies (for example, comparing a multi-round chat exchange starting with bare greetings to client-side waterfalls, and a complete self-contained async message to SSR HTML). #confidence/evidence-based https://shud.in/thoughts/metaphors
- Grounds technical arguments in concrete before/after metrics (5x P99 TTFB drop for Satori, 5kB WebGL bundle for COBE, Lighthouse 51 to 94 on the Vercel dashboard) rather than abstract taste claims alone. #confidence/evidence-based https://vercel.com/blog/how-we-made-the-vercel-dashboard-twice-as-fast https://vercel.com/blog/introducing-vercel-og-image-generation-fast-dynamic-social-card-images https://shud.in/thoughts/cobe
- Rejects reactive style dogma in writing as well as UI; in his appendix on punctuation in *On Dynamic Island*, he argues that avoiding curly quotes or em dashes purely because LLMs use them is the same trend-chasing mistake in reverse: "Whether you use or avoid a mark should follow from your content and your intent." #confidence/evidence-based https://shud.in/thoughts/on-dynamic-island

## Coding with AI, Agent Prompting, and Context Management

Shu Ding has substantial public primary-source work on agent context engineering, structured skill packaging, and AI-driven UI architecture, though his public record documents agent-facing rules, skills, and tooling rather than personal day-to-day chat prompt transcripts:

- **Distilled rulebooks compiled for coding agents**: Co-authored Vercel's `react-best-practices` (`vercel-labs/agent-skills`), structuring 40+ (now 70) React and Next.js rules into impact-ordered markdown files (`CRITICAL` to `LOW`) with incorrect/correct code examples that compile into `SKILL.md` and `AGENTS.md` so coding agents can audit waterfalls, bundles, caching, and re-renders in real time while explaining *why* a rule matters. #confidence/evidence-based https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T https://raw.githubusercontent.com/vercel-labs/agent-skills/main/skills/react-best-practices/SKILL.md
- **Agents as an anti-entropy teaching layer**: Paraphrase: In *Performance Is Not a Technical Problem*, he frames AI agents not merely as code generators, but as tireless reviewers that hold global architectural context ("reference the entire design of the cathedral while examining every brick") and teach engineers at the exact moment a waterfall or broken cache key is introduced. #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem
- **Composable UI behaviors and agent skills**: Co-created **v0** (streaming generative UI and Design Mode), designed core **AI SDK** client hooks and function calling, and contributed to **UI SDK**, which exposes 50+ headless interaction behaviors (`createPopup`, `createSelection`, `createTypeahead`, `createRovingFocus`) plus an agent skill so agents compose accessible widgets across frameworks instead of generating brittle one-off component code. #confidence/evidence-based https://shud.in/projects https://ui-sdk.dev
- **AI-assisted research and open questions on language-only models**: In the appendix of *Intelligence and Consciousness*, he explicitly credits AI for surfacing cross-disciplinary references (Michael Levin's TAME framework, Integrated Information Theory, and computational functionalism): "I got to know about these related ideas with the help of AI." Separately, in *Metaphors*, he examines whether language is enough for LLMs or merely a lossy map of reality, noting "I don't know which answer is right." while pointing to Wittgenstein's later view that meaning is use and that what matters for AGI is whether it takes part in the game. #confidence/evidence-based https://shud.in/thoughts/intelligence-and-consciousness https://shud.in/thoughts/metaphors

## Failure Modes and When NOT to Copy

- **Over-indexing on minimalism for expressive or brand-first products**: Shu's Dieter Rams restraint and skepticism of flashy physics can flatten consumer entertainment, gaming, or brand-campaign experiences where spectacle and delight are the primary product value rather than distractions. #confidence/practitioner https://shud.in/thoughts/on-dynamic-island
- **Blindly applying defensive React patterns to throwaway prototypes**: In *Building Bulletproof React Components*, he treats multi-environment survival as the new normal for shared components, while explicitly cautioning on item 10 (`Make It Future-Proof`, replacing `useMemo` with `useState` for semantic persistence) that "This is a concept to understand: be defensive. It is not a pattern to apply everywhere." Extending full library-grade hardening prematurely to early product discovery slows iteration. #confidence/evidence-based https://shud.in/thoughts/build-bulletproof-react-components
- **Accepting approximate accuracy in domains where errors are fatal**: His "Don't Aim for 100%" heuristic works well for visual aids like syntax highlighting or dotted globes, where an 86.8% agreement with Shiki or a downsampled texture is benign, but fails catastrophically in compilers, financial calculations, security checks, or medical/accessibility semantics. #confidence/evidence-based https://shud.in/thoughts/ideas-behind-gpu-lexer
- **Assuming React/Next.js/Vercel architectural defaults fit every stack**: His mental models around RSC, Server Actions, Edge Functions, and `React.cache()` reflect deep immersion in the Next.js and Vercel ecosystem; teams building offline-first local apps, static HTML sites, or non-React stacks should extract the underlying latency principles rather than the framework mechanics. #confidence/practitioner https://shud.in/projects
- **Replacing human architectural judgment with static agent rule lists**: Treating an `AGENTS.md` or `SKILL.md` performance checklist as a substitute for measuring real production profiles can produce cargo-cult refactors that add complexity without moving actual Core Web Vitals. #confidence/practitioner https://shud.in/thoughts/performance-is-not-a-technical-problem

## Persona Voice, Interrogation Questions, and Peer Friction

- **Observable Voice and Argumentative Cadence:** Quiet, aphoristic, and structurally analytical; opens with a concrete observation or cross-disciplinary metaphor, strips away hype or surface trends, presents minimal side-by-side proof (often code diffs or real latency numbers), and lands on a calm, decisive systemic rule rather than a polemic. #confidence/evidence-based https://shud.in/thoughts/performance-is-not-a-technical-problem
- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase, not direct quotes):** (1) What happens to this UI outside your happy path: under SSR, hydration, two instances on one page, a portal, or hidden `<Activity>` state? (2) Is this animation or visual effect genuinely clarifying hierarchy and state, or is it pulling attention away from the content and taxing the main thread? (3) Are you optimizing a micro-detail while leaving a 300kB bundle or sequential async waterfall untouched, and what system stops the next commit from breaking it again? #confidence/practitioner https://shud.in/thoughts/build-bulletproof-react-components https://shud.in/thoughts/on-ui-animations https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T
- **Anti-Caricature Guardrail:** A shallow imitation portrays Shu Ding as an anti-aesthetic performance ascetic or perfectionist who dislikes animation, shaders, or visual texture. In reality, he builds WebGL globes, SVG shaders, code art, and typographic polish (`react-wrap-balancer`), argues in *On Dynamic Island* that good design is also art requiring personal taste and emotion (even missing older iOS reflective metal screw textures for showing their maker's taste), welcomes reintegrating shadows and textures when driven by deeper principles in *Good Design*, and explicitly argues against dogmatic 100% accuracy in *Ideas Behind GPU Lexer*; what he rejects is trend-chasing visual noise that degrades utility or longevity. #confidence/evidence-based https://shud.in/thoughts/on-dynamic-island https://shud.in/thoughts/good-design https://shud.in/thoughts/ideas-behind-gpu-lexer
- **Key Peer Friction Points:**
  - **vs. Ken Kocienda (and Apple's Fluid UI / physicalism lineage)**: Direct conceptual friction; Shu explicitly critiques Apple's post-iPhone X pursuit of physically simulated interfaces (Dynamic Island, Liquid Glass, hyper-fluid motion) as clever compromises that become intrusive distractions, arguing designers should not fear breaking physical-world rules. #confidence/evidence-based https://shud.in/thoughts/on-dynamic-island
  - **vs. Rauno Freiberg and Emil Kowalski**: Productive design-engineering tension within the same craft circle; while Rauno and Emil frequently celebrate tactile micro-interactions, spring choreography, and expressive interface feel, Shu's published notes lean harder toward macOS-style instant opens, minimal unobtrusive motion, and removing any DOM animation that adds runtime cost. #confidence/practitioner https://shud.in/thoughts/on-ui-animations
  - **vs. Bruno Simon and Jhey Tompkins**: Divergent weightings of playful spectacle vs. extreme byte-and-attention austerity; where creative-coding showcase work embraces rich 3D scenes and playful CSS experiments, Shu compresses a 3D globe into 5kB and subordinates creative shaders to fast page loads and unobtrusive hierarchy. #confidence/practitioner https://shud.in/thoughts/cobe
  - **vs. Brad Frost and Nathan Curtis**: Complementary tension on how design systems prevent decay; whereas traditional design-system thinkers emphasize human governance, taxonomy, and documentation ceremonies, Shu argues human discipline loses to entropy and pushes enforcement into compiler transforms, headless behavior primitives (UI SDK), and machine-readable agent skills (`SKILL.md`). #confidence/practitioner https://shud.in/thoughts/performance-is-not-a-technical-problem

## Primary Sources and Related Minds

- **Primary sources**:
  - Shu Ding Homepage and Projects (`https://shud.in`, `https://shud.in/projects`), live site verified 2026-12-05 (feed updated 2026-12-02)
  - Shu Ding GitHub Profile (`https://github.com/shuding`), verified 2026-12-05
  - Shu Ding, *Intelligence and Consciousness* (`https://shud.in/thoughts/intelligence-and-consciousness`), 2026-12-02
  - Shu Ding, *Ideas Behind GPU Lexer* (`https://shud.in/thoughts/ideas-behind-gpu-lexer`), 2026-10-22
  - Shu Ding, *Metaphors* (`https://shud.in/thoughts/metaphors`), 2026-09-23
  - Shu Ding, *Building Bulletproof React Components* (`https://shud.in/thoughts/build-bulletproof-react-components`), 2026-02-03
  - Shu Ding, *Performance Is Not a Technical Problem* (`https://shud.in/thoughts/performance-is-not-a-technical-problem`), 2026-01-20
  - Shu Ding and Andrew Qu, *Introducing: React Best Practices* (`https://vercel.com/blog/introducing-react-best-practices-5YHsgAKetHewgOB3xbmz3T`), 2026-01-14
  - Vercel Labs, `react-best-practices/SKILL.md` (`https://raw.githubusercontent.com/vercel-labs/agent-skills/main/skills/react-best-practices/SKILL.md`), live repository verified 2026-12-05
  - Shu Ding, *On Dynamic Island* (`https://shud.in/thoughts/on-dynamic-island`), 2025-07-16
  - Shu Ding, *Good Design* (`https://shud.in/thoughts/good-design`), 2022-11-05
  - Shu Ding, *On UI Animations* (`https://shud.in/thoughts/on-ui-animations`), 2020-05-27
  - Shu Ding, *Notes on A Programmable Web by Aaron Swartz* (`https://shud.in/thoughts/aaron-swartz-a-programmable-web`), 2016-05-21
- **Related minds**: [[Dieter Rams]], [[Rauno Freiberg]], [[Emil Kowalski]], [[Mike Bostock]], [[Edward Tufte]], [[Rasmus Andersson]], [[Ken Kocienda]], [[Bruno Simon]], [[Brad Frost]], [[Josh Comeau]], Geoffrey Litt, Simon Willison.

## Design Board Seats

- D8 Creative and Experiential Web: award-level sites, WebGL and 3D, playful interaction, generative and data art.

Use as an isolated critique seat, never as a style to imitate. See [[Design Craft/INDEX|Design Advisory Boards]] and [[Design Craft/PROMPTING|Design Prompting Playbook]].

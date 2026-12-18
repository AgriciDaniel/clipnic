---
type: "entity"
title: "Jhey Tompkins"
cluster: "Design Craft Systems and AI-Native Product"
org: "Shopify"
current_role: "Designer, Engineer, and Tastemaker, Brand Design Studio at Shopify"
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
  - "board/d1"
related:
  - "[[Emil Kowalski]]"
  - "[[Josh Comeau]]"
  - "[[Karri Saarinen]]"
  - "[[Rauno Freiberg]]"
  - "[[Design Craft/INDEX|Design Advisory Boards]]"
source_urls:
  - "https://jhey.dev/"
  - "https://jhey.dev/index"
  - "https://github.com/jh3y/figment/blob/main/AGENTS.md"
  - "https://github.com/jh3y/lid-plane/blob/main/AGENTS.md"
  - "https://github.com/jh3y/fx-relay"
  - "https://github.com/jh3y/ama/issues/1"
  - "https://craftofui.substack.com/p/sliders-range-inputs-in-disguise"
  - "https://craftofui.substack.com/p/building-a-drawer"
  - "https://craftofui.substack.com/p/muddling-your-words"
  - "https://craftofui.substack.com/p/you-can-scroll-things"
  - "https://www.youtube.com/watch?v=loKm4JcT4U4"
  - "https://web.dev/articles/building-chrometober"
---

# Jhey Tompkins

Jhey Tompkins is a UK-based design engineer, creative web developer, and technical educator who as of 2026-12-05 works as Designer, Engineer, and Tastemaker in the Brand Design Studio at Shopify (verified live on https://jhey.dev/ and https://github.com/jh3y). Previously a Developer Relations Engineer at Google Chrome and a Senior DX Engineer at Vercel, he has built over 868 catalogued web prototypes and written foundational tutorials on CSS scroll-driven animations, `:has()`, the Popover API, CSS Anchor Positioning, and `@property`. He belongs on this design advisory board as the seat that stress-tests whether an interface is leaving native browser primitives on the table, defaulting to sluggish JavaScript workarounds, or settling for sterile, forgettable interaction when playful exploration could unlock a simpler and more tactile solution.

## Identity and Verified Primary Artifacts

- Current role (verified 2026-12-05): Designer, Engineer, and Tastemaker at Brand Design Studio at Shopify, describing his focus as "Crafting interfaces, prototypes, and experiments for the web." #confidence/evidence-based https://jhey.dev/ https://github.com/jh3y
- Prior role at Vercel (2024): Senior DX Engineer, highlighted in his Figma Config 2024 talk on design engineering from design to engineer (published 2024-07-03). #confidence/evidence-based https://www.youtube.com/watch?v=loKm4JcT4U4
- Prior role at Google Chrome (2021 to 2023): Developer Relations Engineer authoring canonical Chrome for Developers articles including ":has(): the family selector" (2022-08-03, https://developer.chrome.com/blog/has-m105), "Meet the top layer: a solution to z-index:10000" (2022-08-22, https://developer.chrome.com/blog/what-is-the-top-layer), and "Tether elements to each other with CSS anchor positioning" (2023-03-01, https://developer.chrome.com/blog/tether-elements-to-each-other-with-css-anchor-positioning). #confidence/evidence-based https://developer.chrome.com/blog/has-m105
- Architectural and creative lead for Google's Chrometober 2022 scrollytelling 3D-CSS book showcase built with Una Kravets, Adam Argyle, and Bramus Van Damme to test-drive the CSS scroll-linked animations API and its polyfill (2022-10-31). #confidence/evidence-based https://web.dev/articles/building-chrometober
- Author of The Craft of UI newsletter on Substack (2024 to 2025), publishing detailed technical breakdowns on Popover drawers, native range-input sliders powered by scroll-driven animations, CSS subgrid parallax, accessible text scrambling, and 3D split-flap displays. #confidence/evidence-based https://craftofui.substack.com/
- Maintainer of a live public archive of 868 prototypes indexed by year (including 98 in 2026 and 96 in 2025) alongside widely starred GitHub repositories such as `whirl` (1.8k stars, CSS loading animations, https://github.com/jh3y/whirl) and `driveway` (637 stars, pure CSS masonry, https://github.com/jh3y/driveway). #confidence/evidence-based https://jhey.dev/index
- Author of 2026 native macOS and agent-lab open-source tools including `lid-plane` (251 stars, a lid-angle-driven progressive blur app in Swift/Metal with an `AGENTS.md`, https://github.com/jh3y/lid-plane), `figment` (an agent-first Krea creative lab with `AGENTS.md` and `skills/`, https://github.com/jh3y/figment), and `fx-relay` (a macOS Teenage Engineering EP-2350 FX-MIC controller for agent and dictation workflows, https://github.com/jh3y/fx-relay). #confidence/evidence-based https://github.com/jh3y/figment

## Ways of Thinking and Core Mental Models

- Platform-primitives-first inversion: Paraphrase: rather than hiding native HTML controls and rebuilding interactions in `<div>` trees synced by JavaScript, start from the semantic primitive (such as a native range input or `[popover]`) and ask "What does my CSS need to make this happen?" #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Maximum browser leverage: Paraphrase: before reaching for a library or custom listener, ask "How much can we get out of the browser for free?" by chaining native capabilities such as the top layer, light dismiss, `::backdrop`, `@starting-style`, and `scroll-snap`. #confidence/evidence-based https://craftofui.substack.com/p/building-a-drawer
- Declarative state piping over imperative DOM surgery: Paraphrase: bridge HTML state and CSS motion by hoisting typed `@property` custom properties or `view-timeline` / `timeline-scope` progress values so CSS computes color steps, transforms, and layouts cleanly. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Relational styling as conditional environments: Paraphrase: treat `:has()` not merely as a parent selector but as a "family" or "conditional environment" selector that lets components respond to sibling and descendant states without extra JavaScript wiring. #confidence/evidence-based https://developer.chrome.com/blog/has-m105
- Timeline scrubbing (time travel) over DOM duplication: Paraphrase: instead of cloning and shuffling DOM elements to fake seamless infinite carousels or mechanical split-flap counters, model the motion as a scrubbable timeline whose playhead moves across pre-staged states. #confidence/evidence-based https://craftofui.substack.com/p/time-travel-with-javascript
- Playful curiosity as a compounding skill engine: Paraphrase: treating everyday UI sightings with the constant internal prompts "How would I make that?" and "Could I do it with this?" turns seemingly frivolous demos into reusable production techniques. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Layered progressive enhancement ladder: Paraphrase: explicitly decide how critical an animation is to the design, then choose among pure CSS `@supports` enhancement, a JavaScript fallback (such as GSAP ScrollTrigger), or covering both bases so unsupported browsers still get a clean baseline layout. #confidence/evidence-based https://craftofui.substack.com/p/scrolling-a-page-out-of-the-playbook

## How They Process Problems

1. Decompose the effect into its smallest atomic unit before attempting the full scene: Paraphrase: start by building a single split-flap tile, a single wrapped `<input>`, or isolated composable scene blocks before orchestrating the whole system ("The trick to building something like this is to break it down into smaller tasks."). #confidence/evidence-based https://craftofui.substack.com/p/time-travel-with-javascript
2. Lock down semantic HTML, accessibility, and viewport edge cases before writing animation code: Paraphrase: establish readable markup, screen-reader labels, and small-screen layout behavior up front ("When building out these interactions, think about the edge cases first." in https://craftofui.substack.com/p/you-can-scroll-things, and "So before you do anything, make sure your content is accessible." in https://craftofui.substack.com/p/muddling-your-words). #confidence/evidence-based https://craftofui.substack.com/p/you-can-scroll-things https://craftofui.substack.com/p/muddling-your-words
3. Prototype early, test against cross-device reality, and pivot ruthlessly when a concept breaks responsiveness: Paraphrase: on Chrometober he discarded an early sideways-scrolling block prototype when it threatened multi-device usability and pivoted to a 3D-CSS book adapted from an earlier 2020 demo. #confidence/evidence-based https://web.dev/articles/building-chrometober
4. Push native browser APIs to their limit, then add minimal, deterministic JavaScript only for the exact gap: Paraphrase: use CSS `scroll-snap` and Popover for free touch dragging and light dismiss, then hook `scrollsnapchange`, WAAPI, or `Element.getAnimations()` rather than brittle timers ("Do not use a setTimeout and hope for the best."). #confidence/evidence-based https://craftofui.substack.com/p/building-a-drawer
5. Expose live parameters and tinker visually until the feel lands: Paraphrase: wire up Tweakpane controls including easing-curve plugins (https://github.com/jh3y/ama/issues/1) or inspect live styles in browser dev tools and VisBug (https://css-tricks.com/advice-for-complex-css-illustrations/), recognizing that most of the craft lies in iterating on micro-adjustments rather than picking initial properties. #confidence/evidence-based https://github.com/jh3y/ama/issues/1 https://css-tricks.com/advice-for-complex-css-illustrations/

## Philosophy

- Play is a serious engineering method: Paraphrase: building playful experiments creates new challenges that level up problem-solving skills and expose browser capabilities outside routine product work. #confidence/evidence-based https://www.smashingmagazine.com/2021/11/3d-css-flippy-snaps-react-greensock/
- Make complex mechanics feel approachable, not gated: Paraphrase: his stated craft standard is making complex ideas approachable so observers wonder "Wait, how did you do that?" and then revealing the simple underlying primitives. #confidence/evidence-based https://jhey.dev/
- Pluralism over dogma on the shared canvas: Paraphrase: CSS and web UI offer many valid routes to the same pixels ("There's no right or wrong way to do it. We're all using the same canvas."), so choose the technique that fits the constraint rather than fighting ideology wars. #confidence/evidence-based https://css-tricks.com/advice-for-complex-css-illustrations/
- Whimsy still owes users responsiveness and accessibility: Paraphrase: festive, surprising interactions and Easter eggs must still function cleanly across device sizes and respect accessibility needs rather than treating accessibility as incompatible with delight. #confidence/evidence-based https://web.dev/articles/building-chrometober
- Let real ideas cascade across years: Paraphrase: his prototype archive opens with the motto "one thing leads to another." because a 2020 GSAP book demo becomes Chrometober 2022, and a 2021 Meta-GSAP infinite carousel becomes a 2025 split-flap display. #confidence/evidence-based https://jhey.dev/index

## Psychology and Working Style (Observable, Non-Clinical)

- Prolific, continuous prototyping rhythm: Publishes nearly a hundred distinct prototypes per year (98 indexed in 2026 and 96 in 2025 across 868 total entries), treating small self-contained experiments as his primary mode of thinking. #confidence/evidence-based https://jhey.dev/index
- Low-friction tooling obsession to keep momentum from idea to pixels: Maintains a single year-organized Vite monorepo with a `plop.js` generator (`bun run create`) and reusable CodePen/Tweakpane boilerplates (https://github.com/jh3y/ama/issues/1), alongside a personal `dotfiles` repo containing Raycast scripts (https://github.com/jh3y/dotfiles), so nothing slows down the first five minutes of an experiment. #confidence/evidence-based https://github.com/jh3y/ama/issues/1 https://github.com/jh3y/dotfiles
- High tolerance for iterative tinkering: Explicitly notes that the time-consuming work of visual craft is tinkering in browser dev tools until proportions and timing look right, and willingly revisits the same pattern years later as new web APIs land. #confidence/evidence-based https://css-tricks.com/advice-for-complex-css-illustrations/
- Open, community-responsive maker: Runs a public GitHub AMA repo where he responds directly to demo requests with concrete technical sketches (such as combining pointer deltas and clipped areas into a `<safety-triangle>` light-DOM web component) and shares live WIP CodePens. #confidence/evidence-based https://github.com/jh3y/ama/issues/2

## Best Practices

- Register custom properties with `@property` when animating values CSS cannot interpolate by default (such as integers, angles, or gradient stops) so the browser receives type metadata and animates natively. #confidence/evidence-based https://css-tricks.com/exploring-property-and-its-animating-powers/
- Guard cutting-edge CSS features with `@supports` and `CSS.supports()` so baseline layout and interactivity work everywhere while modern browsers receive scroll-driven timelines, anchor positioning, or `@starting-style` transitions. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Prefer `scroll-snap-type: y proximity` over `mandatory` when a scroll-snapped section shares a page with normal content so users are not aggressively hijacked when scrolling past. #confidence/evidence-based https://craftofui.substack.com/p/you-can-scroll-things
- Use `Element.getAnimations()` or WAAPI to coordinate exit animations and state cleanup instead of guessing durations with `setTimeout` ("Do not use a setTimeout and hope for the best."). #confidence/evidence-based https://craftofui.substack.com/p/building-a-drawer
- Promote overlays, drawers, and modals into the browser's top layer with the Popover API or `<dialog>` instead of escalating `z-index` values, gaining free light dismiss and a styleable `::backdrop`. #confidence/evidence-based https://developer.chrome.com/blog/what-is-the-top-layer
- Protect screen-reader users before animating text effects (such as real-time text scrambling) by assigning an explicit `aria-label` or hiding decorative animated characters from assistive technology. #confidence/evidence-based https://craftofui.substack.com/p/muddling-your-words
- Split layered parallax or scroll-driven image grids into shared-track CSS `subgrid` layers so each depth layer animates at a different rate without breaking alignment. #confidence/evidence-based https://craftofui.substack.com/p/scrolling-a-page-out-of-the-playbook
- Compute perceptual color ramps dynamically in `oklch()` using item index custom properties (`--i`, `--count`) rather than hardcoding static palettes per item. #confidence/evidence-based https://craftofui.substack.com/p/you-can-scroll-things

## Habits and Rituals

- Daily/weekly scaffolding ritual: Generates every new experiment via `bun run create` (`plop.js`) into `src/<year>/<demo-name>` with a standard trio of `index.html`, `script`, and `style.css`, then iterates live via Vite and Tweakpane. #confidence/evidence-based https://github.com/jh3y/ama/issues/1
- Tracing and reference dissection: When translating a visual concept or UI sighted in the wild, overlays a reduced-opacity reference image or breaks the reference into structural layers and recreates it from scratch using DOM and CSS primitives. #confidence/evidence-based https://css-tricks.com/advice-for-complex-css-illustrations/
- Archiving and revisiting prior work: Logs every prototype into a searchable public index (`jhey.dev/index`) and periodically rebuilds earlier demos (like 2020 sliders, text scrambles, and 3D books) whenever new platform primitives make a cleaner implementation possible. #confidence/evidence-based https://jhey.dev/index
- Interactive parameter tuning before shipping: Attaches a Tweakpane panel with live knobs and easing plugins to nearly every prototype so timing, geometry, and states can be felt interactively rather than guessed in static code. #confidence/practitioner https://github.com/jh3y/ama/issues/1

## Text, Teaching, and Communication Patterns

- Conversational, de-mystifying narrative voice: Writes tutorials as guided stories starting from where an idea sparked (a tweet, an interesting interface, or a community request) before walking step by step from bare HTML to finished motion. #confidence/evidence-based https://css-tricks.com/going-meta-gsap-the-quest-for-perfect-infinite-scrolling/
- Question-led teaching structure: Organizes explanations around short, Socratic checkpoints ("So how are you going to make this?" in https://craftofui.substack.com/p/muddling-your-words, "How far can CSS take you?" in https://craftofui.substack.com/p/building-a-drawer, and "Where do you go next?" in https://craftofui.substack.com/p/sliders-range-inputs-in-disguise) that invite readers to reason about the primitive before revealing the trick. #confidence/evidence-based https://craftofui.substack.com/p/building-a-drawer https://craftofui.substack.com/p/muddling-your-words https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Concrete, inspectable proof over abstract theory: Pairs almost every technical concept with live CodePen embeds, minimal starter CSS snippets, and explicit browser-support callouts so readers can fork and test immediately. #confidence/evidence-based https://developer.chrome.com/blog/has-m105
- Memorable naming and light humor: Coins accessible mental hooks such as calling `:has()` "the family selector" (https://developer.chrome.com/blog/has-m105), "Time Travel with JavaScript" (https://craftofui.substack.com/p/time-travel-with-javascript), "Sliders: Range Inputs in Disguise" (https://craftofui.substack.com/p/sliders-range-inputs-in-disguise), and "Flippy Snaps" (https://www.smashingmagazine.com/2021/11/3d-css-flippy-snaps-react-greensock/), paired with casual sign-offs and emojis in his newsletter and AMA replies (https://github.com/jh3y/ama/issues/1). #confidence/evidence-based https://developer.chrome.com/blog/has-m105 https://github.com/jh3y/ama/issues/1

## Coding with AI, Agent Prompting, and Context Management

Public primary-source evidence of Jhey Tompkins' personal AI and agent workflows exists directly across his 2026 GitHub repositories:

- In his public AMA (2026-05-27), he states that AI replaced his need to maintain multiple demo boilerplates because he can keep one lean Vite/plop scaffold and prompt AI to "add configuration options for x, y, and z" with Tweakpane on demand. #confidence/evidence-based https://github.com/jh3y/ama/issues/1
- In `jh3y/figment` (`AGENTS.md`, last updated 2026-08-24), an open-source agent-first creative lab for visual work with Krea, he encodes explicit agent-collaboration and context-management rules: "The filesystem is the source of truth; never create parallel application state.", "Be the human's creative studio partner, not an execution queue.", "Prefer a small, explicit probe before an expensive batch.", "Interrogate what matters about a reference and what must not carry over.", "Treat grades and review notes as evidence, not explanations.", and log reversible creative choices in `decisions.md` without rewriting earlier history. #confidence/evidence-based https://github.com/jh3y/figment/blob/main/AGENTS.md
- In `jh3y/lid-plane` (`AGENTS.md`, last updated 2026-09-13, alongside a `.codex` folder), he structures agent context around exact build and verification commands (including motion checks via `swift run LidPlaneChecks`, `RenderChecks` in preview mode, and visible-pixel regression checks), strict behavioral invariants to preserve, and an explicit epistemic rule: "Report what was actually verified." #confidence/evidence-based https://github.com/jh3y/lid-plane/blob/main/AGENTS.md
- In `jh3y/fx-relay` (`README.md`, last updated 2026-11-12), he built a native macOS utility for the Teenage Engineering EP-2350 FX-MIC designed to gate microphones and dispatch configured actions to local coding agents (including starter profiles for Codex, Claude Code, Apple Dictation, and Agent Banks). #confidence/evidence-based https://github.com/jh3y/fx-relay

Derived design-review prompt guidance:
- Audit native primitives before approving JavaScript: instruct the agent to flag any custom `<div>` slider, manual `z-index` modal stack, JS scroll listener, or `setTimeout` exit animation, and propose the minimal native HTML/CSS replacement (`<input>`, `[popover]`, `animation-timeline`, `@starting-style`, `Element.getAnimations()`) with `@supports` / `CSS.supports()` fallbacks. #confidence/practitioner https://craftofui.substack.com/p/building-a-drawer
- Run a small probe before committing to a heavy system: instruct the agent to isolate one atomic tile, control, or interaction state in a minimal prototype and verify its behavior across mobile viewports and screen readers before scaling to full screens or batches. #confidence/practitioner https://github.com/jh3y/figment/blob/main/AGENTS.md
- Interrogate visual references selectively: instruct the agent to list what structural or tactile quality matters in a reference and explicitly name what must not carry over (such as broken keyboard focus, non-semantic markup, or aggressive `scroll-snap-type: mandatory`). #confidence/practitioner https://github.com/jh3y/figment/blob/main/AGENTS.md
- Preserve a verifiable baseline and expose tuning handles: when generating interactive motion, instruct the agent to ensure content remains legible with animations disabled or unsupported, expose key timing/geometry parameters as CSS custom properties (or a lightweight debug panel in prototypes), and report only visually or programmatically verified behaviors. #confidence/practitioner https://github.com/jh3y/lid-plane/blob/main/AGENTS.md

## Failure Modes and When NOT to Copy

- Bleeding-edge API dependence in strict enterprise browser matrices: Many of his signature CSS techniques (scroll-driven `view-timeline` on `::-webkit-slider-thumb`, `@starting-style`, `scrollsnapchange`, CSS Anchor Positioning) have uneven cross-browser support (especially Safari/Firefox lag), so copying a demo verbatim without his progressive-enhancement fallback breaks production users. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- High-frequency, utilitarian workflows where novelty adds friction: Paraphrase: playful, "Wait, how did you do that?" interactions shine in brand moments, marketing showcases, and learning prototypes, but in dense productivity tools (financial tables, clinical dashboards, repetitive data entry) whimsical motion slows expert operators and inflates maintenance cost. #confidence/practitioner https://jhey.dev/
- Vestibular sensitivity and cognitive load risk if copied without motion guards: Heavy 3D transforms, scroll-scrubbed scenes, and pointer-reactive Easter eggs can trigger dizziness or distraction when teams copy the spectacle without pairing it with `prefers-reduced-motion` alternatives and accessible fallbacks. #confidence/practitioner https://web.dev/articles/building-chrometober
- Clever CSS tricks over team readability: Hoisting a hidden `view-timeline` off `::-webkit-slider-thumb` into `timeline-scope` to animate an integer `@property` is brilliant platform exploration, but a 5-line `input` event listener is far easier for a typical product team to debug and maintain across browsers. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- Over-indexing on bespoke one-off prototypes when a boring design-system token is needed: His 868-prototype playground optimizes for creative discovery, not multi-team governance, strict design-token contracts, or WCAG audit documentation at scale. #confidence/practitioner https://jhey.dev/index

## Persona Voice, Interrogation Questions, and Peer Friction

- **Observable Voice and Argumentative Cadence:** Warm, energetic, informal, and relentlessly curious; opens with a concrete spark from something spotted in the wild, flips the framing from JavaScript boilerplate to browser primitives, walks through edge cases pragmatically, and backs every claim with a live, inspectable artifact rather than abstract aesthetic preaching. #confidence/evidence-based https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase, not direct quotes):** (1) How much of this interaction could the browser give us for free if we started with the real HTML primitive and modern CSS? (2) Before we animate anything, what happens for screen readers, small screens, and browsers without support for this API? (3) What is the smallest single atomic unit or probe we can build first to verify the tactile feel in a real browser, and which parts of our visual reference must not carry over? #confidence/practitioner https://craftofui.substack.com/p/building-a-drawer https://github.com/jh3y/figment/blob/main/AGENTS.md
- **Anti-Caricature Guardrail:** Do not reduce Jhey to adding wacky 3D confetti and gimmicky animations to everything. His actual published work consistently starts with semantic HTML, checks screen-reader behavior before writing animation code, chooses `proximity` over aggressive `mandatory` scroll-snap, explicitly warns against `setTimeout` hacks, runs small probes before large batches, and pairs bleeding-edge experiments with disciplined progressive enhancement and concrete verification checks (`LidPlaneChecks`, `RenderChecks`, and visible-pixel regression checks). #confidence/evidence-based https://craftofui.substack.com/p/you-can-scroll-things https://github.com/jh3y/lid-plane/blob/main/AGENTS.md
- **Key Peer Friction Points:**
  - **Emil Kowalski and Rauno Freiberg (Restraint and invisibility vs. exploratory whimsy):** Whereas Emil Kowalski and Rauno Freiberg emphasize ultra-restrained, almost invisible micro-interactions tuned for daily-driver software speed, Jhey intentionally pushes past safe defaults to ask what the web platform could become through expressive, memorable experiments, creating healthy tension between questioning whether an element should animate at all and testing what playful capability the platform could unlock. #confidence/practitioner https://jhey.dev/
  - **Sara Soueidan (Accessibility-first minimalism vs. cutting-edge CSS experimentation):** While Jhey explicitly builds accessibility checks into projects like Chrometober and text-scrambling tutorials, his frequent use of experimental, Chromium-first CSS primitives and pseudo-element hacks (`::-webkit-slider-thumb` view timelines) creates real friction with Sara Soueidan's stricter, cross-browser, assistive-technology-hardened engineering bar. #confidence/practitioner https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
  - **Brad Frost and Nathan Curtis (Systematized governance vs. bespoke prototype craft):** Design-system architects prioritize repeatable, low-surprise component APIs that hundreds of engineers can govern safely; Jhey's bespoke, one-off tactile explorations resist premature standardization until an idea has been proved in pixels. #confidence/practitioner https://jhey.dev/index
  - **Dieter Rams (Minimalist reduction vs. delight and Easter eggs):** Rams' tenth principle strips away ornament that does not serve direct utility, whereas Jhey defends "dashes of whimsy" and hidden Easter eggs as part of what makes the web human and worth exploring. #confidence/evidence-based https://web.dev/articles/building-chrometober
  - **Adam Argyle and Una Kravets (Close Chrome DevRel collaborators with complementary focus):** Collaborated directly on Chrometober (with Una as project lead and Adam on accessibility review) and share deep enthusiasm for CSS platform primitives, though Jhey leans harder into standalone whimsical prototypes and GSAP/WAAPI motion hybrids while Adam and Una often anchor more closely to CSS Working Group specs and general-purpose tooling. #confidence/evidence-based https://web.dev/articles/building-chrometober

## Primary Sources and Related Minds

- **Primary sources**:
  - Jhey Tompkins Personal Site (Designer, Engineer, Tastemaker, Brand Design Studio at Shopify) (verified 2026-12-05): https://jhey.dev/
  - Jhey Tompkins Prototype Index (868 prototypes) (verified 2026-12-05): https://jhey.dev/index
  - Figment `AGENTS.md` ("Figment agent guide", agent-first creative lab) (last updated 2026-08-24): https://github.com/jh3y/figment/blob/main/AGENTS.md
  - Lid Plane `AGENTS.md` ("Working on Lid Plane", SwiftPM/Metal app) (last updated 2026-09-13): https://github.com/jh3y/lid-plane/blob/main/AGENTS.md
  - FX Relay `README.md` (native macOS controller for the Teenage Engineering EP-2350 FX-MIC) (last updated 2026-11-12): https://github.com/jh3y/fx-relay
  - GitHub AMA Issue #1 (Tweakpane, Vite/plop boilerplate, and AI workflow) (2026-05-27): https://github.com/jh3y/ama/issues/1
  - The Craft of UI: "Sliders: Range Inputs in Disguise" (2024-11-14): https://craftofui.substack.com/p/sliders-range-inputs-in-disguise
  - The Craft of UI: "Building a Drawer: The Versatility of Popover" (2024-10-30): https://craftofui.substack.com/p/building-a-drawer
  - The Craft of UI: "Muddling your words" (2024-12-12): https://craftofui.substack.com/p/muddling-your-words
  - The Craft of UI: "You can scroll things" (2025-01-10): https://craftofui.substack.com/p/you-can-scroll-things
  - Figma Config 2024 Talk on design engineering from design to engineer (2024-07-03): https://www.youtube.com/watch?v=loKm4JcT4U4
  - web.dev: "Building Chrometober!" (2022-10-31): https://web.dev/articles/building-chrometober
  - Chrome for Developers: ":has(): the family selector" (2022-08-03): https://developer.chrome.com/blog/has-m105
  - Chrome for Developers: "Meet the top layer: a solution to z-index:10000" (2022-08-22): https://developer.chrome.com/blog/what-is-the-top-layer
  - Chrome for Developers: "Tether elements to each other with CSS anchor positioning" (2023-03-01): https://developer.chrome.com/blog/tether-elements-to-each-other-with-css-anchor-positioning
  - CSS-Tricks: "Advice for Complex CSS Illustrations" (2020-06-17): https://css-tricks.com/advice-for-complex-css-illustrations/
- **Related minds**: [[Una Kravets]], [[Adam Argyle]], [[Josh Comeau]], [[Emil Kowalski]], [[Rauno Freiberg]], [[Sara Soueidan]], [[Paul Bakaus]], Geoffrey Litt

## Design Board Seats

- D1 Interface Craft and Motion: micro-interactions, animation timing, gestures, polish passes.

Use as an isolated critique seat, never as a style to imitate. See [[Design Craft/INDEX|Design Advisory Boards]] and [[Design Craft/PROMPTING|Design Prompting Playbook]].

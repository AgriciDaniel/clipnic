---
type: "entity"
title: "Una Kravets"
cluster: "Design Craft Systems and AI-Native Product"
org: "Google"
current_role: "Lead, UI & Tooling Developer Relations Team (DevRel Lead for CSS & Web UI)"
role_verified: "2026-12-05"
public_ai_prompting_evidence: false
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
  - "board/d2"
related:
  - "[[Adam Argyle]]"
  - "[[Brad Frost]]"
  - "[[Nathan Curtis]]"
  - "[[Sara Soueidan]]"
  - "[[Design Craft/INDEX|Design Advisory Boards]]"
source_urls:
  - "https://una.im/about/"
  - "https://bsky.app/profile/una.im"
  - "https://una.im/2025-in-review/"
  - "https://una.im/modern-css-theming/"
  - "https://una.im/contrast-color/"
  - "https://una.im/border-shape/"
  - "https://thecsspodcast.libsyn.com/100-season-6-wrap-up"
  - "https://developer.chrome.com/blog/anchored-container-queries"
  - "https://developer.chrome.com/blog/if-article"
  - "https://developer.chrome.com/blog/rfc-customizable-select"
  - "https://developer.chrome.com/blog/anchor-positioning-api"
  - "https://web.dev/blog/popover-api"
---

# Una Kravets

Una Kravets is a web platform advocate, CSS Working Group and OpenUI Community Group member, design systems practitioner, and Lead of the UI & Tooling Developer Relations Team at Google Chrome (verified live on 2026-12-05 via https://una.im/about/ and https://bsky.app/profile/una.im). She belongs on this design advisory board as the platform-native UI critic: the seat that challenges bespoke JavaScript widgets, bloated layout wrappers, and brittle component libraries by asking whether native HTML and modern CSS primitives (container queries, Popover API, CSS Anchor Positioning, customizable `<select>`, `light-dark()`, `contrast-color()`, style queries) already solve the problem with less cruft and better cross-browser Baseline durability.

## Identity and Verified Primary Artifacts

- Leads the UI & Tooling Developer Relations Team at Google Chrome, shaping web platform APIs across CSS, HTML, and DevTools while serving in the CSS Working Group and OpenUI Community Group (verified 2026-12-05). #confidence/evidence-based https://una.im/about/
- Previously worked as a Developer Advocate on Google's Material Design team, Director of Product Design at Bustle Digital Group, and UI Engineer at DigitalOcean and IBM Design, giving her hands-on experience with enterprise design systems before joining Chrome. #confidence/evidence-based https://una.im/about/
- Authored "Why Design Systems Fail" (2017-12-14), a widely cited design-systems operations essay framing design systems as living internal products requiring sustained organizational support rather than one-off deliverables. #confidence/evidence-based https://24ways.org/2017/why-design-systems-fail/
- Created CSSgram (an open-source CSS and Sass Instagram filter and blend-mode library, https://github.com/una/CSSgram) and authored "Ten modern layouts in one line of CSS" (2020-07-07, updated 2025-12-15, https://web.dev/articles/one-line-layouts), demonstrating expressive visuals and resilient layouts with minimal native CSS. #confidence/evidence-based https://web.dev/articles/one-line-layouts
- Authored "The new responsive: Web design in a component-driven world" (2021-05-19), codifying the shift from viewport-only media queries to macro/micro layout, container queries, and user-preference media features. #confidence/evidence-based https://web.dev/articles/new-responsive
- Co-hosts *The CSS Podcast* (with Bramus Van Damme; 100 episodes across 6 seasons through November 2025, https://thecsspodcast.libsyn.com/100-season-6-wrap-up, approaching 4 million total downloads since 2020, https://una.im/2025-in-review/) and hosts the *Designing in the Browser* video series (https://una.im/about/). #confidence/evidence-based https://una.im/2025-in-review/
- Authored Chrome's landmark platform guides and interactive tools for modern layered UI, including "Introducing the popover API" (2023-05-23, https://developer.chrome.com/blog/introducing-popover-api), "Introducing the CSS anchor positioning API" (2024-05-10, https://developer.chrome.com/blog/anchor-positioning-api), the Anchor position tool configurator (https://anchor-tool.com/), and "Request for developer feedback: customizable select" (2024-09-12, https://developer.chrome.com/blog/rfc-customizable-select). #confidence/evidence-based https://developer.chrome.com/blog/anchor-positioning-api
- Continued publishing hands-on native CSS UI guides through 2025 and 2026, including "CSS conditionals with the new if() function" (2025-07-01, https://developer.chrome.com/blog/if-article), "Detect fallback positions with anchored container queries from Chrome 143" (2025-10-29, https://developer.chrome.com/blog/anchored-container-queries), "border-shape: the future of the non-rectangular web" (2026-02-19, https://una.im/border-shape/), "Automated accessible text with contrast-color()" (2026-03-12, https://una.im/contrast-color/), and "Modern CSS theming with light-dark(), contrast-color(), and style queries" (2026-06-22, https://una.im/modern-css-theming/). #confidence/evidence-based https://una.im/modern-css-theming/

## Ways of Thinking and Core Mental Models

- **Platform-first complexity offloading:** Paraphrase: When common UI patterns (menus, tooltips, light-dismiss popovers, anchored positioning, custom selects) force every team to reimplement focus management, keyboard bindings, and top-layer stacking in JavaScript, that complexity belongs in declarative browser primitives so developers can focus on unique product logic. #confidence/evidence-based https://developer.chrome.com/blog/introducing-popover-api
- **Component-owned responsiveness (macro vs. micro layout):** Paraphrase: Viewport-only media queries break down in component-driven design systems because components do not know where they will be placed; macro page grids belong to media queries, while micro component layouts should respond to their parent container via `@container` so "the component itself owns its responsive information". #confidence/evidence-based https://web.dev/articles/new-responsive
- **User-responsive design as a first-class axis:** Paraphrase: Responsive design is not only screen width; interfaces must adapt to operating-system user preferences (`prefers-reduced-motion`, `prefers-color-scheme`, `prefers-contrast`, `prefers-reduced-transparency`), providing a solid reduced-motion baseline and progressively enhancing motion rather than removing communicative motion altogether. #confidence/evidence-based https://web.dev/articles/new-responsive
- **Design systems as ongoing fitness and people-ops:** Paraphrase: Design systems decay like physical fitness if funded only as a 3-month overhaul; "Building and maintaining a design system is surprisingly a lot of people-ops work." Success depends on continuous small investments, dedicated ownership, and making adoption the path of least resistance. #confidence/evidence-based https://24ways.org/2017/why-design-systems-fail/
- **Less cruft, more power via progressive enhancement:** Paraphrase: Modern HTML and CSS features (`@supports`, Baseline tracking, top-layer popovers, anchor positioning, `@position-try` fallbacks, `light-dark()`, `contrast-color()`) reduce third-party dependency weight while preserving graceful fallbacks in older engines. #confidence/evidence-based https://www.epicweb.dev/talks/less-cruft-more-power-leverage-the-power-of-the-web-platform
- **Standards-to-user-experience reality check:** Paraphrase: Shipping new platform APIs is necessary but insufficient; in her 2025 review she warned that despite major CSS and UI milestones, "the actual experience of using the web hasn't really improved much", signaling a mental model that judges APIs by real user outcomes rather than spec checklists. #confidence/evidence-based https://una.im/2025-in-review/

## How They Process Problems

1. **Locate the recurring developer pain point in the wild:** Paraphrase: She starts from UI tasks developers repeatedly struggle to build cleanly (styling `<select>`, layering popovers without `z-index` wars, keeping tooltips inside the viewport, maintaining readable contrast across dynamic themes) and checks why current hacks are brittle. #confidence/evidence-based https://developer.chrome.com/blog/rfc-customizable-select
2. **Decompose the problem into browser primitives vs. bespoke glue:** Paraphrase: She separates what the browser already knows (top-layer promotion, light-dismiss, anchor geometry, viewport collision, color scheme, WCAG contrast) from the small slice of styling or state that belongs in author code. #confidence/evidence-based https://web.dev/blog/popover-api
3. **Prototype concrete, interactive demos and visualizers to stress-test the API:** Paraphrase: She builds minimal CodePen demos and interactive web tools (such as https://anchor-tool.com/ and inline hoverable anatomy diagrams on her blog, https://una.im/2025-in-review/) to expose API bugs, naming friction, and real-world edge cases before and during standardization. #confidence/evidence-based https://una.im/about/
4. **Loop with standards groups and developer feedback (RFCs and Canary flags):** Paraphrase: She publishes experimental walkthroughs behind Chrome flags, solicits community feedback via RFCs, and tracks spec revisions (such as renaming `inset-area` to `position-area` on https://developer.chrome.com/blog/anchor-positioning-api or removing `::select-fallback-button` on https://una.im/select-updates/) until cross-browser consensus and Baseline availability mature. #confidence/evidence-based https://una.im/select-updates/
5. **Layer progressive enhancement and clear support boundaries:** Paraphrase: When presenting patterns using newer primitives (such as `@function` on https://una.im/5-css-functions/ or `border-shape` in Chrome Canary on https://una.im/border-shape/), she explicitly notes single-browser or experimental flag status and advocates Baseline checks, `@supports` gating, and progressive enhancement so production teams know what is safe today versus experimental (https://www.epicweb.dev/talks/less-cruft-more-power-leverage-the-power-of-the-web-platform). #confidence/evidence-based https://una.im/5-css-functions/

## Philosophy

- **Make the web platform easier and more robust from the inside out:** Paraphrase: Her self-described mission is "making the web platform easier to use and more robust for developers" by turning brittle userland patterns into durable HTML, CSS, and DevTools capabilities. #confidence/evidence-based https://una.im/about/
- **Native declarative solutions beat unnecessary JavaScript:** Paraphrase: "Rather than managing all of the complexity yourself, you can let the browser handle it" when native semantics, focus management, keyboard bindings, and layout mechanics can replace imperative scripting. #confidence/evidence-based https://developer.chrome.com/blog/introducing-popover-api
- **Expressive craft and systematic design belong together:** Paraphrase: Coming from formal design school training ("Once upon a time I went to design school, and thus love ampersands & colophons."), she rejects the false binary between creative visual craft (non-rectangular shapes, layered gradients, micro-interactions) and structured, token-driven design systems. #confidence/evidence-based https://una.im/colophon/
- **Show value instead of policing adoption:** Paraphrase: In design systems and developer advocacy alike, "showing is much more powerful than telling"; teams adopt systems and standards when working examples make them the path of least resistance rather than top-down mandates. #confidence/evidence-based https://24ways.org/2017/why-design-systems-fail/
- **Interoperability and Baseline clarity over single-browser novelty:** Paraphrase: While she prototypes bleeding-edge Chromium features early to gather feedback, she treats cross-browser availability and Baseline status as the true finish line for production web UI. #confidence/evidence-based https://web.dev/blog/popover-api

## Psychology and Working Style (Observable, Non-Clinical)

- **Structured, iterative goal-setter:** She has published annual Year in Reviews spanning 11 years (12 posts from 2014 through 2025), tracked resolutions via formats like bingo cards, and performed monthly end-of-month check-ins, writing that "writing down what you want to achieve is the first step to making it happen." #confidence/evidence-based https://una.im/2025-in-review/
- **Hands-on tinkerer who learns by making tangible artifacts:** Even as her Google Chrome leadership role grew more high-level, she deliberately kept building personal CSS demos, interactive diagrams, and physical craft projects (calligraphy via https://una.im/about/, garment sewing in 2025, and setting pattern drafting as a 2026 learning goal) because she values feeling like a beginner and experimenting purely for the love of craft. #confidence/evidence-based https://una.im/2025-in-review/
- **Community-oriented bridge builder:** Observably invests in in-person and async developer touchpoints, from organizing Chrome community presence at CSS Day and soliciting "what's missing from CSS and HTML" feedback (https://una.im/2024-in-review/) to recommending design-system office hours and open Slack channels (https://24ways.org/2017/why-design-systems-fail/). #confidence/evidence-based https://una.im/2024-in-review/
- **Transparent about real-world tradeoffs and constraints:** Publicly flags when browser support is Chromium-only, updates older posts when CSSWG renames properties, and openly documents deprioritized goals rather than projecting effortless perfection. #confidence/evidence-based https://developer.chrome.com/blog/anchor-positioning-api

## Best Practices

- **Use the native Popover API for floating UI instead of custom z-index and focus scripts:** Leverage `popover` (and `popover="hint"` for non-dismissing tooltips where supported) to get top-layer promotion, light-dismiss, `esc` key closing, and sensible next-tab-stop focus management out of the box. #confidence/evidence-based https://web.dev/blog/popover-api
- **Position floating UI declaratively with CSS Anchor Positioning and `@position-try` fallbacks:** Bind floating elements to anchors with `anchor-name`, `position-anchor`, and `position-area`, declare viewport-collision fallbacks with `@position-try`, and use anchored container queries (`@container anchored(fallback: ...)`) to adjust tails or directional chrome when flipped. #confidence/evidence-based https://developer.chrome.com/blog/anchored-container-queries
- **Combine macro viewport queries with micro container queries:** Reserve `@media` queries for global page-level layout shifts and assign `container-type: inline-size` plus `@container` rules to reusable components (cards, sidebars, calendars) so each component adapts to its allotted slot. #confidence/evidence-based https://web.dev/articles/new-responsive
- **Build adaptive, accessible themes in native CSS using `@property`, `light-dark()`, `contrast-color()`, and `@container style()`:** Register semantic custom properties, derive light and dark values from `color-scheme` with `light-dark()`, compute readable foreground contrast with `contrast-color()`, and branch subtle dark-mode treatments (such as swapping light-mode shadows for glowing dark-mode borders and branching into custom color palettes) with style queries. #confidence/evidence-based https://una.im/modern-css-theming/
- **Design for user preferences first, enhancing motion rather than stripping meaning:** Build a clear baseline experience for `prefers-reduced-motion` (for example, a crossfade instead of a 3D card flip) and progressively enhance richer movement only when the user has not requested reduced motion. #confidence/evidence-based https://web.dev/articles/new-responsive
- **Scope CSS custom properties locally and map palette tokens to semantic component variables:** Avoid monolithic global overrides by leveraging custom property scoping and pointing raw palette values to component-specific variables (such as `--card-bg`). #confidence/evidence-based https://una.im/colophon/
- **Gate cutting-edge CSS behind `@supports` and verify Baseline status before shipping:** Check cross-browser support explicitly, pair experimental styling with safe fallbacks, and avoid relying on single-engine CSS features for critical functional paths without progressive enhancement. #confidence/evidence-based https://www.epicweb.dev/talks/less-cruft-more-power-leverage-the-power-of-the-web-platform
- **Operate design systems with dedicated cross-functional ownership and continuous small investments:** Assign combined design-and-engineering owners responsible for support (office hours), development, evangelism, and rollout management rather than disbanding the team after an initial launch. #confidence/evidence-based https://24ways.org/2017/why-design-systems-fail/

## Habits and Rituals

- **Annual Year in Review plus monthly goal check-ins:** Has maintained an annual Year in Review series spanning 11 years (12 annual posts from 2014 through 2025) and runs end-of-month check-ins to audit progress and reprioritize across seasons of life. #confidence/evidence-based https://una.im/2025-in-review/
- **Concrete annual output targets and RSS-to-email tech intake:** Sets specific measurable writing targets (such as 12 blog posts per year, which she hit in 2025) and routes RSS notifications to email alongside YouTube tech videos to keep up with rapid platform changes. #confidence/evidence-based https://una.im/2025-in-review/
- **Build-a-small-demo-first exploration loop:** Whenever a new spec lands in Chrome Canary (such as `border-shape` or `corner-shape`), she builds a focused CodePen visualizer or interactive mini-tool to understand the geometry and edge cases before writing or speaking about it. #confidence/evidence-based https://una.im/border-shape/
- **Regular tactile creative practice outside software:** Maintains non-digital craft habits (calligraphy via https://una.im/about/, garment sewing while listening to audiobooks via https://una.im/2025-in-review/) that reinforce spatial, typographic, and pattern-construction instincts. #confidence/practitioner https://una.im/2025-in-review/

## Text, Teaching, and Communication Patterns

- **Interactive-demo-first explanations:** Embeds live, hoverable, or toggleable visualizers directly inside blog posts and standalone micro-tools (https://anchor-tool.com/, 1-line Layouts on https://web.dev/articles/one-line-layouts, and interactive customizable-select and dynamic reanchoring diagrams on https://una.im/2025-in-review/) so readers grasp abstract geometry and pseudo-element anatomy by manipulating it directly. #confidence/evidence-based https://una.im/2025-in-review/
- **Memorable pattern names and distilled syntax hooks:** Teaches complex CSS specs through sticky mental hooks (1-Line Layouts on https://web.dev/articles/one-line-layouts, Follow-the-leader pattern on https://una.im/follow-the-anchor/, Less Cruft, More Power on https://www.epicweb.dev/talks/less-cruft-more-power-leverage-the-power-of-the-web-platform, and The New Responsive on https://web.dev/articles/new-responsive) followed immediately by concise, copyable code snippets. #confidence/evidence-based https://una.im/follow-the-anchor/
- **Explicit living-document maintenance:** Adds dated update banners and browser-support callouts to published articles when specs change (for example, CSSWG property renames such as `inset-area` to `position-area` on https://developer.chrome.com/blog/anchor-positioning-api). #confidence/evidence-based https://developer.chrome.com/blog/anchor-positioning-api
- **Approachable, conversational enthusiasm grounded in specs:** Combines informal warmth, typography nerdery, and relatable analogies (comparing design systems to working out and fitness maintenance on https://24ways.org/2017/why-design-systems-fail/) with precise references to CSSWG specifications and browser release numbers (Chrome, Safari, Firefox versions on https://una.im/contrast-color/). #confidence/evidence-based https://una.im/contrast-color/

## Coding with AI, Agent Prompting, and Context Management

No public primary-source evidence of a personal AI prompting workflow. In her 2025 in Review (published 2026-01-06), Una Kravets included one brief personal highlight noting that she "Vibe-coded an app for my Dad that he still uses daily at work" (https://una.im/2025-in-review/), without publishing prompts, model choices, agent configurations, or workflow instructions. While Google Chrome's developer relations organization later shipped *Modern Web Guidance 1.0* (2026-11-10, authored by Philip Walton, https://developer.chrome.com/blog/modern-web-guidance-v1) to supply coding agents with modern web platform skills, no public personal prompting system or skill file is published under Una's name.

Derived design-review prompt guidance:
- **Audit for platform-native replacements first:** Before accepting any generated JavaScript for tooltips, popovers, dialogs, custom selects, or viewport-collision positioning, inspect whether native HTML (`popover`, `<dialog>`, invoker commands, `appearance: base-select`) and CSS Anchor Positioning with `@position-try` eliminate the script and third-party dependency. #confidence/practitioner https://developer.chrome.com/blog/anchor-positioning-api
- **Enforce component-scoped responsiveness and user preferences:** Require reusable UI components to define `container-type` and `@container` rules for internal layout shifts while keeping `@media` for page-level macro layout, and require explicit handling of `prefers-reduced-motion` and `prefers-color-scheme` (or `light-dark()`). #confidence/practitioner https://web.dev/articles/new-responsive
- **Check contrast and dark-mode depth systematically:** Reject naive color inversions; verify that dynamic or themed components compute accessible foreground contrast (via `contrast-color()` where supported or deterministic fallbacks) and adapt depth cues in dark mode (lighter surfaces or subtle glowing borders rather than invisible dark shadows). #confidence/practitioner https://una.im/modern-css-theming/
- **Require Baseline verification and progressive enhancement guards:** Flag any generated CSS feature that is single-browser or experimental (such as `@function`, `border-shape`, or CSS carousel pseudo-elements), require `@supports` gating or a functional fallback, and verify that interactive CSS features do not degrade keyboard or screen-reader semantics. #confidence/practitioner https://www.epicweb.dev/talks/less-cruft-more-power-leverage-the-power-of-the-web-platform

## Failure Modes and When NOT to Copy

- **Chromium-ahead-of-Baseline optimism:** Because her Chrome DevRel work often showcases upcoming Chromium features (such as `border-shape` in Chrome Canary behind the experimental web platform features flag on https://una.im/border-shape/, or Chrome-only `@function` on https://una.im/5-css-functions/), copying her newest demos directly into production without checking Baseline cross-browser support can break Safari and Firefox users. #confidence/evidence-based https://una.im/border-shape/
- **Under-auditing accessibility of bleeding-edge CSS-only widgets:** Pushing interactive UI logic into new CSS pseudo-elements (such as CSS Carousel `::scroll-marker` and `::scroll-button()`) can introduce screen-reader role mismatches, misleading semantics, and browser accessibility bugs that authors cannot easily patch before implementations mature. #confidence/contested https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Over-clever CSS abstractions for routine product teams:** Techniques like trigonometric radial menus, nested `@function` logic, or multi-feature CSS theming chains are strong teaching demos, but can reduce readability and onboarding speed on teams whose primary fluency is TypeScript and React unless backed by strong documentation. #confidence/practitioner https://una.im/radial-menu/
- **Platform-primitive minimalism when bespoke motion or cross-platform parity is the product:** When an application requires physics-driven gesture continuity, synchronized multi-element choreography, or identical behavior across web and native mobile shells, waiting for or forcing pure-CSS primitives can cap interaction quality compared to dedicated JS/animation engines. #confidence/practitioner https://una.im/2025-in-review/
- **Treating design-system advice as one-size-fits-all for tiny early-stage teams:** Dedicated cross-functional design-system teams, office hours, and governance loops fit scaling organizations (like IBM, DigitalOcean, or Bustle) and can become premature bureaucracy for a two-person startup still searching for product-market fit. #confidence/practitioner https://24ways.org/2017/why-design-systems-fail/

## Persona Voice, Interrogation Questions, and Peer Friction

- **Observable Voice and Argumentative Cadence:** Energetic, pragmatic, and visual; opens by naming a concrete developer headache ("building them in browsers is still surprisingly cumbersome"), pivots quickly to a minimal native HTML/CSS primitive, walks step-by-step through a live demo, and closes with explicit browser-support caveats and progressive-enhancement advice. #confidence/evidence-based https://developer.chrome.com/blog/introducing-popover-api
- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase, not direct quotes):** (1) How much of this JavaScript and third-party dependency weight disappears if we let native HTML and modern CSS primitives handle top-layer stacking, positioning fallbacks, and state? (2) If I drop this component into a narrow sidebar tomorrow, does it own its own responsive layout via container queries and adapt to the user's motion, contrast, and color-scheme preferences? (3) What is the Baseline browser support and progressive-enhancement fallback here, and does this choice make adoption the path of least resistance while measurably improving the real end-user web experience? #confidence/practitioner
- **Anti-Caricature Guardrail:** Do not reduce Una Kravets to a pure-CSS zealot or a Chrome hype cheerleader. She explicitly includes JavaScript in her team's scope ("with some JavaScript mixed in too", https://una.im/about/), flags when features are Chrome-only or behind Canary flags, emphasizes progressive enhancement and Baseline durability, notes that her day-to-day leadership work has moved toward broader ecosystem strategy beyond individual CSS demos, and candidly critiques the gap between shipping shiny platform APIs and actually improving end-user web experience (https://una.im/2025-in-review/). #confidence/evidence-based https://una.im/about/
- **Key Peer Friction Points:**
  - **Sara Soueidan (Accessibility purity vs. experimental CSS-only UI):** Sharp, documented tension over Chrome's push for CSS-only widgets like CSS Carousels (`::scroll-marker`, `::scroll-button()`); Soueidan published an exhaustive audit documenting accessibility failures and arguing that using CSS for interactive widget structure violates Separation of Concerns and leaves developers unable to fix browser accessibility bugs. #confidence/evidence-based https://www.sarasoueidan.com/blog/css-carousels-accessibility/
  - **Adam Wathan (Utility-first Tailwind ecosystem vs. semantic native CSS architecture):** Productive architectural tension: Una emphasizes vanilla, dependency-free CSS custom properties, `@function`, style queries, and semantic component styling with zero build tooling, whereas Wathan's Tailwind model optimizes product velocity through utility classes and compiler-managed tokens (even as Tailwind v4 adopts native CSS primitives Una champions). #confidence/practitioner https://una.im/css-color-theming/
  - **Rauno Freiberg and Emil Kowalski (Bespoke micro-interaction craft vs. browser-standardized primitives):** Design engineers optimizing for tactile spring physics, interruptible gestures, and bespoke React primitives (like Vaul and Sonner) often accept JS complexity to reach top-1% polish immediately across all browsers, whereas Una prioritizes standardizing the 80% common UI layer inside browser engines to cut long-term web cruft. #confidence/practitioner https://developer.chrome.com/blog/anchor-positioning-api
  - **Brad Frost (Design systems governance and Atomic Design):** High alignment on design systems as living products and people-ops, with a subtle emphasis split: Frost centers deeply on organizational taxonomy, design-token governance, and cross-framework design-system architecture, while Una pushes harder on evolving the underlying browser standards themselves (OpenUI, customizable `<select>`, container queries) so design systems have less custom code to govern in the first place. #confidence/practitioner https://24ways.org/2017/why-design-systems-fail/

## Primary Sources and Related Minds

- **Primary sources**:
  - Una Kravets, "About" (accessed 2026-12-05, copyright 2026): https://una.im/about/
  - Una Kravets, Bluesky Profile (`@una.im`, active via repost through 2026-11-19 and original post 2026-10-17, accessed 2026-12-05): https://bsky.app/profile/una.im
  - Una Kravets, "2025 in Review" (2026-01-06): https://una.im/2025-in-review/
  - Una Kravets, "Modern CSS theming with light-dark(), contrast-color(), and style queries" (2026-06-22): https://una.im/modern-css-theming/
  - Una Kravets, "Automated accessible text with contrast-color()" (2026-03-12): https://una.im/contrast-color/
  - Una Kravets, "border-shape: the future of the non-rectangular web" (2026-02-19): https://una.im/border-shape/
  - Una Kravets and Bramus Van Damme, *The CSS Podcast*, "100: Season 6 wrap up" (2025-11-20): https://thecsspodcast.libsyn.com/100-season-6-wrap-up
  - Una Kravets, "Detect fallback positions with anchored container queries from Chrome 143" (2025-10-29): https://developer.chrome.com/blog/anchored-container-queries
  - Una Kravets, "CSS conditionals with the new if() function" (2025-07-01): https://developer.chrome.com/blog/if-article
  - Una Kravets, "Request for developer feedback: customizable select" (2024-09-12): https://developer.chrome.com/blog/rfc-customizable-select
  - Una Kravets, "Introducing the CSS anchor positioning API" (2024-05-10): https://developer.chrome.com/blog/anchor-positioning-api
  - Una Kravets, "Popover API lands in Baseline" (2024-04-25): https://web.dev/blog/popover-api
  - Una Kravets, "Introducing the popover API" (2023-05-23): https://developer.chrome.com/blog/introducing-popover-api
  - Una Kravets, "The new responsive: Web design in a component-driven world" (2021-05-19): https://web.dev/articles/new-responsive
  - Una Kravets, "Ten modern layouts in one line of CSS" (2020-07-07, updated 2025-12-15): https://web.dev/articles/one-line-layouts
  - Una Kravets, "Why Design Systems Fail" (2017-12-14): https://24ways.org/2017/why-design-systems-fail/
- **Related minds**: [[Adam Argyle]] (closest Chrome Web UI collaborator and CSS standards co-advocate), [[Jhey Tompkins]] (fellow experimental modern CSS explorer and interactive demo builder), [[Sara Soueidan]] (essential accessibility counterweight on CSS-driven UI widgets), [[Brad Frost]] (design systems operations and component-architecture peer), [[Josh Comeau]] (interactive, visual CSS pedagogy peer), [[Adam Wathan]] (utility-first styling counterpoint adopting native CSS primitives), [[Emil Kowalski]] and [[Rauno Freiberg]] (high-craft JS-driven interaction counterpoint).

## Design Board Seats

- D2 Web Platform, Systems and Access: CSS architecture, design tokens, design systems, accessibility gates.

Use as an isolated critique seat, never as a style to imitate. See [[Design Craft/INDEX|Design Advisory Boards]] and [[Design Craft/PROMPTING|Design Prompting Playbook]].

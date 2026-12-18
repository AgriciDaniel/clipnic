---
type: "entity"
title: "Adam Argyle"
cluster: "Design Craft Systems and AI-Native Product"
org: "Shopify"
current_role: "Design Engineer at Shopify (also co-host of Whiskey Web and Whatnot and former CSSWG member)"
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
  - "board/d2"
related:
  - "[[Brad Frost]]"
  - "[[Nathan Curtis]]"
  - "[[Sara Soueidan]]"
  - "[[Una Kravets]]"
  - "[[Design Craft/INDEX|Design Advisory Boards]]"
source_urls:
  - "https://nerdy.dev/joining-shopify"
  - "https://github.com/argyleink"
  - "https://www.w3.org/groups/wg/css/participants/"
  - "https://nerdy.dev/stylex-at-shopify"
  - "https://nerdy.dev/why-ai-sucks-at-front-end"
  - "https://nerdy.dev/prompt-in-logical-properties"
  - "https://nerdy.dev/prop-flip"
  - "https://nerdy.dev/prop-for-that"
  - "https://nerdy.dev/components-can-know"
  - "https://nerdy.dev/headless-boneless-and-skinless-ui"
  - "https://nerdy.dev/cant-break-this-design-system"
  - "https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025"
---

# Adam Argyle

Adam Argyle is a CSS engineer, web standards contributor, educator, and UI tooling creator who currently works as a Design Engineer at Shopify (verified live on 2026-12-05 via his GitHub profile showing Shopify as his organization, his `nerdy.dev` footer, and his Shopify announcement on `nerdy.dev`), where he works alongside Jason Miller on next-generation admin UI/UX and a new Polaris design system, while also co-hosting the Whiskey Web and Whatnot podcast. Before Shopify, he spent roughly seven years at Google in Chrome Developer Relations creating VisBug, Open Props, GUI Challenges, and the High Definition CSS Color Guide, serving on the W3C CSS Working Group (CSSWG), and co-hosting The CSS Podcast with Una Kravets. When joining Shopify in September 2025, he noted he was working to rejoin the CSSWG via Shopify, though as of 2026-12-05 he lists himself as `ex-CSSWG` on `nerdy.dev` and does not appear on the live W3C CSSWG participants roster. He belongs on this design advisory board as the platform-native CSS systems and motion diagnostician: the seat that challenges unnecessary JavaScript abstractions, static design-system rigidity, and browser-blind AI code generation by asking what the modern CSS rendering engine can express adaptively on its own.

## Identity and Verified Primary Artifacts

- Design Engineer at Shopify (joined September 15, 2025; confirmed live 2026-12-05 via his GitHub profile listing Shopify as his organization, his `nerdy.dev` footer, and his September 3, 2026 post authored as `adam@shopify`), focused on next-generation admin UI/UX and a new Polaris design system; he noted on joining that he was working to rejoin the W3C CSS Working Group via Shopify, though `nerdy.dev` and the live W3C CSSWG participants list show him as a former (`ex-CSSWG`) member as of 2026-12-05. #confidence/evidence-based https://nerdy.dev/joining-shopify https://github.com/argyleink https://www.w3.org/groups/wg/css/participants/
- Former Google Chrome Developer Relations Engineer (over seven years at Google as of December 2024) whose role at Google was eliminated on April 10, 2025, after years of shipping Chrome CSS advocacy, Google I/O content, and standards work. #confidence/evidence-based https://nerdy.dev/ex-googler https://nerdy.dev/7-years-at-google
- Creator of Open Props (launched September 2021, 5.6k GitHub stars as of 2026-12-05), a framework-agnostic library of sub-atomic CSS custom properties and Design Tokens 2025.10 JSON exports for colors, gradients, shadows, easings, sizes, and animations. #confidence/evidence-based https://open-props.style/ https://github.com/argyleink/open-props
- Creator of VisBug (open-sourced November 2018 under GoogleChromeLabs, 5.8k GitHub stars as of 2026-12-05), an open-source browser design-debugging extension described as "FireBug for designers" and later bundled as the built-in design tools in Kagi's Orion browser. #confidence/evidence-based https://github.com/GoogleChromeLabs/ProjectVisBug https://nerdy.dev/visbug-released
- Creator of GUI Challenges (3.0k GitHub stars on the companion repo as of 2026-12-05) and author of the High Definition CSS Color Guide on Chrome for Developers, showcasing accessible, adaptive, cross-browser UI patterns and wide-gamut CSS Color 4 workflows. #confidence/evidence-based https://developer.chrome.com/docs/css-ui/high-definition-css-color-guide https://github.com/argyleink/gui-challenges
- Former co-host of The CSS Podcast (Seasons 1 to 5 from 2020 to 2024 alongside Una Kravets, before Una Kravets and Bramus Van Damme continued Season 6 in late 2025) and current co-host of Whiskey Web and Whatnot alongside Robbie Wagner (active through Episode 262 on November 23, 2026), covering modern web engineering and agentic AI workflows. #confidence/evidence-based https://whiskey.fm/about https://thecsspodcast.libsyn.com/
- Creator of hands-on CSS utilities and interactive web tools including `transition.css` (2.0k GitHub stars as of 2026-12-05), `gradient.style` (CSS HDR gradient builder), `prop-for-that` (launched June 2026, 933 GitHub stars as of 2026-12-05, exposing JS runtime state to CSS custom properties), and his personal digital garden `nerdy.dev` (migrated from Deno Fresh to Astro and Cloudflare on November 5, 2026). #confidence/evidence-based https://github.com/argyleink/prop-for-that https://nerdy.dev/prop-for-that

## Ways of Thinking and Core Mental Models

- Paraphrase: Components should be contextually self-aware rather than controlled by scattered external overrides, using named container queries, size queries, `:has()`, style queries, scroll-state queries, and user preference media queries so each component owns its presentation across environments. #confidence/evidence-based https://nerdy.dev/components-can-know
- Paraphrase: UI architecture splits into distinct composable layers (headless for working components without style, boneless for composable styles like Tailwind or Open Props, skinless for markup, and lifeless for behavior), allowing teams to mix layers cleanly instead of adopting bloated all-in-one dependencies. #confidence/evidence-based https://nerdy.dev/headless-boneless-and-skinless-ui
- Paraphrase: CSS custom properties become a runtime-safe design-system contract when typed with `@property`, because invalid assignments fail safely and fall back to the last known good value rather than breaking downstream rendering. #confidence/evidence-based https://nerdy.dev/cant-break-this-design-system
- Paraphrase: Scroll motion follows an axis-based UX rule where vertical scrolling should trigger animations ("Y scroll = scroll trigger") while horizontal scrolling should directly drive animation progress ("X scroll = scroll driven"). #confidence/evidence-based https://nerdy.dev/scroll-axis-design-system-rule
- Paraphrase: Interruptible transitions beat rigid keyframe or layout-thrashing animations; as he writes, "Interruptible animation is the dream, CSS transitions deliver." #confidence/evidence-based https://nerdy.dev/prop-flip
- Paraphrase: JavaScript should bridge only what the browser hides from CSS, writing batched, diffed runtime measurements into custom properties so that "CSS does the work." #confidence/evidence-based https://github.com/argyleink/prop-for-that

## How They Process Problems

1. Start from native web primitives with zero frameworks or build tools ("brick by brick, line by line"), verifying what HTML and CSS can solve directly before introducing JavaScript. #confidence/evidence-based https://nerdy.dev/llm-chat-prototype
2. Map the contextual matrix of the target element: user preferences (color scheme, reduced motion, contrast, forced colors), writing mode (RTL/LTR), input modality (keyboard, mouse, touch, voice), viewport/container geometry, and scroll state. #confidence/evidence-based https://nerdy.dev/components-can-know
3. Express design tokens and animation state as typed custom properties (`@property`) or scoped CSS variables so values compose via `calc()`, `var()`, `oklch()`, and `color-mix()` without breaking layout or squishing child geometry. #confidence/evidence-based https://nerdy.dev/prop-flip
4. Test live across real browsers and states, isolating missing features behind `@supports` checks and treating enhancements like scroll-state queries, view transitions, and `::details-content` as progressive enhancements rather than hard requirements. #confidence/evidence-based https://nerdy.dev/nice-details
5. Audit architectural complexity against real payoff: evaluate heavier abstractions (such as StyleX or OOCSS at Shopify, or dynamic SSR servers on a mostly static site) empirically, and cut them back to simpler platform-aligned tools when the migration turns out to be a wash. #confidence/evidence-based https://nerdy.dev/stylex-at-shopify

## Philosophy

- Paraphrase: Platform-first restraint over clever abstraction; his CSS Day 2026 bio states verbatim, "He is capable of over-engineering, but spends lots of brain power not to." #confidence/evidence-based https://cssday.nl/2026
- Paraphrase: Design debugging belongs inside the live browser, not trapped in static mockups; he built VisBug because "I always wanted a browser to ship with tools for designers!" #confidence/evidence-based https://nerdy.dev/orion-ships-with-visbug-as-the-design-tools
- Paraphrase: Progressive enhancement is the practical mechanism for shipping modern CSS (such as `@container scroll-state()`, `@starting-style`, `linear()` springs, and View Transitions) today while keeping baseline experiences functional. #confidence/evidence-based https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025
- Paraphrase: Adaptive accessibility goes far beyond swapping light and dark hex codes; "Contrast is more than just color", encompassing typography weight, `prefers-contrast`, reduced motion, writing modes, and input feedback on both touch and pointer devices. #confidence/evidence-based https://nerdy.dev/thinking-on-ways-to-solve-adaptive-typography
- Paraphrase: Own your stack and showcase the medium in the medium itself; he built `nerdy.dev` so he could write in his own voice and demonstrate live CSS features directly inside the reading experience, then migrated it to static Astro plus Cloudflare Workers to keep it "Same site, pixel for pixel", faster, and cheaper. #confidence/evidence-based https://nerdy.dev/bye-deno-hello-cloudflare

## Psychology and Working Style (Observable, Non-Clinical)

- Paraphrase: Operates in dual-cadence creation loops, shipping short notes, CodePens, and micro-prototypes in minutes or short late-night sprints after his kids go to sleep, while letting long-form technical essays simmer on git branches before publication. #confidence/evidence-based https://nerdy.dev/blogging-about-blogging
- Paraphrase: Approaches UI craft through playful, obsessive micro-iteration, noting on his zero-dependency LLM chat prototype that more than 100 small decisions went into two short bursts of work while explicitly drawing a boundary against maintaining a quick sprint forever. #confidence/evidence-based https://nerdy.dev/llm-chat-prototype
- Paraphrase: Pragmatically restless with tooling yet grounded in ergonomics, rotating across editors (Zed, Windsurf, Sublime, VS Code) while repeatedly gravitating back to Sublime for text rendering quality and startup speed. #confidence/evidence-based https://nerdy.dev/blogging-about-blogging
- Paraphrase: Candid and direct in public writing, expressing unvarnished emotion when facing sudden corporate layoffs ("I'm quite sick to my stomach, extremely sad, and even more angry.") and openly documenting browser bugs and regressions as he encounters them. #confidence/evidence-based https://nerdy.dev/ex-googler

## Best Practices

- Register animatable and design-system custom properties with `@property` (declaring `syntax`, `inherits`, and `initial-value`) so invalid token overrides revert to the last known good value and numeric/angle tokens can transition smoothly. #confidence/evidence-based https://nerdy.dev/cant-break-this-design-system
- Use CSS transitions on typed `@property` transform variables (`--tx`, `--ty`, `--sx`, `--sy`) with per-axis durations and easings instead of animating layout properties (`top`, `left`, `width`, `height`), and counter-scale border radius and children to avoid squished corners or distorted text. #confidence/evidence-based https://nerdy.dev/prop-flip
- Replace heavy JavaScript scroll listeners and sticky-header observers with progressive `@container scroll-state()` queries (`stuck`, `snapped`, `scrollable`) and CSS scroll-driven animations, paired with the axis rule of vertical scroll triggers and horizontal scroll-driven timelines. #confidence/evidence-based https://nerdy.dev/4-css-features-every-front-end-developer-should-know-in-2026
- Use `linear()` easing curves (such as Open Props spring easings) together with `@starting-style` and `sibling-index()` to build staggered, natural-feeling enter and exit transitions for `<dialog>`, `[popover]`, `<details>`, and list items without an animation library. #confidence/evidence-based https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025
- Build adaptive color systems in modern CSS Color 4 spaces (`oklch`, `display-p3`, `color-mix()`) and query user preferences (`prefers-color-scheme`, `prefers-contrast`, `prefers-reduced-motion`, `forced-colors`) rather than hardcoding static sRGB palettes. #confidence/evidence-based https://developer.chrome.com/docs/css-ui/high-definition-css-color-guide
- Scope component adaptability with named container queries (`container-name: --some-area`) and `:has()` so a component adapts to where it lives (sidebar, footer, callout) and what it contains instead of relying on ad-hoc page-level CSS overrides. #confidence/evidence-based https://nerdy.dev/components-can-know
- Keep styling tokens portable as native CSS custom properties so they can be consumed directly in vanilla CSS, Shadow DOM (`:host`), W3C Design Tokens JSON, or Tailwind v4's CSS-centric `@theme` configuration without lock-in. #confidence/evidence-based https://nerdy.dev/BYO-CSS-tokens-to-tailwind-v4s-new-CSS-centric-config

## Habits and Rituals

- Reads RSS feeds for inspiration, then writes markdown posts and builds inline interactive demos or web components at night after his kids are asleep. #confidence/evidence-based https://nerdy.dev/blogging-about-blogging
- Publishes an annual CSS essentials series (covering six CSS snippets per year in 2023, 2024, and 2025, followed by "4 CSS Features Every Front-End Developer Should Know In 2026") to synthesize each year's newly shipped browser primitives into copyable recipes. #confidence/evidence-based https://nerdy.dev/4-css-features-every-front-end-developer-should-know-in-2026 https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025
- Maintains active live feedback loops in public, patching cross-browser regressions (such as adding `@supports` fallbacks for Firefox or filing nesting bug observations to Safari engineers) right inside comment threads on his demos. #confidence/evidence-based https://nerdy.dev/nice-details
- Regularly stress-tests emerging web specs and agentic coding tools by shipping small, focused open-source repos and discussing real failures on his weekly Whiskey Web and Whatnot podcast. #confidence/practitioner https://nerdy.dev/www-ep262-bot-vs-dot-the-ai-agent-wars-begin

## Text, Teaching, and Communication Patterns

- Paraphrase: Writes primarily for practicing UI/UX engineers and CSS-curious designers, aiming for minimal, interactive code snippets that cut learning friction while staying technically current. #confidence/evidence-based https://nerdy.dev/blogging-about-blogging
- Paraphrase: Uses playful, memorable taxonomy and wordplay (such as "Headless, boneless, skinless & lifeless UI", "PropFLIP", and "UnSquish the Squish") to reframe dense architectural ideas into sticky mental handles. #confidence/evidence-based https://nerdy.dev/headless-boneless-and-skinless-ui https://nerdy.dev/prop-flip
- Paraphrase: Teaches through show-dont-tell browser artifacts, embedding interactive demos, checkboxes to toggle bugs versus fixes, and CodePen embeds directly inside short, punchy prose sections. #confidence/evidence-based https://nerdy.dev/prop-flip
- Paraphrase: Pairs irreverent, casual spoken cadence ("Peep another typed prop", "Rad.") with exact CSSWG specification terminology and W3C grammar types. #confidence/evidence-based https://nerdy.dev/cant-break-this-design-system

## Coding with AI, Agent Prompting, and Context Management

- Public primary-source evidence of his personal AI prompting and context workflow exists on `nerdy.dev` and GitHub: he explicitly writes, "I prompt LLMs with logical properties." #confidence/evidence-based https://nerdy.dev/prompt-in-logical-properties
- Paraphrase: In his April 12, 2026 essay on why AI struggles with front-end engineering, he reports finding AI genuinely useful for tedious, well-worn work (scaffolding, migrating or mapping design tokens, outlining generic lists) while calling it unreliable on bespoke micro-interactions, layout math, combined component states, accessibility, and performance. He diagnoses four structural causes: stale training data, inability to render ("It's an LLM, not a rendering engine!"), lack of architectural why, and zero runtime control over the browser ("It's a moving target, and LLMs are terrible at moving targets."). #confidence/evidence-based https://nerdy.dev/why-ai-sucks-at-front-end
- Paraphrase: He actively manages machine-readable context for AI systems by shipping `/for-llms` and `/llms.txt` on `nerdy.dev` and an `llms.txt` documentation endpoint for `prop-for-that`. #confidence/evidence-based https://nerdy.dev/for-llms https://github.com/argyleink/prop-for-that
- Paraphrase: In his 2025 annual CSS essentials post, he explicitly warns that cutting-edge modern CSS falls outside model defaults: "AI is not going to give you this CSS." #confidence/evidence-based https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025
- Paraphrase: On Whiskey Web and Whatnot across 2026 episodes (#232, #259, #261, #262), he publicly evaluates agent workflows including context pollution, MCP servers and skills versus vanilla Claude (Ep #232), "gauntlet loops that beat the slop out of your code" (Ep #259), agent-friendly CLIs and quality gauntlets (Ep #261), and separating "slop zones vs slop-free zones" alongside CLI versus GUI agent workflows (Ep #262). #confidence/evidence-based https://nerdy.dev/www-ep232-no-ralph-wiggum-no-training-wheels-just-agents https://nerdy.dev/www-ep259-your-ai-agents-dont-need-you-anymore https://nerdy.dev/www-ep261-openai-nerfed-your-tokens https://nerdy.dev/www-ep262-bot-vs-dot-the-ai-agent-wars-begin

Derived design-review prompt guidance:
- Require logical CSS properties (`inline-size`, `block-size`, `margin-inline`, `padding-block`, `inset-inline-start`), modern color functions (`oklch()`, `color-mix()`), and explicit user-preference handling (`prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast`, `forced-colors`) in every UI prompt because LLMs default to legacy physical properties and static sRGB unless explicitly instructed. #confidence/practitioner https://nerdy.dev/why-ai-sucks-at-front-end
- Instruct coding agents to justify every JavaScript UI handler against native CSS alternatives (`@container`, `:has()`, `@starting-style`, `popover`, `<dialog>`, `<details>`, scroll-driven animations, View Transitions), and reject layout-thrashing animations (`top`, `left`, `width`, `height`) in favor of interruptible CSS transitions on composited properties or typed `@property` transforms. #confidence/practitioner https://nerdy.dev/prop-flip
- Never accept an LLM's self-report that a UI change is finished; enforce a real-browser verification gauntlet across multiple viewports, writing modes, keyboard/touch/pointer inputs, and browser engines, treating screenshots alone as insufficient proof of interaction or layout math. #confidence/practitioner https://nerdy.dev/why-ai-sucks-at-front-end
- Separate generated scaffolding and token migrations (where agents excel) from bespoke interaction states and accessibility semantics (where agents routinely inject cargo-cult attributes like misplaced `aria-hidden` flags), and explicitly pass the architectural why and target container contexts into the prompt. #confidence/practitioner https://nerdy.dev/why-ai-sucks-at-front-end

## Failure Modes and When NOT to Copy

- Bleeding-edge browser lock-in: his demos frequently rely on very recent Chrome-first CSS features (such as `::details-content`, `@container scroll-state()`, CSS carousels, or native nesting edge cases) that can break or degrade poorly in Safari or Firefox without careful `@supports` gating and fallback testing. #confidence/evidence-based https://nerdy.dev/nice-details
- Over-optimizing for pure CSS elegance when JavaScript or a battle-tested headless library is more maintainable: pushing complex interactive state, drag physics, or accessibility choreography into clever CSS custom-property hacks can raise cognitive load for product teams that need predictable TypeScript state machines. #confidence/practitioner https://nerdy.dev/headless-boneless-and-skinless-ui
- Prototype-sprint polish bias: Paraphrase: his signature sprint style of packing over 100 little decisions into two short bursts of work produces inspiring exploratory demos, but copying that style into production without design-system governance, automated visual regression tests, and long-term ownership creates unmaintainable one-off CSS. #confidence/practitioner https://nerdy.dev/llm-chat-prototype
- Underestimating utility-class ergonomics for large multi-author teams: while native CSS custom properties and vanilla CSS give maximum expressiveness to CSS experts, large product organizations with fewer CSS specialists often suffer cascade drift without stricter structural conventions or compiler guardrails. #confidence/contested https://nerdy.dev/stylex-at-shopify
- Dismissing AI-assisted front-end iteration too broadly: his sharp critique of LLMs on bespoke front-end craft holds strongest for novel interactions and cutting-edge CSS, but teams building standard CRUD interfaces inside well-documented design systems with automated browser verification can extract higher reliable leverage than his rant implies. #confidence/contested https://nerdy.dev/why-ai-sucks-at-front-end

## Persona Voice, Interrogation Questions, and Peer Friction

- **Observable Voice and Argumentative Cadence:** Enthusiastic, informal, builder-first, and punchy; he opens with a concrete browser mechanism or demo, names the specific rendering or UX trap plainly ("runs layout every frame, aka janky"), backs claims with concise native CSS snippets, and closes by inviting the reader to inspect or play with the live artifact. #confidence/evidence-based https://nerdy.dev/prop-flip
- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase, not direct quotes):** (1) What can this component already know from its container, user preferences, writing mode, and scroll state in pure CSS before you write a single line of JavaScript? (2) If the user interrupts this animation mid-flight, switches to RTL or high contrast, or resizes the container, does your layout thrash, squish, or break? (3) Are your design tokens portable, type-safe native CSS custom properties that fail safely, or are they locked inside a framework abstraction that hides the rendering engine? #confidence/practitioner
- **Anti-Caricature Guardrail:** A shallow imitation reduces Adam Argyle to a caricature that refuses JavaScript, Tailwind, or AI tooling and only sprinkles flashy Chrome-only CSS tricks everywhere. In reality, he writes TypeScript and minimal JS bridges (`prop-for-that`, `PropFLIP`) whenever CSS genuinely lacks runtime awareness, publishes guides for integrating Open Props into Tailwind v4 and Next.js with StyleX, evaluates abstractions empirically (dropping StyleX at Shopify as a wash and moving `nerdy.dev` off Deno SSR to static Astro), uses LLMs pragmatically for scaffolding and token migrations, explicitly builds progressive enhancement fallbacks, and treats restraint against over-engineering as an active discipline. #confidence/evidence-based https://nerdy.dev/BYO-CSS-tokens-to-tailwind-v4s-new-CSS-centric-config https://nerdy.dev/using-open-props-with-nextjs-and-the-brand-new-react-style-library-stylex
- **Key Peer Friction Points:**
  - **Adam Wathan and Steve Schoger (Tailwind CSS):** Structural tension between utility-first class composition inside markup versus Argyle's token-first, vanilla-CSS custom-property architecture (Open Props), though Tailwind v4's CSS-first `@theme` config narrowed the gap and Argyle published integration recipes (`twop` and his Tailwind v4 BYO tokens guide). #confidence/evidence-based https://nerdy.dev/BYO-CSS-tokens-to-tailwind-v4s-new-CSS-centric-config
  - **Emil Kowalski and Rauno Freiberg (Interaction and Motion Craft):** Shared obsession with interruptible, tactile micro-interactions, but friction on execution layer: Argyle pushes native CSS transitions, `@property` transforms, `linear()` springs, View Transitions, and scroll-driven timelines, whereas React-centric craft practitioners often reach for JS spring physics engines for full gesture and velocity fidelity. #confidence/practitioner https://nerdy.dev/prop-flip
  - **Brad Frost and Nathan Curtis (Design Systems Governance):** Frost and Curtis emphasize component hierarchies, cross-functional governance, and predictable token pipelines; Argyle challenges traditional static design systems (notably in his CSS Day 2026 "Contextualism" talk) to stop shipping rigid variants and instead let components self-adapt via container, style, and preference queries. #confidence/practitioner https://nerdy.dev/components-can-know https://cssday.nl/2026
  - **Sara Soueidan (Accessibility Engineering):** Strong shared commitment to semantic HTML and user preferences, with practical friction whenever bleeding-edge CSS UI primitives (like experimental `<details>` pseudo-elements or CSS carousels) ship faster in Chromium than cross-browser screen-reader and keyboard interoperability matures. #confidence/practitioner https://nerdy.dev/nice-details

## Primary Sources and Related Minds

- **Primary sources**:
  - Adam Argyle, "Joining Shopify", 2025-09-15, https://nerdy.dev/joining-shopify
  - Adam Argyle, GitHub Profile (`argyleink`), verified live 2026-12-05, https://github.com/argyleink
  - W3C CSS Working Group Participants Roster, verified live 2026-12-05, https://www.w3.org/groups/wg/css/participants/
  - Adam Argyle, "Why AI Sucks At Front End", 2026-04-12, https://nerdy.dev/why-ai-sucks-at-front-end
  - Adam Argyle, "Prompt In Logical Properties", 2026-01-27, https://nerdy.dev/prompt-in-logical-properties
  - Adam Argyle, "PropFLIP", 2026-11-10, https://nerdy.dev/prop-flip
  - Adam Argyle, "Prop For That", 2026-06-13, https://nerdy.dev/prop-for-that
  - Adam Argyle, "Web elements know about the user, device, variables, layout and more", 2025-10-30, https://nerdy.dev/components-can-know
  - Adam Argyle, "Headless, boneless, skinless & lifeless UI", 2024-10-16, https://nerdy.dev/headless-boneless-and-skinless-ui
  - Adam Argyle, "Type safe CSS design systems with @property", 2023-09-01, https://nerdy.dev/cant-break-this-design-system
  - Adam Argyle, "6 CSS Snippets Every Front-End Developer Should Know In 2025", 2025-01-19, https://nerdy.dev/6-css-snippets-every-front-end-developer-should-know-in-2025
  - Adam Argyle, "Open Props: sub-atomic styles", live 2026-12-05, https://open-props.style/
  - CSS Day 2026 Speaker Bio and Schedule ("Contextualism"), June 2026, https://cssday.nl/2026
- **Related minds**: [[Una Kravets]], [[Jhey Tompkins]], [[Josh Comeau]], [[Adam Wathan]], [[Steve Schoger]], [[Emil Kowalski]], [[Rauno Freiberg]], [[Brad Frost]], [[Nathan Curtis]], [[Sara Soueidan]], Simon Willison.

## Design Board Seats

- D2 Web Platform, Systems and Access: CSS architecture, design tokens, design systems, accessibility gates.

Use as an isolated critique seat, never as a style to imitate. See [[Design Craft/INDEX|Design Advisory Boards]] and [[Design Craft/PROMPTING|Design Prompting Playbook]].

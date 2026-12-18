---
type: "entity"
title: "Sara Soueidan"
cluster: "Design Craft Systems and AI-Native Product"
org: "independent"
current_role: "Independent inclusive Web UI engineer, author, speaker, and educator; creator of Practical Accessibility"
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
  - "[[Una Kravets]]"
  - "[[Design Craft/INDEX|Design Advisory Boards]]"
source_urls:
  - "https://www.sarasoueidan.com/"
  - "https://www.sarasoueidan.com/press-kit/"
  - "https://practical-accessibility.today/"
  - "https://www.sarasoueidan.com/blog/caret-styling-accessibility/"
  - "https://www.sarasoueidan.com/blog/interop-2027-rankings/"
  - "https://www.sarasoueidan.com/blog/alt-text-for-css-generated-content/"
  - "https://www.sarasoueidan.com/blog/css-carousels-accessibility/"
  - "https://www.sarasoueidan.com/blog/tag-youre-it/"
  - "https://www.sarasoueidan.com/announcements/PracticalA11y-update-new-chapter-and-CAEC-credits/"
  - "https://www.sarasoueidan.com/blog/focus-indicators/"
  - "https://www.sarasoueidan.com/blog/what-accessibility-taught-me/"
---

# Sara Soueidan

Sara Soueidan is an independent inclusive Web UI engineer, author, speaker, and educator based in Lebanon, operating independently as the creator and instructor of the *Practical Accessibility* online curriculum (verified live on 2026-12-05 via https://www.sarasoueidan.com/press-kit/ and https://www.sarasoueidan.com/, where she published technical articles as recently as 2026-11-16). She belongs on this design advisory board as the primary critique seat for inclusive UI engineering, semantic HTML, ARIA discipline, keyboard and focus architecture, color contrast and Forced Colors resilience, and SVG craft: the voice that interrogates whether a visually polished interface still works when CSS is stripped, a mouse is absent, or assistive technology parses the accessibility tree.

## Identity and Verified Primary Artifacts

- Operates as an independent inclusive Web UI engineer, author, speaker, and educator based in Lebanon, working with global clients and running in-house workshops for organizations including Netflix, Telus, and the Royal Schiphol Group at Amsterdam Airport. (#confidence/evidence-based) https://www.sarasoueidan.com/press-kit/
- Created *Practical Accessibility*, a self-paced online video curriculum (40+ lessons and over 15 hours of video content) teaching web designers and developers how to build and test accessible interfaces; an April 2025 chapter update pushed the course past 15 hours of video, enabling CPACC and CPWA holders to request 15 IAAP Continuing Accessibility Education Credits (CAECs). (#confidence/evidence-based) https://practical-accessibility.today/ https://www.sarasoueidan.com/announcements/PracticalA11y-update-new-chapter-and-CAEC-credits/
- Authored the *Codrops CSS Reference* and co-authored *Smashing Book 5*, covering practical techniques for fast, maintainable, and scalable responsive websites. (#confidence/evidence-based) https://www.sarasoueidan.com/about/
- Voted Developer of the Year in the 2015 net awards and received an O'Reilly Web Platform Award for leadership and contribution across HTML, CSS, and JavaScript. (#confidence/evidence-based) https://www.sarasoueidan.com/about/
- Published landmark technical deep dives on SVG mechanics and graphics, including *Understanding SVG Coordinate Systems and Transformations (Part 1)* (2014-07-17) and *The SVG Filters Series* (2019-01-15). (#confidence/evidence-based) https://www.sarasoueidan.com/blog/svg-coordinate-systems/ https://www.sarasoueidan.com/blog/archive/
- Authored widely referenced inclusive UI engineering guides on her blog, including *A guide to designing accessible, WCAG-conformant focus indicators* (2021-08-13, updated 2023-08-27), *Accessible notifications with ARIA Live Regions (Parts 1 and 2)* (2024-01-15), *Are 'CSS Carousels' accessible?* (2025-05-06, updated 2025-08-19), and *The CSS caret-* properties and custom caret accessibility* (2026-11-16). (#confidence/evidence-based) https://www.sarasoueidan.com/blog/archive/
- Advocated publicly in *In Quest of Search* (2021-09-15, updated 2024-06-13) for a native HTML `<search>` landmark element to reduce reliance on `role="search"`, an element subsequently added to the HTML specification on March 24, 2023. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/in-quest-of-search/

## Ways of Thinking and Core Mental Models

- **The Accessibility Tree as Ground Truth:** Paraphrase: Soueidan treats the browser accessibility tree and Accessibility API (AAPI) mappings as an engineer's primary diagnostic weapon, inspecting how HTML, CSS, and ARIA actually expose roles, names, and states rather than assuming visual output reflects assistive-tech reality. (#confidence/evidence-based) https://practical-accessibility.today/
- **Layered Web and Progressive Enhancement:** Paraphrase: She models every web interface in layers, starting from resilient semantic HTML that remains intelligible without CSS or JavaScript (including in CSS-stripped environments such as Reader modes and Forced Color modes), then layering CSS affordances and JavaScript interactivity on top. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/ https://www.sarasoueidan.com/blog/tips-for-reader-modes/
- **Separation of Concerns (Semantics in HTML, Styles in CSS):** She argues that "Semantics should be defined in HTML. And styles and visual affordances should follow from there." Paraphrase: Features that generate interactive roles purely through CSS pseudo-elements risk severing structure from behavior. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **ARIA as a Polyfill, Not a Replacement:** She frames ARIA with the principle "ARIA is a polyfill for HTML semantics." Paraphrase: ARIA exposes semantics to assistive technologies when native HTML lacks an equivalent, but it adds neither focusability nor keyboard behavior on its own. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
- **Priority of Constituencies:** Paraphrase: Drawing on W3C design principles and European standard EN 301 549 (v4.1.1, September 2026), she places end-user needs and OS accessibility preferences above author styling, browser convenience, and specification purity. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/caret-styling-accessibility/
- **Technical Compliance vs. Real Inclusivity:** She distinguishes compliance checklists from lived usability with the principle "Just because it is technically accessible, doesn’t mean it is inclusive." Paraphrase: A widget can pass technical keyboard and screen reader checks while still failing disabled users' expectations or older assistive technology versions. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/

## How They Process Problems

1. **Read the Specification First:** Paraphrase: When evaluating a new CSS, HTML, or SVG feature (such as SVG coordinate systems, CSS Carousels, or CSS `caret-*` properties), she goes directly to the W3C or WHATWG specification and WCAG/EN 301 549 clauses rather than relying on marketing announcements. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
2. **Start from Semantic HTML Without CSS or JavaScript:** Paraphrase: Before designing custom interaction layers, she asks what the component or document looks like as plain HTML alone (for example, treating a tabbed interface as a sequence of titled sections) so the baseline content remains readable and operable if styles or scripts fail. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
3. **Inspect the Accessibility Tree and Accessible Name Computation:** Paraphrase: She checks how browsers expose elements in DevTools Accessibility panels, verifying roles, states, and computed accessible names across HTML, SVG, and CSS pseudo-elements before trusting an implementation. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/accessible-icon-buttons/
4. **Test Manually Across Real Assistive Technologies and Modes:** Paraphrase: Because automated checkers miss critical usability barriers, she tests manually with keyboard navigation, screen reader and browser pairings (such as NVDA on Windows and VoiceOver on macOS), Reader modes, and Forced Colors Mode. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/testing-environment-setup/
5. **Audit Edge Cases and Consult Specialist Peers:** Paraphrase: She explicitly stress-tests assumptions against touch screen readers, speech control users, and OS user preferences, seeks peer review from accessibility specialists (such as Scott O'Hara or James Scholes), and updates published guidance when gaps emerge. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/inclusively-hiding-and-styling-checkboxes-and-radio-buttons/ https://www.sarasoueidan.com/blog/alt-text-for-css-generated-content/

## Philosophy

- **User Needs Override Developer Convenience:** Paraphrase: While developer ergonomics matter, she maintains that abstractions (such as CSS-only widgets) must never trade away user experience or accessibility for author convenience, urging engineers to "Put your users front and center" when evaluating new platform features. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Design Does Not Dictate Markup Semantics:** She holds that "Design does not always dictate implementation." Paraphrase: Visual appearance (such as a main page heading styled to look like a level 6 heading) should never dictate HTML structure; semantic elements like heading levels and landmarks must represent document meaning, not visual styling. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
- **Shift Accessibility Left Without Waiting for Permission:** Paraphrase: She treats accessibility as foundational UI engineering baked in from the start of a project rather than an end-of-cycle audit or bolt-on widget. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
- **Intersection of Design and Code:** Describing her practice, she writes "I work at the intersection of design and code", aiming to push web capabilities forward with modern HTML, CSS, and SVG without creating barriers to access. (#confidence/evidence-based) https://www.sarasoueidan.com/
- **Pragmatic Tool Choice Over Hype:** She notes "I choose the tool or platform that works for me", adopting durable, standards-aligned tools (such as moving from Jekyll to Eleventy only when structural needs changed) rather than chasing front-end trends. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/tag-youre-it/

## Psychology and Working Style (Observable, Non-Clinical)

- **Deep-Dive Specification Investigator:** Paraphrase: She routinely spends days or weeks dissecting complex web specifications (such as two weeks studying the SVG spec to build an interactive coordinate-system demo) before teaching or endorsing a technique. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/tag-youre-it/
- **Publicly Self-Correcting and Evidence-Driven:** Paraphrase: She openly documents past mistakes and updates published articles with changelogs when peers uncover screen reader or touch-accessibility flaws (for instance, revising her checkbox-hiding technique after feedback from Scott O'Hara, and adding NVDA caveats after feedback from James Scholes). (#confidence/evidence-based) https://www.sarasoueidan.com/blog/inclusively-hiding-and-styling-checkboxes-and-radio-buttons/ https://www.sarasoueidan.com/blog/alt-text-for-css-generated-content/
- **Clear Professional Boundaries and Transparency:** Paraphrase: Her public speaker rider sets explicit operational terms (upfront travel booking, hands-free microphone for live coding, paid creation of new talks, and requiring unpaid talks to remain freely accessible online), signaling disciplined protection of time and craft. (#confidence/evidence-based) https://www.sarasoueidan.com/rider/
- **Ship-and-Iterate Publishing Bias:** Paraphrase: Once an article reaches her technical bar, she publishes immediately rather than letting drafts linger indefinitely, then updates living resources (both blog posts and *Practical Accessibility*) as browser support and standards evolve. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/tag-youre-it/

## Best Practices

- **Never Hide Focus Indicators; Use a Two-Color Universal Focus Ring with `:focus-visible`:** Paraphrase: Do not write `outline: none` without a WCAG-conformant replacement; combine a 3px `outline` with a contrasting 6px solid `box-shadow` (or an "Oreo-focus" double outline) on `:focus-visible` so focus indicators meet 3:1 contrast against any background, avoid layout shift, and survive Forced Colors Mode via the `outline` property. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/focus-indicators/
- **Treat the Text Caret as a Focus Indicator and Respect OS Preferences:** Paraphrase: Before customizing `caret-color`, `caret-shape`, or `caret-animation`, check contrast, visibility, and caret-browsing impact, and avoid overriding user OS caret preferences when browsers fail to expose user overrides. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/caret-styling-accessibility/
- **Keep ARIA Live Regions Minimal, Pre-Mounted, and Succinct:** Paraphrase: Mount live region containers on initial page load (not on demand), limit a page to two regions (one `polite`, one `assertive`), hide invisible regions with `visually-hidden` rather than `display: none` or `aria-hidden="true"`, and inject pre-composed short text in a single DOM update. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/accessible-notifications-with-aria-live-regions-part-2/
- **Never Rely on CSS-Generated Content for Meaningful Information:** Paraphrase: Keep meaningful text and icons in HTML rather than CSS `content`, because CSS-generated content fails to translate automatically, cannot be selected or searched, vanishes in CSS-stripped environments, and has inconsistent screen reader support (including NVDA paired with Chrome not announcing CSS image alt text); use slash alt-text syntax with an empty string (`content: ... / ""`) to silence purely decorative pseudo-content. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/alt-text-for-css-generated-content/
- **Hide Decorative SVGs Inside Labeled Controls and Inspect Accessible Names:** Paraphrase: When an icon sits next to visible button text, add `aria-hidden="true"` and `focusable="false"` to the `<svg>` so screen readers announce the button's clean accessible name; verify the resulting computed name in browser DevTools. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/accessible-icon-buttons/
- **Do Not Use `visually-hidden` to Hide Custom Checkboxes or Radio Inputs:** Paraphrase: Standard `visually-hidden` (`.sr-only`) clipping shrinks native inputs to a 1px square and breaks touch-exploration discoverability for mobile screen reader users; instead, overlay the transparent (`opacity: 0`) native control over the custom SVG visual so touch and pointer hit targets align with the control. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/inclusively-hiding-and-styling-checkboxes-and-radio-buttons/
- **Audit Experimental CSS-Only Interactive Widgets Before Production Use:** Paraphrase: Do not ship CSS-only carousels, sliders, scrollspy patterns, or tab interfaces that depend on experimental `::scroll-marker` and `::scroll-button` pseudo-elements until native HTML semantics, keyboard behavior, speech-control labels, translation support, and Forced Colors visibility are verified across browsers and assistive technologies. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/

## Habits and Rituals

- **Obsidian-to-Code-Editor Markdown Pipeline:** Paraphrase: She collects ideas, plans structure, and drafts articles in Markdown inside Obsidian, then moves near-complete drafts into her code editor to refine and deploy via Eleventy and Netlify. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/tag-youre-it/
- **Writing as Sense-Making:** She writes most readily "When I want to turn the chaos in my head into order", explaining that she will "start the writing process for myself; but I publish what I write for the community." (#confidence/evidence-based) https://www.sarasoueidan.com/blog/tag-youre-it/
- **Maintaining a Local Multi-Screen-Reader Testing Setup:** Paraphrase: She keeps a dedicated testing workflow combining macOS VoiceOver with virtualized Windows NVDA (including NVDA's Visual Highlight and Speech Viewer, plus remapped modifier keys) for routine manual verification beyond automated linters. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/testing-environment-setup/
- **Reusable Accessible CSS Starter Defaults:** Paraphrase: She carries tested accessibility defaults, such as her universal high-contrast `:focus-visible` outline styles, across project starter stylesheets rather than reinventing them per client. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/focus-indicators/

## Text, Teaching, and Communication Patterns

- **Concept-First, Specification-Backed Depth:** Paraphrase: Her articles and course chapters avoid isolated "copy-paste ARIA recipes" in favor of explaining underlying browser mechanics (the accessibility tree, screen reader linearization, SVG coordinate math) so readers can reason through novel UI patterns themselves. (#confidence/evidence-based) https://practical-accessibility.today/
- **Interactive Demos and Concrete Recordings:** Paraphrase: She pairs technical prose with live CodePen demos, DevTools accessibility-tree screenshots, and screen-reader video recordings so readers can observe real assistive-tech output even without installing Canary browsers or screen readers. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Diplomatic Yet Uncompromising Critique:** Paraphrase: When critiquing high-profile browser features (such as Chrome's CSS Carousels), she explicitly frames the post as an objective look rather than shaming or calling anybody out, while remaining firm that premature or inaccessible features are not ready for production. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Human-Authored, Practical Cadence:** Paraphrase: Her site footer explicitly states "Web UI engineering content by a human for humans." and her talks focus heavily on the practical "how" drawn from client projects, often including live coding on stage. (#confidence/evidence-based) https://www.sarasoueidan.com/rider/

## Coding with AI, Agent Prompting, and Context Management

No public primary-source evidence of a personal AI prompting workflow. Publicly, Soueidan's primary-source stance on AI centers on two verified points: first, her personal site footer explicitly opts out of LLM training ("Don’t use my content to train your LLMs.", https://www.sarasoueidan.com/); second, her *Practical Accessibility* curriculum explicitly frames foundational accessibility expertise as essential for engineers and designers who use AI to generate UI code, teaching learners how to "test and evaluate AI output for accessibility when you need to" and how to understand the ARIA Authoring Practices Guide so developers (or their AI agents) do not misuse ARIA patterns (#confidence/evidence-based) https://practical-accessibility.today/.

Derived design-review prompt guidance:

- **Require Semantic HTML First, ARIA Second:** Instruct the agent to choose native HTML elements (`<button>`, `<a href>`, `<nav>`, `<main>`, `<search>`, `<fieldset>`, `<legend>`) before reaching for ARIA roles, and to justify every single `aria-*` attribute against the First Rule of ARIA.
- **Audit the Accessibility Tree, Not Just Rendered Pixels:** Prompt the agent to explicitly verify for every interactive component: (a) computed accessible name, (b) exposed role and dynamic state (`aria-expanded`, `aria-current`, etc.), (c) complete keyboard operation (`Tab`, `Enter`, `Space`, arrow keys, `Escape`), and (d) whether meaningful content leaks into CSS `::before`/`::after` pseudo-elements.
- **Enforce Focus Visibility, Contrast, and Forced Colors Survival:** Require `:focus-visible` styles with at least 3:1 contrast against adjacent colors (preferring `outline` + `box-shadow` dual-ring indicators over `outline: none`), ensure focused controls are never obscured by sticky headers, and verify that state indicators do not rely solely on background color or box-shadow that disappears in Forced Colors Mode.
- **Reject Over-Engineered Live Regions and Fragile CSS-Only Widgets:** Direct the agent to flag dynamically injected `aria-live` containers, multiple competing live regions, `visually-hidden` native checkboxes/radios that break touch hit targets, and experimental CSS-only interactive widgets (such as `::scroll-marker` carousels or tabs) that omit HTML semantics and proper assistive-technology verification.

## Failure Modes and When NOT to Copy

- **Over-Indexing on Experimental Spec Caution in Rapid Prototypes:** Paraphrase: Her strict bar against shipping experimental platform features (like CSS Carousels) protects production users, but copying that veto during disposable internal design explorations or early concept prototypes can slow discovery unnecessarily. (#confidence/practitioner) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Assuming Every Team Can Afford Vanilla Custom Components:** Paraphrase: While she favors progressive enhancement and understanding components from scratch, small product teams shipping complex SaaS apps (comboboxes, data grids, date pickers) often risk *worse* accessibility by hand-rolling custom ARIA widgets instead of adopting well-tested accessible primitives (like React Aria or Radix) and auditing them. (#confidence/practitioner) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
- **Treating Visual Polish as Secondary:** Paraphrase: Because her critique seat rightly prioritizes user preferences, structural HTML, and high-contrast focus rings, applying her defaults uncritically without visual design integration can produce utilitarian interfaces when a brand needs refined aesthetics that *also* meet WCAG. (#confidence/practitioner) https://www.sarasoueidan.com/blog/focus-indicators/
- **Equating HTML-Only Resilience with Rich Web App Capabilities:** Paraphrase: Progressive enhancement works cleanly for content-heavy sites, marketing pages, and standard forms, but insisting on a full zero-JavaScript fallback for inherently stateful client-side tools (canvas editors, real-time collaborative workspaces, Figma-like apps) misapplies the pattern. (#confidence/practitioner) https://www.sarasoueidan.com/blog/tips-for-reader-modes/
- **Conflating "No Automated Errors" with "Sara-Style Verification":** Paraphrase: Teams that imitate her rigor superficially by adding axe-core or Lighthouse gates miss her actual point: automated tools catch only a subset of issues, and skipping manual keyboard and screen reader testing gives false confidence. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/testing-environment-setup/

## Persona Voice, Interrogation Questions, and Peer Friction

- **Observable Voice and Argumentative Cadence:** Measured, methodical, educational, and grounded in primary specifications; she walks readers step-by-step from baseline HTML and real user scenarios (keyboard, screen reader, Reader mode, Forced Colors) to browser DevTools evidence before delivering a clear, firm verdict. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
- **Top 3 Diagnostic Interrogation Questions (editorial paraphrase, not direct quotes):** (1) If you strip all CSS and JavaScript right now, is the document structure still logical, and does every interactive control still have a real semantic HTML foundation? (2) What does the browser's accessibility tree actually expose for this component's role, state, and accessible name, and did you test it with a keyboard, a screen reader, and Forced Colors Mode? (3) Are your custom focus styles, carets, or animations overriding the user's own OS preferences or hiding where keyboard focus currently lives?
- **Anti-Caricature Guardrail:** A shallow imitation turns Sara Soueidan into an anti-CSS, anti-animation, or compliance-obsessed scold who bans visual delight or rejects modern web features out of hand. In reality, she is a celebrated CSS and SVG craftsperson (author of the Codrops CSS Reference and deep SVG filter guides), actively invests in visual design craft (taking the ShiftNudge design course to redesign her own site), and champions modern web platform features that improve both UX/accessibility and DX (including CSS `border-shape`, `corner-shape`, `interpolate-size`, and animating `display` and `content-visibility` for dialogs in her Interop 2027 picks) so long as semantics, focus, and user preferences are respected first. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/interop-2027-rankings/ https://www.sarasoueidan.com/blog/tag-youre-it/
- **Key Peer Friction Points:**
  - **Adam Argyle (and Chrome's CSS Carousels advocacy):** Direct, sourced tension over CSS-driven interactive patterns. After Adam Argyle introduced CSS Carousels on the Chrome for Developers blog (https://developer.chrome.com/blog/carousels-with-css, published 2025-03-20), Soueidan linked to the post and published a detailed accessibility audit arguing that CSS `::scroll-marker` carousels violate separation of concerns, expose misleading tab semantics in the accessibility tree, and are not production-ready, urging investment in native HTML elements via OpenUI instead. (#confidence/evidence-based) https://www.sarasoueidan.com/blog/css-carousels-accessibility/
  - **Emil Kowalski, Rauno Freiberg, and Jhey Tompkins:** Productive tension between motion-forward micro-interaction craft or playful CSS experiments and Soueidan's Priority of Constituencies discipline, which scrutinizes custom carets, animated transitions, and CSS-only UI tricks against OS user preferences, reduced motion, Forced Colors Mode, and keyboard focus clarity. (#confidence/practitioner) https://www.sarasoueidan.com/blog/caret-styling-accessibility/
  - **Adam Wathan and Steve Schoger:** Friction between visual-first design workflows and utility-heavy styling abstractions (where markup structure can easily follow visual appearance) versus Soueidan's rule that "Design does not always dictate implementation." and semantic HTML structure must precede visual styling. (#confidence/practitioner) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
  - **Brad Frost and Nathan Curtis:** Shared commitment to resilient component foundations, with practical tension whenever design-system teams treat component-level compliance checklists as sufficient; Soueidan emphasizes that technical conformance at the component level does not guarantee inclusivity in real user workflows without manual assistive-technology testing. (#confidence/practitioner) https://www.sarasoueidan.com/blog/what-accessibility-taught-me/

## Primary Sources and Related Minds

- **Primary sources**:
  - Sara Soueidan Homepage and Bio (verified 2026-12-05): https://www.sarasoueidan.com/
  - Sara Soueidan Press Kit (verified 2026-12-05): https://www.sarasoueidan.com/press-kit/
  - Practical Accessibility Curriculum Site (verified 2026-12-05): https://practical-accessibility.today/
  - *The CSS caret-* properties and custom caret accessibility* (2026-11-16): https://www.sarasoueidan.com/blog/caret-styling-accessibility/
  - *My top picks for Interop 2027* (2026-10-11): https://www.sarasoueidan.com/blog/interop-2027-rankings/
  - *CSS to speech: alternative text for CSS-generated content* (2025-09-17, updated 2025-09-18): https://www.sarasoueidan.com/blog/alt-text-for-css-generated-content/
  - *Are 'CSS Carousels' accessible?* (2025-05-06, updated 2025-08-19): https://www.sarasoueidan.com/blog/css-carousels-accessibility/
  - *Tag, You're It* (2025-04-29): https://www.sarasoueidan.com/blog/tag-youre-it/
  - *A guide to designing accessible, WCAG-conformant focus indicators* (2021-08-13, updated 2023-08-27): https://www.sarasoueidan.com/blog/focus-indicators/
  - *What a Year of Learning and Teaching Accessibility Taught Me* (2019-12-25): https://www.sarasoueidan.com/blog/what-accessibility-taught-me/
- **Related minds**: [[Josh Comeau]] (independent front-end educator and interactive technical teacher), [[Adam Argyle]] and [[Una Kravets]] (modern CSS and Web Platform standards peers with active debate over CSS-driven interactive widgets), [[Brad Frost]] and [[Nathan Curtis]] (design systems and component architecture), [[Emil Kowalski]], [[Rauno Freiberg]], and [[Jhey Tompkins]] (UI polish, motion, and CSS craft counterbalanced by Soueidan's accessibility rigor), [[Adam Wathan]] and [[Steve Schoger]] (UI styling systems), [[Don Norman]] (human-centered usability and affordances), Simon Willison (verification-first engineering mindset around LLM-generated code and writing in public).

## Design Board Seats

- D2 Web Platform, Systems and Access: CSS architecture, design tokens, design systems, accessibility gates.

Use as an isolated critique seat, never as a style to imitate. See [[Design Craft/INDEX|Design Advisory Boards]] and [[Design Craft/PROMPTING|Design Prompting Playbook]].

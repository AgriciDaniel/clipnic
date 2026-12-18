# AI product surfaces: references

Checked 2026-12-08 (every entry below was loaded and viewed that day). Sites change fast in this category. Rules and status words: `README.md` in this folder. Everything here was viewed logged out, so most entries show the empty state or a public page; the working state of a chat (a long thread, tool calls, an agent run) was only visible on Perplexity's public answer pages. Reputation was not sourced in this run, so every entry is Loaded only.

| Site | Status | What it is | Take | Ignore |
|---|---|---|---|---|
| Perplexity answer page, https://www.perplexity.ai/discover (one public article opened from it) | Loaded; running a new query asks for sign-in | Generated answers published as pages | The answer is set as reading text: serif headline and body, a citation chip at the end of each claim, a row of source cards under the lede, a real photo, and the follow-up composer docked at the bottom. Provenance sits next to the sentence it supports | The news-feed framing and the cookie card; the sidebar promo card |
| Replicate model page, https://replicate.com/black-forest-labs/flux-schnell | Loaded; running needs sign-in | Model playground | Input and Output side by side; the form is generated from the model's schema (name, type, default, range shown per field); Form, JSON, Node.js, Python and HTTP are tabs over the same input; a real example output fills the right half | The promo banner; the yellow sign-in slab is a gate, not a pattern |
| Midjourney Explore, https://www.midjourney.com/explore | Loaded; creating needs login | Public gallery inside the product | The outputs are the interface: an edge-to-edge masonry of images, a thin left rail, one wide prompt bar on top. Chrome is quiet so the work carries all the color | The aesthetic of the images; the coral selection tint |
| Arena, https://lmarena.ai/ (redirects to arena.ai) | Loaded | Model comparison chat, empty state | A real typographic decision in a category of gray greetings: serif display headline with one highlighted word, the composer as a plain ruled field, starters as a ruled text list instead of chips | The highlight-marker word and the column logo are its brand |
| Duck.ai, https://duck.ai/ | Loaded | Private AI chat, empty state | The privacy promise is one plain line attached to the composer, where the decision to send is made; model and speed are a single quiet picker inside the field | The mascot and orange |
| ChatGPT, https://chatgpt.com/ | Loaded (logged out; cookie bar over the lower third) | Chat, empty state | The baseline every other surface is measured against: one question as the heading, one rounded composer, one suggestion, nothing else in the main column | Treat it as the category average to differ from, not a look to copy |

## Measured (first viewport, 1440x1000)
| Site | Boxes | Largest / body | Families |
|---|---|---|---|
| Perplexity answer page | 9 (5 pills: citation chips) | 37/16 = 2.3x | own serif, own sans, own mono |
| Replicate | 9 | 32/14 = 2.3x | basier-square, rb-freigeist-neue, JetBrains Mono for field names |
| Midjourney Explore | 2 | 18/16 = 1.1x (the images carry the screen) | DM Sans |
| Arena | 2 | 48/12 = 4.0x | serif display plus grotesk |
| Duck.ai | 2 | 24/12 = 2.0x | own sans |
| ChatGPT | 5 | 24/12 = 2.0x | system sans |

## Principles to take
- Design the working state, not only the empty state. The empty state of every chat product loaded here is the same; the answer, its sources and the run of an agent are where a product can differ (Perplexity).
- Provenance in place: the source sits at the claim it supports, and the list of sources is one row, not a modal (Perplexity).
- Output is content and gets the space: the image or answer is the largest thing on screen, and the chrome around it stays quiet (Midjourney, Replicate).
- Show the machine honestly where users configure it: each parameter with its type, default and range; the same input as code tabs for developers (Replicate).
- Trust and cost statements go where the user commits, in one plain line (Duck.ai under the composer, Replicate's per-run price in the header row).
- One composer, docked where the next action happens: top for a gallery, bottom for a thread, center only when the screen is empty.
- A type decision is the cheapest way out of the category average (Arena's serif display, Perplexity's serif answers).

## The category default to avoid
Left rail with New chat, a centered greeting question, a large rounded composer with a model picker and a microphone, and a row of pill chips under it; often a soft blue or purple glow behind the composer. Seen in this run on Gemini (https://gemini.google.com/app, glow), HuggingChat (https://huggingface.co/chat/, welcome modal over the same layout), v0 (https://v0.app/, 21 boxes and 11 pills in the first viewport) and ChatGPT. Sparkle icons and "Ask AI" pills on every surface are the same reflex.

## Rejected after loading
Perplexity search URL (a new query opens a sign-in wall), Le Chat (https://chat.mistral.ai/chat redirected to a page blocked by a terms dialog), make real by tldraw (https://makereal.tldraw.com/, needs an API key before anything runs), Hugging Face FLUX Space (Gradio defaults and an empty output box: mediocre as a reference), assistant-ui (marketing page for a component kit, not a product), v0 templates (a catalog grid of about 100 boxes), demo.chat-sdk.dev and phind.com (both returned 404).

# Mobile apps: references

Checked 2026-12-08 (every entry below was loaded and viewed that day at 390x844 CSS px, device pixel ratio 2, a mobile Safari user agent and touch emulation). Sites change. Rules and status words: `README.md` in this folder. Native apps cannot be opened in a browser, so this set mixes three kinds, named in the Kind column: live mobile web apps, one mobile-first product page, and public platform guidance pages. Reputation was not sourced in this run, so every entry is Loaded only.

| Site | Kind | Status | Take | Ignore |
|---|---|---|---|---|
| Airbnb, https://www.airbnb.com/ | Live mobile web app | Loaded (app banner on top) | Search is the first object, full width; a bottom tab bar with three labelled items; content as horizontal rows of large photos with two short lines under each; a one-line fee statement floats once as a toast | Category chips with 3D icons and the "Guest favorite" pills are its brand; the install banner |
| Wikipedia mobile, https://en.m.wikipedia.org/wiki/Typography | Live mobile web app | Loaded | Reading at phone size done right: 16px body, the serif title as the only display text, three icon actions in one row, disambiguation as one tinted note, then the text. Nothing else competes | The legacy chrome color |
| Bluesky profile, https://bsky.app/profile/bsky.app | Live mobile web app | Loaded (logged out) | A profile reads top to bottom: name, handle, counts as bold numbers with plain labels, bio, then text tabs and the feed. Actions per post are icon plus count. The sign-up bar is docked at the bottom where the thumb is | The blue sky banner; the logged-out bar replaces the real tab bar |
| Google Flights, https://www.google.com/travel/flights | Live mobile web app | Loaded | The task form is the first screen: trip type, passengers and class as text menus, origin prefilled, destination and dates as large fields, one filled search button | The illustration strip and the AI card under the form |
| Things, https://culturedcode.com/things/ | Mobile-first product page | Loaded | The app icon is the hero, the product name, one sentence, one link; lower down the real app on phone, tablet, desktop and watch in its true state | The award line is the page's own claim and was not verified here |
| Apple Human Interface Guidelines, tab bars, https://developer.apple.com/design/human-interface-guidelines/tab-bars | Platform guidance | Loaded | Rules seen on the page: use a tab bar to navigate, not to provide actions; do not disable or hide tab bar buttons even when content is unavailable, and explain why a section is empty; include short labels with the icons | Liquid Glass styling belongs to iOS chrome; do not paint it on web pages |
| Material Design 3, navigation bar guidelines, https://m3.material.io/components/navigation-bar/guidelines | Platform guidance | Loaded | Rules seen on the page: three to five destinations; mobile or tablet only; not for single tasks such as viewing one email; top-level destinations only | The expressive purple and blob shapes of the docs site itself |

## Measured (first viewport, 390x844)
| Site | Boxes | Largest / body | Families |
|---|---|---|---|
| Airbnb | 17 (16 pills: chips, badges, tab items) | 18/14 = 1.3x | Airbnb Cereal |
| Wikipedia mobile | 0 | 27/16 = 1.7x | Linux Libertine title, system sans |
| Bluesky | 28 | 24/16 = 1.5x | Inter |
| Google Flights | 6 (3 pills) | 36/14 = 2.6x | Google Sans, Roboto |
| Things | 0 | 20/20 = 1.0x (the wordmark is an image) | system sans |
| Apple HIG | 0 | 32/17 = 1.9x | SF Pro |
| Material 3 | 1 | 45/14 = 3.2x | Google Sans |

## Principles to take
- The first screen on a phone is the task: search, a form, or the content itself (Airbnb, Google Flights, Wikipedia). No hero, no marketing block, no onboarding deck.
- Primary navigation is a bottom bar with three to five labelled destinations, never actions (Apple, Material, Airbnb).
- Reading is the default content: 16px or more, a short measure, one display line (Wikipedia, Bluesky).
- Thumb reach: the main action or the persistent bar sits at the bottom (Bluesky, Airbnb's toast and tab bar).
- Few sizes, few faces: the first viewports here use 2 to 6 distinct text sizes and one family, sometimes with a separate display face.
- Real content at real size shows the product (Things' screenshots of the real app, Airbnb's photos). Device frames only where the device is the point.
- Empty or unavailable sections explain themselves rather than disappear (Apple).

## The category default to avoid
A desktop page squeezed to 390px: a hamburger with every destination hidden, a hero image and a headline before any task, a row of four tiny icon tabs without labels, cards inside cards, and modals for app install, cookies and sign-up stacked on first load (Google Maps and the Starbucks menu showed two of these in this run).

## Rejected after loading
Google Maps mobile web (an app-install dialog covers the map), Starbucks menu (a cookie dialog covers the first viewport), Mastodon explore at 390 (loaded and fine, left out because it is already in `saas-app.md`).

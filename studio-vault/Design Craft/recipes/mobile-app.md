# Recipe: mobile app (React Native)

Goal: each screen opens on the user's task and feels native on its platform.

## Procedure
1. Job: in `DESIGN.md`, the 3 to 5 top-level destinations and each screen's one task.
2. References: `../references/mobile-app.md` plus shipped apps doing the same job, viewed at 390 wide; take and ignore per reference.
3. Composition (`../techniques/app-mobile-ux-and-microcopy.md`): the task or content is the first screen, no onboarding deck; a labelled bottom bar for destinations, never actions; the main action in thumb reach; boxes only for pickable items.
4. Stack, below.
5. Verify beside two references at phone and tablet sizes: 44pt or 48dp targets, text at 200%, Reduce Motion (`useReducedMotion`) and Reduce Transparency, text 4.5:1, the cue that identifies a control 3:1 (SC 1.4.11 does not require a border).

## Stack
- Expo SDK 58 (expo/expo), New Architecture only.
- Reanimated 4 and Gesture Handler.
- react-native-skia 3.x for drawing (unscoped from wcandillon/react-native-skia; @shopify stopped at 2.14.0).
- Styling: NativeWind, Uniwind (Tailwind v4, newer) or Unistyles 3 (license unconfirmed).
- Components: react-native-reusables.
iOS owns Liquid Glass chrome, Android Material 3 Expressive; share screens and tokens.

## Avoid
Moti for new work (dormant, no commits in 12 months; Reanimated 4 covers most of it).

## Other platforms
Flutter: Forui (license unconfirmed) or flutter-shadcn-ui with FlexColorScheme (license unconfirmed, one maintainer). Compose: Haze, Compose Unstyled. Desktop: Tauri 2 or Electron; Electrobun is young (two active authors).

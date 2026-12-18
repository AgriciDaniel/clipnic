# Point of View and Three Directions (Gate 3)

Input: `design-proof/01-brief.md`, `design-proof/02-references.md`, and the reference screenshots. Do not touch production files yet.

## 1. Point of view
Write at the top of `design-proof/03-direction.md`:
- This page is {what} and is not {what}. One sentence.
- The first screen is carried by {the single image or object from the imagery plan}.
- Left out on purpose: {features, sections, decoration}, and why.

## 2. Three directions, rendered
Build the first screen only, three times: `design-proof/directions/a/index.html`, `b/`, `c/`. An image-led direction may be an image file instead. Use the brief's real copy and the planned image, or a stand-in of the same kind and crop marked as a stand-in.
- They differ on at least three of: layout structure, type, color and ground, imagery medium, density. One layout in three palettes counts as one direction.
- Each draws on named references from `02-references.md`; state which principle it takes from which.
- None may be one of the defaults named in the brief's templated-risk section.

Capture each: `design-brain verify-ui design-proof/directions/a --out design-proof/directions/a/shot` (then `b`, `c`).

## 3. Choose by comparison
Open the three desktop screenshots beside the reference screenshots. In `03-direction.md`, for each direction:
- What you see first, and where it holds up against its closest reference and where it falls short. Describe the screenshot, not your intent.
- How well it serves the one job.

Pick one, or combine named parts and say which. If a human is available, show them the three screenshots and record their pick instead. Keep the two losers and their screenshots.

## Proof
- `03-direction.md` holds the point of view, three entries, and the choice.
- `design-proof/directions/{a,b,c}/shot/desktop-1440x900.png` exist and visibly differ in structure, not only color.
- Fails if any direction exists only as prose.

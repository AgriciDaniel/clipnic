---
name: db-critique
description: Run a blind, reference-anchored visual design critique using Design Craft boards D1 to D9 and critic_pack.py before shipping a UI screen or programmatic video render.
category: design-craft
engine: all
---

# Design Craft: Blind Critique (`db-critique`)

Use `studio-vault/scripts/design_minds.py` (38 Design Mind dossiers in `Design Craft/minds/`) and `studio-vault/scripts/critic_pack.py` to run isolated, reference-anchored visual reviews.

## Advisory Boards (`D1` to `D9`)

Load any board via `python3 studio-vault/scripts/design_minds.py --board D1` (or `clipnic design board --id D1` / MCP `studio_design_board`):

- `D1` Interface Craft and Motion (Rauno Freiberg, Emil Kowalski, Josh Comeau, Jhey Tompkins, Karri Saarinen)
- `D2` Web Platform, Systems and Access (Una Kravets, Adam Argyle, Brad Frost, Nathan Curtis, Sara Soueidan)
- `D3` Visual Taste and Product Judgment (Steve Schoger, Adam Wathan, Karri Saarinen, Dieter Rams, Don Norman)
- `D4` AI-Native Design and Prompting (Ryo Lu, Jordan Singer, Jenny Wen, Paul Bakaus, Rauno Freiberg)
- `D5` Dashboards and Data (Edward Tufte, Stephen Few, Mike Bostock, Amelia Wattenberger, Steve Schoger)
- `D6` Type and Brand (Erik Spiekermann, Tobias Frere-Jones, Rasmus Andersson, Matthew Butterick, Michael Bierut)
- `D7` Apps, Mobile and Product UX (Luke Wroblewski, Julie Zhuo, Ken Kocienda, Liam Spradlin, Katie Dill)
- `D8` Creative and Experiential Web (Bruno Simon, Jhey Tompkins, Shu Ding, Nadieh Bremer, Josh Comeau)
- `D9` Designing AI Products (Joel Lewenstein, Meaghan Choi, John Maeda, Jenny Wen, Amelia Wattenberger)

## Blind Critique Loop

1. Keep 3 or more real shipped reference screenshots outside the repo (`~/.cache/design-brain/critic-references/<category>/`).
2. Pack build and reference images with stripped metadata: `python3 studio-vault/scripts/critic_pack.py pack --target <url-or-dir> --category <cat> --brief brief.txt --seed 7`.
3. Run isolated `forced-choice run-1`, `forced-choice run-2`, and `full` passes against `Design Craft/prompts/05-separate-critic.md` and `Design Craft/SLOP-BANLIST.md`. Judge pixels only; never inspect hashes, file sizes, or filenames.
4. Score with `python3 studio-vault/scripts/critic_pack.py score --key <key> --answer run1.json --answer run2.json --answer full.json` and persist the result via `clipnic critic submit --slug <slug> --status ship|revise|reject --reviewer "Lens (Visual Design Critic)"`.

A clean, competent, generic screen or video contact sheet is a `revise` or `reject`, never an automatic `ship`.

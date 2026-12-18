//! Workspace Library views:
//! - [`render_ai_team_view`]: Unified Brain & Team Hub opening on the AI Team specialists tab
//!   with real portrait thumbnails, Linked Skills / Brains / Peer Reviewers, Soul & Agent
//!   contracts, and 60fps interactive Knowledge Graph.
//! - [`render_library_view`]: Unified Brain & Team Hub opening on Wiki & Brains or Skills
//!   with Brainstein v3 health badge, clickable `[[wikilinks]]`, Backlinks, and 32-step Back stack.
//! - [`render_workflows_view`]: Unified Brain & Team Hub opening on `WF-001`..`WF-029`
//!   (27 active studio playbooks) with one-click launch and Knowledge Graph cross-linking.
//! - [`render_components_21st_view`]: live `EngineRouter` recommender, native Rust
//!   `FFrames` and React `Remotion v4 + 21st.dev` preflight & scaffold cards, and
//!   the 5-category `21st.dev/community/video` catalog with license notice.

mod ai_team;
mod graph_canvas;
mod knowledge;
mod motion_engines;
mod workflows;

pub use ai_team::render_ai_team_view;
pub use knowledge::render_library_view;
pub use motion_engines::render_components_21st_view;
pub use workflows::render_workflows_view;

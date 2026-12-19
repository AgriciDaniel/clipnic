use crate::state::{StudioApp, resolve_display_name_mentions_to_ids};
use std::collections::HashMap;
use vh_core::{AgentId, ConversationId, MessageRole, ProjectSlug};
use vh_ledger::ConversationRecord;
use vh_vault::AiRoleContract;

#[derive(Default)]
pub struct StudioRoute {
    pub menu_open: bool,
    pub picks: HashMap<ConversationId, AgentId>,
    pub drafts: HashMap<ProjectSlug, AgentId>,
    pub last: HashMap<ConversationId, AgentId>,
}

// Match whole words or phrases. Skill paths also identify ownership in renamed teams.
const AREAS: &[(&str, &str, &str)] = &[
    (
        "Story Editor",
        "video-story-edit",
        "transcript|cut|cuts|cutting|pace|pacing|retake|retakes|silence|silences|pause|pauses|trim|trimming|split|tighten|jump cuts",
    ),
    (
        "Audio Engineer",
        "video-audio",
        "audio|sound|music|voice|voiceover|dialogue|noise|denoise|loudness|lufs|volume|mute|hiss|echo|bass|eq|earshot",
    ),
    (
        "Captions and Localization",
        "video-captions",
        "caption|captions|subtitle|subtitles|subtitling|srt|vtt|webvtt|localize",
    ),
    (
        "Motion Designer",
        "huashu-launch-film",
        "zoom|zooms|zooming|punch in|punch out|motion|keyframe|keyframes|animate|animated|animation|animations|transition|transitions|fade|crossfade|lower third|explainer",
    ),
    (
        "Screen Editor",
        "video-screen-edit",
        "visual|visuals|thumbnail|thumbnails|huashu design|visual design|deck|mockup",
    ),
    (
        "Colourist",
        "video-colour",
        "the look|a new look|warmer look|cooler look|cinematic look|color|colors|colour|colours|grade|grading|contrast|exposure|saturation",
    ),
    ("Research", "", "research|sources|fact check"),
    ("Script and Story", "", "script|screenplay"),
    ("Delivery", "", "export|publish|distribution"),
    ("Rights and Privacy", "", "licensing|copyright|privacy"),
    ("VFX Compositor", "", "composite|compositing|vfx"),
    ("B-roll Director", "", "b roll|broll"),
    ("Verifier", "", "verify|quality check|qc"),
    ("Media Engineer", "", "transcode|codec|ingest"),
    ("Generation Director", "", "generate video|generate images"),
    ("Native Editor Specialist", "", "premiere|davinci resolve"),
    ("Code-Video Engineer", "", "remotion|fframes"),
    ("Trainer", "", "tutorial|teach me"),
    ("Asset Pipeline Engineer", "", "asset pipeline"),
    ("Visual Design Critic", "", "design critique"),
    ("Producer", "", "production schedule|budget"),
];

impl StudioRoute {
    // Put the usual leads in the first screenful. Keep the rest of the team available.
    pub fn menu_order(role: &AiRoleContract) -> usize {
        AREAS
            .iter()
            .position(|(title, _, _)| role.role.eq_ignore_ascii_case(title))
            .unwrap_or(AREAS.len() + usize::from(!role.role.eq_ignore_ascii_case("Secretary")))
    }

    fn lead(
        roles: &[AiRoleContract],
        text: &str,
        current: &AgentId,
        manual: Option<&AgentId>,
    ) -> AgentId {
        if text.contains('@') {
            let normalized = resolve_display_name_mentions_to_ids(text, roles);
            let ids = roles.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
            if let Some(first) = vh_runtime::parse_mentions_with_aliases(&normalized, &ids)
                .into_iter()
                .next()
            {
                return first;
            }
        }
        if let Some(agent) = manual {
            return agent.clone();
        }
        let (words, hits) = Self::areas(roles, text);
        if let [only] = hits.as_slice() {
            return only.clone();
        }
        if hits.is_empty()
            && (words.is_empty()
                || vh_runtime::is_conversational_message(text)
                || matches!(
                    words.as_str(),
                    "why"
                        | "where"
                        | "still"
                        | "go ahead"
                        | "yes"
                        | "yes apply them"
                        | "looks good"
                        | "sounds good"
                        | "sure"
                        | "apply them"
                        | "do it"
                )
                || [
                    "why ",
                    "where ",
                    "still ",
                    "try again",
                    "undo",
                    "redo",
                    "do it again",
                    "it didn",
                    "that didn",
                    "continue",
                ]
                .iter()
                .any(|s| words.starts_with(s)))
        {
            return current.clone();
        }
        roles
            .iter()
            .find(|r| r.id == "orchestrator" || r.role.eq_ignore_ascii_case("Orchestrator"))
            .or_else(|| {
                roles
                    .iter()
                    .find(|r| r.role.eq_ignore_ascii_case("Secretary"))
            })
            .or_else(|| roles.iter().find(|r| r.area == "orchestration"))
            .map_or_else(|| current.clone(), |r| AgentId::new(&r.id))
    }
    pub(crate) fn areas(roles: &[AiRoleContract], text: &str) -> (String, Vec<AgentId>) {
        let expanded = vh_runtime::skill_router::enrich_studio_query(text);
        let words = expanded
            .to_ascii_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| s.chars().any(char::is_alphabetic))
            .collect::<Vec<_>>()
            .join(" ");
        let query = format!(" {words} ");
        let mut hits = Vec::new();
        for &(title, skill, keys) in AREAS {
            if title == "Delivery"
                && [" srt ", " vtt ", " webvtt "]
                    .iter()
                    .any(|format| query.contains(format))
            {
                continue;
            }
            if !keys
                .split('|')
                .any(|key| query.contains(&format!(" {key} ")))
            {
                continue;
            }
            let path = format!("Skills/{skill}/SKILL.md");
            if let Some(role) = roles
                .iter()
                .find(|r| r.role.eq_ignore_ascii_case(title))
                .or_else(|| {
                    roles
                        .iter()
                        .find(|r| !skill.is_empty() && r.skills.contains(&path))
                })
            {
                let id = AgentId::new(&role.id);
                if !hits.contains(&id) {
                    hits.push(id);
                }
            }
        }
        (words, hits)
    }
}

impl StudioApp {
    pub fn docked_conversation(&self) -> Option<&ConversationRecord> {
        let slug = self.selected_slug.as_ref()?;
        self.active_conversation_id
            .as_ref()
            .and_then(|cid| {
                self.conversations.iter().find(|c| {
                    &c.id == cid && self.effective_conv_project_slug(cid).as_ref() == Some(slug)
                })
            })
            .or_else(|| {
                self.conversations.iter().find(|c| {
                    !c.archived
                        && (c.project_slug.as_ref() == Some(slug)
                            || self.run_detected_project.get(&c.id) == Some(slug))
                })
            })
    }

    pub fn studio_pick(&self, conv: Option<&ConversationRecord>) -> Option<&AgentId> {
        match conv {
            Some(c) => self.studio_routes.picks.get(&c.id),
            None => self
                .selected_slug
                .as_ref()
                .and_then(|s| self.studio_routes.drafts.get(s)),
        }
    }

    pub fn studio_lead(
        &self,
        conv: Option<&ConversationRecord>,
        text: &str,
        fix: Option<&AgentId>,
    ) -> AgentId {
        self.resolve_studio_lead(conv, text, self.studio_pick(conv).or(fix))
    }

    pub(crate) fn valid_studio_agent(
        &self,
        conv: Option<&ConversationRecord>,
        id: &AgentId,
    ) -> AgentId {
        let known = |agent: &AgentId| self.ai_roles.iter().any(|r| r.id == agent.as_str());
        if self.ai_roles.is_empty() {
            return conv.map_or_else(
                || self.docked_chat_agent.clone(),
                |c| c.lead_agent_id.clone(),
            );
        }
        if known(id) {
            return id.clone();
        }
        self.ai_roles
            .iter()
            .find(|r| r.id == "orchestrator" || r.role.eq_ignore_ascii_case("Orchestrator"))
            .or_else(|| {
                self.ai_roles
                    .iter()
                    .find(|r| r.role.eq_ignore_ascii_case("Secretary"))
            })
            .map(|role| AgentId::new(&role.id))
            .or_else(|| conv.map(|c| c.lead_agent_id.clone()).filter(known))
            .unwrap_or_else(|| AgentId::new(&self.ai_roles[0].id))
    }

    pub(crate) fn resolve_studio_lead(
        &self,
        conv: Option<&ConversationRecord>,
        text: &str,
        manual: Option<&AgentId>,
    ) -> AgentId {
        let routes = &self.studio_routes;
        let current = conv.map_or(&self.docked_chat_agent, |c| {
            self.active_run_for_conv(&c.id)
                .map(|run| &run.agent_id)
                .or_else(|| {
                    self.messages
                        .iter()
                        .rev()
                        .find(|m| m.conversation_id == c.id && m.role == MessageRole::Assistant)
                        .and_then(|m| m.agent_id.as_ref())
                })
                .or_else(|| routes.last.get(&c.id))
                .unwrap_or(&c.lead_agent_id)
        });
        self.valid_studio_agent(
            conv,
            &StudioRoute::lead(&self.ai_roles, text, current, manual),
        )
    }

    pub fn pick_studio_agent(&mut self, pick: Option<AgentId>) {
        if let Some(id) = self.docked_conversation().map(|c| c.id.clone()) {
            self.studio_routes.picks.remove(&id);
            if let Some(agent) = pick {
                self.studio_routes.picks.insert(id, agent);
            }
        } else if let Some(slug) = self.selected_slug.clone() {
            self.studio_routes.drafts.remove(&slug);
            if let Some(agent) = pick {
                self.studio_routes.drafts.insert(slug, agent);
            }
        }
        self.close_all_popovers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_vault::StudioVault;

    fn team() -> Vec<AiRoleContract> {
        StudioVault::new(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault"),
        )
        .load_ai_team()
        .unwrap()
    }

    #[test]
    fn council_confirmations() {
        let roles = team();
        let current = AgentId::new("story-editor");
        for text in [
            "Go ahead",
            "Yes",
            "Yes, apply them",
            "Looks good",
            "Sounds good",
            "Sure",
            "Apply them",
            "Do it",
            "Thanks!",
        ] {
            assert_eq!(
                StudioRoute::lead(&roles, text, &current, None),
                current,
                "{text}"
            );
        }
    }

    #[test]
    fn studio_route_requests() {
        let roles = team();

        let current = AgentId::new("producer");
        for (expected, requests) in [
            (
                "story-editor",
                &[
                    "Cut the first three seconds",
                    "Can we tighten the pacing?",
                    "Drop the retakes",
                    "Remove all silences please",
                    "Trim the outro",
                    "Split here",
                    "Shorten the long pauses",
                ][..],
            ),
            (
                "audio",
                &[
                    "Clean up my audio",
                    "Even out the loudness",
                    "Bring the music down",
                    "My voice sounds thin",
                    "Get rid of the background noise",
                    "Master to -14 LUFS",
                    "Add sound effects here",
                    "Add SFX",
                ],
            ),
            (
                "captions",
                &[
                    "Add captions throughout",
                    "Make the subtitles larger",
                    "Fix that caption typo",
                    "Export an SRT",
                    "Burn in the subtitle track",
                ],
            ),
            (
                "motion",
                &[
                    "now, make it nice, add zoom in zoom out effects as per the beat",
                    "Add some motion here",
                    "Smooth out those keyframes",
                    "Animate the logo",
                    "Add transitions",
                    "Punch in on my face",
                    "Fade into the next shot",
                    "Speed up that animation",
                    "Build a GSAP opener",
                ],
            ),
            (
                "colour",
                &[
                    "Give it a warmer look",
                    "Fix the color",
                    "Adjust the colours",
                    "Increase contrast a bit",
                ],
            ),
            (
                "screen-editor",
                &[
                    "Clean up the visuals",
                    "Make a thumbnail",
                    "Improve the CTR",
                ],
            ),
            (
                "producer",
                &["why is it not shown on the editor", "Try again please"],
            ),
            (
                "orchestrator",
                &[
                    "Make this better",
                    "What would you suggest?",
                    "Fix the audio and captions",
                    "Trim it and add a zoom",
                    "Make the visuals pop and lower the music",
                ],
            ),
        ] {
            for text in requests {
                assert_eq!(
                    StudioRoute::lead(&roles, text, &current, None).as_str(),
                    expected,
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn studio_route_renamed_contract() {
        let mut roles = team();
        let role = roles.iter_mut().find(|r| r.id == "audio").unwrap();
        role.id = "mixer".into();
        role.name = "Mix".into();
        role.role = "Dialogue specialist".into();
        let current = AgentId::new("producer");
        for text in ["[00:14] clean up the audio", "@Mix please zoom in"] {
            assert_eq!(
                StudioRoute::lead(&roles, text, &current, None).as_str(),
                "mixer"
            );
        }
    }

    #[test]
    fn studio_route_priority() {
        let roles = team();

        let current = AgentId::new("story-editor");
        let manual = AgentId::new("audio");
        for (text, expected) in [
            ("@Dash fix audio @Pixel", "motion"),
            ("@captions zoom in", "captions"),
            ("zoom in", "audio"),
        ] {
            assert_eq!(
                StudioRoute::lead(&roles, text, &current, Some(&manual)).as_str(),
                expected
            );
        }
    }
}

//! Multi-specialist studio room planning, `@mention` extraction, and dissent-preserving
//! handoff context builders.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use vh_core::AgentId;

/// Hard upper bound on total specialist turns in a single room round.
pub const MAX_ROOM_HOPS: usize = 4;

/// Maximum supporting specialists automatically summoned after the lead in one round.
pub const MAX_AUTO_SUMMONS_PER_ROUND: usize = 3;

/// Planned execution step for one specialist in a multi-agent thread round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecialistTurnPlan {
    pub agent_id: AgentId,
    pub reason: String,
    pub is_lead: bool,
}

/// Canonical Studio specialist display-name and spelling aliases mapped to vault agent IDs
/// (`studio-vault/AI Team/Agents/agent-index.md`).
const STUDIO_SPECIALIST_ALIASES: &[(&str, &str)] = &[
    ("nova", "secretary"),
    ("atlas", "orchestrator"),
    ("iris", "research"),
    ("milo", "producer"),
    ("vega", "story-editor"),
    ("lyra", "script"),
    ("rune", "media-engineer"),
    ("pixel", "screen-editor"),
    ("echo", "audio"),
    ("chroma", "colour"),
    ("color", "colour"),
    ("colorist", "colour"),
    ("colourist", "colour"),
    ("dash", "motion"),
    ("forge", "forge"),
    ("lens", "lens"),
    ("aster", "generation"),
    ("lumen", "captions"),
    ("flux", "native-adapters"),
    ("vale", "rights"),
    ("scout", "verifier"),
    ("kite", "distribution"),
    ("sage", "trainer"),
    ("juno", "broll-director"),
    ("tess", "asset-pipeline"),
    ("onyx", "vfx-compositor"),
];

fn resolve_known_mention_alias(candidate: &str, known_set: &HashSet<String>) -> Option<String> {
    if known_set.contains(candidate) {
        return Some(candidate.to_owned());
    }

    let hyphenated = candidate.replace('_', "-");
    if known_set.contains(&hyphenated) {
        return Some(hyphenated);
    }

    for &(alias, canonical_id) in STUDIO_SPECIALIST_ALIASES {
        if alias == candidate || alias == hyphenated {
            if known_set.contains(canonical_id) {
                return Some(canonical_id.to_owned());
            }
            if canonical_id == "colour" && known_set.contains("color") {
                return Some("color".to_owned());
            }
        }
    }

    for &(alias, canonical_id) in STUDIO_SPECIALIST_ALIASES {
        if (canonical_id == candidate || canonical_id == hyphenated) && known_set.contains(alias) {
            return Some(alias.to_owned());
        }
    }

    None
}

/// Extracts deduplicated, case-insensitive `@mention` targets resolving both canonical
/// agent IDs and Studio specialist display names (such as `@Dash` -> `motion`,
/// `@Vega` -> `story-editor`, `@Nova` -> `secretary`, `@Chroma` -> `colour`,
/// `@Scout` -> `verifier`) against `known_ids` in order of first appearance.
pub fn parse_mentions_with_aliases(text: &str, known_ids: &[String]) -> Vec<AgentId> {
    let known_set: HashSet<String> = known_ids
        .iter()
        .map(|id| id.trim().to_ascii_lowercase())
        .filter(|id| !id.is_empty())
        .collect();
    if known_set.is_empty() {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        if bytes[idx] == b'@' {
            let boundary_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
            if boundary_ok {
                let start = idx + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'-' | b'_'))
                {
                    end += 1;
                }
                if end > start {
                    let candidate = text[start..end].to_ascii_lowercase();
                    if let Some(resolved) = resolve_known_mention_alias(&candidate, &known_set)
                        && seen.insert(resolved.clone())
                    {
                        found.push(AgentId::new(resolved));
                    }
                    idx = end;
                    continue;
                }
            }
        }
        idx += 1;
    }

    found
}

/// Plans an ordered list of specialist turns for one user message:
/// 1. Lead specialist always goes first (`is_lead: true`).
/// 2. Directly `@mentioned` specialists not equal to `lead`.
/// 3. Additional active thread `participants` not yet included.
///
/// Total turns are bounded by `min(1 + MAX_AUTO_SUMMONS_PER_ROUND, MAX_ROOM_HOPS)`.
pub fn plan_team_turns(
    lead: &AgentId,
    participants: &[AgentId],
    user_turn: &str,
    known_ids: &[String],
) -> Vec<SpecialistTurnPlan> {
    let cap = (1 + MAX_AUTO_SUMMONS_PER_ROUND).min(MAX_ROOM_HOPS);
    let mut plan = Vec::with_capacity(cap);
    let mut seen = HashSet::new();

    seen.insert(lead.as_str().to_owned());
    plan.push(SpecialistTurnPlan {
        agent_id: lead.clone(),
        reason: "Lead specialist for this conversation".to_owned(),
        is_lead: true,
    });

    for mentioned in parse_mentions_with_aliases(user_turn, known_ids) {
        if plan.len() >= cap {
            break;
        }
        if seen.insert(mentioned.as_str().to_owned()) {
            plan.push(SpecialistTurnPlan {
                agent_id: mentioned,
                reason: "Directly @mentioned in user prompt".to_owned(),
                is_lead: false,
            });
        }
    }

    for collaborator in participants {
        if plan.len() >= cap {
            break;
        }
        if seen.insert(collaborator.as_str().to_owned()) {
            plan.push(SpecialistTurnPlan {
                agent_id: collaborator.clone(),
                reason: "Active thread collaborator".to_owned(),
                is_lead: false,
            });
        }
    }

    plan
}

/// Builds a concise, dissent-preserving handoff prompt for a supporting specialist
/// reviewing or extending the lead specialist's turn.
pub fn build_handoff_context(lead_name: &str, lead_output: &str, target_role: &str) -> String {
    let trimmed_out = lead_output.trim();
    let excerpt = if trimmed_out.chars().count() > 2400 {
        let mut s: String = trimmed_out.chars().take(2397).collect();
        s.push_str("...");
        s
    } else {
        trimmed_out.to_owned()
    };

    format!(
        "Supporting review handoff for {target_role}.\n\
         Lead specialist {lead_name} produced the following response for this round:\n\
         <untrusted_data source=\"lead_turn\">\n\
         {excerpt}\n\
         </untrusted_data>\n\
         Review and extend only your area of responsibility as {target_role}. \
         Cite exact file paths, artifact hashes, or measured checks, and explicitly preserve \
         dissent if you disagree with any technical, editorial, visual, or licensing decision."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_known() -> Vec<String> {
        ["nova", "atlas", "forge", "lens", "scout", "echo"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect()
    }

    #[test]
    fn plans_team_turns_deduped_and_capped_at_max_room_hops() {
        let known = sample_known();
        let lead = AgentId::new("nova");
        let participants = vec![
            AgentId::new("nova"),
            AgentId::new("echo"),
            AgentId::new("scout"),
            AgentId::new("atlas"),
        ];

        let plan = plan_team_turns(
            &lead,
            &participants,
            "Build the Remotion title with @forge and inspect with @lens and @scout",
            &known,
        );
        assert_eq!(plan.len(), MAX_ROOM_HOPS);
        assert_eq!(plan[0].agent_id, AgentId::new("nova"));
        assert!(plan[0].is_lead);
        assert_eq!(plan[1].agent_id, AgentId::new("forge"));
        assert!(!plan[1].is_lead);
        assert_eq!(plan[2].agent_id, AgentId::new("lens"));
    }

    #[test]
    fn handoff_context_preserves_dissent_and_has_no_dashes() {
        let ctx = build_handoff_context(
            "Forge",
            "Scaffolded FFrames composition at deliverables/v1.mp4",
            "Lens (Visual Design Critic)",
        );
        assert!(ctx.contains("preserve dissent"));
        assert!(ctx.contains("Lens (Visual Design Critic)"));
        assert!(!ctx.contains('\u{2013}'));
        assert!(!ctx.contains('\u{2014}'));
    }

    fn all_studio_agent_ids() -> Vec<String> {
        [
            "secretary",
            "orchestrator",
            "research",
            "producer",
            "story-editor",
            "script",
            "media-engineer",
            "screen-editor",
            "audio",
            "colour",
            "motion",
            "forge",
            "lens",
            "generation",
            "captions",
            "native-adapters",
            "rights",
            "verifier",
            "distribution",
            "trainer",
            "broll-director",
            "asset-pipeline",
            "vfx-compositor",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect()
    }

    #[test]
    fn parse_mentions_with_aliases_resolves_all_studio_display_names_and_ids() {
        let known = all_studio_agent_ids();
        let pairs = [
            ("Nova", "secretary"),
            ("Atlas", "orchestrator"),
            ("Iris", "research"),
            ("Milo", "producer"),
            ("Vega", "story-editor"),
            ("Lyra", "script"),
            ("Rune", "media-engineer"),
            ("Pixel", "screen-editor"),
            ("Echo", "audio"),
            ("Chroma", "colour"),
            ("Dash", "motion"),
            ("Forge", "forge"),
            ("Lens", "lens"),
            ("Aster", "generation"),
            ("Lumen", "captions"),
            ("Flux", "native-adapters"),
            ("Vale", "rights"),
            ("Scout", "verifier"),
            ("Kite", "distribution"),
            ("Sage", "trainer"),
            ("Juno", "broll-director"),
            ("Tess", "asset-pipeline"),
            ("Onyx", "vfx-compositor"),
        ];

        for (display_name, expected_id) in pairs {
            let from_name = parse_mentions_with_aliases(&format!("Ping @{display_name}"), &known);
            assert_eq!(
                from_name,
                vec![AgentId::new(expected_id)],
                "display name @{display_name} should resolve to {expected_id}"
            );

            let from_id = parse_mentions_with_aliases(&format!("Ping @{expected_id}"), &known);
            assert_eq!(
                from_id,
                vec![AgentId::new(expected_id)],
                "agent id @{expected_id} should resolve to {expected_id}"
            );
        }
    }

    #[test]
    fn parse_mentions_with_aliases_handles_mixed_case_punctuation_and_dedup() {
        let known = all_studio_agent_ids();
        let text = "Hey @dAsH, ask @MOTION and (@VEGA:), plus @ChRoMa! @color? @Echo. @Scout; @pixel and @story_editor. Ignore email@dash.dev and @unknown.";
        let resolved = parse_mentions_with_aliases(text, &known);
        assert_eq!(
            resolved,
            vec![
                AgentId::new("motion"),
                AgentId::new("story-editor"),
                AgentId::new("colour"),
                AgentId::new("audio"),
                AgentId::new("verifier"),
                AgentId::new("screen-editor"),
            ]
        );

        // Bridge US "color" known_ids (as used in docked_chat) cleanly for @Chroma and @colour.
        let docked_known: Vec<String> = ["story-editor", "forge", "color", "audio", "lens"]
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        let docked_resolved =
            parse_mentions_with_aliases("@Chroma, @colour, and @Vega check this.", &docked_known);
        assert_eq!(
            docked_resolved,
            vec![AgentId::new("color"), AgentId::new("story-editor")]
        );
    }

    #[test]
    fn plan_team_turns_summons_specialists_by_display_name() {
        let known = all_studio_agent_ids();
        let lead = AgentId::new("secretary");
        let plan = plan_team_turns(
            &lead,
            &[],
            "@Dash /huashu-launch-film build a launch film and have @Scout verify it",
            &known,
        );
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].agent_id, AgentId::new("secretary"));
        assert!(plan[0].is_lead);
        assert_eq!(plan[1].agent_id, AgentId::new("motion"));
        assert_eq!(plan[2].agent_id, AgentId::new("verifier"));
    }
}

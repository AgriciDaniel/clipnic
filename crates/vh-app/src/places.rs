//! The three places a person works in (Projects, Studio, Settings) and the older screens
//! that left the sidebar and top bar. Older screens stay reachable from the command palette
//! under "Older screens" until Daniel decides which to delete.

use crate::state::{FilmTab, NavSection, StudioApp};
use gpui_kit::{Context, Window};

/// Sidebar order. Nothing else appears in the sidebar.
pub const SIDEBAR_PLACES: [NavSection; 3] =
    [NavSection::Projects, NavSection::Studio, NavSection::Settings];

/// The section the app opens on.
pub const START_PLACE: NavSection = NavSection::Projects;

/// A screen kept for now but no longer in the sidebar or top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OlderScreen {
    ProjectlessChat,
    MediaLibrary,
    Packaging,
    ShotDirector,
    AiTeam,
    NotesAndSkills,
    Workflows,
    MotionEngines,
    DesignReferences,
}

impl OlderScreen {
    pub const ALL: [Self; 9] = [
        Self::ProjectlessChat,
        Self::MediaLibrary,
        Self::Packaging,
        Self::ShotDirector,
        Self::AiTeam,
        Self::NotesAndSkills,
        Self::Workflows,
        Self::MotionEngines,
        Self::DesignReferences,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ProjectlessChat => "older-chat",
            Self::MediaLibrary => "older-media",
            Self::Packaging => "older-packaging",
            Self::ShotDirector => "older-shots",
            Self::AiTeam => "older-team",
            Self::NotesAndSkills => "older-notes",
            Self::Workflows => "older-workflows",
            Self::MotionEngines => "older-engines",
            Self::DesignReferences => "older-design",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::ProjectlessChat => "Chat without a project",
            Self::MediaLibrary => "Media library",
            Self::Packaging => "YouTube packaging",
            Self::ShotDirector => "Shot planner",
            Self::AiTeam => "AI team",
            Self::NotesAndSkills => "Notes and skills",
            Self::Workflows => "Workflows",
            Self::MotionEngines => "Motion tools",
            Self::DesignReferences => "Design references",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ProjectlessChat => "Ask the team something outside a video",
            Self::MediaLibrary => "All media of the open project, full screen",
            Self::Packaging => "Titles, thumbnail, chapters and description",
            Self::ShotDirector => "Plan shots, camera and look for the open project",
            Self::AiTeam => "Who is on the team and what each one does",
            Self::NotesAndSkills => "The team's notes and skills",
            Self::Workflows => "Step by step recipes the team follows",
            Self::MotionEngines => "Animation and motion graphics tools",
            Self::DesignReferences => "Open source design references and boards",
        }
    }

    pub fn icon_path(self) -> &'static str {
        match self {
            Self::ProjectlessChat => "icons/message-square.svg",
            Self::MediaLibrary | Self::ShotDirector => "icons/film.svg",
            Self::Packaging => "icons/download.svg",
            Self::AiTeam => "icons/sparkles.svg",
            Self::NotesAndSkills => "icons/book-open.svg",
            Self::Workflows => "icons/zap.svg",
            Self::MotionEngines => "icons/code.svg",
            Self::DesignReferences => "icons/eye.svg",
        }
    }

    /// Whether a palette query matches this screen.
    pub fn matches(self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        q.is_empty()
            || "older screens".contains(&q)
            || self.title().to_ascii_lowercase().contains(&q)
            || self.description().to_ascii_lowercase().contains(&q)
    }

    pub fn open(self, app: &mut StudioApp, window: &mut Window, cx: &mut Context<StudioApp>) {
        app.stop_playback_streams();
        app.close_all_popovers();
        match self {
            Self::ProjectlessChat => app.start_new_conversation(window, cx),
            Self::MediaLibrary => app.enter_studio_workbench(Some(FilmTab::Media)),
            Self::Packaging => app.enter_studio_workbench(Some(FilmTab::Packaging)),
            Self::ShotDirector => app.open_hybrid_director_panel(),
            Self::AiTeam => app.active_section = NavSection::AiTeam,
            Self::NotesAndSkills => app.active_section = NavSection::Library,
            Self::Workflows => app.active_section = NavSection::Workflows,
            Self::MotionEngines => app.active_section = NavSection::Components21st,
            Self::DesignReferences => app.active_section = NavSection::DesignCraft,
        }
    }
}

pub fn open_video(app: &mut StudioApp, slug: &vh_core::ProjectSlug, shots: bool) {
    app.close_all_popovers();
    app.final_check_open = false;
    if app.selected_slug.as_ref() != Some(slug) {
        app.request_video_open(slug, shots);
        return;
    }
    app.cancel_video_open();
    app.open_studio_for_project(slug, FilmTab::Review);
    app.inspector_open = true;
    app.inspector_tab = if shots {
        crate::state::InspectorTab::Director
    } else {
        crate::state::InspectorTab::Chat
    };
}

/// Opens one of the three places.
pub fn open_place(app: &mut StudioApp, place: NavSection) {
    app.cancel_video_open();
    app.close_all_popovers();
    app.final_check_open = false;
    if place == NavSection::Studio {
        app.enter_studio_workbench(Some(FilmTab::Review));
    } else {
        app.stop_playback_streams();
        app.active_section = place;
    }
}

/// Which sidebar place is lit for the current screen. Older screens light nothing.
pub fn active_place(app: &StudioApp) -> Option<NavSection> {
    match app.active_section {
        NavSection::Projects => Some(NavSection::Projects),
        NavSection::Settings => Some(NavSection::Settings),
        NavSection::Studio if app.film_tab == FilmTab::Review => Some(NavSection::Studio),
        _ => None,
    }
}

/// Words a person would not use. None of these may appear in the three places, the Final
/// Check sheet or the palette outside Settings.
#[cfg(test)]
pub const JARGON: [&str; 10] = [
    "Huashu", "Nuwa", "Darwin", "WF-", "EDL", "Gate", "MCP", "Remotion", "SLOP", "LUFS",
];

#[cfg(test)]
mod tests {
    use super::{JARGON, OlderScreen, SIDEBAR_PLACES};
    use crate::state::NavSection;

    #[test]
    fn sidebar_has_exactly_three_places_in_order() {
        assert_eq!(
            SIDEBAR_PLACES,
            [NavSection::Projects, NavSection::Studio, NavSection::Settings]
        );
    }

    #[test]
    fn older_screens_cover_every_removed_section_and_use_plain_words() {
        for screen in OlderScreen::ALL {
            for word in JARGON {
                assert!(!screen.title().contains(word), "{}", screen.title());
                assert!(!screen.description().contains(word), "{}", screen.description());
            }
            assert!(screen.matches("older screens"));
        }
        assert!(OlderScreen::Packaging.matches("thumbnail"));
        assert!(!OlderScreen::Packaging.matches("zzz"));
    }
}

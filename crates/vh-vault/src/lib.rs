pub mod conversations_md;
pub mod design_craft;
pub mod graph;
pub mod rag;

pub use conversations_md::{
    ConversationMarkdownSnapshot, ConversationMarkdownTurn, conversation_date_prefix,
    conversation_markdown_path, conversation_short_id, conversation_slug,
    render_conversation_markdown, sanitize_no_dashes, write_conversation_markdown_atomic,
};
pub use design_craft::{
    AgentLinks, DesignCraftRepoEntry, DesignMindSummary, load_all_agent_links, load_design_minds,
    load_unified_repo_catalog, scan_huashu_motion_music_tracks,
};
pub use graph::{
    EdgeKind, GraphBounds, GraphEdge, GraphLayout, GraphNeighborItem, GraphNeighborsResult,
    GraphNode, GraphPoint, HubNodeKind, LayoutNode, LinkGraph, LinkSymbolTable, NeighborDirection,
    SPATIAL_GRID_CELL_PX, SpatialGrid, extract_wikilink_targets, mask_protected_regions,
    rewrite_wikilinks, slugify_heading, strip_duplicate_h1_and_description,
};
pub use rag::{
    DEFAULT_MAX_CHARS, HARD_MAX_CHARS, INDEX_SCHEMA_STAMP, PackedRagContext, RagChunk, RagHit,
    RagIndex, RagQueryOptions, TrustTier, chunk_markdown_document, classify_trust_tier,
    default_rag_cache_dir, is_ignored_vault_rel_path, pack_hits, wrap_untrusted_data,
};

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;
use vh_core::fs::write_atomic;
use vh_core::{ArtifactHash, ClientRequestId, ConfinedPath, ProjectSlug};
use vh_ledger::{ArtifactRecord, ProjectRecord, ReviewRecord};

const FENCE_START: &str = "<!-- vh:human-notes:start -->";
const FENCE_END: &str = "<!-- vh:human-notes:end -->";

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("core path error: {0}")]
    Core(#[from] vh_core::CoreError),

    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("obsidian CAS conflict on {path}: expected hash {expected}, found {actual}")]
    CasConflict {
        path: PathBuf,
        expected: String,
        actual: String,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
struct AgentFrontmatter {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    avatar: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    brains: Vec<String>,
    #[serde(default)]
    reviewers: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct SkillFrontmatter {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    engine: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct NoteFrontmatter {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default, rename = "type")]
    note_type: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    updated: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRoleContract {
    pub id: String,
    pub name: String,
    pub role: String,
    pub area: String,
    pub role_dir: String,
    pub path: PathBuf,
    pub portrait_path: Option<PathBuf>,
    pub preview_line: String,
    pub markdown: String,
    pub soul_markdown: Option<String>,
    pub skills: Vec<String>,
    pub brains: Vec<String>,
    pub reviewers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioSkill {
    pub name: String,
    pub path: PathBuf,
    pub description: String,
    pub category: String,
    pub engine_scope: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioWorkflow {
    pub id: String,
    pub title: String,
    pub description: String,
    pub path: PathBuf,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainNoteEntry {
    pub rel_path: String,
    pub title: String,
    pub note_type: String,
    pub status: String,
    pub updated: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultHealthReport {
    pub has_codex: bool,
    pub has_hot_cache: bool,
    pub has_index: bool,
    pub has_source_ledger: bool,
    pub has_evals: bool,
    pub has_brain_mcp: bool,
    pub agent_count: usize,
    pub skill_count: usize,
    pub workflow_count: usize,
    pub wiki_note_count: usize,
    pub source_count: usize,
    pub broken_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultSearchHit {
    pub rel_path: String,
    pub title: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultFileEntry {
    pub category: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub is_leftover: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignRepoPick {
    pub category: String,
    pub name: String,
    pub repo_or_url: String,
    pub license: String,
    pub flags: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignBoardSummary {
    pub id: String,
    pub name: String,
    pub use_for: String,
    pub seats: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignDocEntry {
    pub kind: String,
    pub slug: String,
    pub title: String,
    pub rel_path: String,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesignSyncReport {
    pub copied_files: usize,
    pub minds_copied: usize,
    pub source_root: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAssetCard {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub category: String,
    pub title: String,
    pub prompt: Option<String>,
    pub model: Option<String>,
    pub resolution: Option<String>,
    pub duration_sec: Option<f64>,
    pub aspect_ratio: Option<String>,
    pub reference_assets: Vec<String>,
    pub size_bytes: u64,
}

/// Entry from the vault SFX library, optional user-installed `Mixkit` folder, or personal local sound-effects folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoundLibraryItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub group: String,
    pub source_kind: String,
    pub abs_path: PathBuf,
    pub license_url: String,
    pub tags: Vec<String>,
}

/// Persisted provenance and rights clearance record for a single project asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetRightsRecord {
    pub rel_path: String,
    pub status: String,
    pub basis: String,
    pub license: String,
    pub attribution: String,
    pub reviewer: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct StudioVault {
    root: PathBuf,
}

impl StudioVault {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn ledger_path(&self) -> PathBuf {
        self.root.join("_system").join("ledger.sqlite3")
    }

    pub fn project_dir(&self, slug: &ProjectSlug) -> PathBuf {
        self.root
            .join("Projects")
            .join("Active")
            .join(slug.as_str())
    }

    pub fn scaffold_project_dirs(&self, slug: &ProjectSlug) -> Result<PathBuf, VaultError> {
        let dir = self.project_dir(slug);
        for sub in [
            "inputs",
            "work",
            "deliverables",
            "reviews",
            "briefs",
            "sandboxes",
        ] {
            std::fs::create_dir_all(dir.join(sub))?;
        }
        Ok(dir)
    }

    /// Loads all AI Team role contracts from `AI Team/Agents/*/AGENT.md` with YAML frontmatter,
    /// companion `SOUL.md`, and resolved portrait images.
    pub fn load_ai_team(&self) -> Result<Vec<AiRoleContract>, VaultError> {
        let agents_root = self.root.join("AI Team").join("Agents");
        if !agents_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut roles = Vec::new();
        for entry in std::fs::read_dir(&agents_root)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                let agent_md = path.join("AGENT.md");
                if agent_md.is_file() {
                    let content = std::fs::read_to_string(&agent_md)?;
                    let fm: AgentFrontmatter = parse_frontmatter(&content).unwrap_or_default();
                    let role_dir = entry.file_name().to_string_lossy().into_owned();
                    let id = fm.id.unwrap_or_else(|| slugify_id(&role_dir));
                    let name = fm.name.unwrap_or_else(|| role_dir.clone());
                    let role = fm.role.unwrap_or_else(|| role_dir.clone());
                    let area = fm.area.unwrap_or_else(|| "studio".to_owned());
                    let preview_line = fm.description.unwrap_or_else(|| {
                        first_body_line(&content)
                            .unwrap_or_else(|| "AI Team specialist role".to_owned())
                    });
                    let soul_path = path.join("SOUL.md");
                    let soul_markdown = if soul_path.is_file() {
                        std::fs::read_to_string(&soul_path).ok()
                    } else {
                        None
                    };
                    let portrait_path = fm
                        .avatar
                        .as_deref()
                        .map(|rel| self.root.join(rel))
                        .filter(|p| p.is_file())
                        .or_else(|| {
                            let fallback = self
                                .root
                                .join("AI Team")
                                .join("Portraits")
                                .join(format!("{id}.png"));
                            fallback.is_file().then_some(fallback)
                        });
                    roles.push(AiRoleContract {
                        id,
                        name,
                        role,
                        area,
                        role_dir,
                        path: agent_md,
                        portrait_path,
                        preview_line,
                        markdown: content,
                        soul_markdown,
                        skills: fm.skills,
                        brains: fm.brains,
                        reviewers: fm.reviewers,
                    });
                }
            }
        }
        roles.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(roles)
    }

    /// Loads all production Skills from `studio-vault/Skills/*/SKILL.md`.
    pub fn load_skills(&self) -> Result<Vec<StudioSkill>, VaultError> {
        let skills_root = self.root.join("Skills");
        if !skills_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&skills_root)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                let skill_md = path.join("SKILL.md");
                if skill_md.is_file() {
                    let content = std::fs::read_to_string(&skill_md)?;
                    let fm: SkillFrontmatter = parse_frontmatter(&content).unwrap_or_default();
                    let dir_name = entry.file_name().to_string_lossy().into_owned();
                    let name = fm.name.unwrap_or(dir_name);
                    let description = fm.description.unwrap_or_else(|| {
                        first_body_line(&content)
                            .unwrap_or_else(|| "Studio production skill".to_owned())
                    });
                    let category = fm.category.unwrap_or_else(|| "production".to_owned());
                    let engine_scope = fm.engine.unwrap_or_else(|| "all".to_owned());
                    out.push(StudioSkill {
                        name,
                        path: skill_md,
                        description,
                        category,
                        engine_scope,
                        markdown: content,
                    });
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Loads studio production workflows from `studio-vault/Workflows/*.md`.
    pub fn load_workflows(&self) -> Result<Vec<StudioWorkflow>, VaultError> {
        let wf_root = self.root.join("Workflows");
        if !wf_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&wf_root)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file()
                || path
                    .extension()
                    .is_none_or(|e| !e.eq_ignore_ascii_case("md"))
            {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if stem.eq_ignore_ascii_case("catalog") || stem.eq_ignore_ascii_case("readme") {
                continue;
            }
            let content = std::fs::read_to_string(&path)?;
            let fm: NoteFrontmatter = parse_frontmatter(&content).unwrap_or_default();
            let title = fm.title.or(fm.name).unwrap_or_else(|| stem.clone());
            let description = fm
                .description
                .or_else(|| first_body_line(&content))
                .unwrap_or_else(|| "Studio workflow".to_owned());
            out.push(StudioWorkflow {
                id: stem,
                title,
                description,
                path,
                markdown: content,
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    /// Loads Brainstein knowledge notes from `studio-vault/wiki/**/*.md`.
    pub fn load_brain_notes(&self) -> Result<Vec<BrainNoteEntry>, VaultError> {
        let wiki_root = self.root.join("wiki");
        if !wiki_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        collect_markdown_recursive(&wiki_root, &self.root, &mut out)?;
        out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        Ok(out)
    }

    /// Computes Brainstein vault structure health and validates agent skill/brain path links.
    pub fn brain_health(&self) -> Result<VaultHealthReport, VaultError> {
        let agents = self.load_ai_team()?;
        let skills = self.load_skills()?;
        let workflows = self.load_workflows()?;
        let notes = self.load_brain_notes()?;

        let ledger_path = self.root.join("references").join("source-ledger.json");
        let source_count = if ledger_path.is_file() {
            std::fs::read_to_string(&ledger_path)
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|v| v.get("sources").and_then(|s| s.as_array()).map(Vec::len))
                .unwrap_or(0)
        } else {
            0
        };

        let mut broken = BTreeSet::new();
        for a in &agents {
            for rel in a.skills.iter().chain(a.brains.iter()) {
                if !self.root.join(rel).exists() {
                    broken.insert(format!("{}: missing {}", a.name, rel));
                }
            }
        }

        Ok(VaultHealthReport {
            has_codex: self.root.join("CODEX.md").is_file(),
            has_hot_cache: self.root.join("wiki").join("hot.md").is_file(),
            has_index: self.root.join("wiki").join("index.md").is_file(),
            has_source_ledger: ledger_path.is_file(),
            has_evals: self.root.join("evals").is_dir()
                || self.root.join("tests/eval_suite.json").is_file(),
            has_brain_mcp: self
                .root
                .join("scripts")
                .join("brain_mcp_server.py")
                .is_file(),
            agent_count: agents.len(),
            skill_count: skills.len(),
            workflow_count: workflows.len(),
            wiki_note_count: notes.len(),
            source_count,
            broken_paths: broken.into_iter().collect(),
        })
    }

    /// Searches markdown notes, skills, workflows, and agent contracts inside the vault safely.
    pub fn search_vault(
        &self,
        query: &str,
        scope: Option<&str>,
    ) -> Result<Vec<VaultSearchHit>, VaultError> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let search_roots: Vec<PathBuf> = match scope.unwrap_or("all") {
            "agents" => vec![self.root.join("AI Team").join("Agents")],
            "skills" => vec![self.root.join("Skills")],
            "workflows" => vec![self.root.join("Workflows")],
            "wiki" => vec![self.root.join("wiki")],
            "design" => vec![self.root.join("Design Craft")],
            _ => vec![
                self.root.join("wiki"),
                self.root.join("Skills"),
                self.root.join("Workflows"),
                self.root.join("Design Craft"),
                self.root.join("AI Team").join("Agents"),
                self.root.join("AI Team").join("Knowledge"),
            ],
        };

        let mut hits = Vec::new();
        for dir in search_roots {
            if !dir.is_dir() {
                continue;
            }
            search_dir_recursive(&dir, &self.root, &needle, &mut hits)?;
            if hits.len() >= 25 {
                break;
            }
        }
        hits.truncate(25);
        Ok(hits)
    }

    /// Reads compact hot cache + index context for Prompting Master Brain fixed prefix caching.
    pub fn fixed_context_summary(&self) -> String {
        let mut out = String::new();
        let hot = self.root.join("wiki").join("hot.md");
        if let Ok(raw) = std::fs::read_to_string(&hot) {
            out.push_str("=== Studio Vault Hot Cache ===\n");
            for line in raw.lines().take(55) {
                out.push_str(line);
                out.push('\n');
            }
            out.push('\n');
        }
        if let Ok(health) = self.brain_health() {
            let _ = writeln!(
                out,
                "Studio Vault inventory: {} specialists, {} skills, {} workflows, {} wiki notes, {} cited sources.",
                health.agent_count,
                health.skill_count,
                health.workflow_count,
                health.wiki_note_count,
                health.source_count
            );
        }
        out
    }

    /// Scans a project directory into grouped categories for the `Files` view and `Cleanup` tab.
    pub fn scan_project_files(
        &self,
        slug: &ProjectSlug,
    ) -> Result<Vec<VaultFileEntry>, VaultError> {
        let base = self.project_dir(slug);
        if !base.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let groups = [
            ("inputs", "Source & Inputs"),
            ("work", "Work & Stems"),
            ("deliverables", "Renders & Deliverables"),
            ("reviews", "Reviews & Evidence"),
            ("briefs", "Agent Briefs"),
            ("sandboxes", "Code-Video Sandboxes"),
        ];
        for (sub, cat) in groups {
            let dir = base.join(sub);
            if !dir.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_file() {
                    let fname = entry.file_name().to_string_lossy().into_owned();
                    let is_leftover = fname.starts_with(".vh-stage-")
                        || Path::new(&fname)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"));
                    out.push(VaultFileEntry {
                        category: if is_leftover {
                            "Leftovers".to_owned()
                        } else {
                            cat.to_owned()
                        },
                        rel_path: format!("{sub}/{fname}"),
                        size_bytes: meta.len(),
                        is_leftover,
                    });
                }
            }
        }
        for root_file in ["PROJECT.md", project_json_name(&base)] {
            let p = base.join(root_file);
            if let Ok(meta) = std::fs::metadata(&p) {
                out.push(VaultFileEntry {
                    category: "Metadata".to_owned(),
                    rel_path: root_file.to_owned(),
                    size_bytes: meta.len(),
                    is_leftover: false,
                });
            }
        }
        Ok(out)
    }

    /// Scans project media directories (`inputs/`, `deliverables/`, `ready ones/`, `work/`,
    /// nested `work/*/out/` up to depth 3, `reviews/`, `characters/`) into categorized
    /// `MediaAssetCard`s and cross-references `flow/shots.json` metadata when available.
    /// Rejects symlinks and bounds traversal depth and entry count.
    pub fn scan_project_media_bin(
        &self,
        slug: &ProjectSlug,
    ) -> Result<Vec<MediaAssetCard>, VaultError> {
        const MAX_WORK_NESTED_DEPTH: usize = 3;
        const MAX_MEDIA_BIN_ENTRIES: usize = 2_000;

        let base = self.project_dir(slug);
        if std::fs::symlink_metadata(&base)
            .map_or(true, |m| m.file_type().is_symlink() || !m.is_dir())
        {
            return Ok(Vec::new());
        }
        let Ok(canon_base) = std::fs::canonicalize(&base) else {
            return Ok(Vec::new());
        };

        let flow_shots = load_flow_shot_meta(&base);
        let mut out = Vec::new();
        let mut remaining_budget = MAX_MEDIA_BIN_ENTRIES;
        let scan_dirs = [
            "inputs",
            "deliverables",
            "ready ones",
            "work",
            "reviews",
            "characters",
        ];

        for sub in scan_dirs {
            if remaining_budget == 0 {
                break;
            }
            let dir = base.join(sub);
            if std::fs::symlink_metadata(&dir)
                .map_or(true, |m| m.file_type().is_symlink() || !m.is_dir())
            {
                continue;
            }
            let mut paths = Vec::new();
            collect_media_bin_files(
                &dir,
                sub == "work",
                false,
                0,
                MAX_WORK_NESTED_DEPTH,
                &mut remaining_budget,
                &canon_base,
                &mut paths,
            );
            paths.sort();

            for path in paths {
                let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if fname.starts_with('.') {
                    continue;
                }
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() || !meta.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                let is_video = matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm");
                let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp");
                let is_scene_doc = matches!(ext.as_str(), "json" | "md")
                    && (sub == "reviews" || fname.contains("scene") || fname.contains("shot"));
                let is_audio = matches!(ext.as_str(), "wav" | "mp3" | "m4a" | "flac");

                if !is_video && !is_image && !is_scene_doc && !is_audio && sub != "characters" {
                    continue;
                }

                let category = if sub == "characters" {
                    "Characters"
                } else if sub == "inputs" {
                    "Uploads"
                } else if sub == "reviews" || is_scene_doc {
                    "Scenes"
                } else if is_video {
                    "Videos"
                } else if is_image {
                    "Images"
                } else {
                    "Uploads"
                };

                let title = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(fname)
                    .replace(['-', '_'], " ");

                let rel_path = path.strip_prefix(&base).map_or_else(
                    |_| format!("{sub}/{fname}"),
                    |rel| rel.to_string_lossy().replace('\\', "/"),
                );
                let fname_lower = fname.to_ascii_lowercase();
                let matched_shot = flow_shots.iter().find(|shot| {
                    fname_lower.contains(&shot.shot_id_lower)
                        || shot.reference_assets.iter().any(|r| {
                            r.eq_ignore_ascii_case(&rel_path) || r.eq_ignore_ascii_case(fname)
                        })
                });

                out.push(MediaAssetCard {
                    rel_path,
                    abs_path: path,
                    category: category.to_owned(),
                    title,
                    prompt: matched_shot.and_then(|s| s.prompt.clone()),
                    model: matched_shot.and_then(|s| s.model.clone()),
                    resolution: None,
                    duration_sec: if is_video {
                        matched_shot.and_then(|s| s.duration_sec)
                    } else {
                        None
                    },
                    aspect_ratio: matched_shot.and_then(|s| s.aspect_ratio.clone()),
                    reference_assets: matched_shot
                        .map_or_else(Vec::new, |s| s.reference_assets.clone()),
                    size_bytes: meta.len(),
                });
            }
        }

        Ok(out)
    }

    /// Moves a project-confined file into `<project_dir>/.trash/<id>-<filename>` instead of
    /// hard-deleting it. Refuses traversal paths, absolute paths, and symlinks.
    pub fn soft_trash_project_file(
        &self,
        slug: &ProjectSlug,
        rel_path: &str,
    ) -> Result<PathBuf, VaultError> {
        let base = self.project_dir(slug);
        let confined = ConfinedPath::new(&base, Path::new(rel_path))?;
        let meta = std::fs::symlink_metadata(confined.as_path())?;
        if meta.file_type().is_symlink() {
            return Err(VaultError::Core(vh_core::CoreError::PathConfined(
                confined.as_path().to_path_buf(),
            )));
        }
        if !meta.is_file() {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("not a regular file: {}", confined.as_path().display()),
            )));
        }
        let trash_dir = base.join(".trash");
        std::fs::create_dir_all(&trash_dir)?;
        let fname = confined
            .as_path()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("trashed-file");
        let unique_id = ClientRequestId::generate();
        let trashed = trash_dir.join(format!("{}-{fname}", unique_id.as_str()));
        std::fs::rename(confined.as_path(), &trashed)?;
        Ok(trashed)
    }

    /// Projects ledger state into Obsidian-compatible `PROJECT.md` and `clipnic-project.json`,
    /// preserving any existing human notes inside the fenced human block.
    pub fn project_obsidian_view(
        &self,
        project: &ProjectRecord,
        artifacts: &[ArtifactRecord],
        reviews: &[ReviewRecord],
    ) -> Result<PathBuf, VaultError> {
        let dir = self.scaffold_project_dirs(&project.slug)?;
        let md_path = dir.join("PROJECT.md");
        let _lock = lock_project_notes(&md_path)?;

        let preserved_human_notes = match read_project_markdown(&md_path) {
            Ok(existing) => existing[notes_range(&existing)?].to_owned(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => "\n\n".to_owned(),
            Err(err) => return Err(err.into()),
        };

        let mut md = format!(
            "---\ntype: project\nslug: \"{}\"\ntitle: {}\nkind: \"{}\"\nstage: \"{}\"\nupdated_at: \"{}\"\n---\n\n# {}\n\n- **Stage**: `{}`\n- **Kind**: `{}`\n\n## Verified Artifacts\n\n",
            project.slug,
            serde_json::to_string(&project.title)?,
            project.kind.as_str(),
            project.stage.as_str(),
            project.updated_at,
            project.title,
            project.stage.as_str(),
            project.kind.as_str()
        );

        if artifacts.is_empty() {
            md.push_str("_No promoted artifacts yet._\n\n");
        } else {
            for a in artifacts {
                let _ = writeln!(
                    md,
                    "- `{}` (`{}`) sha256:`{}` by {}",
                    a.rel_path,
                    a.artifact_type,
                    a.sha256.short_hex(),
                    a.produced_by_role
                );
            }
            md.push('\n');
        }

        md.push_str("## Reviews and Preserved Dissent\n\n");
        if reviews.is_empty() {
            md.push_str("_No reviews recorded yet._\n\n");
        } else {
            for r in reviews {
                let _ = writeln!(
                    md,
                    "- **[{}]** `{}` on `{}`: {}",
                    r.verdict.as_str(),
                    r.reviewer_role,
                    r.artifact_sha256.short_hex(),
                    r.notes
                );
            }
            md.push('\n');
        }

        // Escape reserved markers in all generated fields, including multiline reviews.
        let mut md = md.replace("<!-- vh:human-notes:", "&lt;!-- vh:human-notes:");
        md.push_str("## Human Notes\n\n");
        md.push_str(FENCE_START);
        md.push_str(&preserved_human_notes);
        md.push_str(FENCE_END);
        md.push('\n');

        let vh_json = serde_json::json!({
            "schema_version": 2,
            "slug": project.slug.as_str(),
            "title": project.title,
            "kind": project.kind.as_str(),
            "stage": project.stage.as_str(),
            "latest_sha256": artifacts.first().map(|a| a.sha256.to_hex()),
        });
        // Publish JSON first. A Markdown failure leaves the previous notes for retry.
        write_atomic(
            &dir.join("clipnic-project.json"),
            &serde_json::to_vec_pretty(&vh_json)?,
        )?;
        write_atomic(&md_path, md.as_bytes())?;
        Ok(md_path)
    }

    /// Compare-and-swap update for the human-editable fenced notes block in `PROJECT.md`.
    pub fn update_human_notes_cas(
        &self,
        slug: &ProjectSlug,
        expected_hash: ArtifactHash,
        new_notes: &str,
    ) -> Result<ArtifactHash, VaultError> {
        let md_path = self.project_dir(slug).join("PROJECT.md");
        let _lock = lock_project_notes(&md_path)?;
        if new_notes.contains(FENCE_START) || new_notes.contains(FENCE_END) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Human notes cannot contain reserved PROJECT.md fence markers",
            )
            .into());
        }
        let mut existing = read_project_markdown(&md_path)?;
        let range = notes_range(&existing)?;
        let current_notes = &existing[range.clone()];
        let actual_hash = ArtifactHash::of_slice(current_notes.trim().as_bytes());
        if actual_hash != expected_hash {
            return Err(VaultError::CasConflict {
                path: md_path,
                expected: expected_hash.to_hex(),
                actual: actual_hash.to_hex(),
            });
        }

        existing.replace_range(range, &format!("\n{new_notes}\n"));
        write_atomic(&md_path, existing.as_bytes())?;
        Ok(ArtifactHash::of_slice(new_notes.trim().as_bytes()))
    }

    /// Parses curated open-source UI, motion, 3D, and design-system picks from `Design Craft/INDEX.md`.
    pub fn load_design_catalog(&self) -> Result<Vec<DesignRepoPick>, VaultError> {
        let index_path = self.root.join("Design Craft").join("INDEX.md");
        if !index_path.is_file() {
            return Ok(Vec::new());
        }
        let raw = std::fs::read_to_string(&index_path)?;
        let mut category = String::from("General");
        let mut picks = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(heading) = trimmed.strip_prefix("## ") {
                let clean = heading.split(" (cards/").next().unwrap_or(heading).trim();
                clean.clone_into(&mut category);
                continue;
            }
            if let Some(item) = trimmed.strip_prefix("- ") {
                let parts: Vec<&str> = item.split(" | ").map(str::trim).collect();
                if parts.len() >= 3 {
                    picks.push(DesignRepoPick {
                        category: category.clone(),
                        name: parts[0].to_owned(),
                        repo_or_url: parts[1].to_owned(),
                        license: parts[2].to_owned(),
                        flags: parts.get(3).copied().unwrap_or("-").to_owned(),
                    });
                }
            }
        }
        Ok(picks)
    }

    /// Returns all nine Design Craft advisory boards (`D1` through `D9`) with exact seat rosters.
    #[allow(clippy::unused_self)]
    pub fn load_design_boards(&self) -> Vec<DesignBoardSummary> {
        let defs: [(&str, &str, &str, [&str; 5]); 9] = [
            (
                "D1",
                "Interface Craft and Motion",
                "micro-interactions, animation timing, gestures, polish passes",
                [
                    "Rauno Freiberg",
                    "Emil Kowalski",
                    "Josh Comeau",
                    "Jhey Tompkins",
                    "Karri Saarinen",
                ],
            ),
            (
                "D2",
                "Web Platform, Systems and Access",
                "CSS architecture, design tokens, design systems, accessibility gates",
                [
                    "Una Kravets",
                    "Adam Argyle",
                    "Brad Frost",
                    "Nathan Curtis",
                    "Sara Soueidan",
                ],
            ),
            (
                "D3",
                "Visual Taste and Product Judgment",
                "visual hierarchy, layout, typography, color, whether the product idea is clear",
                [
                    "Steve Schoger",
                    "Adam Wathan",
                    "Karri Saarinen",
                    "Dieter Rams",
                    "Don Norman",
                ],
            ),
            (
                "D4",
                "AI-Native Design and Prompting",
                "prompting agents for UI, agent design skills, design with and for AI",
                [
                    "Ryo Lu",
                    "Jordan Singer",
                    "Jenny Wen",
                    "Paul Bakaus",
                    "Rauno Freiberg",
                ],
            ),
            (
                "D5",
                "Dashboards and Data",
                "dashboards, charts, tables, data density, honest data display",
                [
                    "Edward Tufte",
                    "Stephen Few",
                    "Mike Bostock",
                    "Amelia Wattenberger",
                    "Steve Schoger",
                ],
            ),
            (
                "D6",
                "Type and Brand",
                "typography, type pairing and setting, identity systems, brand voice in UI",
                [
                    "Erik Spiekermann",
                    "Tobias Frere-Jones",
                    "Rasmus Andersson",
                    "Matthew Butterick",
                    "Michael Bierut",
                ],
            ),
            (
                "D7",
                "Apps, Mobile and Product UX",
                "app flows, forms, mobile and platform conventions, product quality bar",
                [
                    "Luke Wroblewski",
                    "Julie Zhuo",
                    "Ken Kocienda",
                    "Liam Spradlin",
                    "Katie Dill",
                ],
            ),
            (
                "D8",
                "Creative and Experiential Web",
                "award-level sites, WebGL and 3D, playful interaction, generative and data art",
                [
                    "Bruno Simon",
                    "Jhey Tompkins",
                    "Shu Ding",
                    "Nadieh Bremer",
                    "Josh Comeau",
                ],
            ),
            (
                "D9",
                "Designing AI Products",
                "AI-native product UX, agent interfaces, trust and control, designing for improving models",
                [
                    "Joel Lewenstein",
                    "Meaghan Choi",
                    "John Maeda",
                    "Jenny Wen",
                    "Amelia Wattenberger",
                ],
            ),
        ];

        defs.into_iter()
            .map(|(id, name, use_for, seats)| DesignBoardSummary {
                id: id.to_owned(),
                name: name.to_owned(),
                use_for: use_for.to_owned(),
                seats: seats.into_iter().map(ToOwned::to_owned).collect(),
            })
            .collect()
    }

    /// Loads Design Craft guides (`SLOP-BANLIST.md`, `PROMPTING.md`), techniques, and recipes.
    pub fn load_design_docs(&self) -> Result<Vec<DesignDocEntry>, VaultError> {
        let dc_root = self.root.join("Design Craft");
        if !dc_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut docs = Vec::new();
        for (fname, slug) in [
            ("SLOP-BANLIST.md", "slop-banlist"),
            ("PROMPTING.md", "prompting"),
        ] {
            let path = dc_root.join(fname);
            if path.is_file() {
                let markdown = std::fs::read_to_string(&path)?;
                let title = extract_h1_title(&markdown).unwrap_or_else(|| slug.to_owned());
                docs.push(DesignDocEntry {
                    kind: "guide".to_owned(),
                    slug: slug.to_owned(),
                    title,
                    rel_path: format!("Design Craft/{fname}"),
                    markdown,
                });
            }
        }
        for (subdir, kind) in [("techniques", "technique"), ("recipes", "recipe")] {
            let dir = dc_root.join(subdir);
            if !dir.is_dir() {
                continue;
            }
            let mut entries = Vec::new();
            for entry in std::fs::read_dir(&dir)? {
                let path = entry?.path();
                if path.is_file()
                    && path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
                {
                    entries.push(path);
                }
            }
            entries.sort();
            for path in entries {
                let slug = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let fname = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let markdown = std::fs::read_to_string(&path)?;
                let title = extract_h1_title(&markdown).unwrap_or_else(|| slug.clone());
                docs.push(DesignDocEntry {
                    kind: kind.to_owned(),
                    slug,
                    title,
                    rel_path: format!("Design Craft/{subdir}/{fname}"),
                    markdown,
                });
            }
        }
        Ok(docs)
    }

    /// Read-only sync of `agent/`, Design Mind entity dossiers, and helper scripts from a local
    /// Design Brain checkout into `studio-vault/Design Craft/`, sanitizing any em or en dashes.
    pub fn sync_design_craft_from(
        &self,
        design_brain_root: &Path,
    ) -> Result<DesignSyncReport, VaultError> {
        let mut copied_files = 0usize;
        let mut minds_copied = 0usize;

        let agent_src = design_brain_root.join("agent");
        let dc_dst = self.root.join("Design Craft");
        if agent_src.is_dir() {
            copy_sanitized_tree(&agent_src, &dc_dst, &mut copied_files)?;
        }

        let minds_candidates = [
            design_brain_root
                .join("vault")
                .join("wiki")
                .join("entities"),
            design_brain_root
                .parent()
                .map_or_else(|| design_brain_root.to_path_buf(), Path::to_path_buf)
                .join("design-vault")
                .join("wiki")
                .join("entities"),
        ];
        if let Some(entities_dir) = minds_candidates.into_iter().find(|p| p.is_dir()) {
            let minds_dst = dc_dst.join("minds");
            std::fs::create_dir_all(&minds_dst)?;
            for entry in std::fs::read_dir(&entities_dir)? {
                let path = entry?.path();
                if !path.is_file()
                    || path
                        .extension()
                        .is_none_or(|e| !e.eq_ignore_ascii_case("md"))
                {
                    continue;
                }
                let Some(fname) = path.file_name() else {
                    continue;
                };
                if fname.to_string_lossy().starts_with('_') {
                    continue;
                }
                let raw = std::fs::read_to_string(&path)?;
                let head = raw.split("\n---").next().unwrap_or("");
                if head.contains("Design Craft Systems and AI-Native Product") {
                    std::fs::write(minds_dst.join(fname), sanitize_dashes(&raw))?;
                    minds_copied += 1;
                }
            }
        }

        let scripts_src = design_brain_root.join("scripts");
        let scripts_dst = self.root.join("scripts");
        if scripts_src.is_dir() {
            std::fs::create_dir_all(&scripts_dst)?;
            for script_name in ["critic_pack.py", "verify_ui.py"] {
                let src = scripts_src.join(script_name);
                if src.is_file() {
                    let raw = std::fs::read_to_string(&src)?;
                    std::fs::write(scripts_dst.join(script_name), sanitize_python_dashes(&raw))?;
                    copied_files += 1;
                }
            }
        }

        Ok(DesignSyncReport {
            copied_files,
            minds_copied,
            source_root: design_brain_root.to_path_buf(),
        })
    }

    /// Scans user-supplied vault SFX (`Audio Library/SFX/` and optional local
    /// `Audio Library/mixkit/library-manifest.json`) plus personal local sound effects
    /// under `$HOME/Music/sound effects` (max depth 2, skipping symlinks).
    pub fn scan_sound_library(&self) -> Vec<SoundLibraryItem> {
        const DEFAULT_MIXKIT_LICENSE: &str = "https://mixkit.co/license/";

        if !design_craft::is_safe_dir(&self.root) {
            return Vec::new();
        }

        let mut items = Vec::new();
        let audio_library_dir = self.root.join("Audio Library");
        let vault_sfx_dir = audio_library_dir.join("SFX");
        if design_craft::is_safe_dir(&audio_library_dir)
            && design_craft::is_safe_dir(&vault_sfx_dir)
        {
            scan_local_sfx_dir(&vault_sfx_dir, &vault_sfx_dir, 0, "vault-sfx", &mut items);
        }
        let mixkit_dir = audio_library_dir.join("mixkit");
        let sounds_dir = mixkit_dir.join("sounds");
        let manifest_path = mixkit_dir.join("library-manifest.json");
        if design_craft::is_safe_dir(&audio_library_dir)
            && design_craft::is_safe_dir(&mixkit_dir)
            && design_craft::is_safe_dir(&sounds_dir)
            && let Some(raw) =
                design_craft::read_regular_file_bounded(&manifest_path, 2 * 1024 * 1024)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        {
            let default_license = val
                .get("licenseUrl")
                .and_then(serde_json::Value::as_str)
                .filter(|url| design_craft::is_valid_https_url(url))
                .unwrap_or(DEFAULT_MIXKIT_LICENSE)
                .to_owned();
            if let Some(entries) = val.get("items").and_then(serde_json::Value::as_array) {
                for entry in entries {
                    let Some(filename) = entry.get("filename").and_then(serde_json::Value::as_str)
                    else {
                        continue;
                    };
                    let Some(sound_path) =
                        design_craft::resolve_confined_audio_file(&sounds_dir, filename)
                    else {
                        continue;
                    };
                    let id = entry
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(filename)
                        .to_owned();
                    let title = entry
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(filename)
                        .to_owned();
                    let description = entry
                        .get("description")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Local Mixkit sound effect")
                        .to_owned();
                    let tags: Vec<String> = entry
                        .get("tags")
                        .and_then(serde_json::Value::as_array)
                        .map_or_else(Vec::new, |arr| {
                            arr.iter()
                                .filter_map(serde_json::Value::as_str)
                                .map(ToOwned::to_owned)
                                .collect()
                        });
                    let group = mixkit_group_from_tags(&tags);
                    items.push(SoundLibraryItem {
                        id,
                        title,
                        description,
                        group,
                        source_kind: "mixkit".to_owned(),
                        abs_path: sound_path,
                        license_url: default_license.clone(),
                        tags,
                    });
                }
            }
        }

        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            if let Some(personal_root) =
                design_craft::safe_join_dirs(&home, &["Music", "sound effects"])
            {
                scan_local_sfx_dir(&personal_root, &personal_root, 0, "local-sfx", &mut items);
            }
            let data = vh_core::compat::data_root(&home);
            if data.ancestors().all(design_craft::is_safe_dir)
                && let Some(huashu_dir) =
                    design_craft::safe_join_dirs(&data, &["engines", "huashu-motion"])
            {
                items.extend(design_craft::scan_huashu_motion_music_tracks(&huashu_dir));
            }
        }

        items.sort_by(|left, right| {
            (left.source_kind != "mixkit")
                .cmp(&(right.source_kind != "mixkit"))
                .then_with(|| left.group.cmp(&right.group))
                .then_with(|| left.title.cmp(&right.title))
                .then_with(|| left.id.cmp(&right.id))
        });
        items
    }

    /// Copies a validated local sound file (refusing symlinks, URLs, and path traversal)
    /// into `<project>/inputs/sfx/<sanitized-filename>`.
    pub fn import_sound_into_project(
        &self,
        slug: &ProjectSlug,
        src: &Path,
    ) -> Result<PathBuf, VaultError> {
        let raw_src = src.to_string_lossy();
        let lower_src = raw_src.to_ascii_lowercase();
        for bad_scheme in [
            "http://", "https://", "file://", "rtsp://", "rtmp://", "concat:", "pipe:",
        ] {
            if lower_src.starts_with(bad_scheme) {
                return Err(VaultError::Core(vh_core::CoreError::PathConfined(
                    src.to_path_buf(),
                )));
            }
        }
        if src
            .components()
            .any(|comp| matches!(comp, Component::ParentDir))
        {
            return Err(VaultError::Core(vh_core::CoreError::PathConfined(
                src.to_path_buf(),
            )));
        }
        let meta = std::fs::symlink_metadata(src)?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(VaultError::Core(vh_core::CoreError::PathConfined(
                src.to_path_buf(),
            )));
        }

        let proj_dir = self.scaffold_project_dirs(slug)?;
        let sfx_dir = proj_dir.join("inputs").join("sfx");
        std::fs::create_dir_all(&sfx_dir)?;

        let stem_raw = src.file_stem().and_then(|s| s.to_str()).unwrap_or("sound");
        let clean_stem = slugify_id(stem_raw);
        let safe_stem = if clean_stem.is_empty() {
            "sound".to_owned()
        } else {
            clean_stem
        };
        let ext_raw = src
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("wav")
            .to_ascii_lowercase();
        let safe_ext: String = ext_raw
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let final_name = if safe_ext.is_empty() {
            safe_stem
        } else {
            format!("{safe_stem}.{safe_ext}")
        };

        let confined = ConfinedPath::new(&sfx_dir, Path::new(&final_name))?;
        std::fs::copy(src, confined.as_path())?;
        Ok(confined.as_path().to_path_buf())
    }

    /// Loads `<project>/work/rights.json` asset provenance and clearance records.
    pub fn load_asset_rights(
        &self,
        slug: &ProjectSlug,
    ) -> Result<Vec<AssetRightsRecord>, VaultError> {
        let path = self.project_dir(slug).join("work").join("rights.json");
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let raw = std::fs::read_to_string(&path)?;
        let records: Vec<AssetRightsRecord> = serde_json::from_str(&raw)?;
        Ok(records)
    }

    /// Atomically persists asset provenance and clearance records to `<project>/work/rights.json`.
    pub fn save_asset_rights(
        &self,
        slug: &ProjectSlug,
        records: &[AssetRightsRecord],
    ) -> Result<PathBuf, VaultError> {
        let dir = self.scaffold_project_dirs(slug)?;
        let work_dir = dir.join("work");
        let dest = work_dir.join("rights.json");
        let serialized = serde_json::to_string_pretty(records)?;
        vh_core::fs::write_atomic(&dest, serialized.as_bytes())?;
        Ok(dest)
    }
}

fn mixkit_group_from_tags(tags: &[String]) -> String {
    let first = tags
        .first()
        .map(String::as_str)
        .map(str::to_ascii_lowercase);
    match first.as_deref() {
        Some("ui") => "UI".to_owned(),
        Some("motion") => "Motion".to_owned(),
        Some("impact") => "Impact".to_owned(),
        Some("tech") => "Tech".to_owned(),
        Some("camera") => "Camera".to_owned(),
        Some("story") => "Story".to_owned(),
        _ => "Mixkit".to_owned(),
    }
}

fn scan_local_sfx_dir(
    dir: &Path,
    root: &Path,
    depth: usize,
    source_kind: &str,
    out: &mut Vec<SoundLibraryItem>,
) {
    if depth > 2 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if depth < 2 {
                scan_local_sfx_dir(&path, root, depth + 1, source_kind, out);
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "mp3" | "wav" | "ogg" | "flac"
        ) {
            continue;
        }
        let rel_str = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sound");
        let title = stem.replace(['-', '_'], " ");
        let mut tags = vec![
            if source_kind == "vault-sfx" {
                "vault".to_owned()
            } else {
                "personal".to_owned()
            },
            ext.to_ascii_lowercase(),
        ];
        let default_desc = if source_kind == "vault-sfx" {
            "Vault local sound effect"
        } else {
            "Personal local sound effect"
        };
        let label_prefix = if source_kind == "vault-sfx" {
            "Vault SFX"
        } else {
            "Personal SFX"
        };
        let description = path
            .parent()
            .and_then(|p| p.strip_prefix(root).ok())
            .and_then(|p| p.to_str())
            .filter(|s| !s.is_empty())
            .map_or_else(
                || default_desc.to_owned(),
                |sub| {
                    tags.push(sub.to_ascii_lowercase());
                    format!("{label_prefix} ({sub})")
                },
            );
        out.push(SoundLibraryItem {
            id: format!("{source_kind}:{}", slugify_id(&rel_str)),
            title,
            description,
            group: "Personal".to_owned(),
            source_kind: source_kind.to_owned(),
            abs_path: path,
            license_url: String::new(),
            tags,
        });
    }
}

fn parse_frontmatter<T: for<'de> Deserialize<'de>>(content: &str) -> Option<T> {
    let trimmed = content.trim_start_matches('\u{feff}');
    let rest = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---").or_else(|| rest.find("\r\n---"))?;
    let yaml_block = &rest[..end];
    serde_saphyr::from_str(yaml_block).ok()
}

fn first_body_line(content: &str) -> Option<String> {
    let body = if let Some(rest) = content
        .trim_start_matches('\u{feff}')
        .strip_prefix("---\n")
        .or_else(|| {
            content
                .trim_start_matches('\u{feff}')
                .strip_prefix("---\r\n")
        }) {
        rest.find("\n---")
            .map_or(content, |end| &rest[(end + 4).min(rest.len())..])
    } else {
        content
    };
    body.lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty() && !l.starts_with('#') && !l.starts_with("---") && !l.starts_with('>')
        })
        .map(ToOwned::to_owned)
}

fn slugify_id(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn collect_markdown_recursive(
    dir: &Path,
    vault_root: &Path,
    out: &mut Vec<BrainNoteEntry>,
) -> Result<(), VaultError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_recursive(&path, vault_root, out)?;
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            let content = std::fs::read_to_string(&path)?;
            let fm: NoteFrontmatter = parse_frontmatter(&content).unwrap_or_default();
            let rel_path = path
                .strip_prefix(vault_root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let fallback_title = path
                .file_stem()
                .map_or_else(|| rel_path.clone(), |s| s.to_string_lossy().into_owned());
            out.push(BrainNoteEntry {
                rel_path,
                title: fm.title.or(fm.name).unwrap_or(fallback_title),
                note_type: fm.note_type.unwrap_or_else(|| "note".to_owned()),
                status: fm.status.unwrap_or_else(|| "active".to_owned()),
                updated: fm.updated,
                tags: fm.tags,
            });
        }
    }
    Ok(())
}

fn search_dir_recursive(
    dir: &Path,
    vault_root: &Path,
    needle: &str,
    hits: &mut Vec<VaultSearchHit>,
) -> Result<(), VaultError> {
    for entry in std::fs::read_dir(dir)? {
        if hits.len() >= 25 {
            break;
        }
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            search_dir_recursive(&path, vault_root, needle, hits)?;
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let lower = content.to_ascii_lowercase();
            if let Some(pos) = lower.find(needle) {
                let rel_path = path
                    .strip_prefix(vault_root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let fm: NoteFrontmatter = parse_frontmatter(&content).unwrap_or_default();
                let title = fm.title.or(fm.name).unwrap_or_else(|| rel_path.clone());
                let line_start = content[..pos].rfind('\n').map_or(0, |i| i + 1);
                let snippet_end = content
                    .char_indices()
                    .map(|(i, _)| i)
                    .find(|&i| i >= (line_start + 180).min(content.len()))
                    .unwrap_or(content.len());
                let snippet = content[line_start..snippet_end]
                    .lines()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                hits.push(VaultSearchHit {
                    rel_path,
                    title,
                    snippet,
                });
            }
        }
    }
    Ok(())
}

fn extract_h1_title(markdown: &str) -> Option<String> {
    markdown
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("# ").map(|s| s.trim().to_owned()))
}

fn sanitize_dashes(text: &str) -> String {
    text.replace(" \u{2014} ", ": ")
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', "-")
}

fn sanitize_python_dashes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.contains('\u{2013}') || line.contains('\u{2014}') {
            if line.trim_start().starts_with('#') {
                out.push_str(&sanitize_dashes(line));
            } else {
                out.push_str(
                    &line
                        .replace('\u{2013}', "\\u2013")
                        .replace('\u{2014}', "\\u2014"),
                );
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

fn copy_sanitized_tree(src: &Path, dst: &Path, count: &mut usize) -> Result<(), VaultError> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_sanitized_tree(&path, &target, count)?;
        } else if path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                std::fs::write(&target, sanitize_dashes(&raw))?;
            } else {
                std::fs::copy(&path, &target)?;
            }
            *count += 1;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn collect_media_bin_files(
    dir: &Path,
    descend_work_out: bool,
    inside_out: bool,
    depth: usize,
    max_depth: usize,
    remaining_budget: &mut usize,
    canon_base: &Path,
    out_paths: &mut Vec<PathBuf>,
) {
    if *remaining_budget == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    children.sort();

    for path in children {
        if *remaining_budget == 0 {
            break;
        }
        *remaining_budget = remaining_budget.saturating_sub(1);
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            if depth == 0 || inside_out {
                if std::fs::canonicalize(&path).map_or(true, |c| !c.starts_with(canon_base)) {
                    continue;
                }
                out_paths.push(path);
            }
        } else if meta.is_dir() && descend_work_out && depth < max_depth {
            let lower = name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "node_modules" | "venv" | "sandboxes" | "suggestions" | "target"
            ) {
                continue;
            }
            let child_inside_out = inside_out || lower == "out";
            collect_media_bin_files(
                &path,
                true,
                child_inside_out,
                depth + 1,
                max_depth,
                remaining_budget,
                canon_base,
                out_paths,
            );
        }
    }
}

struct FlowShotMetaEntry {
    shot_id_lower: String,
    prompt: Option<String>,
    model: Option<String>,
    aspect_ratio: Option<String>,
    duration_sec: Option<f64>,
    reference_assets: Vec<String>,
}

fn load_flow_shot_meta(project_dir: &Path) -> Vec<FlowShotMetaEntry> {
    let manifest_path = project_dir.join("flow").join("shots.json");
    let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    let Some(shots) = val.get("shots").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    shots
        .iter()
        .filter_map(|shot| {
            let shot_id = shot.get("shot_id").and_then(serde_json::Value::as_str)?;
            let prompt = shot
                .get("prompt")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let model = shot
                .get("model")
                .or_else(|| shot.get("mode"))
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let aspect_ratio = shot
                .get("aspect_ratio")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let duration_sec = shot.get("duration_sec").and_then(serde_json::Value::as_f64);
            let reference_assets = shot
                .get("reference_assets")
                .and_then(serde_json::Value::as_array)
                .map_or_else(Vec::new, |arr| {
                    arr.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(ToOwned::to_owned)
                        .collect()
                });
            Some(FlowShotMetaEntry {
                shot_id_lower: shot_id.to_ascii_lowercase(),
                prompt,
                model,
                aspect_ratio,
                duration_sec,
                reference_assets,
            })
        })
        .collect()
}

// Atomic replacement changes the document inode. Keep a stable sibling for flock.
fn lock_project_notes(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::File::options();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path.with_file_name(".PROJECT.md.lock"))?;
    file.lock()?;
    Ok(file)
}

fn read_project_markdown(path: &Path) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    if std::fs::symlink_metadata(path)?.is_symlink() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "Refusing PROJECT.md symlink",
        ));
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "PROJECT.md must be a regular file",
        ));
    }
    std::io::read_to_string(file)
}

fn notes_range(doc: &str) -> Result<std::ops::Range<usize>, VaultError> {
    let damaged = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "Refusing to overwrite PROJECT.md: expected one ordered pair of {FENCE_START} and {FENCE_END}"
            ),
        )
    };
    let (before, rest) = doc.split_once(FENCE_START).ok_or_else(damaged)?;
    let (notes, after) = rest.split_once(FENCE_END).ok_or_else(damaged)?;
    let starts_line = |s: &str| s.is_empty() || s.ends_with('\n');
    let ends_line = |s: &str| s.is_empty() || s.starts_with('\n') || s.starts_with("\r\n");
    if before.contains(FENCE_END)
        || rest.contains(FENCE_START)
        || after.contains(FENCE_END)
        || !starts_line(before)
        || !ends_line(rest)
        || !notes.ends_with('\n')
        || !ends_line(after)
    {
        return Err(damaged().into());
    }
    let start = before.len() + FENCE_START.len();
    Ok(start..start + notes.len())
}

/// Prefer the current projection, including when it exists but cannot be read.
pub fn project_json_name(dir: &Path) -> &'static str {
    let current = "clipnic-project.json";
    if dir
        .join(current)
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && dir.join("videohub-project.json").exists()
    {
        "videohub-project.json"
    } else {
        current
    }
}

#[test]
fn legacy_projection_is_only_a_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(dir.join("videohub-project.json"), "{}").unwrap();
    assert_eq!(project_json_name(dir), "videohub-project.json");
    std::fs::write(dir.join("clipnic-project.json"), "{}").unwrap();
    assert_eq!(project_json_name(dir), "clipnic-project.json");
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::{ClientRequestId, ProjectKind};
    use vh_ledger::Ledger;

    #[test]
    fn disk_regression_rights_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("disk").unwrap();
        let work = vault.scaffold_project_dirs(&slug).unwrap().join("work");
        std::fs::create_dir(work.join("rights.json")).unwrap();
        let count = std::fs::read_dir(&work).unwrap().count();
        assert!(vault.save_asset_rights(&slug, &[]).is_err());
        assert_eq!(std::fs::read_dir(work).unwrap().count(), count);
    }

    fn notes_project() -> (tempfile::TempDir, StudioVault, ProjectRecord) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let mut ledger = Ledger::open(&vault.ledger_path()).expect("ledger");
        let slug = ProjectSlug::parse("cas-test").expect("slug");
        let proj = ledger
            .create_project(
                &slug,
                "CAS Test",
                ProjectKind::Hybrid,
                "Projects/Active/cas-test",
                &ClientRequestId::generate(),
            )
            .expect("create");

        (tmp, vault, proj)
    }

    #[test]
    fn title_is_one_quoted_yaml_scalar() {
        let (_tmp, vault, mut project) = notes_project();
        project.title = "A \"cut\" \\ path\nnext".into();
        let note =
            std::fs::read_to_string(vault.project_obsidian_view(&project, &[], &[]).unwrap())
                .unwrap();
        assert!(
            note.lines()
                .any(|line| line == r#"title: "A \"cut\" \\ path\nnext""#)
        );
    }
    #[test]
    fn health_detects_eval_suite() {
        let (tmp, vault, _) = notes_project();
        std::fs::create_dir(tmp.path().join("tests")).unwrap();
        std::fs::write(tmp.path().join("tests/eval_suite.json"), "[]").unwrap();
        assert!(vault.brain_health().unwrap().has_evals);
    }
    #[test]
    fn concurrent_writers_only_one_notes_cas_succeeds() {
        let (_tmp, vault, proj) = notes_project();
        let path = vault
            .project_obsidian_view(&proj, &[], &[])
            .expect("project");
        let mut expected = ArtifactHash::of_slice(b"");
        for round in 0..40 {
            let start = std::sync::Barrier::new(2);
            let write = |id| {
                let notes = format!("round {round} writer {id}");
                start.wait();
                vault.update_human_notes_cas(&proj.slug, expected, &notes)
            };
            let (a, b) = std::thread::scope(|scope| {
                let first = scope.spawn(|| write(1));
                let second = write(2);
                (first.join().expect("writer"), second)
            });
            expected = match (a, b) {
                (Ok(hash), Err(VaultError::CasConflict { .. }))
                | (Err(VaultError::CasConflict { .. }), Ok(hash)) => hash,
                other => {
                    panic!("round {round}: expected one winner and one conflict, got {other:?}")
                }
            };
            let doc = std::fs::read_to_string(&path).expect("read project");
            let notes = &doc[notes_range(&doc).expect("notes")];
            assert_eq!(ArtifactHash::of_slice(notes.trim().as_bytes()), expected);
        }
    }

    #[test]
    fn incomplete_notes_block_prevents_projection_and_cas() {
        let (_tmp, vault, proj) = notes_project();
        let path = vault
            .project_obsidian_view(&proj, &[], &[])
            .expect("project");
        let partial = format!("# Project\n{FENCE_START}\nkeep this");
        std::fs::write(&path, &partial).expect("simulate truncation");
        let projection = vault.project_obsidian_view(&proj, &[], &[]);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), partial);
        assert!(
            projection
                .expect_err("missing end")
                .to_string()
                .contains(FENCE_END)
        );
        let edit =
            vault.update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b""), "replacement");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), partial);
        assert!(
            edit.expect_err("missing end")
                .to_string()
                .contains(FENCE_END)
        );
    }

    #[test]
    fn notes_survive_atomic_project_save() {
        let (_tmp, vault, proj) = notes_project();
        let path = vault
            .project_obsidian_view(&proj, &[], &[])
            .expect("project");
        let json = path.with_file_name("clipnic-project.json");
        let notes = "Director note\n".repeat(24000);
        let mut old = std::fs::File::open(&path).expect("open");
        let original = std::fs::read(&path).expect("read");
        vault
            .update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b""), &notes)
            .expect("edit");
        assert_eq!(
            std::io::read_to_string(&mut old).expect("old").as_bytes(),
            original
        );
        let saved = std::fs::read(&path).expect("saved");
        let old_md = std::fs::File::open(&path).expect("open");
        std::fs::write(&json, "{}").expect("old json");
        let old_json = std::fs::File::open(&json).expect("open");
        let mut proj = proj;
        proj.title = "Changed title".into();
        vault.project_obsidian_view(&proj, &[], &[]).expect("save");
        assert_eq!(
            std::io::read_to_string(old_md).expect("old").as_bytes(),
            saved
        );
        assert_eq!(std::io::read_to_string(old_json).expect("old"), "{}");
        assert!(
            std::fs::read_to_string(path)
                .expect("read")
                .contains(&notes)
        );
        assert!(
            std::fs::read_to_string(json)
                .expect("read")
                .contains("Changed title")
        );
    }

    #[test]
    fn cas_detects_concurrent_obsidian_edit() {
        let (_tmp, vault, proj) = notes_project();
        let slug = proj.slug.clone();
        vault
            .project_obsidian_view(&proj, &[], &[])
            .expect("project");
        let empty_hash = ArtifactHash::of_slice(b"");

        let h1 = vault
            .update_human_notes_cas(&slug, empty_hash, "Initial director note")
            .expect("first update");

        let err = vault
            .update_human_notes_cas(&slug, empty_hash, "Stale overwrite")
            .expect_err("must conflict");
        assert!(matches!(err, VaultError::CasConflict { .. }));

        vault
            .update_human_notes_cas(&slug, h1, "Updated director note")
            .expect("second update");
    }

    #[test]
    fn parses_yaml_frontmatter_soul_and_validates_links() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let agent_dir = tmp.path().join("AI Team/Agents/Code Video Engineer");
        std::fs::create_dir_all(&agent_dir).expect("mkdir");
        std::fs::create_dir_all(tmp.path().join("Skills/fframes-studio")).expect("mkdir skill");
        std::fs::write(
            tmp.path().join("Skills/fframes-studio/SKILL.md"),
            "---\nname: fframes-studio\ndescription: Rust programmatic video\ncategory: motion\nengine: fframes\n---\n# FFrames\n",
        )
        .expect("write skill");
        std::fs::write(
            agent_dir.join("AGENT.md"),
            "---\nid: forge\nname: Forge\nrole: Code-Video Engineer\narea: motion\ndescription: Builds FFrames and Remotion videos\nskills:\n  - Skills/fframes-studio/SKILL.md\n  - Skills/missing/SKILL.md\n---\n# Forge\n",
        )
        .expect("write agent");
        std::fs::write(
            agent_dir.join("SOUL.md"),
            "# Soul\nFast, crisp visual craft.\n",
        )
        .expect("write soul");

        let vault = StudioVault::new(tmp.path());
        let team = vault.load_ai_team().expect("team");
        assert_eq!(team.len(), 1);
        assert_eq!(team[0].id, "forge");
        assert_eq!(team[0].name, "Forge");
        assert!(team[0].soul_markdown.is_some());

        let health = vault.brain_health().expect("health");
        assert_eq!(health.agent_count, 1);
        assert_eq!(health.skill_count, 1);
        assert_eq!(health.broken_paths.len(), 1);

        let hits = vault
            .search_vault("fframes", Some("skills"))
            .expect("search");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn loads_design_catalog_boards_and_docs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dc = tmp.path().join("Design Craft");
        std::fs::create_dir_all(dc.join("techniques")).expect("mkdir tech");
        std::fs::create_dir_all(dc.join("recipes")).expect("mkdir recipes");
        std::fs::write(
            dc.join("INDEX.md"),
            "# Design Brain agent index\n\n## Motion and Animation (cards/motion-and-animation.md)\n- Motion | motiondivision/motion | MIT | -\n- GSAP | greensock/GSAP | Standard | license-restricted\n",
        )
        .expect("write index");
        std::fs::write(
            dc.join("SLOP-BANLIST.md"),
            "# Slop Banlist\nZero generic gradients.\n",
        )
        .expect("write banlist");
        std::fs::write(
            dc.join("PROMPTING.md"),
            "# Four-Gate Prompting\nBrief first.\n",
        )
        .expect("write prompting");
        std::fs::write(
            dc.join("techniques/typography-and-color-craft.md"),
            "# Typography and Color Craft\nUse tabular numerals.\n",
        )
        .expect("write tech");
        std::fs::write(
            dc.join("recipes/saas-app.md"),
            "# SaaS App Recipe\nNeutral graphite surfaces.\n",
        )
        .expect("write recipe");

        let vault = StudioVault::new(tmp.path());
        let picks = vault.load_design_catalog().expect("catalog");
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].category, "Motion and Animation");
        assert_eq!(picks[0].name, "Motion");
        assert_eq!(picks[1].flags, "license-restricted");

        let boards = vault.load_design_boards();
        assert_eq!(boards.len(), 9);
        assert_eq!(boards[0].id, "D1");
        assert_eq!(boards[0].seats.len(), 5);
        assert_eq!(boards[8].id, "D9");

        let docs = vault.load_design_docs().expect("docs");
        assert_eq!(docs.len(), 4);
        assert!(
            docs.iter()
                .any(|d| d.slug == "slop-banlist" && d.kind == "guide")
        );
        assert!(
            docs.iter()
                .any(|d| d.slug == "saas-app" && d.kind == "recipe")
        );
    }

    #[test]
    fn scans_media_bin_and_soft_trashes_confined_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("bin-demo").expect("slug");
        let proj = vault.scaffold_project_dirs(&slug).expect("scaffold");
        std::fs::create_dir_all(proj.join("characters")).expect("chars");
        std::fs::create_dir_all(proj.join("flow")).expect("flow");

        std::fs::write(proj.join("deliverables/shot-01-hero.mp4"), b"fake-mp4").expect("mp4");
        std::fs::write(proj.join("work/poster.png"), b"fake-png").expect("png");
        std::fs::write(proj.join("characters/daniel-ref.png"), b"fake-char").expect("char");
        std::fs::write(proj.join("inputs/raw-cam.mp4"), b"fake-upload").expect("upload");
        std::fs::write(proj.join("reviews/scene-01-sheet.png"), b"fake-scene").expect("scene");
        std::fs::write(
            proj.join("flow/shots.json"),
            r#"{"schema_version":1,"project_title":"Bin Demo","continuity_notes":"","shots":[{"shot_id":"shot-01","title":"Hero","mode":"text-to-video","prompt":"Neutral dark graphite studio opening","negative_prompt":"","aspect_ratio":"16:9","duration_sec":6,"reference_assets":["characters/daniel-ref.png"],"camera_motion":"slow push"}]}"#,
        )
        .expect("shots");

        let cards = vault.scan_project_media_bin(&slug).expect("scan bin");
        assert_eq!(cards.len(), 5);
        let hero = cards
            .iter()
            .find(|c| c.rel_path == "deliverables/shot-01-hero.mp4")
            .expect("hero card");
        assert_eq!(hero.category, "Videos");
        assert_eq!(
            hero.prompt.as_deref(),
            Some("Neutral dark graphite studio opening")
        );
        assert_eq!(hero.aspect_ratio.as_deref(), Some("16:9"));

        assert!(
            cards
                .iter()
                .any(|c| c.category == "Images" && c.rel_path == "work/poster.png")
        );
        assert!(
            cards
                .iter()
                .any(|c| c.category == "Characters" && c.rel_path == "characters/daniel-ref.png")
        );
        assert!(
            cards
                .iter()
                .any(|c| c.category == "Uploads" && c.rel_path == "inputs/raw-cam.mp4")
        );
        assert!(
            cards
                .iter()
                .any(|c| c.category == "Scenes" && c.rel_path == "reviews/scene-01-sheet.png")
        );

        // Traversal attempt must be refused.
        assert!(
            vault
                .soft_trash_project_file(&slug, "../outside.txt")
                .is_err()
        );

        // Legitimate file moves cleanly to .trash/ without hard deletion.
        let trashed = vault
            .soft_trash_project_file(&slug, "work/poster.png")
            .expect("soft trash");
        assert!(trashed.is_file());
        assert!(trashed.starts_with(proj.join(".trash")));
        assert!(!proj.join("work/poster.png").exists());
    }

    #[test]
    fn scans_ready_ones_and_nested_work_out_with_depth_and_symlink_guards() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let vault = StudioVault::new(tmp.path());
        let slug = ProjectSlug::parse("nested-bin").expect("slug");
        let proj = vault.scaffold_project_dirs(&slug).expect("scaffold");

        std::fs::create_dir_all(proj.join("ready ones")).expect("ready ones");
        std::fs::create_dir_all(proj.join("work/showcase-10s/out")).expect("work out");
        std::fs::create_dir_all(proj.join("work/act1/shot02/out")).expect("depth 3 out");
        std::fs::create_dir_all(proj.join("work/a/b/c/out")).expect("depth 4 out");
        std::fs::create_dir_all(proj.join("work/showcase-10s/scratch")).expect("scratch");

        std::fs::write(proj.join("ready ones/final-master.mp4"), b"ready-mp4").expect("ready");
        std::fs::write(proj.join("work/showcase-10s/out/cut.mp4"), b"cut-mp4").expect("cut");
        std::fs::write(proj.join("work/act1/shot02/out/beat.png"), b"beat-png").expect("beat");
        std::fs::write(proj.join("work/a/b/c/out/too-deep.mp4"), b"deep").expect("deep");
        std::fs::write(proj.join("work/showcase-10s/scratch/tmp.png"), b"tmp").expect("tmp");

        #[cfg(unix)]
        {
            let outside_file = tmp.path().join("outside.mp4");
            std::fs::write(&outside_file, b"outside").expect("outside");
            std::os::unix::fs::symlink(&outside_file, proj.join("ready ones/linked.mp4"))
                .expect("symlink file");
            let outside_dir = tmp.path().join("outside-out");
            std::fs::create_dir_all(&outside_dir).expect("outside dir");
            std::fs::write(outside_dir.join("escaped.mp4"), b"escaped").expect("escaped");
            std::os::unix::fs::symlink(&outside_dir, proj.join("work/escaped-shot"))
                .expect("symlink dir");
        }

        let cards = vault.scan_project_media_bin(&slug).expect("scan nested");
        let rels: Vec<&str> = cards.iter().map(|c| c.rel_path.as_str()).collect();
        assert!(
            rels.contains(&"ready ones/final-master.mp4"),
            "got {rels:?}"
        );
        assert!(
            rels.contains(&"work/showcase-10s/out/cut.mp4"),
            "got {rels:?}"
        );
        assert!(
            rels.contains(&"work/act1/shot02/out/beat.png"),
            "got {rels:?}"
        );
        assert!(
            !rels.iter().any(|r| r.contains("too-deep.mp4")),
            "depth > 3 must not be scanned: {rels:?}"
        );
        assert!(
            !rels.iter().any(|r| r.contains("scratch/tmp.png")),
            "non-out nested work dir must not be scanned: {rels:?}"
        );
        assert!(
            !rels
                .iter()
                .any(|r| r.contains("linked.mp4") || r.contains("escaped.mp4")),
            "symlinks must be skipped: {rels:?}"
        );
    }

    #[test]
    fn scans_sound_library_imports_sfx_safely_and_roundtrips_asset_rights() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mixkit_sounds = tmp.path().join("Audio Library/mixkit/sounds");
        std::fs::create_dir_all(&mixkit_sounds).expect("mixkit dir");
        std::fs::write(mixkit_sounds.join("01-ui-select.wav"), b"RIFFfakewav").expect("wav");
        std::fs::write(
            tmp.path().join("Audio Library/mixkit/library-manifest.json"),
            r#"{"version":1,"licenseUrl":"https://mixkit.co/license/","items":[{"id":"mixkit:1109","category":"sounds","title":"UI Select","description":"Compact click.","filename":"01-ui-select.wav","tags":["ui","click"]}]}"#,
        )
        .expect("manifest");

        let vault = StudioVault::new(tmp.path());
        let lib = vault.scan_sound_library();
        assert!(
            lib.iter()
                .any(|s| s.id == "mixkit:1109" && s.source_kind == "mixkit")
        );

        let slug = ProjectSlug::parse("sfx-rights").expect("slug");
        let src_wav = mixkit_sounds.join("01-ui-select.wav");
        let imported = vault
            .import_sound_into_project(&slug, &src_wav)
            .expect("import sfx");
        assert!(imported.is_file());
        assert!(imported.ends_with("inputs/sfx/01-ui-select.wav"));

        // Refuse traversal and symlinks.
        assert!(
            vault
                .import_sound_into_project(&slug, Path::new("../outside.wav"))
                .is_err()
        );
        #[cfg(unix)]
        {
            let link = tmp.path().join("link.wav");
            std::os::unix::fs::symlink(&src_wav, &link).expect("symlink");
            assert!(vault.import_sound_into_project(&slug, &link).is_err());
        }

        // Asset rights round-trip.
        assert_eq!(
            vault.load_asset_rights(&slug).expect("empty rights").len(),
            0
        );
        let records = vec![AssetRightsRecord {
            rel_path: "inputs/sfx/01-ui-select.wav".into(),
            status: "cleared".into(),
            basis: "royalty-free-commercial".into(),
            license: "Mixkit Sound Effects Free License".into(),
            attribution: "Mixkit".into(),
            reviewer: "Daniel".into(),
            updated_at: "2026-12-14T14:00:00Z".into(),
        }];
        let saved = vault
            .save_asset_rights(&slug, &records)
            .expect("save rights");
        assert!(saved.is_file());
        let loaded = vault.load_asset_rights(&slug).expect("load rights");
        assert_eq!(loaded, records);
    }

    #[test]
    fn studio_vault_does_not_redistribute_mixkit_audio_files() {
        let real_vault = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault");
        if !real_vault.is_dir() {
            return;
        }
        let mixkit_dir = real_vault.join("Audio Library/mixkit");
        assert!(
            !mixkit_dir.exists(),
            "Mixkit Sound Effects Free License forbids redistributing audio files in a source repo, tool, or template; remove {}",
            mixkit_dir.display()
        );
        let audio_readme = real_vault.join("Audio Library/README.md");
        assert!(
            audio_readme.is_file(),
            "expected Audio Library/README.md explaining CC0 and user-supplied SFX options"
        );
    }

    #[test]
    fn scans_vault_local_sfx_folder_for_user_supplied_audio() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let sfx_dir = tmp.path().join("Audio Library/SFX");
        std::fs::create_dir_all(&sfx_dir).expect("sfx dir");
        std::fs::write(sfx_dir.join("cc0-click.wav"), b"RIFFfakewav").expect("wav");

        let vault = StudioVault::new(tmp.path());
        let lib = vault.scan_sound_library();
        assert!(
            lib.iter()
                .any(|s| s.source_kind == "vault-sfx" && s.abs_path.ends_with("SFX/cc0-click.wav")),
            "expected Audio Library/SFX/cc0-click.wav in scanned sound library, got: {lib:?}"
        );
    }
}

//! Studio preferences and defaults for new videos, chosen in Settings and saved in
//! `<vault>/_system/studio-defaults.json`, so the start box needs no technical choices.

use crate::state::RenderSpeedPreset;
use std::path::{Path, PathBuf};
use vh_core::{EngineKind, ExecutionMode, ReasoningEffort};
use vh_runtime::available_models;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudioDefaults {
    pub volume: Volume,
    pub is_dark: bool,
    pub reduce_motion: bool,
    pub attach_studio_mcp_per_run: bool,
    pub speed_preset: RenderSpeedPreset,
    pub engine: EngineKind,
    pub model: String,
    pub effort: ReasoningEffort,
    pub mode: ExecutionMode,
    pub typesafe_jev_second_opinion: bool,
}

impl Default for StudioDefaults {
    fn default() -> Self {
        let engine = EngineKind::Agy;
        Self {
            volume: Volume::default(),
            is_dark: true,
            reduce_motion: false,
            attach_studio_mcp_per_run: true,
            speed_preset: RenderSpeedPreset::Balanced,
            engine,
            model: default_model_for(engine),
            // Medium: the real test films ran on it, and speed matters for a first video.
            effort: ReasoningEffort::Medium,
            mode: ExecutionMode::Auto,
            typesafe_jev_second_opinion: false,
        }
    }
}

pub fn default_model_for(engine: EngineKind) -> String {
    let models = available_models(engine);
    models
        .iter()
        .find(|m| m.is_default)
        .or_else(|| models.first())
        .map(|m| m.id.clone())
        .unwrap_or_default()
}

pub fn defaults_path(vault_root: &Path) -> PathBuf {
    vault_root.join("_system").join("studio-defaults.json")
}

// StudioApp loads settings synchronously on the UI thread. Hand the
// startup toast to the window once, without persisting it in settings.
thread_local! {
    static RECOVERY_NOTICE: std::cell::Cell<Option<String>> = const { std::cell::Cell::new(None) };
}

pub fn take_recovery_notice() -> Option<String> {
    RECOVERY_NOTICE.take()
}

fn preserve_invalid(vault_root: &Path, path: &Path) {
    let now = jiff::Timestamp::now();
    let name = format!("studio-defaults.json.broken-{}", now.as_nanosecond());
    let message = match std::fs::rename(path, path.with_file_name(&name)) {
        Ok(()) => format!("Settings reset. Invalid file saved as _system/{name}"),
        Err(err) => format!("Settings invalid. Could not back up studio-defaults.json: {err}"),
    };
    let log = vh_runtime::StudioDiagnosticsLog::for_vault(vault_root);
    if let Err(err) = log.append_entry(&vh_runtime::diagnostics::DiagnosticsEntry {
        timestamp: now.to_string(),
        level: "warn".into(),
        event: "settings.invalid".into(),
        run_id: String::new(),
        engine: None,
        model: None,
        session_id: None,
        message: message.clone(),
        duration_ms: None,
        tokens_in: None,
        tokens_out: None,
        exit_code: None,
    }) {
        eprintln!("{message}. Could not write diagnostics: {err}");
    }
    RECOVERY_NOTICE.set(Some(message));
}

impl StudioDefaults {
    /// Reads saved defaults. A missing, unreadable or invalid file gives the built-in ones;
    /// an unknown model for the saved engine falls back to that engine's default model.
    pub fn load(vault_root: &Path) -> Self {
        let path = defaults_path(vault_root);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return Self::default();
        };
        if !meta.is_file() {
            return Self::default();
        }
        if meta.len() <= 64 * 1024 {
            let Ok(bytes) = std::fs::read(&path) else {
                return Self::default();
            };
            if let Ok(value @ serde_json::Value::Object(_)) = serde_json::from_slice(&bytes) {
                return Self::from_value(&value);
            }
        }
        preserve_invalid(vault_root, &path);
        Self::default()
    }

    #[cfg(test)]
    pub fn parse(text: &str) -> Self {
        serde_json::from_str(text).map_or_else(|_| Self::default(), |v| Self::from_value(&v))
    }

    fn from_value(v: &serde_json::Value) -> Self {
        let base = Self::default();
        let field = |k: &str| v.get(k).and_then(serde_json::Value::as_str);
        let engine = field("engine").and_then(EngineKind::parse).unwrap_or(base.engine);
        let model = field("model")
            .filter(|m| available_models(engine).iter().any(|o| o.id == *m))
            .map_or_else(|| default_model_for(engine), str::to_owned);
        Self {
            volume: Volume::load(v),
            is_dark: v
                .get("is_dark")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(base.is_dark),
            reduce_motion: v
                .get("reduce_motion")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(base.reduce_motion),
            attach_studio_mcp_per_run: v
                .get("attach_studio_mcp_per_run")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(base.attach_studio_mcp_per_run),
            speed_preset: match field("speed_preset") {
                Some("full") => RenderSpeedPreset::FullPower,
                Some("quiet") => RenderSpeedPreset::Quiet,
                _ => base.speed_preset,
            },
            engine,
            model,
            effort: field("effort")
                .and_then(ReasoningEffort::parse)
                .unwrap_or(base.effort),
            typesafe_jev_second_opinion: v.get("typesafe_jev_second_opinion")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            mode: field("mode").and_then(ExecutionMode::parse).unwrap_or(base.mode),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({
            "volume": self.volume.level,
            "muted": self.volume.muted,
            "is_dark": self.is_dark,
            "reduce_motion": self.reduce_motion,
            "attach_studio_mcp_per_run": self.attach_studio_mcp_per_run,
            "speed_preset": match self.speed_preset {
                RenderSpeedPreset::FullPower => "full",
                RenderSpeedPreset::Balanced => "balanced",
                RenderSpeedPreset::Quiet => "quiet",
            },
            "engine": self.engine.as_str(),
            "model": self.model,
            "effort": self.effort.as_str(),
            "mode": self.mode.as_str(),
            "typesafe_jev_second_opinion": self.typesafe_jev_second_opinion,
        })
        .to_string()
    }

    /// Saves atomically (write a temporary file, then rename).
    pub fn save(&self, vault_root: &Path) -> std::io::Result<()> {
        let path = defaults_path(vault_root);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        vh_core::fs::write_atomic(&path, self.to_json().as_bytes())
    }

    pub fn model_label(&self) -> String {
        available_models(self.engine)
            .into_iter()
            .find(|m| m.id == self.model)
            .map_or_else(|| self.model.clone(), |m| m.label)
    }

    /// One plain line for the start box, such as
    /// "Uses Claude, Sonnet 5.5, high effort, works on its own".
    pub fn summary_line(&self) -> String {
        format!(
            "Uses {}, {}, {} effort, {}",
            self.engine.short_label(),
            self.model_label(),
            effort_words(self.effort),
            mode_words(self.mode)
        )
    }
}

pub fn effort_words(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
        ReasoningEffort::XHigh => "highest",
    }
}

pub fn mode_words(mode: ExecutionMode) -> &'static str {
    match mode {
        ExecutionMode::ReadOnly => "read-only",
        ExecutionMode::Edit => "edit",
        ExecutionMode::Auto => "auto",
        ExecutionMode::FullAccess => "full access",
    }
}

/// Keep the last audible level even when dragging to silence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    level: u8,
    muted: bool,
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            level: 100,
            muted: false,
        }
    }
}

impl Volume {
    fn load(v: &serde_json::Value) -> Self {
        let level = v["volume"].as_u64().unwrap_or(100).min(100) as u8;
        Self {
            level: if level == 0 { 100 } else { level },
            muted: level == 0 || v["muted"].as_bool().unwrap_or(false),
        }
    }

    pub fn effective(self) -> u8 {
        if self.muted { 0 } else { self.level }
    }

    pub fn toggle(&mut self) {
        self.muted = !self.muted;
    }

    pub fn set(&mut self, level: u8) {
        self.muted = level == 0;
        if !self.muted {
            self.level = level.min(100);
        }
    }

    pub fn step(self, up: bool) -> u8 {
        if up {
            (self.effective() + 5).min(100)
        } else {
            self.effective().saturating_sub(5)
        }
    }
}

#[cfg(test)]
#[test]
fn volume_restore_steps_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = StudioDefaults::parse("{}");
    let v = &mut settings.volume;
    assert_eq!(v.effective(), 100);
    assert_eq!(v.step(true), 100);
    v.set(255);
    assert_eq!(v.step(false), 95);
    v.set(37);
    assert_eq!((v.step(false), v.step(true)), (32, 42));
    v.toggle();
    assert_eq!(v.effective(), 0);
    settings.save(dir.path()).unwrap();
    let mut restored = StudioDefaults::load(dir.path()).volume;
    assert_eq!(restored.effective(), 0);
    assert_eq!(restored.step(false), 0);
    restored.toggle();
    assert_eq!(restored.effective(), 37);
    restored.set(0);
    assert_eq!(restored.effective(), 0);
    restored.toggle();
    assert_eq!(restored.effective(), 37);
}
#[cfg(test)]
mod tests {
    use super::{StudioDefaults, default_model_for};
    use vh_core::{EngineKind, ExecutionMode, ReasoningEffort};

    #[test]
    fn h8_corrupt_settings_are_preserved_logged_and_announced_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = super::defaults_path(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bad in [b"{broken".as_slice(), b"[]", &[0xff]] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(StudioDefaults::load(root), StudioDefaults::default());
            assert!(!path.exists());
            let notice = super::take_recovery_notice().unwrap();
            let log = vh_runtime::StudioDiagnosticsLog::for_vault(root);
            let entries = std::fs::read_to_string(log.log_path()).unwrap();
            let backup = std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .flatten()
                .find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("studio-defaults.json.broken-")
                        && std::fs::read(e.path()).unwrap() == bad
                })
                .unwrap();
            let name = backup.file_name();
            assert!(entries.contains(name.to_str().unwrap()));
            assert!(notice.contains(name.to_str().unwrap()));
            assert!(super::take_recovery_notice().is_none());
            StudioDefaults::load(root);
            assert!(super::take_recovery_notice().is_none());
        }
    }

    #[test]
    fn h8_independent_saves_publish_whole_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = super::defaults_path(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let shared = path.with_extension("json.tmp");
        std::fs::write(&shared, "other writer").unwrap();
        let a = StudioDefaults::default();
        let b = StudioDefaults {
            mode: ExecutionMode::Edit,
            ..a.clone()
        };
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for settings in [&a, &b] {
                let barrier = &start;
                scope.spawn(move || {
                    barrier.wait();
                    settings.save(root).unwrap();
                });
            }
        });
        let saved = std::fs::read_to_string(path).unwrap();
        assert!(saved == a.to_json() || saved == b.to_json());
        assert_eq!(std::fs::read_to_string(shared).unwrap(), "other writer");
    }

    #[test]
    fn defaults_round_trip_through_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(StudioDefaults::load(dir.path()), StudioDefaults::default());
        let chosen = StudioDefaults {
            engine: EngineKind::Claude,
            model: default_model_for(EngineKind::Claude),
            effort: ReasoningEffort::Medium,
            mode: ExecutionMode::Edit,
            typesafe_jev_second_opinion: true,
            ..StudioDefaults::default()
        };
        chosen.save(dir.path()).expect("save");
        assert_eq!(StudioDefaults::load(dir.path()), chosen);
        let line = chosen.summary_line();
        assert!(line.starts_with("Uses Claude, "), "{line}");
        assert!(line.contains("medium effort"), "{line}");
    }

    #[test]
    fn jev_is_opt_in_and_survives_reload() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut defaults = StudioDefaults::load(dir.path());
        assert!(!defaults.typesafe_jev_second_opinion);
        assert!(!StudioDefaults::parse(r#"{"engine":"claude"}"#).typesafe_jev_second_opinion);
        for enabled in [true, false] {
            defaults.typesafe_jev_second_opinion = enabled;
            defaults.save(dir.path()).expect("save");
            assert_eq!(StudioDefaults::load(dir.path()), defaults);
        }
    }

    #[test]
    fn new_videos_default_to_medium_effort() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(StudioDefaults::load(dir.path()).effort, ReasoningEffort::Medium);
        assert!(StudioDefaults::default().summary_line().contains("medium effort"));
    }

    #[test]
    fn unknown_values_fall_back_safely() {
        let d = StudioDefaults::parse(r#"{"engine":"codex","model":"nope","effort":"x"}"#);
        assert_eq!(d.engine, EngineKind::Codex);
        assert_eq!(d.model, default_model_for(EngineKind::Codex));
        assert_eq!(d.effort, StudioDefaults::default().effort);
        assert_eq!(StudioDefaults::parse("not json"), StudioDefaults::default());
    }
}

//! Provider model discovery. Only listing commands run here, never a prompt.
use crate::{ModelOption, find_engine_binary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{LazyLock, RwLock, mpsc},
    time::{Duration, SystemTime},
};
use vh_core::{EngineKind as Engine, ReasoningEffort as Effort};

#[derive(Clone, Serialize, Deserialize)]
pub struct CodexInfo {
    pub path: PathBuf,
    pub version: String,
    pub hint: Option<String>,
}

pub fn codex_info() -> Option<CodexInfo> {
    CURRENT.read().unwrap().codex_info.clone()
}

#[derive(Clone, Serialize, Deserialize)]
struct Catalog {
    #[serde(default)]
    codex_info: Option<CodexInfo>,
    checked: u64,
    codex: Vec<ModelOption>,
    claude: Vec<ModelOption>,
    agy: Vec<ModelOption>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 128
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn entries(rows: &Value, engine: Engine) -> Vec<ModelOption> {
    let mut models = Vec::new();
    for m in rows.as_array().into_iter().flatten() {
        if m["hidden"] == true
            || m["deprecated"] == true
            || m["visibility"] == "hide"
            || m["section"] == "deprecated"
        {
            continue;
        }
        let (id, label, levels) = if engine == Engine::Claude {
            (&m["id"], &m["name"], &m["thinking"]["effort_options"])
        } else if m["slug"].is_string() {
            (
                &m["slug"],
                &m["display_name"],
                &m["supported_reasoning_levels"],
            )
        } else {
            (
                &m["model"],
                &m["displayName"],
                &m["supportedReasoningEfforts"],
            )
        };
        let Some(id) = id.as_str().filter(|id| valid_id(id)) else {
            continue;
        };
        let label = label.as_str().unwrap_or(id);
        let label = if engine == Engine::Claude {
            format!("Claude {label}")
        } else {
            label
                .replace("-Astra", " Astra")
                .replace("-Sol", " Sol")
                .replace("-Luna", " Luna")
                .replace("-Terra", " Terra")
        };
        let efforts = levels
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                Effort::parse(
                    e["reasoningEffort"]
                        .as_str()
                        .or(e["effort"].as_str())
                        .or(e["id"].as_str())?,
                )
            })
            .filter(|e| engine != Engine::Claude || *e != Effort::XHigh)
            .collect::<Vec<_>>();
        let default_effort = m["defaultReasoningEffort"]
            .as_str()
            .or(m["default_reasoning_level"].as_str())
            .and_then(Effort::parse)
            .unwrap_or(Effort::Medium);
        models.push(ModelOption {
            id: id.into(),
            label,
            efforts,
            default_effort,
            is_default: m["isDefault"] == true || m["priority"] == 1,
            description: m["description"]
                .as_str()
                .unwrap_or("Earlier release")
                .chars()
                .take(90)
                .collect(),
        });
    }
    if engine == Engine::Claude {
        models.sort_by_key(|m| {
            std::cmp::Reverse(
                m.label
                    .split_whitespace()
                    .last()
                    .unwrap_or("")
                    .split('.')
                    .map(|s| s.parse::<u32>().unwrap_or(0))
                    .collect::<Vec<_>>(),
            )
        });
    }
    if engine == Engine::Claude {
        mark_default(&mut models);
    }
    models
}

fn mark_default(models: &mut [ModelOption]) {
    if !models.iter().any(|m| m.is_default)
        && let Some(first) = models.first_mut()
    {
        first.is_default = true;
    }
}

fn agy_models(text: &str) -> Vec<ModelOption> {
    let mut models = Vec::new();
    for line in text.lines() {
        if line.to_ascii_lowercase().contains("deprecated") {
            continue;
        }
        let Some(id) = line
            .split_whitespace()
            .next()
            .filter(|s| s.starts_with("gemini-") || s.starts_with("claude-"))
        else {
            continue;
        };
        if !valid_id(id) || models.iter().any(|m: &ModelOption| m.id == id) {
            continue;
        }
        let (base, effort) = id
            .rsplit_once('-')
            .and_then(|(b, e)| Effort::parse(e).map(|e| (b, Some(e))))
            .unwrap_or((id, None));
        let display = line
            .trim()
            .strip_prefix(id)
            .unwrap_or_default()
            .trim()
            .trim_end_matches("(default)")
            .trim();
        let label = if display.is_empty() {
            base
        } else if effort.is_some() {
            display.split_once(" (").map_or(display, |(name, _)| name)
        } else {
            display
        };
        models.push(ModelOption {
            id: id.into(),
            label: label.to_owned(),
            description: if base.contains("orchestrator") {
                "Coordinate work across agents"
            } else if base.starts_with("claude-") {
                "Claude through Antigravity"
            } else {
                "Gemini through Antigravity"
            }
            .into(),
            efforts: effort.into_iter().collect(),
            default_effort: effort.unwrap_or(Effort::Medium),
            is_default: line.to_lowercase().contains("default"),
        });
    }
    if !models.iter().any(|m| m.is_default)
        && let Some(neon) = models.iter_mut().find(|m| m.id == "gemini-4-neon-high")
    {
        neon.is_default = true;
    }
    mark_default(&mut models);
    models
}

static BUNDLED_CODEX: LazyLock<Vec<ModelOption>> = LazyLock::new(|| {
    entries(
        &serde_json::from_str(include_str!("codex_models.json")).unwrap(),
        Engine::Codex,
    )
});

static CURRENT: LazyLock<RwLock<Catalog>> = LazyLock::new(|| {
    RwLock::new(Catalog {
        checked: 0,
        codex_info: None,
        codex: BUNDLED_CODEX.clone(),
        claude: entries(
            &serde_json::from_str(include_str!("claude_models.json")).unwrap(),
            Engine::Claude,
        ),
        agy: agy_models(include_str!("agy_models.tsv")),
    })
});

pub fn available_models(engine: Engine) -> Vec<ModelOption> {
    let c = CURRENT.read().unwrap();
    match engine {
        Engine::Claude => &c.claude,
        Engine::Codex => &c.codex,
        Engine::Agy => &c.agy,
    }
    .clone()
}

fn read_json(path: &Path) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    serde_json::from_reader(file.take(4 * 1024 * 1024)).ok()
}

fn claude_cache(home: &Path) -> Vec<ModelOption> {
    let dir = home.join(".claude/cache/model-catalog");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with("-cc.json"))
        .filter_map(|f| read_json(&f.path()))
        .max_by_key(|c| c["fetchedAt"].as_u64())
        .map_or_else(Vec::new, |c| {
            entries(&c["catalog"]["config"]["models"], Engine::Claude)
        })
}

fn codex_list(mut input: impl Write, output: impl Read) -> Option<Vec<ModelOption>> {
    writeln!(input,"{}",json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"models","version":"1"}}})).ok()?;
    let mut lines = BufReader::new(output.take(4 * 1024 * 1024)).lines();
    let mut response = |id: u64| loop {
        let v: Value = serde_json::from_str(&lines.next()?.ok()?).ok()?;
        if v["id"] == id {
            return v.get("result").cloned();
        }
    };
    response(1)?;
    writeln!(input, "{}", json!({"method":"initialized"})).ok()?;
    let mut cursor = Value::Null;
    let mut models = Vec::new();
    for id in 2..32 {
        writeln!(
            input,
            "{}",
            json!({"method":"model/list","id":id,"params":{"includeHidden":false,"cursor":cursor}})
        )
        .ok()?;
        let page = response(id)?;
        models.extend(entries(&page["data"], Engine::Codex));
        cursor = page["nextCursor"].clone();
        if cursor.is_null() {
            mark_default(&mut models);
            return Some(models);
        }
    }
    None
}

fn list(engine: Engine) -> Option<Vec<ModelOption>> {
    let mut cmd = Command::new(find_engine_binary(engine)?);
    cmd.arg(if engine == Engine::Codex {
        "app-server"
    } else {
        "models"
    })
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = vh_core::proc::spawn_media_child(&mut cmd).ok()?;
    let input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let rows = if engine == Engine::Codex {
            codex_list(input, output)
        } else {
            drop(input);
            String::from_utf8(vh_core::proc::drain_pipe_bounded(output, 512 * 1024))
                .ok()
                .map(|s| agy_models(&s))
        };
        let _ = tx.send(rows);
    });
    let rows = rx.recv_timeout(Duration::from_secs(12)).ok().flatten();
    let status = child.try_wait();
    if let Ok(Some(status)) = status {
        if !status.success() {
            return None;
        }
    } else {
        vh_core::proc::kill_process_group_and_reap(&mut child);
    }
    rows
}

fn cache_path(home: &Path) -> PathBuf {
    home.join(".cache/clipnic/models.json")
}

pub fn load_cache(home: &Path) {
    if let Some(c) =
        read_json(&cache_path(home)).and_then(|v| serde_json::from_value::<Catalog>(v).ok())
        && [&c.agy, &c.claude, &c.codex]
            .iter()
            .all(|rows| !rows.is_empty() && rows.iter().all(|m| valid_id(&m.id)))
    {
        *CURRENT.write().unwrap() = c;
    }
}

fn update_hint(rows: &[ModelOption]) -> Option<String> {
    let newest = BUNDLED_CODEX.first()?;
    (!rows.iter().any(|m| m.id == newest.id)).then(|| {
        format!(
            "Codex did not list {}. Update Codex, then click Refresh.",
            newest.label
        )
    })
}

pub fn refresh(home: &Path, force: bool) -> usize {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = LOCK.try_lock() else {
        return 0;
    };
    let mut c = CURRENT.read().unwrap().clone();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let detected = crate::engine::probe_codex();
    let unchanged = c
        .codex_info
        .as_ref()
        .map(|info| (&info.path, &info.version))
        == detected.as_ref().map(|(path, version)| (path, version));
    if !force && unchanged && now >= c.checked && now - c.checked < 86400 {
        // A newer Clipnic build may bundle a new model even with the same CLI.
        if let Some(info) = &mut c.codex_info {
            info.hint = update_hint(&c.codex);
        }
        *CURRENT.write().unwrap() = c;
        return 0;
    }
    let fresh_codex = detected
        .as_ref()
        .and_then(|_| list(Engine::Codex))
        .unwrap_or_default();
    let listed = !fresh_codex.is_empty();
    c.codex_info = detected.map(|(path, version)| CodexInfo {
        path,
        version,
        hint: if listed {
            update_hint(&fresh_codex)
        } else {
            Some("Could not refresh Codex models. Showing saved models.".into())
        },
    });
    let mut count = 0;
    for (rows, fresh) in [
        (&mut c.claude, claude_cache(home)),
        (&mut c.codex, fresh_codex),
        (&mut c.agy, list(Engine::Agy).unwrap_or_default()),
    ] {
        if !fresh.is_empty() {
            *rows = fresh;
            count += 1;
        }
    }
    if count == 0 {
        c.checked = 0;
        *CURRENT.write().unwrap() = c;
        return 0;
    }
    c.checked = if !listed && c.codex_info.is_some() {
        0
    } else {
        now
    };
    let path = cache_path(home);
    if let Some(dir) = path.parent()
        && fs::create_dir_all(dir).is_ok()
        && let Ok(bytes) = serde_json::to_vec(&c)
    {
        let stage = path.with_extension(format!("{}.tmp", ulid::Ulid::new()));
        if fs::write(&stage, bytes).is_ok() {
            let _ = fs::rename(stage, path);
        }
    }
    *CURRENT.write().unwrap() = c;
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_catalogs_filter_hidden_and_deprecated_models() {
        let agy = available_models(Engine::Agy);
        assert_eq!(agy.len(), 20);
        assert!(
            agy.iter()
                .any(|m| m.id == "gemini-4-carbon-low" && m.label == "Gemini 4 Carbon")
        );
        let codex = available_models(Engine::Codex);
        assert_eq!(codex.len(), 9);
        assert_eq!(codex[0].label, "GPT-6.3 Astra");
        assert!(!codex.iter().any(|m| m.id == "gpt-reserve"));
        let claude = available_models(Engine::Claude);
        assert_eq!(claude.len(), 12);
        assert!(!claude.iter().any(|m| m.id == "claude-sonnet-4-6"));
        assert!(claude.iter().any(|m| m.id == "claude-fable-5-2"));
        assert!(
            claude
                .iter()
                .any(|m| m.id == "claude-haiku-4-5-20251001" && m.efforts.is_empty())
        );
    }

    #[test]
    fn model_list_handles_notifications_pagination_and_effort_subsets() {
        let response = br#"{"id":1,"result":{}}
{"method":"warning"}
{"id":2,"result":{"data":[{"model":"gpt-a","displayName":"A","supportedReasoningEfforts":[{"reasoningEffort":"low"}]}],"nextCursor":"next"}}
{"id":3,"result":{"data":[{"model":"gpt-b","displayName":"B","isDefault":true},{"model":"hidden","hidden":true}],"nextCursor":null}}
"#;
        let mut requests = Vec::new();
        let models = codex_list(&mut requests, &response[..]).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].efforts, [Effort::Low]);
        assert!(!models[0].is_default && models[1].is_default);
        let sent = String::from_utf8(requests).unwrap();
        assert!(sent.contains(r#""cursor":"next""#));
        assert!(!sent.contains("turn/start"));
    }

    #[test]
    fn fallback_claude_catalog_omits_mythos_while_live_cache_allows_it() {
        let fallback = available_models(Engine::Claude);
        assert!(
            !fallback.iter().any(|m| m.id.starts_with("claude-mythos-")),
            "built-in fallback catalog must not include claude-mythos-* entries: {:?}",
            fallback.iter().map(|m| m.id.as_str()).collect::<Vec<_>>()
        );

        let tmp = tempfile::tempdir().unwrap();
        let cache_dir = tmp.path().join(".claude/cache/model-catalog");
        fs::create_dir_all(&cache_dir).unwrap();
        let live_payload = json!({
            "fetchedAt": 1790000000u64,
            "catalog": {
                "config": {
                    "models": [
                        {
                            "id": "claude-opus-5-5",
                            "name": "Opus 5.5",
                            "priority": 1,
                            "thinking": { "effort_options": [{ "id": "high" }] }
                        },
                        {
                            "id": "claude-mythos-5-2",
                            "name": "Mythos 5.2",
                            "section": "overflow",
                            "thinking": { "effort_options": [{ "id": "high" }] }
                        }
                    ]
                }
            }
        });
        fs::write(
            cache_dir.join("live-cc.json"),
            serde_json::to_vec(&live_payload).unwrap(),
        )
        .unwrap();

        let live = claude_cache(tmp.path());
        assert!(
            live.iter().any(|m| m.id == "claude-mythos-5-2"),
            "live local Claude Code catalog should still show claude-mythos-*"
        );
    }

    #[test]
    fn agy_preserves_listed_ids() {
        let rows = agy_models(
            "Available models:\n gemini-4-neon (default)\n gemini-old deprecated\n gemini-4-flash",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "gemini-4-neon");
        assert_eq!(rows[0].efforts, [] as [Effort; 0]);
    }

    static CATALOG_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct CatalogReset(Catalog);
    impl Drop for CatalogReset {
        fn drop(&mut self) {
            *CURRENT.write().unwrap() = self.0.clone();
        }
    }

    struct EnvReset(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for EnvReset {
        fn drop(&mut self) {
            for (k, v) in self.0.drain(..).rev() {
                // SAFETY: serialized under CATALOG_TEST_LOCK in unit tests.
                unsafe {
                    match v {
                        Some(val) => std::env::set_var(k, val),
                        None => std::env::remove_var(k),
                    }
                }
            }
        }
    }

    #[test]
    fn atk2_corrupt_and_invalid_cache_files_preserve_fallback_catalog() {
        let _lock = CATALOG_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CatalogReset(CURRENT.read().unwrap().clone());
        let baseline_claude = available_models(Engine::Claude);
        let baseline_codex = available_models(Engine::Codex);
        let baseline_agy = available_models(Engine::Agy);

        let tmp = tempfile::tempdir().unwrap();
        let path = cache_path(tmp.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();

        let bad_payloads = [
            b"{not valid json".to_vec(),
            b"[]".to_vec(),
            serde_json::to_vec(&json!({"checked": 100, "codex": [], "claude": [], "agy": []}))
                .unwrap(),
            serde_json::to_vec(&json!({
                "checked": 100,
                "codex": [{"id": "--inject", "label": "Bad", "default_effort": "medium", "efforts": ["low"], "description": "x", "is_default": true}],
                "claude": baseline_claude,
                "agy": baseline_agy
            }))
            .unwrap(),
        ];

        for payload in bad_payloads {
            fs::write(&path, payload).unwrap();
            load_cache(tmp.path());
            assert_eq!(available_models(Engine::Claude), baseline_claude);
            assert_eq!(available_models(Engine::Codex), baseline_codex);
            assert_eq!(available_models(Engine::Agy), baseline_agy);
        }
    }

    #[test]
    fn atk2_future_cache_timestamp_triggers_refresh_and_does_not_freeze_catalog() {
        let _lock = CATALOG_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CatalogReset(CURRENT.read().unwrap().clone());
        let tmp = tempfile::tempdir().unwrap();
        let _env = EnvReset(
            ["CLIPNIC_CODEX_BIN", "CLIPNIC_AGY_BIN", "VIDEO_HUB_CODEX_BIN", "VIDEO_HUB_AGY_BIN"]
                .into_iter()
                .map(|k| (k, std::env::var_os(k)))
                .collect(),
        );
        // Point codex/agy to nonexistent paths so refresh is strictly offline.
        let missing = tmp.path().join("no-such-bin");
        // SAFETY: serialized under CATALOG_TEST_LOCK.
        unsafe {
            std::env::set_var("CLIPNIC_CODEX_BIN", &missing);
            std::env::set_var("CLIPNIC_AGY_BIN", &missing);
        }

        // Write a cache file stamped 1 year into the future.
        let mut future_cat = CURRENT.read().unwrap().clone();
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        future_cat.checked = now + 365 * 86400;
        let path = cache_path(tmp.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_vec(&future_cat).unwrap()).unwrap();
        load_cache(tmp.path());

        // Add a fresh local Claude catalog and verify non-forced refresh runs despite future timestamp.
        let claude_dir = tmp.path().join(".claude/cache/model-catalog");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join("fresh-cc.json"),
            serde_json::to_vec(&json!({
                "fetchedAt": now,
                "catalog": {
                    "config": {
                        "models": [{
                            "id": "claude-opus-5-5",
                            "name": "Opus 5.5",
                            "thinking": { "effort_options": [{ "id": "high" }] }
                        }]
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let updated = refresh(tmp.path(), false);
        assert_eq!(
            updated, 1,
            "cache with future timestamp must not suppress startup refresh"
        );
        assert_eq!(available_models(Engine::Claude).len(), 1);
    }

    #[test]
    fn atk2_offline_refresh_must_not_stamp_checked_and_block_subsequent_online_refresh() {
        let _lock = CATALOG_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CatalogReset(CURRENT.read().unwrap().clone());
        let tmp = tempfile::tempdir().unwrap();
        let _env = EnvReset(
            ["CLIPNIC_CODEX_BIN", "CLIPNIC_AGY_BIN", "VIDEO_HUB_CODEX_BIN", "VIDEO_HUB_AGY_BIN"]
                .into_iter()
                .map(|k| (k, std::env::var_os(k)))
                .collect(),
        );
        let missing = tmp.path().join("offline-missing-bin");
        // SAFETY: serialized under CATALOG_TEST_LOCK.
        unsafe {
            std::env::set_var("CLIPNIC_CODEX_BIN", &missing);
            std::env::set_var("CLIPNIC_AGY_BIN", &missing);
        }

        // Start from unchecked state (checked = 0) and run startup refresh while offline.
        CURRENT.write().unwrap().checked = 0;
        let first_updated = refresh(tmp.path(), false);
        assert_eq!(first_updated, 0, "offline refresh updates 0 providers");

        // Now local Claude catalog becomes available; next startup refresh (force=false)
        // should NOT be suppressed for 24h by the failed offline attempt.
        let claude_dir = tmp.path().join(".claude/cache/model-catalog");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join("online-cc.json"),
            serde_json::to_vec(&json!({
                "fetchedAt": 1790000001u64,
                "catalog": {
                    "config": {
                        "models": [{
                            "id": "claude-sonnet-5-5",
                            "name": "Sonnet 5.5",
                            "thinking": { "effort_options": [{ "id": "medium" }, { "id": "high" }] }
                        }]
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let second_updated = refresh(tmp.path(), false);
        assert_eq!(
            second_updated, 1,
            "an offline refresh with 0 updated providers must not stamp checked=now and block startup refresh for 24h"
        );
    }

    #[test]
    fn atk2_mythos_absent_from_all_built_in_fallback_catalogs() {
        let _lock = CATALOG_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for engine in [Engine::Claude, Engine::Codex, Engine::Agy] {
            for m in available_models(engine) {
                assert!(
                    !m.id.to_ascii_lowercase().contains("mythos")
                        && !m.label.to_ascii_lowercase().contains("mythos"),
                    "Mythos must be absent from fallback catalog for {engine:?}: {m:?}"
                );
            }
        }
    }

    #[test]
    fn atk2_claude_command_omits_or_clamps_unsupported_effort_for_model() {
        let _lock = CATALOG_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _reset = CatalogReset(CURRENT.read().unwrap().clone());
        // Simulate a catalog model that only supports Medium and High (not Low).
        {
            let mut cat = CURRENT.write().unwrap();
            cat.claude.push(ModelOption {
                id: "claude-restricted-5".into(),
                label: "Claude Restricted 5".into(),
                default_effort: Effort::Medium,
                efforts: vec![Effort::Medium, Effort::High],
                description: "Restricted effort model".into(),
                is_default: false,
            });
        }
        let req = crate::RunRequest {
            engine: Engine::Claude,
            execution_mode: vh_core::ExecutionMode::Auto,
            working_dir: std::env::temp_dir(),
            system_prompt: String::new(),
            prompt: "hi".into(),
            model: Some("claude-restricted-5".into()),
            reasoning_effort: Effort::Low,
            session_id: None,
            allowed_tools: vec![],
            mcp_server_cmd: None,
            isolate_mcp: false,
            studio_env: std::collections::BTreeMap::new(),
            prepend_path: None,
        };
        let cmd = crate::build_claude_cmd(Path::new("/usr/bin/claude"), &req, None);
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let effort_idx = args.iter().position(|a| a == "--effort");
        if let Some(i) = effort_idx {
            let sent = args.get(i + 1).map(String::as_str);
            assert_ne!(
                sent,
                Some("low"),
                "build_claude_cmd emitted unsupported --effort low for claude-restricted-5: {args:?}"
            );
        }
    }
}

#[cfg(all(test, unix))]
mod picker_tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn fake(home: &Path, dir: &str, version: &str, model: &str) -> PathBuf {
        let path = home.join(dir).join("codex");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then echo "codex-cli {version}"; exit 0; fi
[ "$1" = app-server ] || exit 1
read -r init
echo '{{"id":1,"result":{{}}}}'
read -r ready
read -r list
echo '{{"id":2,"result":{{"data":[{{"model":"{model}"}}]}}}}'
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    // Isolate HOME, PATH and the process-wide catalog from parallel tests.
    fn isolated(name: &str) -> Option<PathBuf> {
        if let Some(home) = std::env::var_os("PICKER_CHILD") {
            return Some(home.into());
        }
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .arg(name)
                .env_clear()
                .env("PICKER_CHILD", home)
                .env("HOME", home)
                .env(
                    "PATH",
                    std::env::join_paths(["broken", "bin", "other"].map(|d| home.join(d))).unwrap()
                )
                .env("CLIPNIC_AGY_BIN", home.join("missing"))
                .status()
                .unwrap()
                .success()
        );
        None
    }

    #[test]
    fn picker_path_and_newest() {
        let Some(home) = isolated("picker_path_and_newest") else {
            return;
        };
        for dir in [".local/bin", ".npm-global/bin", ".cargo/bin"] {
            fake(&home, dir, "0.8.0", "old");
        }
        let bin = fake(&home, "bin", "0.9.0", "old");
        assert_eq!(find_engine_binary(Engine::Codex), Some(bin.clone()));
        let broken = fake(&home, "broken", "", "");
        fs::write(broken, "#!/bin/sh\nexit 1\n").unwrap();
        let other = fake(&home, "other", "0.10.0", "new");
        refresh(&home, true);
        assert_eq!(find_engine_binary(Engine::Codex), Some(other.clone()));
        fs::remove_file(&other).unwrap();
        symlink(&bin, &other).unwrap();
        refresh(&home, true);
        assert_eq!(find_engine_binary(Engine::Codex), Some(bin.clone()));
        fs::remove_file(bin).unwrap();
        refresh(&home, true);
        assert_eq!(
            find_engine_binary(Engine::Codex),
            Some(home.join(".local/bin/codex"))
        );
    }

    #[test]
    fn picker_catalog_update() {
        let Some(home) = isolated("picker_catalog_update") else {
            return;
        };
        let bin = fake(&home, "bin", "0.9.0", "old");
        assert_eq!(refresh(&home, false), 1);
        let saved = read_json(&cache_path(&home)).unwrap();
        let info = &saved["codex_info"];
        assert_eq!(info["path"], json!(bin));
        assert_eq!(info["version"], "0.9.0");
        let hint = info["hint"].as_str().unwrap();
        assert!(hint.contains("GPT-6.3 Astra") && hint.contains("Update Codex"));
        assert_eq!(refresh(&home, false), 0);
        fake(&home, "bin", "0.10.0", "gpt-6.3-astra");
        assert_eq!(refresh(&home, false), 1);
        assert!(read_json(&cache_path(&home)).unwrap()["codex_info"]["hint"].is_null());
    }

    #[test]
    fn picker_banner_and_unversioned_codex_still_lists() {
        let Some(home) = isolated("picker_banner_and_unversioned_codex_still_lists") else {
            return;
        };
        let path = home.join("bin/codex");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Leading date token before the real dotted version must still parse.
        fs::write(
            &path,
            r#"#!/bin/sh
if [ "$1" = --version ]; then echo "2026-12-18 codex-cli v0.11.0"; exit 0; fi
[ "$1" = app-server ] || exit 1
read -r init
echo '{"id":1,"result":{}}'
read -r ready
read -r list
echo '{"id":2,"result":{"data":[{"model":"gpt-6.3-astra"}]}}'
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(refresh(&home, true), 1);
        let saved = read_json(&cache_path(&home)).unwrap();
        assert_eq!(saved["codex_info"]["version"], "0.11.0");

        // Unversioned CLI (--version fails) must still run app-server model listing.
        fs::write(
            &path,
            r#"#!/bin/sh
if [ "$1" = --version ]; then exit 1; fi
[ "$1" = app-server ] || exit 1
read -r init
echo '{"id":1,"result":{}}'
read -r ready
read -r list
echo '{"id":2,"result":{"data":[{"model":"old-model"}]}}'
"#,
        )
        .unwrap();
        assert_eq!(refresh(&home, true), 1);
        let saved = read_json(&cache_path(&home)).unwrap();
        assert_eq!(saved["codex_info"]["version"], "unknown");
        assert!(saved["codex_info"]["hint"].as_str().unwrap().contains("Update Codex"));
    }
}

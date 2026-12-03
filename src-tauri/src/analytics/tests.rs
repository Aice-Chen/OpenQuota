use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use chrono::{Duration, TimeZone, Utc};
use rusqlite::Connection;
use tempfile::tempdir;

use super::{
    capacity::record_snapshot_observations,
    collector::{CollectorSources, IsolatedCageSource, IsolatedRootSource},
    export::CSV_HEADER,
    models::{
        AnalyticsExportFormat, AnalyticsTimePreset, CapacityAnalyticsQuery, CapacityConfidence,
        TokenAnalyticsQuery,
    },
    schema,
    timeline::{self, reconcile_active_accounts},
    AnalyticsEngine,
};
use crate::{
    models::{
        LanguagePreference, MetricDefinition, MetricSection, ProviderDefinition, ProviderSnapshot,
        QuotaFormat, QuotaWindow, UsageHistory,
    },
    pricing::PricingStore,
    providers::{OwnedCacheIdentity, ProviderError, ProviderRegistry, UsageProvider},
    service::ProviderService,
    settings::SettingsService,
    storage::Storage,
};

struct MockAccountRuntime {
    definition: ProviderDefinition,
    identity: Mutex<Option<String>>,
    active: AtomicBool,
    multi_account_manager: bool,
    removable: bool,
    label: Option<String>,
}

impl MockAccountRuntime {
    fn new(
        id: &str,
        display_name: &str,
        identity: Option<&str>,
        active: bool,
        multi_account_manager: bool,
        removable: bool,
    ) -> Arc<Self> {
        let def = ProviderDefinition {
            id: id.to_owned(),
            display_name: display_name.to_owned(),
            short_name: display_name.chars().take(2).collect(),
            fallback_enabled: !removable,
            dynamic_quotas: true,
            local_usage_source_note: None,
            links: Vec::new(),
            metrics: vec![
                MetricDefinition::quota(
                    &format!("{id}.session"),
                    "Session",
                    "session",
                    true,
                    true,
                    MetricSection::AlwaysVisible,
                    !removable,
                    "S",
                ),
                MetricDefinition::quota(
                    &format!("{id}.weekly"),
                    "Weekly",
                    "weekly",
                    false,
                    true,
                    MetricSection::AlwaysVisible,
                    false,
                    "W",
                ),
            ],
        };
        Arc::new(Self {
            definition: def,
            identity: Mutex::new(identity.map(str::to_owned)),
            active: AtomicBool::new(active),
            multi_account_manager,
            removable,
            label: None,
        })
    }

    fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::SeqCst);
    }

    fn set_identity(&self, identity: Option<&str>) {
        *self.identity.lock().unwrap() = identity.map(str::to_owned);
    }
}

impl UsageProvider for MockAccountRuntime {
    fn definition(&self) -> ProviderDefinition {
        self.definition.clone()
    }

    fn has_local_credentials(&self) -> bool {
        self.identity.lock().unwrap().is_some()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        unreachable!("mock runtime uses direct storage snapshots in unit tests")
    }

    fn cache_identity(&self) -> OwnedCacheIdentity {
        match self.identity.lock().unwrap().clone() {
            Some(id) => OwnedCacheIdentity::Resolved(id),
            None => OwnedCacheIdentity::Unscoped,
        }
    }

    fn account_identity(&self) -> Option<String> {
        self.identity.lock().unwrap().clone()
    }

    fn account_label(&self) -> Option<String> {
        self.label.clone()
    }

    fn is_active_account(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    fn supports_account_names(&self) -> bool {
        true
    }

    fn supports_multi_account_management(&self) -> bool {
        self.multi_account_manager
    }

    fn is_removable_account(&self) -> bool {
        self.removable
    }
}

struct TestHarness {
    _dir: tempfile::TempDir,
    root: PathBuf,
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    registry: Arc<ProviderRegistry>,
    settings: Arc<SettingsService>,
    service: Arc<ProviderService>,
}

impl TestHarness {
    fn new(runtimes: Vec<Arc<dyn UsageProvider>>) -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let storage = Arc::new(Storage::open(&root.join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(root.join("pricing")).unwrap());
        let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
        let (settings_svc, _) =
            SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
        let settings = Arc::new(settings_svc);
        let service = Arc::new(ProviderService::new_with_settings(
            registry.clone(),
            storage.clone(),
            settings.clone(),
        ));
        Self {
            _dir: dir,
            root,
            storage,
            pricing,
            registry,
            settings,
            service,
        }
    }

    fn engine(&self, sources: CollectorSources) -> AnalyticsEngine {
        AnalyticsEngine::with_test_sources(
            self.storage.clone(),
            self.pricing.clone(),
            self.registry.clone(),
            self.settings.clone(),
            self.service.clone(),
            self.root.join("app-data"),
            sources,
        )
    }
}

type TestAntigravityEntry<'a> = (i64, &'a str, &'a str, &'a str, u64, u64, u64, u64);

#[allow(clippy::too_many_arguments)]
fn write_claude_jsonl_line(
    ts_rfc3339: &str,
    msg_id: &str,
    req_id: &str,
    model: &str,
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
    speed: &str,
    cost_usd: Option<f64>,
) -> String {
    let mut obj = serde_json::json!({
        "timestamp": ts_rfc3339,
        "requestId": req_id,
        "message": {
            "id": msg_id,
            "model": model,
            "usage": {
                "input_tokens": input,
                "cache_creation_input_tokens": cache_write,
                "cache_read_input_tokens": cache_read,
                "output_tokens": output,
                "speed": speed
            }
        }
    });
    if let Some(cost) = cost_usd {
        obj["costUSD"] = serde_json::json!(cost);
    }
    obj.to_string()
}

fn write_antigravity_test_db(db_path: &Path, entries: &[TestAntigravityEntry<'_>]) {
    fn write_varint(out: &mut Vec<u8>, mut value: u64) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
    }
    fn field_varint(out: &mut Vec<u8>, field: u32, value: u64) {
        write_varint(out, u64::from(field) << 3);
        write_varint(out, value);
    }
    fn field_bytes(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
        write_varint(out, (u64::from(field) << 3) | 2);
        write_varint(out, payload.len() as u64);
        out.extend_from_slice(payload);
    }

    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let conn = Connection::open(db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB);
         CREATE TABLE gen_metadata (id INTEGER PRIMARY KEY AUTOINCREMENT, data BLOB);",
    )
    .unwrap();

    for (idx, (unix_secs, req_id, slug, display_name, input, cache_w, cache_r, output)) in
        entries.iter().enumerate()
    {
        let step_idx = (idx as i64) + 1;
        let resp_id = format!("resp-{req_id}");
        let mut ts_proto = Vec::new();
        field_varint(&mut ts_proto, 1, *unix_secs as u64);
        let mut step_meta = Vec::new();
        field_bytes(&mut step_meta, 1, &ts_proto);
        field_bytes(&mut step_meta, 35, resp_id.as_bytes());
        conn.execute(
            "INSERT INTO steps(idx, metadata) VALUES (?1, ?2)",
            rusqlite::params![step_idx, step_meta],
        )
        .unwrap();

        let mut usage_proto = Vec::new();
        field_varint(&mut usage_proto, 2, *input);
        field_varint(&mut usage_proto, 3, *output);
        field_varint(&mut usage_proto, 4, *cache_w);
        field_varint(&mut usage_proto, 5, *cache_r);
        field_bytes(&mut usage_proto, 7, resp_id.as_bytes());

        let mut step_kv = Vec::new();
        field_bytes(&mut step_kv, 1, b"last_step_index");
        field_bytes(&mut step_kv, 2, step_idx.to_string().as_bytes());

        let mut req_kv = Vec::new();
        field_bytes(&mut req_kv, 1, b"request_id");
        field_bytes(&mut req_kv, 2, req_id.as_bytes());

        let mut inner = Vec::new();
        field_bytes(&mut inner, 4, &usage_proto);
        field_bytes(&mut inner, 19, slug.as_bytes());
        field_bytes(&mut inner, 20, &step_kv);
        field_bytes(&mut inner, 20, &req_kv);
        field_bytes(&mut inner, 21, display_name.as_bytes());

        let mut outer = Vec::new();
        field_bytes(&mut outer, 1, &inner);
        conn.execute(
            "INSERT INTO gen_metadata(data) VALUES (?1)",
            rusqlite::params![outer],
        )
        .unwrap();
    }
}

#[test]
fn dual_track_attribution_handles_isolated_dirs_offline_switch_gaps_and_slot_promotion() {
    let claude_primary = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("aaaaaaaa11111111"),
        true,
        true,
        false,
    );
    let claude_secondary = MockAccountRuntime::new(
        "claude@bbbb2222",
        "Claude Work",
        Some("bbbbbbbb22222222"),
        false,
        false,
        true,
    );
    let grok = MockAccountRuntime::new("grok", "Grok", None, false, false, false);

    let harness = TestHarness::new(vec![claude_primary.clone(), claude_secondary.clone(), grok]);

    let mut cfg = harness.settings.get();
    cfg.language = LanguagePreference::ZhCn;
    harness.settings.update(cfg).unwrap();

    let base = Utc.with_ymd_and_hms(2026, 7, 15, 10, 0, 0).unwrap();
    let t0 = base.timestamp_millis();
    let t_verified_a = (base + Duration::minutes(10)).timestamp_millis();
    let t_switch_b = (base + Duration::minutes(40)).timestamp_millis();
    let now = base + Duration::minutes(60);

    // 1. Account A active on [10:00, 10:10], then offline switch before Account B reconciled at 10:40.
    reconcile_active_accounts(&harness.storage, &harness.registry, t0).unwrap();
    reconcile_active_accounts(&harness.storage, &harness.registry, t_verified_a).unwrap();

    claude_primary.set_active(false);
    claude_secondary.set_active(true);
    reconcile_active_accounts(&harness.storage, &harness.registry, t_switch_b).unwrap();

    let shared_root = harness.root.join("claude-shared");
    let shared_log = shared_root.join("projects/demo/session.jsonl");
    fs::create_dir_all(shared_log.parent().unwrap()).unwrap();
    fs::write(
        &shared_log,
        [
            // Event 1 at 10:05 -> inside Account A's verified segment [10:00, 10:10]
            write_claude_jsonl_line(
                "2026-07-15T10:05:00Z",
                "m_a",
                "r_a",
                "claude-sonnet-4-5-20250929",
                1000,
                200,
                300,
                500,
                "standard",
                Some(0.25),
            ),
            // Event 2 at 10:25 -> inside offline switch gap (10:10, 10:40) -> claude::unattributed!
            write_claude_jsonl_line(
                "2026-07-15T10:25:00Z",
                "m_gap",
                "r_gap",
                "claude-sonnet-4-5-20250929",
                800,
                0,
                200,
                100,
                "standard",
                Some(0.15),
            ),
            // Event 3 at 10:45 -> inside Account B's open segment [10:40, NULL)
            write_claude_jsonl_line(
                "2026-07-15T10:45:00Z",
                "m_b_shared",
                "r_b_shared",
                "claude-opus-4-6",
                2000,
                500,
                1500,
                400,
                "fast",
                Some(1.20),
            ),
        ]
        .join("\n"),
    )
    .unwrap();

    // Track A isolated directory for claude@bbbb2222 at 10:20 (even during the shared offline gap,
    // isolated logs bind permanently to claude@bbbb2222!).
    let isolated_root = harness.root.join("claude-isolated-b");
    let isolated_log = isolated_root.join("projects/work/isolated.jsonl");
    fs::create_dir_all(isolated_log.parent().unwrap()).unwrap();
    fs::write(
        &isolated_log,
        write_claude_jsonl_line(
            "2026-07-15T10:20:00Z",
            "m_b_iso",
            "r_b_iso",
            "claude-opus-4-6",
            500,
            100,
            400,
            200,
            "standard",
            Some(0.80),
        ),
    )
    .unwrap();

    // Single-account-only family (Grok) binds directly to "grok" without needing timeline rows.
    let grok_log = harness.root.join("grok/unified.jsonl");
    fs::create_dir_all(grok_log.parent().unwrap()).unwrap();
    fs::write(
        &grok_log,
        r#"{"ts":"2026-07-15T10:15:00Z","pid":42,"msg":"model changed","ctx":{"model":"grok-build"}}
{"ts":"2026-07-15T10:16:00Z","pid":42,"msg":"shell.turn.inference_done","ctx":{"prompt_tokens":1000,"cached_prompt_tokens":400,"completion_tokens":200,"reasoning_tokens":50}}"#,
    )
    .unwrap();

    let sources = CollectorSources {
        claude_shared_roots: vec![shared_root],
        claude_isolated_roots: vec![IsolatedRootSource {
            identity_key: "bbbbbbbb22222222".into(),
            fallback_account_id: Some("claude@bbbb2222".into()),
            roots: vec![isolated_root],
        }],
        grok_log_paths: vec![grok_log],
        ..CollectorSources::default()
    };
    let engine = harness.engine(sources);

    let res = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();

    let row_a = res
        .by_account
        .iter()
        .find(|r| r.account_id == "claude")
        .expect("primary account row");
    assert_eq!(row_a.total_tokens, 2_000);
    assert!(!row_a.is_unattributed);
    assert!((row_a.estimated_cost_usd - 0.25).abs() < 1e-9);

    let row_b = res
        .by_account
        .iter()
        .find(|r| r.account_id == "claude@bbbb2222")
        .expect("secondary account row");
    assert_eq!(row_b.total_tokens, 4_400 + 1_200);
    assert!(!row_b.is_unattributed);
    assert!((row_b.estimated_cost_usd - 2.00).abs() < 1e-9);

    let row_unattrib = res
        .by_account
        .iter()
        .find(|r| r.account_id == "claude::unattributed")
        .expect("unattributed bucket row");
    assert!(row_unattrib.is_unattributed);
    assert_eq!(row_unattrib.display_name, "未归因（家族汇总）");
    assert_eq!(row_unattrib.total_tokens, 1_100);

    let row_grok = res
        .by_account
        .iter()
        .find(|r| r.account_id == "grok")
        .expect("single-account grok row");
    assert!(!row_grok.is_unattributed);
    assert_eq!(row_grok.total_tokens, 1_250);
    assert_eq!(row_grok.reasoning_tokens, 50);

    // Verify slot promotion seamlessly moves claude@bbbb2222's timeline, isolated events,
    // and quota observations to primary slot "claude" without inheriting displaced A's rows!
    let snap_b = ProviderSnapshot {
        provider_id: "claude@bbbb2222".into(),
        plan: Some("Max 5x".into()),
        quotas: vec![QuotaWindow {
            id: "session".into(),
            label: "Claude · 5h".into(),
            used_percent: 35.0,
            resets_at: Some(now + Duration::hours(3)),
            period_seconds: 18_000,
            format: QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        }],
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: now,
    };
    record_snapshot_observations(
        &harness.storage,
        "claude@bbbb2222",
        Some("bbbbbbbb22222222"),
        &snap_b,
    )
    .unwrap();

    claude_primary.set_identity(Some("bbbbbbbb22222222"));
    claude_primary.set_active(true);
    harness
        .service
        .promote_provider_state("claude@bbbb2222", "claude");
    harness.registry.unregister("claude@bbbb2222").unwrap();

    let after_promote = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                families: vec!["claude".into()],
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();

    let promoted_primary = after_promote
        .by_account
        .iter()
        .find(|r| r.account_id == "claude")
        .expect("promoted primary account");
    assert_eq!(
        promoted_primary.total_tokens,
        5_600,
        "promoted account keeps both its isolated and timeline-attributed tokens without old primary's 2000 tokens"
    );
    assert!(after_promote
        .by_account
        .iter()
        .all(|r| r.account_id != "claude@bbbb2222"));
}

#[test]
fn token_analytics_filters_window_presets_metrics_multipliers_and_exports_work() {
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-id-11111111"),
        true,
        true,
        false,
    );
    let agy = MockAccountRuntime::new(
        "antigravity",
        "Antigravity",
        Some("agy-id-22222222"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![codex, agy]);

    let now = Utc.with_ymd_and_hms(2026, 7, 15, 15, 0, 0).unwrap();
    let cycle_start = now - Duration::hours(2); // session resets in +3h -> started 2h ago (13:00Z)
    let resets_at = now + Duration::hours(3);

    let codex_snap = ProviderSnapshot {
        provider_id: "codex".into(),
        plan: Some("Plus".into()), // inferred $20/mo
        quotas: vec![
            QuotaWindow {
                id: "session".into(),
                label: "Codex · 5h".into(),
                used_percent: 25.0,
                resets_at: Some(resets_at),
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            },
            QuotaWindow {
                id: "weekly".into(),
                label: "Codex · Week".into(),
                used_percent: 40.0,
                resets_at: Some(now + Duration::days(5)), // started 2d ago
                period_seconds: 604_800,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            },
        ],
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: now,
    };
    harness
        .storage
        .save_snapshot_for_identity(&codex_snap, Some("codex-id-11111111"))
        .unwrap();

    // Custom monthly fee override for antigravity ($150.00 = 15000 cents) + custom account name.
    let mut cfg = harness.settings.get();
    cfg.language = LanguagePreference::En;
    cfg.subscription_monthly_cents
        .insert("antigravity".into(), 15_000);
    cfg.account_names
        .insert("codex".into(), "Codex Main, \"Pro\"".into());
    harness.settings.update(cfg).unwrap();

    // Open timeline from 10 days ago for both families.
    let timeline_start = (now - Duration::days(10)).timestamp_millis();
    reconcile_active_accounts(&harness.storage, &harness.registry, timeline_start).unwrap();

    // Codex session log: one event 4h ago (outside 2h Current5h cycle, inside Current7d) and one 1h ago (inside Current5h).
    let codex_home = harness.root.join("codex-home");
    let codex_log = codex_home.join("sessions/2026/07/rollout.jsonl");
    fs::create_dir_all(codex_log.parent().unwrap()).unwrap();
    fs::write(
        &codex_log,
        [
            r#"{"timestamp":"2026-07-15T11:00:00Z","type":"turn_context","payload":{"model":"gpt-5.4","effort":"high"}}"#,
            r#"{"timestamp":"2026-07-15T11:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10000,"cached_input_tokens":6000,"output_tokens":2000,"reasoning_output_tokens":500,"total_tokens":12500}}}}"#,
            r#"{"timestamp":"2026-07-15T14:00:00Z","type":"turn_context","payload":{"model":"gpt-5.3-codex-spark","effort":"xhigh"}}"#,
            r#"{"timestamp":"2026-07-15T14:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":4000,"cached_input_tokens":3000,"output_tokens":1000,"reasoning_output_tokens":200,"total_tokens":5200}}}}"#,
        ]
        .join("\n"),
    )
    .unwrap();

    // Antigravity conversation DB at 14:30Z (inside Current5h): Claude Thinking High + Gemini Pro Medium.
    let agy_dir = harness.root.join("agy-convos");
    let agy_db = agy_dir.join("conv1.db");
    let ts_1430 = Utc
        .with_ymd_and_hms(2026, 7, 15, 14, 30, 0)
        .unwrap()
        .timestamp();
    write_antigravity_test_db(
        &agy_db,
        &[
            (
                ts_1430,
                "req-agy-1",
                "claude-opus-4-6-thinking",
                "Claude Opus 4.6 (High)",
                2000,
                1000,
                7000,
                500,
            ),
            (
                ts_1430 + 60,
                "req-agy-2",
                "gemini-2.5-pro-medium",
                "Gemini 2.5 Pro (Medium)",
                3000,
                0,
                1000,
                800,
            ),
        ],
    );

    let engine = harness.engine(CollectorSources {
        codex_shared_homes: vec![codex_home],
        antigravity_dirs: vec![agy_dir],
        ..CollectorSources::default()
    });

    // 1. Test Current5h preset: should start at cycle_start (13:00Z), excluding 11:01Z event!
    let res_5h = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Current5h,
                families: vec!["codex".into()],
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();
    assert_eq!(
        res_5h.summary.window_start_ms,
        cycle_start.timestamp_millis()
    );
    assert_eq!(res_5h.summary.turn_count, 1);
    assert_eq!(res_5h.summary.uncached_input_tokens, 1_000);
    assert_eq!(res_5h.summary.cache_read_tokens, 3_000);
    assert_eq!(res_5h.summary.output_tokens, 1_000);
    assert_eq!(res_5h.summary.reasoning_tokens, 200);
    assert_eq!(res_5h.summary.prompt_tokens, 4_000);
    assert_eq!(res_5h.summary.total_tokens, 5_000);
    assert!((res_5h.summary.cache_hit_rate - 0.75).abs() < 1e-9);
    assert!((res_5h.summary.avg_context_length - 4_000.0).abs() < 1e-9);

    // Filter catalog stays populated across ALL ledger dimensions even when `families = ["codex"]`!
    assert_eq!(res_5h.available_filters.families.len(), 2);
    assert!(res_5h
        .available_filters
        .quota_pools
        .iter()
        .any(|p| p.id == "claude_gpt"));
    assert!(res_5h
        .available_filters
        .quota_pools
        .iter()
        .any(|p| p.id == "spark"));
    assert!(res_5h
        .available_filters
        .reasoning_efforts
        .contains(&"xhigh".to_owned()));

    // 2. Test Current7d across both accounts: sum monthly fees = $20 (Codex Plus) + $150 (Antigravity custom) = $170!
    let res_7d = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Current7d,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();
    assert_eq!(res_7d.summary.turn_count, 4);
    assert_eq!(res_7d.summary.subscription_monthly_fee_usd, Some(170.0));
    let expected_mult = res_7d.summary.estimated_cost_usd / 170.0;
    assert!((res_7d.summary.subscription_multiplier.unwrap() - expected_mult).abs() < 1e-12);
    assert!(res_7d
        .daily_series
        .iter()
        .all(|pt| !pt.by_family.is_empty()));
    assert!(res_7d
        .by_account_model
        .iter()
        .any(|m| m.account_id == "codex" && m.model == "gpt-5.4"));
    assert!(!res_7d
        .by_account_model
        .iter()
        .any(|m| m.account_id == "codex" && m.model == "claude-opus-4-6-thinking"));

    // 3. Test CSV & JSON export (including RFC-4180 quote/comma escaping on custom account name!).
    let csv_payload = engine
        .export_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Current7d,
                ..TokenAnalyticsQuery::default()
            },
            AnalyticsExportFormat::Csv,
            now,
        )
        .unwrap();
    assert_eq!(csv_payload.filename, "openquota-token-analytics.csv");
    let mut lines = csv_payload.content.lines();
    assert_eq!(lines.next().unwrap(), CSV_HEADER);
    assert!(csv_payload.content.contains("\"Codex Main, \"\"Pro\"\"\""));
    assert!(csv_payload.content.contains("\nsummary,"));
    assert!(csv_payload.content.contains("\naccount,"));
    assert!(csv_payload.content.contains("\nmodel,"));
    assert!(csv_payload.content.contains("\ndaily,"));

    let json_payload = engine
        .export_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Current7d,
                ..TokenAnalyticsQuery::default()
            },
            AnalyticsExportFormat::Json,
            now,
        )
        .unwrap();
    let parsed_json: serde_json::Value = serde_json::from_str(&json_payload.content).unwrap();
    assert_eq!(parsed_json["summary"]["turnCount"], 4);
}

#[test]
fn capacity_estimator_computes_bounds_quantization_confidence_and_high_confidence_trend() {
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-cap-11111111"),
        true,
        true,
        false,
    );
    let agy = MockAccountRuntime::new(
        "antigravity",
        "Antigravity",
        Some("agy-cap-22222222"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![codex, agy]);

    let base = Utc.with_ymd_and_hms(2026, 7, 10, 0, 0, 0).unwrap();
    let now = base + Duration::days(3);

    // Continuous timeline for antigravity across the entire 3-day test window;
    // for codex, create a gap in Cycle 3 to verify `unattributed_gap`!
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity", "agy-cap-22222222")),
        base.timestamp_millis(),
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity", "agy-cap-22222222")),
        now.timestamp_millis(),
    )
    .unwrap();

    let codex_c1_start = base + Duration::hours(1);
    let codex_c1_end = base + Duration::hours(3);
    let codex_c2_start = base + Duration::hours(10);
    let codex_c2_end = base + Duration::hours(12);
    let codex_c3_start = base + Duration::hours(20);
    let codex_c3_gap_close = base + Duration::hours(21);
    let codex_c3_reopen = base + Duration::hours(22);
    let codex_c3_end = base + Duration::hours(23);

    timeline::reconcile_family_direct(
        &harness.storage,
        "codex",
        Some(("codex", "codex-cap-11111111")),
        base.timestamp_millis(),
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "codex",
        Some(("codex", "codex-cap-11111111")),
        codex_c3_gap_close.timestamp_millis(),
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "codex",
        None,
        (codex_c3_gap_close + Duration::minutes(5)).timestamp_millis(),
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "codex",
        Some(("codex", "codex-cap-11111111")),
        codex_c3_reopen.timestamp_millis(),
    )
    .unwrap();

    // Seed usage events directly into analytics_usage_events for exact arithmetic assertions:
    // - Codex Cycle 1 [1h, 3h]: 10% -> 50% (delta = 40%, s = 1%), cost = $20.0 -> Cap_100 = $50.0 (High)
    // - Codex Cycle 2 [10h, 12h]: 5% -> 15% (delta = 10% < 20%, s = 1%), cost = $6.0 -> Low ("delta_under_20pct")
    // - Codex Cycle 3 [20h, 23h]: 10% -> 60% (delta = 50%, s = 1%), cost = $25.0, has timeline gap (21h..22h) -> Low ("unattributed_gap")
    // - Codex Cycle 4 [30h, 32h]: 20% -> 70% (delta = 50%, s = 1%), cost = $30.0 -> Cap_100 = $60.0 (High)
    let codex_c4_start = base + Duration::hours(30);
    let codex_c4_end = base + Duration::hours(32);

    // - Antigravity Cycle 1 [2h, 5h]: 0% -> 20% (delta = 20%, s = 20%), cost = $10.0 -> Low ("single_quantization_step", upper_bound = None!)
    // - Antigravity Cycle 2 [12h, 16h]: 0% -> 20% -> 60% (delta = 60%, s = 20%), cost = $30.0 -> High (Cap_100 = $50, min = 3000/80 = $37.5, max = 3000/40 = $75.0!)
    let agy_c1_start = base + Duration::hours(2);
    let agy_c1_end = base + Duration::hours(5);
    let agy_c2_start = base + Duration::hours(12);
    let agy_c2_mid = base + Duration::hours(14);
    let agy_c2_end = base + Duration::hours(16);

    harness
        .storage
        .with_connection(|conn| {
            let mut ins = conn.prepare(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (?1, ?2, ?3, 'shared', NULL, 'seed', ?4, ?5, 'standard', ?6, 0, 0, 0, 0, 1, ?7)",
            )?;
            let rows = [
                ("cx-1", (codex_c1_start + Duration::minutes(30)).timestamp_millis(), "codex", "codex_main", "gpt-5.4", 100_000_i64, 20.0_f64),
                ("cx-2", (codex_c2_start + Duration::minutes(30)).timestamp_millis(), "codex", "codex_main", "gpt-5.4", 30_000, 6.0),
                ("cx-3", (codex_c3_start + Duration::minutes(20)).timestamp_millis(), "codex", "codex_main", "gpt-5.4", 125_000, 25.0),
                ("cx-4", (codex_c4_start + Duration::minutes(30)).timestamp_millis(), "codex", "codex_main", "gpt-5.4", 150_000, 30.0),
                ("ag-1", (agy_c1_start + Duration::minutes(30)).timestamp_millis(), "antigravity", "claude_gpt", "claude-opus-4-6", 50_000, 10.0),
                ("ag-2", (agy_c2_start + Duration::minutes(45)).timestamp_millis(), "antigravity", "claude_gpt", "claude-opus-4-6", 150_000, 30.0),
            ];
            for (uid, ts, fam, pool, model, toks, cost) in rows {
                ins.execute(rusqlite::params![uid, ts, fam, pool, model, toks, cost])?;
            }
            Ok(())
        })
        .unwrap();

    let observe = |provider_id: &str,
                   id_key: &str,
                   plan: &str,
                   quota_id: &str,
                   label: &str,
                   at: chrono::DateTime<Utc>,
                   pct: f64,
                   reset_at: chrono::DateTime<Utc>| {
        let snap = ProviderSnapshot {
            provider_id: provider_id.to_owned(),
            plan: Some(plan.to_owned()),
            quotas: vec![QuotaWindow {
                id: quota_id.to_owned(),
                label: label.to_owned(),
                used_percent: pct,
                resets_at: Some(reset_at),
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(&harness.storage, provider_id, Some(id_key), &snap).unwrap();
    };

    let r1 = codex_c1_start + Duration::hours(5);
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c1_start,
        10.0,
        r1,
    );
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c1_start + Duration::hours(1),
        27.0,
        r1 + Duration::seconds(20),
    );
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c1_end,
        50.0,
        r1,
    );

    let r2 = codex_c2_start + Duration::hours(5);
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c2_start,
        5.0,
        r2,
    );
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c2_end,
        15.0,
        r2,
    );

    let r3 = codex_c3_start + Duration::hours(5);
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c3_start,
        10.0,
        r3,
    );
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c3_end,
        60.0,
        r3,
    );

    let r4 = codex_c4_start + Duration::hours(5);
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c4_start,
        20.0,
        r4,
    );
    observe(
        "codex",
        "codex-cap-11111111",
        "Pro",
        "session",
        "Codex · 5h",
        codex_c4_end,
        70.0,
        r4,
    );

    let ar1 = agy_c1_start + Duration::hours(5);
    observe(
        "antigravity",
        "agy-cap-22222222",
        "Pro",
        "claude",
        "Claude · 5h",
        agy_c1_start,
        0.0,
        ar1,
    );
    observe(
        "antigravity",
        "agy-cap-22222222",
        "Pro",
        "claude",
        "Claude · 5h",
        agy_c1_end,
        20.0,
        ar1,
    );

    let ar2 = agy_c2_start + Duration::hours(5);
    observe(
        "antigravity",
        "agy-cap-22222222",
        "Pro",
        "claude",
        "Claude · 5h",
        agy_c2_start,
        0.0,
        ar2,
    );
    observe(
        "antigravity",
        "agy-cap-22222222",
        "Pro",
        "claude",
        "Claude · 5h",
        agy_c2_mid,
        20.0,
        ar2,
    );
    observe(
        "antigravity",
        "agy-cap-22222222",
        "Pro",
        "claude",
        "Claude · 5h",
        agy_c2_end,
        60.0,
        ar2,
    );

    let engine = harness.engine(CollectorSources::default());
    let result = engine
        .query_capacity_analytics_at(&CapacityAnalyticsQuery::default(), now)
        .unwrap();

    let codex_pool = result
        .pools
        .iter()
        .find(|p| p.provider_id == "codex" && p.quota_id == "session")
        .expect("codex session pool");
    assert!((codex_pool.quantization_step_percent - 1.0).abs() < 1e-9);
    // Codex Cycle 4 started observing at 20% > 0%, so full-cycle cumulative cost is not reported as exact.
    assert_eq!(codex_pool.current_cycle_cost_usd, None);
    assert_eq!(codex_pool.high_confidence_count, 2);
    assert_eq!(codex_pool.low_confidence_count, 2);
    // Median of High samples ($50.0 and $60.0) = $55.0!
    assert!((codex_pool.median_high_confidence_cap_100_usd.unwrap() - 55.0).abs() < 1e-9);
    // trend_series MUST contain ONLY High-Confidence samples ordered chronologically!
    assert_eq!(codex_pool.trend_series.len(), 2);
    assert!(codex_pool
        .trend_series
        .iter()
        .all(|s| s.confidence == CapacityConfidence::High));
    assert!(
        codex_pool.trend_series[0].window_start_ms < codex_pool.trend_series[1].window_start_ms
    );
    assert!((codex_pool.trend_series[0].implied_cap_100_usd - 50.0).abs() < 1e-9);
    assert!((codex_pool.trend_series[0].lower_bound_cap_100_usd - (2000.0 / 41.0)).abs() < 1e-9);
    assert!(
        (codex_pool.trend_series[0].upper_bound_cap_100_usd.unwrap() - (2000.0 / 39.0)).abs()
            < 1e-9
    );

    let codex_samples = result
        .samples
        .iter()
        .filter(|s| s.provider_id == "codex")
        .collect::<Vec<_>>();
    assert!(codex_samples.iter().any(|s| s
        .low_confidence_reasons
        .contains(&"delta_under_20pct".to_owned())));
    assert!(codex_samples.iter().any(|s| s
        .low_confidence_reasons
        .contains(&"unattributed_gap".to_owned())));

    let agy_pool = result
        .pools
        .iter()
        .find(|p| p.provider_id == "antigravity" && p.quota_id == "claude")
        .expect("antigravity claude pool");
    assert!((agy_pool.quantization_step_percent - 20.0).abs() < 1e-9);
    // Antigravity Cycle 2 observed 0% -> 20% -> 60% cleanly, so full-cycle cumulative cost is exact $30.0.
    assert!((agy_pool.current_cycle_cost_usd.unwrap() - 30.0).abs() < 1e-9);
    assert_eq!(agy_pool.high_confidence_count, 1);
    assert_eq!(agy_pool.low_confidence_count, 1);
    assert_eq!(agy_pool.trend_series.len(), 1);
    let agy_high = &agy_pool.trend_series[0];
    assert!((agy_high.implied_cap_100_usd - 50.0).abs() < 1e-9);
    assert!((agy_high.lower_bound_cap_100_usd - 37.5).abs() < 1e-9);
    assert!((agy_high.upper_bound_cap_100_usd.unwrap() - 75.0).abs() < 1e-9);

    let agy_single_step = result
        .samples
        .iter()
        .find(|s| s.provider_id == "antigravity" && (s.delta_percent - 20.0).abs() < 1e-9)
        .expect("antigravity single step sample");
    assert_eq!(agy_single_step.confidence, CapacityConfidence::Low);
    assert!(agy_single_step
        .low_confidence_reasons
        .contains(&"single_quantization_step".to_owned()));
    assert_eq!(agy_single_step.upper_bound_cap_100_usd, None);
}

#[test]
fn retention_pruning_and_manual_clear_preserve_credentials_and_open_timeline() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-ret-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude]);

    let now = Utc.with_ymd_and_hms(2026, 8, 1, 12, 0, 0).unwrap();
    let now_ms = now.timestamp_millis();
    let day_ms = 86_400_000_i64;

    // Seed account record, cached snapshot, and settings to verify preservation.
    harness
        .storage
        .save_provider_account_record(
            "claude",
            "claude-ret-11111111",
            "claude",
            r#"{"label":"Main"}"#,
        )
        .unwrap();
    let snap = ProviderSnapshot {
        provider_id: "claude".into(),
        plan: Some("Max 20x".into()),
        quotas: Vec::new(),
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: now,
    };
    harness
        .storage
        .save_snapshot_for_identity(&snap, Some("claude-ret-11111111"))
        .unwrap();

    let mut cfg = harness.settings.get();
    cfg.subscription_monthly_cents
        .insert("claude".into(), 20_000);
    harness.settings.update(cfg).unwrap();

    // Seed events & observations at ages: 400d, 200d, 100d, 45d, 10d, plus 1 closed timeline (400d) and 1 open timeline.
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO active_account_timeline (
                   provider_family, provider_id, identity_key, started_at_ms, last_verified_at_ms, ended_at_ms
                 ) VALUES ('claude', 'claude', 'old-id', ?1, ?2, ?2)",
                rusqlite::params![now_ms - 410 * day_ms, now_ms - 400 * day_ms],
            )?;
            conn.execute(
                "INSERT INTO active_account_timeline (
                   provider_family, provider_id, identity_key, started_at_ms, last_verified_at_ms, ended_at_ms
                 ) VALUES ('claude', 'claude', 'claude-ret-11111111', ?1, ?2, NULL)",
                rusqlite::params![now_ms - 400 * day_ms, now_ms],
            )?;
            for age_days in [400_i64, 200, 100, 45, 10] {
                let ts = now_ms - age_days * day_ms;
                conn.execute(
                    "INSERT INTO analytics_usage_events (
                       event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                       source_key, quota_pool, model, reasoning_effort,
                       uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                       output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                     ) VALUES (?1, ?2, 'claude', 'shared', NULL, 'seed', 'session_weekly', 'claude-opus-4-6', 'standard', 100, 0, 0, 50, 0, 1, 0.01)",
                    rusqlite::params![format!("ev-{age_days}"), ts],
                )?;
                conn.execute(
                    "INSERT INTO quota_observations (
                       observed_at_ms, provider_id, identity_key, family_id,
                       quota_id, quota_label, plan, used_percent, resets_at, period_seconds
                     ) VALUES (?1, 'claude', 'claude-ret-11111111', 'claude', 'session', '5h', 'Max', 10.0, NULL, 18000)",
                    rusqlite::params![ts],
                )?;
            }
            Ok(())
        })
        .unwrap();

    let engine = harness.engine(CollectorSources::default());

    // 0 = unlimited -> prunes nothing!
    schema::prune_retention(&harness.storage, 0, now_ms).unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 5);
    assert_eq!(engine.storage_stats().unwrap().active_timeline_segments, 2);

    // 365d -> prunes 400d event, observation, and closed 400d timeline segment, keeping open timeline!
    schema::prune_retention(&harness.storage, 365, now_ms).unwrap();
    let stats_365 = engine.storage_stats().unwrap();
    assert_eq!(stats_365.total_rollup_rows, 4);
    assert_eq!(stats_365.total_quota_observations, 4);
    assert_eq!(stats_365.active_timeline_segments, 1);

    // 180d -> keeps 100d, 45d, 10d (3 rows)
    schema::prune_retention(&harness.storage, 180, now_ms).unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 3);

    // 90d -> keeps 45d, 10d (2 rows)
    schema::prune_retention(&harness.storage, 90, now_ms).unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 2);

    // 30d -> keeps 10d (1 row)
    schema::prune_retention(&harness.storage, 30, now_ms).unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 1);

    // Manual clear_historical_data -> clears all events & observations, preserves open timeline,
    // snapshot, account record, and AppSettings!
    let cleared = engine.clear_historical_data().unwrap();
    assert_eq!(cleared.total_rollup_rows, 0);
    assert_eq!(cleared.total_quota_observations, 0);
    assert_eq!(cleared.earliest_bucket_start_ms, None);
    assert_eq!(cleared.latest_bucket_start_ms, None);
    assert_eq!(cleared.active_timeline_segments, 1);

    assert_eq!(
        harness
            .storage
            .load_provider_account_records("claude")
            .unwrap()
            .len(),
        1
    );
    assert!(harness
        .storage
        .load_snapshot_for_identity(
            "claude",
            crate::providers::CacheIdentity::Resolved("claude-ret-11111111")
        )
        .unwrap()
        .is_some());
    assert_eq!(
        harness
            .settings
            .get()
            .subscription_monthly_cents
            .get("claude"),
        Some(&20_000)
    );
    let _ = HashSet::<String>::new();
}

#[test]
fn manual_clear_watermark_blocks_reingestion_and_accepts_appended_post_clear_events() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-clear-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude]);

    let base = Utc.with_ymd_and_hms(2026, 9, 10, 10, 0, 0).unwrap();
    reconcile_active_accounts(&harness.storage, &harness.registry, base.timestamp_millis())
        .unwrap();

    let shared_root = harness.root.join("claude-clear-shared");
    let log_file = shared_root.join("projects/app/session.jsonl");
    fs::create_dir_all(log_file.parent().unwrap()).unwrap();
    let line_pre = write_claude_jsonl_line(
        "2026-09-10T10:05:00Z",
        "msg-pre",
        "req-pre",
        "claude-sonnet-4-5-20250929",
        1_000,
        0,
        0,
        500,
        "standard",
        Some(0.50),
    );
    fs::write(&log_file, format!("{line_pre}\n")).unwrap();

    let engine = harness.engine(CollectorSources {
        claude_shared_roots: vec![shared_root],
        ..CollectorSources::default()
    });

    let t_before_clear = base + Duration::minutes(10);
    let initial = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            t_before_clear,
        )
        .unwrap();
    assert_eq!(initial.summary.turn_count, 1);
    assert_eq!(initial.summary.total_tokens, 1_500);

    // Clear at 10:30Z -> immediate query at 10:31Z must return 0 events despite log_file remaining on disk.
    let t_clear = base + Duration::minutes(30);
    engine
        .clear_historical_data_at(t_clear.timestamp_millis())
        .unwrap();

    let after_clear = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(31),
        )
        .unwrap();
    assert_eq!(after_clear.summary.turn_count, 0);
    assert_eq!(after_clear.summary.total_tokens, 0);

    // Expand retention (90 -> 0 unlimited), which resets file watermarks -> still 0 pre-clear events!
    let mut cfg = harness.settings.get();
    let prev_days = cfg.analytics_retention_days;
    cfg.analytics_retention_days = 0;
    harness.settings.update(cfg).unwrap();
    engine.on_retention_days_changed(prev_days, 0);

    let after_expand = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days365,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(32),
        )
        .unwrap();
    assert_eq!(after_expand.summary.turn_count, 0);

    // Append a post-clear event (10:45Z) to the SAME file -> ONLY the post-clear event is ingested!
    let line_post = write_claude_jsonl_line(
        "2026-09-10T10:45:00Z",
        "msg-post",
        "req-post",
        "claude-sonnet-4-5-20250929",
        2_000,
        0,
        0,
        800,
        "standard",
        Some(1.10),
    );
    fs::write(&log_file, format!("{line_pre}\n{line_post}\n")).unwrap();

    let after_append = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(50),
        )
        .unwrap();
    assert_eq!(after_append.summary.turn_count, 1);
    assert_eq!(after_append.summary.total_tokens, 2_800);
    assert!((after_append.summary.estimated_cost_usd - 1.10).abs() < 1e-9);
}

#[test]
fn isolated_identity_promotion_and_saved_cli_archival_prevent_merge_and_duplication() {
    let dir = tempdir().unwrap();
    let app_data_dir = dir.path().join("app-data");
    fs::create_dir_all(&app_data_dir).unwrap();
    let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
    let pricing = Arc::new(PricingStore::new(dir.path().join("pricing")).unwrap());

    // Set up primary saved_cli account A on "claude" and Cage account B on "claude@cageb"
    let id_a = "aaaaaaaa111122223333444455556666";
    let cli_primary_dir = app_data_dir.join("claude/accounts/cli_claude");
    let cli_primary_proj = cli_primary_dir.join("projects/proj-a");
    fs::create_dir_all(&cli_primary_proj).unwrap();
    fs::write(
        cli_primary_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"tok-a","refreshToken":"ref-a","expiresAt":0,"scopes":["user:profile"]}}"#,
    )
    .unwrap();
    fs::write(
        cli_primary_dir.join(".openquota-account.json"),
        serde_json::json!({ "accountIdentity": id_a }).to_string(),
    )
    .unwrap();
    fs::write(
        cli_primary_proj.join("conv-a.jsonl"),
        write_claude_jsonl_line(
            "2026-09-12T09:00:00Z",
            "msg-a1",
            "req-a1",
            "claude-sonnet-4-5-20250929",
            1_000,
            0,
            0,
            500,
            "standard",
            Some(0.40),
        ),
    )
    .unwrap();
    storage
        .save_provider_account_record(
            "claude-managed",
            id_a,
            "claude",
            r#"{"kind":"saved_cli","customName":"Account A"}"#,
        )
        .unwrap();

    // Create isolated Cage profile directory for Account B with projects/*.jsonl
    let cage_dir_b = dir.path().join("cage-b");
    let cage_proj_b = cage_dir_b.join(".claude/projects/proj-b");
    fs::create_dir_all(&cage_proj_b).unwrap();
    fs::write(cage_dir_b.join("config.json"), "{}").unwrap();
    fs::write(
        cage_dir_b.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [{
                "id": "guest-b",
                "number": 1,
                "source": "managed",
                "enabled": true,
                "email": "b@example.com",
                "plan": "max",
                "status": "ready"
            }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        cage_proj_b.join("conv-b.jsonl"),
        write_claude_jsonl_line(
            "2026-09-12T09:30:00Z",
            "msg-b1",
            "req-b1",
            "claude-opus-4-6",
            2_000,
            0,
            0,
            1_200,
            "standard",
            Some(1.50),
        ),
    )
    .unwrap();
    let cage_targets = crate::providers::claude::cage::targets_from_dirs_detailed(&[(
        cage_dir_b.clone(),
        false,
        true,
    )]);
    assert_eq!(cage_targets.len(), 1);
    let target_b = cage_targets[0].clone();
    let id_b = target_b.identity.clone();
    let slot_b = format!("claude@{}", &id_b[..8]);
    storage
        .save_provider_account_record(
            "claude-managed",
            &id_b,
            &slot_b,
            &serde_json::json!({
                "kind": "cage",
                "configDir": cage_dir_b.to_string_lossy(),
                "customName": "Account B"
            })
            .to_string(),
        )
        .unwrap();

    let runtimes =
        crate::providers::claude::runtimes(storage.clone(), pricing.clone(), &app_data_dir)
            .unwrap();
    let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
    let (settings_svc, _) =
        SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
    let settings = Arc::new(settings_svc);
    let service = Arc::new(ProviderService::new_with_settings(
        registry.clone(),
        storage.clone(),
        settings.clone(),
    ));

    let now = Utc.with_ymd_and_hms(2026, 9, 12, 12, 0, 0).unwrap();

    // Discover isolated sources from real ClaudeProvider runtimes (excluding host ~/.claude).
    let mut pre_sources = CollectorSources::discover(&registry, &app_data_dir);
    pre_sources.antigravity_dirs.clear();
    pre_sources.claude_shared_roots.clear();
    pre_sources.codex_shared_homes.clear();
    pre_sources.grok_log_paths.clear();
    pre_sources.opencode_db_paths.clear();
    pre_sources.pi_session_dirs.clear();

    let engine_pre = AnalyticsEngine::with_test_sources(
        storage.clone(),
        pricing.clone(),
        registry.clone(),
        settings.clone(),
        service.clone(),
        app_data_dir.clone(),
        pre_sources,
    );
    let res_pre = engine_pre
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();
    let pre_a = res_pre
        .by_account
        .iter()
        .find(|r| r.account_id == "claude")
        .expect("pre-promote primary A");
    let pre_b = res_pre
        .by_account
        .iter()
        .find(|r| r.account_id == slot_b)
        .expect("pre-promote secondary B");
    assert_eq!(pre_a.total_tokens, 1_500);
    assert_eq!(pre_b.total_tokens, 3_200);

    // Promote B onto primary "claude": A's saved_cli projects must be archived under analytics-archive!
    let primary_rt = registry.runtime("claude").unwrap();
    primary_rt
        .promote_account_from(
            &slot_b,
            Some(&id_b),
            Some("Account B"),
            false,
            &storage,
            &app_data_dir,
        )
        .unwrap();
    service.promote_provider_state(&slot_b, "claude");
    registry.unregister(&slot_b).unwrap();

    let archived = crate::providers::claude::archived_isolated_analytics_sources(&app_data_dir);
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].0, id_a);

    // Re-discover sources after promotion: B is now on "claude" and A is discovered from archive.
    let mut post_sources = CollectorSources::discover(&registry, &app_data_dir);
    post_sources.antigravity_dirs.clear();
    post_sources.claude_shared_roots.clear();
    post_sources.codex_shared_homes.clear();
    post_sources.grok_log_paths.clear();
    post_sources.opencode_db_paths.clear();
    post_sources.pi_session_dirs.clear();

    let engine_post = AnalyticsEngine::with_test_sources(
        storage,
        pricing,
        registry,
        settings,
        service,
        app_data_dir,
        post_sources,
    );
    let res_post = engine_post
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();

    // B on primary "claude" owns ONLY B's 3,200 tokens (1x, zero duplication, zero A contamination!).
    let post_primary = res_post
        .by_account
        .iter()
        .find(|r| r.account_id == "claude")
        .expect("post-promote primary B");
    assert_eq!(post_primary.total_tokens, 3_200);
    assert_eq!(post_primary.turn_count, 1);

    // Displaced A is preserved under its archived slot ID, NOT merged into "claude"!
    let archived_a_id = timeline::archived_slot_id("claude", id_a, "", "claude");
    let post_archived_a = res_post
        .by_account
        .iter()
        .find(|r| r.account_id == archived_a_id)
        .expect("archived A row");
    assert_eq!(post_archived_a.total_tokens, 1_500);
    assert_eq!(res_post.summary.total_tokens, 4_700);
}

#[test]
fn per_family_reconciliation_isolates_other_families_and_bounds_unverified_open_segments() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-fam-11111111"),
        true,
        true,
        false,
    );
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-fam-22222222"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude.clone(), codex]);

    let base = Utc.with_ymd_and_hms(2026, 9, 15, 10, 0, 0).unwrap();
    let t0 = base.timestamp_millis();
    let t30 = (base + Duration::minutes(30)).timestamp_millis();
    reconcile_active_accounts(&harness.storage, &harness.registry, t0).unwrap();

    // Refreshing ONLY codex at +30m must NOT advance claude's last_verified_at_ms!
    timeline::reconcile_refreshed_provider(
        &harness.storage,
        &harness.registry,
        "codex",
        Some("codex-fam-22222222"),
        t30,
    )
    .unwrap();

    let by_fam = timeline::load_timeline_by_family(&harness.storage).unwrap();
    assert_eq!(by_fam["codex"][0].last_verified_at_ms, t30);
    assert_eq!(by_fam["claude"][0].last_verified_at_ms, t0);

    // Open segment for claude has last_verified_at_ms = t0 (10:00Z).
    // Before any new verification of claude, an event at 10:15Z is beyond last_verified_at_ms -> None!
    let t15 = (base + Duration::minutes(15)).timestamp_millis();
    assert_eq!(
        timeline::resolve_shared_timestamp(&by_fam["claude"], t15),
        None
    );

    // If claude went offline / logged out before query at 10:40Z, event at 10:15Z stays claude::unattributed!
    claude.set_active(false);
    let shared_root = harness.root.join("claude-unverified");
    let shared_log = shared_root.join("projects/p/s.jsonl");
    fs::create_dir_all(shared_log.parent().unwrap()).unwrap();
    fs::write(
        &shared_log,
        write_claude_jsonl_line(
            "2026-09-15T10:15:00Z",
            "m-unv",
            "r-unv",
            "claude-sonnet-4-5-20250929",
            900,
            0,
            0,
            100,
            "standard",
            Some(0.20),
        ),
    )
    .unwrap();

    let engine = harness.engine(CollectorSources {
        claude_shared_roots: vec![shared_root],
        ..CollectorSources::default()
    });
    let res = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(40),
        )
        .unwrap();
    assert_eq!(res.summary.unattributed_tokens, 1_000);
    assert_eq!(res.summary.attributed_tokens, 0);
}

#[test]
fn multi_member_shared_cage_projects_dir_demotes_to_shared_and_avoids_double_count() {
    let m1 = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("cage-member-11111111"),
        true,
        true,
        false,
    );
    let m2 = MockAccountRuntime::new(
        "claude@m2",
        "Claude M2",
        Some("cage-member-22222222"),
        false,
        false,
        true,
    );
    let harness = TestHarness::new(vec![m1, m2]);

    let base = Utc.with_ymd_and_hms(2026, 9, 16, 10, 0, 0).unwrap();
    reconcile_active_accounts(&harness.storage, &harness.registry, base.timestamp_millis())
        .unwrap();

    let cage_dir = harness.root.join("shared-cage");
    let proj_dir = cage_dir.join(".claude/projects/shared-ws");
    fs::create_dir_all(&proj_dir).unwrap();
    fs::write(cage_dir.join("config.json"), "{}").unwrap();
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [
                { "id": "g1", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "m1@example.com", "plan": "max" },
                { "id": "g2", "number": 2, "source": "managed", "enabled": false, "status": "ready", "email": "m2@example.com", "plan": "max" }
            ]
        })
        .to_string(),
    )
    .unwrap();
    // Also write a token-usage.json in the same Cage dir to verify projects/*.jsonl takes precedence without double-counting!
    fs::write(
        cage_dir.join("token-usage.json"),
        serde_json::json!({
            "enabled": true,
            "snapshot": {
                "version": 1,
                "days": [
                    {
                        "date": "2026-09-16",
                        "model": "claude-sonnet-4-5-20250929",
                        "source": "g1",
                        "input_tokens": 9999,
                        "output_tokens": 9999
                    }
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        proj_dir.join("conv.jsonl"),
        write_claude_jsonl_line(
            "2026-09-16T10:10:00Z",
            "msg-shared-cage",
            "req-shared-cage",
            "claude-sonnet-4-5-20250929",
            1_200,
            0,
            0,
            300,
            "standard",
            Some(0.35),
        ),
    )
    .unwrap();

    let targets = crate::providers::claude::cage::targets_from_dirs_detailed(&[(
        cage_dir.clone(),
        true,
        true,
    )]);
    assert_eq!(targets.len(), 2);

    let engine = harness.engine(CollectorSources {
        claude_cage_targets: vec![
            IsolatedCageSource {
                identity_key: "cage-member-11111111".into(),
                fallback_account_id: Some("claude".into()),
                target: targets[0].clone(),
            },
            IsolatedCageSource {
                identity_key: "cage-member-22222222".into(),
                fallback_account_id: Some("claude@m2".into()),
                target: targets[1].clone(),
            },
        ],
        ..CollectorSources::default()
    });

    let res = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(30),
        )
        .unwrap();

    // Multi-member Cage projects/*.jsonl is scanned ONCE as TRACK_UNATTRIBUTED (claude::unattributed),
    // never attributed to host CLI timeline, never duplicated per member, and never double-counted with token-usage.json!
    assert_eq!(res.summary.turn_count, 1);
    assert_eq!(res.summary.total_tokens, 1_500);
    assert_eq!(res.summary.unattributed_tokens, 1_500);
    assert_eq!(res.summary.attributed_tokens, 0);
    assert_eq!(res.by_account.len(), 1);
    assert_eq!(res.by_account[0].account_id, "claude::unattributed");
    assert!(res.by_account[0].is_unattributed);
}

#[test]
fn periodic_retention_pruning_respects_12h_cadence_and_unlimited_zero() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-periodic-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude]);
    let now = Utc.with_ymd_and_hms(2026, 9, 20, 12, 0, 0).unwrap();
    let now_ms = now.timestamp_millis();
    let day_ms = 86_400_000_i64;
    let hour_ms = 3_600_000_i64;

    let mut cfg = harness.settings.get();
    cfg.analytics_retention_days = 0; // unlimited first
    harness.settings.update(cfg).unwrap();

    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES ('old-ev', ?1, 'claude', 'shared', NULL, 'seed', 'session_weekly', 'claude-opus-4-6', 'standard', 100, 0, 0, 50, 0, 1, 0.01)",
                rusqlite::params![now_ms - 60 * day_ms],
            )?;
            Ok(())
        })
        .unwrap();

    let engine = harness.engine(CollectorSources::default());

    // Unlimited (0) -> periodic prune at now_ms keeps the 60d row and records last_pruned_at_ms = now_ms!
    engine.maybe_run_periodic_prune_at(now_ms);
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 1);

    // Switch setting directly in storage/service to 30d without calling on_retention_days_changed,
    // then verify <12h is a no-op while >=12h triggers periodic prune!
    let mut cfg = harness.settings.get();
    cfg.analytics_retention_days = 30;
    harness.settings.update(cfg).unwrap();

    engine.maybe_run_periodic_prune_at(now_ms + 6 * hour_ms);
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 1);

    engine.maybe_run_periodic_prune_at(now_ms + 12 * hour_ms);
    assert_eq!(engine.storage_stats().unwrap().total_rollup_rows, 0);
}

#[test]
fn codex_session_archival_deduplicates_moved_and_transiently_coexisting_rollouts() {
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-arch-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![codex]);

    let base = Utc.with_ymd_and_hms(2026, 7, 15, 13, 0, 0).unwrap();
    let now = base + Duration::hours(2);
    reconcile_active_accounts(&harness.storage, &harness.registry, base.timestamp_millis())
        .unwrap();

    let codex_home = harness.root.join("codex-arch-home");
    let active_path = codex_home.join("sessions/2026/07/15/rollout-2026-07-15-sess1.jsonl");
    let archived_path = codex_home.join("archived_sessions/rollout-2026-07-15-sess1.jsonl");
    fs::create_dir_all(active_path.parent().unwrap()).unwrap();
    fs::create_dir_all(archived_path.parent().unwrap()).unwrap();

    let content = [
        r#"{"timestamp":"2026-07-15T13:59:59Z","type":"session_meta","payload":{"id":"sess-uuid-001"}}"#,
        r#"{"timestamp":"2026-07-15T14:00:00Z","type":"turn_context","payload":{"model":"gpt-5.4","effort":"high"}}"#,
        r#"{"timestamp":"2026-07-15T14:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":4000,"cached_input_tokens":1000,"output_tokens":1000,"reasoning_output_tokens":200,"total_tokens":5200}}}}"#,
    ]
    .join("\n");
    fs::write(&active_path, &content).unwrap();

    let engine = harness.engine(CollectorSources {
        codex_shared_homes: vec![codex_home],
        ..CollectorSources::default()
    });

    // 1. Initial ingest in sessions/
    let res1 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();
    assert_eq!(res1.summary.turn_count, 1);
    assert_eq!(res1.summary.total_tokens, 5_000);
    let cost1 = res1.summary.estimated_cost_usd;

    // 2. Transient coexistence in both sessions/ and archived_sessions/
    fs::write(&archived_path, &content).unwrap();
    let res2 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now + Duration::minutes(1),
        )
        .unwrap();
    assert_eq!(res2.summary.turn_count, 1);
    assert_eq!(res2.summary.total_tokens, 5_000);

    // 3. Complete move (remove active_path, leaving only archived_path) -> still counted once!
    fs::remove_file(&active_path).unwrap();
    let res3 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now + Duration::minutes(2),
        )
        .unwrap();
    assert_eq!(res3.summary.turn_count, 1);
    assert_eq!(res3.summary.total_tokens, 5_000);
    assert!((res3.summary.estimated_cost_usd - cost1).abs() < 1e-12);
}

#[test]
fn claude_model_specific_quota_scope_isolates_sonnet_from_opus_and_flags_ambiguous_quotas() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-scope-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude]);

    let start = Utc.with_ymd_and_hms(2026, 9, 18, 10, 0, 0).unwrap();
    let end = start + Duration::hours(2);
    let reset_at = start + Duration::days(5);
    reconcile_active_accounts(
        &harness.storage,
        &harness.registry,
        start.timestamp_millis(),
    )
    .unwrap();

    // Seed $40 of Opus spend + $10 of Sonnet spend in [start, end]
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES
                 ('op-1', ?1, 'claude', 'shared', NULL, 'seed', 'session_weekly', 'claude-opus-4-6', 'standard', 200000, 0, 0, 50000, 0, 1, 40.0),
                 ('so-1', ?2, 'claude', 'shared', NULL, 'seed', 'session_weekly', 'claude-sonnet-4-5-20250929', 'standard', 100000, 0, 0, 20000, 0, 1, 10.0)",
                rusqlite::params![
                    (start + Duration::minutes(20)).timestamp_millis(),
                    (start + Duration::minutes(40)).timestamp_millis(),
                ],
            )?;
            Ok(())
        })
        .unwrap();

    for (at, pct) in [(start, 0.0), (end, 50.0)] {
        let snap = ProviderSnapshot {
            provider_id: "claude".into(),
            plan: Some("Max 5x".into()),
            quotas: vec![
                QuotaWindow {
                    id: "weekly".into(),
                    label: "Claude · Week".into(),
                    used_percent: pct,
                    resets_at: Some(reset_at),
                    period_seconds: 604_800,
                    format: QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
                QuotaWindow {
                    id: "sonnet".into(),
                    label: "Sonnet · Week".into(),
                    used_percent: pct,
                    resets_at: Some(reset_at),
                    period_seconds: 604_800,
                    format: QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
                QuotaWindow {
                    id: "dyn:fable:week".into(),
                    label: "Fable · Week".into(),
                    used_percent: pct,
                    resets_at: Some(reset_at),
                    period_seconds: 604_800,
                    format: QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
            ],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "claude",
            Some("claude-scope-11111111"),
            &snap,
        )
        .unwrap();
    }

    let engine = harness.engine(CollectorSources::default());
    let cap = engine
        .query_capacity_analytics_at(
            &CapacityAnalyticsQuery::default(),
            end + Duration::minutes(5),
        )
        .unwrap();

    // Account-wide weekly includes Opus ($40) + Sonnet ($10) = $50 over 50% -> Cap_100 = $100 (High)
    let weekly_pool = cap
        .pools
        .iter()
        .find(|p| p.quota_id == "weekly")
        .expect("weekly pool");
    assert_eq!(weekly_pool.high_confidence_count, 1);
    assert!((weekly_pool.median_high_confidence_cap_100_usd.unwrap() - 100.0).abs() < 1e-9);

    // Sonnet weekly includes ONLY Sonnet ($10) over 50% -> Cap_100 = $20 (High), NOT inflated by Opus!
    let sonnet_pool = cap
        .pools
        .iter()
        .find(|p| p.quota_id == "sonnet")
        .expect("sonnet pool");
    assert_eq!(sonnet_pool.high_confidence_count, 1);
    assert!((sonnet_pool.median_high_confidence_cap_100_usd.unwrap() - 20.0).abs() < 1e-9);

    // Unknown dynamic Claude quota gets Low confidence with "ambiguous_quota_scope"!
    let dyn_pool = cap
        .pools
        .iter()
        .find(|p| p.quota_id == "dyn:fable:week")
        .expect("dynamic fable pool");
    assert_eq!(dyn_pool.high_confidence_count, 0);
    let dyn_sample = dyn_pool.latest_estimate.as_ref().unwrap();
    assert_eq!(dyn_sample.confidence, CapacityConfidence::Low);
    assert!(dyn_sample
        .low_confidence_reasons
        .contains(&"ambiguous_quota_scope".to_owned()));
}

#[test]
fn timestamp_precision_and_missing_reset_anchor_rules_hold() {
    let agy_a = MockAccountRuntime::new(
        "antigravity",
        "Antigravity",
        Some("agy-span-aaaa1111"),
        false,
        true,
        false,
    );
    let agy_b = MockAccountRuntime::new(
        "antigravity@b",
        "Antigravity B",
        Some("agy-span-bbbb2222"),
        true,
        false,
        true,
    );
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("cage-day-11111111"),
        true,
        true,
        false,
    );
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-noreset-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![agy_a, agy_b, claude, codex]);

    let day_base = Utc.with_ymd_and_hms(2026, 9, 22, 12, 0, 0).unwrap();
    let t_1000 = (day_base - Duration::hours(2)).timestamp_millis();
    let t_1015 = (day_base - Duration::minutes(105)).timestamp_millis();
    let t_1030 = (day_base - Duration::minutes(90)).timestamp_millis();

    // 1. Antigravity conversation spans [10:00Z, 10:30Z] with account switch at 10:15Z ->
    //    fallback inferred timestamp MUST resolve to antigravity::unattributed!
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity", "agy-span-aaaa1111")),
        t_1000,
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity", "agy-span-aaaa1111")),
        t_1015,
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity@b", "agy-span-bbbb2222")),
        t_1015,
    )
    .unwrap();
    timeline::reconcile_family_direct(
        &harness.storage,
        "antigravity",
        Some(("antigravity@b", "agy-span-bbbb2222")),
        day_base.timestamp_millis(),
    )
    .unwrap();

    // Build an Antigravity DB where step 1 is at 10:00Z, step 2 is at 10:30Z, and gen_metadata references
    // non-existent step 99 + unknown response_id so it falls back to 10:30Z with timestamp_inferred = true!
    let agy_dir = harness.root.join("agy-inferred");
    fs::create_dir_all(&agy_dir).unwrap();
    let agy_db = agy_dir.join("inferred.db");
    {
        let conn = Connection::open(&agy_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB);
             CREATE TABLE gen_metadata (id INTEGER PRIMARY KEY AUTOINCREMENT, data BLOB);",
        )
        .unwrap();
        fn write_varint(out: &mut Vec<u8>, mut value: u64) {
            loop {
                let mut byte = (value & 0x7f) as u8;
                value >>= 7;
                if value != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if value == 0 {
                    break;
                }
            }
        }
        fn field_varint(out: &mut Vec<u8>, field: u32, value: u64) {
            write_varint(out, u64::from(field) << 3);
            write_varint(out, value);
        }
        fn field_bytes(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
            write_varint(out, (u64::from(field) << 3) | 2);
            write_varint(out, payload.len() as u64);
            out.extend_from_slice(payload);
        }
        for (idx, secs, resp) in [(1_i64, t_1000 / 1000, "r1"), (2_i64, t_1030 / 1000, "r2")] {
            let mut ts_p = Vec::new();
            field_varint(&mut ts_p, 1, secs as u64);
            let mut sm = Vec::new();
            field_bytes(&mut sm, 1, &ts_p);
            field_bytes(&mut sm, 35, resp.as_bytes());
            conn.execute(
                "INSERT INTO steps(idx, metadata) VALUES (?1, ?2)",
                rusqlite::params![idx, sm],
            )
            .unwrap();
        }
        let mut usage_p = Vec::new();
        field_varint(&mut usage_p, 2, 1_000);
        field_varint(&mut usage_p, 3, 400);
        field_bytes(&mut usage_p, 7, b"unmatched-resp");
        let mut step_kv = Vec::new();
        field_bytes(&mut step_kv, 1, b"last_step_index");
        field_bytes(&mut step_kv, 2, b"99");
        let mut req_kv = Vec::new();
        field_bytes(&mut req_kv, 1, b"request_id");
        field_bytes(&mut req_kv, 2, b"req-inferred");
        let mut inner = Vec::new();
        field_bytes(&mut inner, 4, &usage_p);
        field_bytes(&mut inner, 19, b"gemini-2.5-pro");
        field_bytes(&mut inner, 20, &step_kv);
        field_bytes(&mut inner, 20, &req_kv);
        let mut outer = Vec::new();
        field_bytes(&mut outer, 1, &inner);
        conn.execute(
            "INSERT INTO gen_metadata(data) VALUES (?1)",
            rusqlite::params![outer],
        )
        .unwrap();
    }

    // 2. Cage daily-only token-usage.json for today's local date
    let cage_dir = harness.root.join("cage-daily-only");
    fs::create_dir_all(&cage_dir).unwrap();
    let local_today_str = day_base
        .with_timezone(&chrono::Local)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    fs::write(cage_dir.join("config.json"), "{}").unwrap();
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [{ "id": "gd1", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "day@example.com", "plan": "max" }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        cage_dir.join("token-usage.json"),
        serde_json::json!({
            "enabled": true,
            "snapshot": {
                "version": 1,
                "days": [
                    {
                        "date": local_today_str,
                        "model": "claude-sonnet-4-5-20250929",
                        "source": "gd1",
                        "input_tokens": 3000,
                        "output_tokens": 1000
                    }
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    let cage_target =
        crate::providers::claude::cage::targets_from_dirs_detailed(&[(cage_dir, true, true)])
            .remove(0);

    // Partial sub-day capacity observation on claude [10:00Z, 12:00Z] -> should flag "coarse_daily_log"!
    let reset_anchor = day_base + Duration::hours(3);
    for (at, pct) in [(day_base - Duration::hours(2), 10.0), (day_base, 50.0)] {
        let snap = ProviderSnapshot {
            provider_id: "claude".into(),
            plan: Some("Max".into()),
            quotas: vec![QuotaWindow {
                id: "session".into(),
                label: "Claude · 5h".into(),
                used_percent: pct,
                resets_at: Some(reset_anchor),
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(&harness.storage, "claude", Some("cage-day-11111111"), &snap)
            .unwrap();
    }

    // 3. Codex observations WITHOUT resets_at: at -6h (10%), -3h (40%), 0h (70%) with period_seconds = 18_000 (5h).
    //    Elapsed from current[0] (-6h -> 0h = 6h >= 5h) MUST split at 0h so segment 1 is [-6h, -3h],
    //    and missing resets_at MUST flag "missing_reset_anchor"!
    timeline::reconcile_family_direct(
        &harness.storage,
        "codex",
        Some(("codex", "codex-noreset-11111111")),
        (day_base - Duration::hours(8)).timestamp_millis(),
    )
    .unwrap();
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES
                 ('nr-1', ?1, 'codex', 'shared', NULL, 'seed', 'codex_main', 'gpt-5.4', 'standard', 50000, 0, 0, 10000, 0, 1, 15.0),
                 ('nr-2', ?2, 'codex', 'shared', NULL, 'seed', 'codex_main', 'gpt-5.4', 'standard', 50000, 0, 0, 10000, 0, 1, 15.0)",
                rusqlite::params![
                    (day_base - Duration::hours(5)).timestamp_millis(),
                    (day_base - Duration::hours(1)).timestamp_millis(),
                ],
            )?;
            Ok(())
        })
        .unwrap();
    for (at, pct) in [
        (day_base - Duration::hours(6), 10.0),
        (day_base - Duration::hours(3), 40.0),
        (day_base, 70.0),
    ] {
        let snap = ProviderSnapshot {
            provider_id: "codex".into(),
            plan: Some("Plus".into()),
            quotas: vec![QuotaWindow {
                id: "session".into(),
                label: "Codex · 5h".into(),
                used_percent: pct,
                resets_at: None,
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "codex",
            Some("codex-noreset-11111111"),
            &snap,
        )
        .unwrap();
    }

    let engine = harness.engine(CollectorSources {
        antigravity_dirs: vec![agy_dir],
        claude_cage_targets: vec![IsolatedCageSource {
            identity_key: "cage-day-11111111".into(),
            fallback_account_id: Some("claude".into()),
            target: cage_target,
        }],
        ..CollectorSources::default()
    });

    // Verify Antigravity inferred event spanning switch -> antigravity::unattributed!
    let agy_tok = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                families: vec!["antigravity".into()],
                ..TokenAnalyticsQuery::default()
            },
            day_base,
        )
        .unwrap();
    assert_eq!(agy_tok.summary.unattributed_tokens, 1_400);
    assert_eq!(agy_tok.summary.attributed_tokens, 0);

    // Verify Cage 'day' row excluded from Current5h, included in Today & Days7!
    let claude_5h = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Current5h,
                families: vec!["claude".into()],
                ..TokenAnalyticsQuery::default()
            },
            day_base,
        )
        .unwrap();
    assert_eq!(claude_5h.summary.total_tokens, 0);

    let claude_today = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Today,
                families: vec!["claude".into()],
                ..TokenAnalyticsQuery::default()
            },
            day_base,
        )
        .unwrap();
    assert_eq!(claude_today.summary.total_tokens, 4_000);

    // Verify capacity estimator flags "coarse_daily_log" on claude and splits/flags "missing_reset_anchor" on codex!
    let cap = engine
        .query_capacity_analytics_at(&CapacityAnalyticsQuery::default(), day_base)
        .unwrap();
    let claude_sample = cap
        .samples
        .iter()
        .find(|s| s.provider_id == "claude")
        .expect("claude partial day sample");
    assert_eq!(claude_sample.confidence, CapacityConfidence::Low);
    assert!(claude_sample
        .low_confidence_reasons
        .contains(&"coarse_daily_log".to_owned()));
    assert_eq!(claude_sample.attributed_tokens, 0);

    let codex_samples = cap
        .samples
        .iter()
        .filter(|s| s.provider_id == "codex")
        .collect::<Vec<_>>();
    // Because 0h split from [-6h, -3h], only [-6h, -3h] (delta 30%) has >=2 points!
    assert_eq!(codex_samples.len(), 1);
    assert!((codex_samples[0].delta_percent - 30.0).abs() < 1e-9);
    assert_eq!(codex_samples[0].confidence, CapacityConfidence::Low);
    assert!(codex_samples[0]
        .low_confidence_reasons
        .contains(&"missing_reset_anchor".to_owned()));
}

#[test]
fn saved_cli_archival_io_error_propagates_without_deleting_source_directory() {
    let dir = tempdir().unwrap();
    let app_data_dir = dir.path().join("app-data");
    let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
    let pricing = Arc::new(PricingStore::new(dir.path().join("pricing")).unwrap());

    let id_sub = "cccccccc111122223333444455556666";
    let slot_sub = "claude@cccc1111";
    let cli_sub_dir = app_data_dir.join("claude/accounts/cli_cccc1111");
    let cli_sub_proj = cli_sub_dir.join("projects/ws");
    fs::create_dir_all(&cli_sub_proj).unwrap();
    fs::write(
        cli_sub_dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"t","refreshToken":"r","expiresAt":0,"scopes":["user:profile"]}}"#,
    )
    .unwrap();
    fs::write(
        cli_sub_dir.join(".openquota-account.json"),
        serde_json::json!({ "accountIdentity": id_sub }).to_string(),
    )
    .unwrap();
    let log_path = cli_sub_proj.join("keep-me.jsonl");
    fs::write(
        &log_path,
        write_claude_jsonl_line(
            "2026-09-25T10:00:00Z",
            "m-keep",
            "r-keep",
            "claude-sonnet-4-5-20250929",
            800,
            0,
            0,
            200,
            "standard",
            Some(0.25),
        ),
    )
    .unwrap();
    storage
        .save_provider_account_record(
            "claude-managed",
            id_sub,
            slot_sub,
            r#"{"kind":"saved_cli","customName":"Sub"}"#,
        )
        .unwrap();

    let runtimes =
        crate::providers::claude::runtimes(storage.clone(), pricing, &app_data_dir).unwrap();
    let registry = ProviderRegistry::new(runtimes).unwrap();
    let sub_rt = registry
        .runtime(slot_sub)
        .expect("secondary saved_cli runtime");

    // Block archive creation by placing a regular file at `app_data_dir/claude/analytics-archive`!
    let archive_blocker = app_data_dir.join("claude/analytics-archive");
    fs::write(&archive_blocker, b"blocked").unwrap();

    let err = sub_rt.remove_account(&storage, &app_data_dir);
    assert!(err.is_err(), "archival I/O failure must propagate Err");
    assert!(
        log_path.is_file(),
        "source projects log must NOT be deleted when archival fails"
    );

    // Unblock archive path -> removal now stages, flushes .openquota-identity, commits, and deletes cli_sub_dir!
    fs::remove_file(&archive_blocker).unwrap();
    sub_rt.remove_account(&storage, &app_data_dir).unwrap();
    assert!(!cli_sub_dir.exists());

    let archived = crate::providers::claude::archived_isolated_analytics_sources(&app_data_dir);
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].0, id_sub);
    assert!(archived[0].1.join(".openquota-identity").is_file());
    assert!(archived[0].1.join("projects/ws/keep-me.jsonl").is_file());
}

#[test]
fn intraday_clear_subtracts_cage_daily_cumulative_baselines_and_gates_quota_observations() {
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("cage-intraday-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![claude]);

    let noon = Utc.with_ymd_and_hms(2026, 9, 26, 12, 0, 0).unwrap();
    let local_date_str = noon
        .with_timezone(&chrono::Local)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();

    let cage_dir = harness.root.join("cage-intraday");
    fs::create_dir_all(&cage_dir).unwrap();
    fs::write(cage_dir.join("config.json"), "{}").unwrap();
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [{ "id": "gi1", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "intra@example.com", "plan": "max" }]
        })
        .to_string(),
    )
    .unwrap();

    let write_cumulative_tokens = |in_tok: u64, out_tok: u64| {
        fs::write(
            cage_dir.join("token-usage.json"),
            serde_json::json!({
                "enabled": true,
                "snapshot": {
                    "version": 1,
                    "days": [{
                        "date": local_date_str,
                        "model": "claude-sonnet-4-5-20250929",
                        "source": "gi1",
                        "input_tokens": in_tok,
                        "output_tokens": out_tok
                    }]
                }
            })
            .to_string(),
        )
        .unwrap();
    };

    // 1. Pre-clear cumulative total = 100 tokens (80 in + 20 out)
    write_cumulative_tokens(80, 20);
    let target = crate::providers::claude::cage::targets_from_dirs_detailed(&[(
        cage_dir.clone(),
        true,
        true,
    )])
    .remove(0);

    let engine = harness.engine(CollectorSources {
        claude_cage_targets: vec![IsolatedCageSource {
            identity_key: target.analytics_identity.clone(),
            fallback_account_id: Some("claude".into()),
            target,
        }],
        ..CollectorSources::default()
    });

    let pre = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Today,
                ..TokenAnalyticsQuery::default()
            },
            noon,
        )
        .unwrap();
    assert_eq!(pre.summary.total_tokens, 100);

    // Record a pre-clear quota observation at 35%
    let make_snap = |at: chrono::DateTime<Utc>, pct: f64| ProviderSnapshot {
        provider_id: "claude".into(),
        plan: Some("Max".into()),
        quotas: vec![QuotaWindow {
            id: "session".into(),
            label: "Claude · 5h".into(),
            used_percent: pct,
            resets_at: Some(noon + Duration::hours(4)),
            period_seconds: 18_000,
            format: QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        }],
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: at,
    };
    record_snapshot_observations(
        &harness.storage,
        "claude",
        Some("cage-intraday-11111111"),
        &make_snap(noon - Duration::minutes(10), 35.0),
    )
    .unwrap();

    // 2. Clear #1 at 12:05 -> immediate query returns 0, stale observation <= clear_ms is rejected,
    //    and first post-clear observation at the SAME 35% is recorded cleanly!
    let clear1 = noon + Duration::minutes(5);
    engine
        .clear_historical_data_at(clear1.timestamp_millis())
        .unwrap();

    record_snapshot_observations(
        &harness.storage,
        "claude",
        Some("cage-intraday-11111111"),
        &make_snap(clear1, 35.0),
    )
    .unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_quota_observations, 0);

    record_snapshot_observations(
        &harness.storage,
        "claude",
        Some("cage-intraday-11111111"),
        &make_snap(clear1 + Duration::minutes(1), 35.0),
    )
    .unwrap();
    assert_eq!(engine.storage_stats().unwrap().total_quota_observations, 1);

    let right_after_clear1 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Today,
                ..TokenAnalyticsQuery::default()
            },
            clear1 + Duration::minutes(2),
        )
        .unwrap();
    assert_eq!(right_after_clear1.summary.total_tokens, 0);

    // 3. Cage updates cumulative row to 110 (88 + 22) -> post-clear net delta MUST be 10 (not 110)!
    write_cumulative_tokens(88, 22);
    let after_delta1 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Today,
                ..TokenAnalyticsQuery::default()
            },
            clear1 + Duration::minutes(10),
        )
        .unwrap();
    assert_eq!(after_delta1.summary.total_tokens, 10);

    // 4. Clear #2 on the SAME day at 12:20 -> accumulates baseline to 110; updating to 125 (100 + 25) yields 15!
    let clear2 = noon + Duration::minutes(20);
    engine
        .clear_historical_data_at(clear2.timestamp_millis())
        .unwrap();
    write_cumulative_tokens(100, 25);
    let after_delta2 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Today,
                ..TokenAnalyticsQuery::default()
            },
            clear2 + Duration::minutes(5),
        )
        .unwrap();
    assert_eq!(after_delta2.summary.total_tokens, 15);
}

#[test]
fn cage_member_replacement_and_source_mode_transitions_clean_up_stale_rows() {
    let dir = tempdir().unwrap();
    let app_data_dir = dir.path().join("app-data");
    fs::create_dir_all(&app_data_dir).unwrap();
    let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
    let pricing = Arc::new(PricingStore::new(dir.path().join("pricing")).unwrap());

    let cage_dir = dir.path().join("cage-trans");
    fs::create_dir_all(&cage_dir).unwrap();
    fs::write(cage_dir.join("config.json"), "{}").unwrap();
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [{ "id": "mem-first", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "first@example.com", "plan": "max" }]
        })
        .to_string(),
    )
    .unwrap();

    let now = Utc.with_ymd_and_hms(2026, 9, 27, 14, 0, 0).unwrap();
    let local_date = now
        .with_timezone(&chrono::Local)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();

    fs::write(
        cage_dir.join("token-usage.json"),
        serde_json::json!({
            "enabled": true,
            "snapshot": {
                "version": 1,
                "days": [{
                    "date": local_date,
                    "model": "claude-sonnet-4-5-20250929",
                    "source": "mem-first",
                    "input_tokens": 1500,
                    "output_tokens": 500
                }]
            }
        })
        .to_string(),
    )
    .unwrap();

    let initial_targets = crate::providers::claude::cage::targets_from_dirs_detailed(&[(
        cage_dir.clone(),
        true,
        true,
    )]);
    let slot_identity = initial_targets[0].identity.clone();
    let mem_first_analytics_id = initial_targets[0].analytics_identity.clone();
    storage
        .save_provider_account_record(
            "claude-managed",
            &slot_identity,
            "claude",
            &serde_json::json!({
                "kind": "cage",
                "configDir": cage_dir.to_string_lossy(),
                "customName": "Cage Primary"
            })
            .to_string(),
        )
        .unwrap();

    let runtimes =
        crate::providers::claude::runtimes(storage.clone(), pricing.clone(), &app_data_dir)
            .unwrap();
    let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
    let (settings_svc, _) =
        SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
    let settings = Arc::new(settings_svc);
    let service = Arc::new(ProviderService::new_with_settings(
        registry.clone(),
        storage.clone(),
        settings.clone(),
    ));

    let discover_isolated_only = || {
        let mut s = CollectorSources::discover(&registry, &app_data_dir);
        s.antigravity_dirs.clear();
        s.claude_shared_roots.clear();
        s.codex_shared_homes.clear();
        s.grok_log_paths.clear();
        s.opencode_db_paths.clear();
        s.pi_session_dirs.clear();
        s
    };

    // Phase 1: Single member with token-usage.json (2,000 tokens) -> attributed to "claude"
    let engine1 = AnalyticsEngine::with_test_sources(
        storage.clone(),
        pricing.clone(),
        registry.clone(),
        settings.clone(),
        service.clone(),
        app_data_dir.clone(),
        discover_isolated_only(),
    );
    let r1 = engine1
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now,
        )
        .unwrap();
    assert_eq!(r1.summary.total_tokens, 2_000);
    assert_eq!(r1.by_account[0].account_id, "claude");

    // Phase 2 (#5): Member "mem-first" is deleted inside Cage and replaced at index 0 by "mem-second" (600 tokens)!
    // Even though target.identity (slot ID) stays the same, analytics_identity changes so "claude" owns ONLY 600 tokens
    // while "mem-first"'s 2,000 tokens archive separately!
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [{ "id": "mem-second", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "second@example.com", "plan": "max" }]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        cage_dir.join("token-usage.json"),
        serde_json::json!({
            "enabled": true,
            "snapshot": {
                "version": 1,
                "days": [{
                    "date": local_date,
                    "model": "claude-sonnet-4-5-20250929",
                    "source": "mem-second",
                    "input_tokens": 400,
                    "output_tokens": 200
                }]
            }
        })
        .to_string(),
    )
    .unwrap();

    let engine2 = AnalyticsEngine::with_test_sources(
        storage.clone(),
        pricing.clone(),
        registry.clone(),
        settings.clone(),
        service.clone(),
        app_data_dir.clone(),
        discover_isolated_only(),
    );
    let r2 = engine2
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now + Duration::minutes(1),
        )
        .unwrap();
    let r2_primary = r2
        .by_account
        .iter()
        .find(|a| a.account_id == "claude")
        .expect("new member 0 on claude");
    assert_eq!(r2_primary.total_tokens, 600);
    let archived_first_id =
        timeline::archived_slot_id("claude", &mem_first_analytics_id, "", "claude");
    let r2_archived = r2
        .by_account
        .iter()
        .find(|a| a.account_id == archived_first_id)
        .expect("archived mem-first row");
    assert_eq!(r2_archived.total_tokens, 2_000);

    // Phase 3 (#6): `.claude/projects/p/chat.jsonl` (900 tokens) appears in cage_dir ->
    // previously ingested `token-usage.json` rows for cage_dir MUST be purged!
    let proj_file = cage_dir.join(".claude/projects/p/chat.jsonl");
    fs::create_dir_all(proj_file.parent().unwrap()).unwrap();
    fs::write(
        &proj_file,
        write_claude_jsonl_line(
            "2026-09-27T13:30:00Z",
            "m-proj",
            "r-proj",
            "claude-sonnet-4-5-20250929",
            700,
            0,
            0,
            200,
            "standard",
            Some(0.30),
        ),
    )
    .unwrap();

    let engine3 = AnalyticsEngine::with_test_sources(
        storage.clone(),
        pricing.clone(),
        registry.clone(),
        settings.clone(),
        service.clone(),
        app_data_dir.clone(),
        discover_isolated_only(),
    );
    let r3 = engine3
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now + Duration::minutes(2),
        )
        .unwrap();
    assert_eq!(r3.summary.total_tokens, 900);
    assert_eq!(r3.by_account.len(), 1);
    assert_eq!(r3.by_account[0].account_id, "claude");

    // Phase 4 (#4 & #6): A second member "mem-third" is added to claude-accounts.json ->
    // `proj_file` transitions from `isolated` ("claude") to `unattributed` ("claude::unattributed"),
    // atomically replacing prior `isolated` rows with ZERO duplication!
    fs::write(
        cage_dir.join("claude-accounts.json"),
        serde_json::json!({
            "accounts": [
                { "id": "mem-second", "number": 1, "source": "managed", "enabled": true, "status": "ready", "email": "second@example.com", "plan": "max" },
                { "id": "mem-third", "number": 2, "source": "managed", "enabled": false, "status": "ready", "email": "third@example.com", "plan": "max" }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let sources4 = discover_isolated_only();
    let engine4 = AnalyticsEngine::with_test_sources(
        storage,
        pricing,
        registry,
        settings,
        service,
        app_data_dir,
        sources4,
    );
    let r4 = engine4
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            now + Duration::minutes(3),
        )
        .unwrap();
    assert_eq!(r4.summary.total_tokens, 900);
    assert_eq!(r4.summary.unattributed_tokens, 900);
    assert_eq!(r4.summary.attributed_tokens, 0);
    assert_eq!(r4.by_account.len(), 1);
    assert_eq!(r4.by_account[0].account_id, "claude::unattributed");
}

#[test]
fn codex_duplicate_copies_keep_fuller_winner_and_retain_future_skewed_events() {
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-winner-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![codex]);

    let base = Utc.with_ymd_and_hms(2026, 7, 20, 14, 0, 0).unwrap();
    reconcile_active_accounts(&harness.storage, &harness.registry, base.timestamp_millis())
        .unwrap();

    let codex_home = harness.root.join("codex-dup-home");
    // Differently named files sharing UUID suffix `019abcde-1234-7000-8000-abcdef123456`
    let full_copy = codex_home
        .join("sessions/2026/07/20/rollout-2026-07-20T14-00-00-019abcde-1234-7000-8000-abcdef123456.jsonl");
    let truncated_copy =
        codex_home.join("archived_sessions/partial-019abcde-1234-7000-8000-abcdef123456.jsonl");
    fs::create_dir_all(full_copy.parent().unwrap()).unwrap();
    fs::create_dir_all(truncated_copy.parent().unwrap()).unwrap();

    let turn1 = [
        r#"{"timestamp":"2026-07-20T14:01:00Z","type":"turn_context","payload":{"model":"gpt-5.4","effort":"high"}}"#,
        r#"{"timestamp":"2026-07-20T14:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":4000,"cached_input_tokens":1000,"output_tokens":1000,"reasoning_output_tokens":0,"total_tokens":5000}}}}"#,
    ]
    .join("\n");
    let turn2 = r#"{"timestamp":"2026-07-20T14:05:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":2000,"cached_input_tokens":0,"output_tokens":1000,"reasoning_output_tokens":0,"total_tokens":3000}}}}"#;
    // Future-skewed turn at 14:20Z (> query1 time 14:10Z) to verify #8: never dropped during ingestion!
    let turn3_future = r#"{"timestamp":"2026-07-20T14:20:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":800,"cached_input_tokens":0,"output_tokens":200,"reasoning_output_tokens":0,"total_tokens":1000}}}}"#;

    fs::write(&full_copy, format!("{turn1}\n{turn2}\n{turn3_future}\n")).unwrap();
    fs::write(&truncated_copy, format!("{turn1}\n")).unwrap();

    let engine = harness.engine(CollectorSources {
        codex_shared_homes: vec![codex_home],
        ..CollectorSources::default()
    });

    // Query 1 at 14:10Z -> full_copy wins; window [.., 14:10Z] includes turn1 (5k) + turn2 (3k) = 8k!
    let q1 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(10),
        )
        .unwrap();
    assert_eq!(q1.summary.turn_count, 2);
    assert_eq!(q1.summary.total_tokens, 8_000);

    // Query 2 at 14:25Z WITHOUT modifying the file -> turn3_future (1k) was retained in DB and now appears (9k),
    // and truncated_copy did NOT overwrite full_copy on the second scan!
    let q2 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(25),
        )
        .unwrap();
    assert_eq!(q2.summary.turn_count, 3);
    assert_eq!(q2.summary.total_tokens, 9_000);

    // Even if full_copy is deleted leaving ONLY truncated_copy, commit_batches refuses to clobber 3 events with 1!
    fs::remove_file(&full_copy).unwrap();
    let q3 = engine
        .query_token_analytics_at(
            &TokenAnalyticsQuery {
                preset: AnalyticsTimePreset::Days7,
                ..TokenAnalyticsQuery::default()
            },
            base + Duration::minutes(26),
        )
        .unwrap();
    assert_eq!(q3.summary.turn_count, 3);
    assert_eq!(q3.summary.total_tokens, 9_000);
}

#[test]
fn inferred_span_confidence_reset_crossing_endpoint_anchors_and_schema_v3_rebuild_hold() {
    // 1. Verify #12: schema version < 3 drops & recreates disposable analytics_usage_events!
    let raw_dir = tempdir().unwrap();
    let db_path = raw_dir.path().join("upgrade.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        schema::initialize(&conn).unwrap();
        conn.execute(
            "UPDATE analytics_meta SET int_value = 2 WHERE key = 'analytics_schema_version'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO analytics_usage_events (
               event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
               source_key, quota_pool, model, reasoning_effort,
               uncached_input_tokens, cache_write_tokens, cache_read_tokens,
               output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
             ) VALUES ('stale-v2', 1000, 'claude', 'shared', NULL, 's', 'session_weekly', 'm', 'standard', 10, 0, 0, 5, 0, 1, 0.01)",
            [],
        )
        .unwrap();
        schema::initialize(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM analytics_usage_events", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            count, 0,
            "schema < 3 must rebuild disposable usage events table"
        );
    }

    // 2. Verify #10 & #11: inferred_time_span, crossed reset anchor split, and partial endpoint anchor check!
    let agy = MockAccountRuntime::new(
        "antigravity",
        "Antigravity",
        Some("agy-r2-11111111"),
        true,
        true,
        false,
    );
    let codex = MockAccountRuntime::new(
        "codex",
        "Codex",
        Some("codex-r2-22222222"),
        true,
        true,
        false,
    );
    let claude = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-r2-33333333"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![agy, codex, claude]);

    let base = Utc.with_ymd_and_hms(2026, 9, 28, 12, 0, 0).unwrap();
    let t_0900 = base - Duration::hours(3);
    let t_0930 = base - Duration::minutes(150);
    let t_1000 = base - Duration::hours(2);
    let t_1030 = base - Duration::minutes(90);
    let t_1200 = base;

    reconcile_active_accounts(
        &harness.storage,
        &harness.registry,
        t_0900.timestamp_millis(),
    )
    .unwrap();

    // Seed an attributed Antigravity 'inferred' event with span_start_ms = 09:30 (< window_start 10:00)
    // and timestamp_ms = 10:30 (inside [10:00, 12:00]), plus valid Codex/Claude usage.
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   isolated_identity_key, time_granularity, span_start_ms,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES
                 ('ag-inf', ?1, 'antigravity', 'shared', NULL, NULL, 'inferred', ?2, 's', 'gemini_pro', 'gemini-2.5-pro', 'standard', 100000, 0, 0, 20000, 0, 1, 25.0),
                 ('cx-anc', ?1, 'codex', 'shared', NULL, NULL, 'exact', NULL, 's', 'codex_main', 'gpt-5.4', 'standard', 100000, 0, 0, 20000, 0, 1, 20.0),
                 ('cl-par', ?1, 'claude', 'shared', NULL, NULL, 'exact', NULL, 's', 'session_weekly', 'claude-sonnet-4-5', 'standard', 100000, 0, 0, 20000, 0, 1, 20.0)",
                rusqlite::params![t_1030.timestamp_millis(), t_0930.timestamp_millis()],
            )?;
            Ok(())
        })
        .unwrap();

    // Antigravity [10:00 (0%), 12:00 (60%)] anchored -> flags "inferred_time_span" because span_start 09:30 < 10:00!
    let agy_reset = t_1000 + Duration::hours(5);
    for (at, pct) in [
        (t_1000, 0.0),
        (t_1000 + Duration::hours(1), 20.0),
        (t_1200, 60.0),
    ] {
        let snap = ProviderSnapshot {
            provider_id: "antigravity".into(),
            plan: Some("Pro".into()),
            quotas: vec![QuotaWindow {
                id: "geminiPro".into(),
                label: "Gemini Pro".into(),
                used_percent: pct,
                resets_at: Some(agy_reset),
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "antigravity",
            Some("agy-r2-11111111"),
            &snap,
        )
        .unwrap();
    }

    // Codex (#11a): obs1 at 10:00 has resets_at = 11:00 (10%), obs2 at 11:05 (> 11:00 + 60s) has resets_at = None (50%) ->
    // MUST split into a new segment so they are NOT merged across the passed reset boundary!
    let cx_reset_1100 = t_1000 + Duration::hours(1);
    for (at, pct, rst) in [
        (t_1000, 10.0, Some(cx_reset_1100)),
        (t_1000 + Duration::minutes(65), 50.0, None),
    ] {
        let snap = ProviderSnapshot {
            provider_id: "codex".into(),
            plan: Some("Plus".into()),
            quotas: vec![QuotaWindow {
                id: "session".into(),
                label: "Codex · 5h".into(),
                used_percent: pct,
                resets_at: rst,
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(&harness.storage, "codex", Some("codex-r2-22222222"), &snap)
            .unwrap();
    }

    // Claude (#11b): obs1 at 10:00 has resets_at = None (10%), obs2 at 12:00 has resets_at = Some(15:00) (50%) ->
    // first.resets_at.is_none() MUST flag "missing_reset_anchor"!
    for (at, pct, rst) in [
        (t_1000, 10.0, None),
        (t_1200, 50.0, Some(t_1000 + Duration::hours(5))),
    ] {
        let snap = ProviderSnapshot {
            provider_id: "claude".into(),
            plan: Some("Max".into()),
            quotas: vec![QuotaWindow {
                id: "session".into(),
                label: "Claude · 5h".into(),
                used_percent: pct,
                resets_at: rst,
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "claude",
            Some("claude-r2-33333333"),
            &snap,
        )
        .unwrap();
    }

    let engine = harness.engine(CollectorSources::default());
    let cap = engine
        .query_capacity_analytics_at(
            &CapacityAnalyticsQuery::default(),
            t_1200 + Duration::minutes(5),
        )
        .unwrap();

    let agy_sample = cap
        .samples
        .iter()
        .find(|s| s.provider_id == "antigravity")
        .expect("antigravity sample");
    assert_eq!(agy_sample.confidence, CapacityConfidence::Low);
    assert!(agy_sample
        .low_confidence_reasons
        .contains(&"inferred_time_span".to_owned()));

    assert!(
        cap.samples.iter().all(|s| s.provider_id != "codex"),
        "codex observation after anchor reset passed must split instead of merging"
    );

    let claude_sample = cap
        .samples
        .iter()
        .find(|s| s.provider_id == "claude")
        .expect("claude partial-anchor sample");
    assert_eq!(claude_sample.confidence, CapacityConfidence::Low);
    assert!(claude_sample
        .low_confidence_reasons
        .contains(&"missing_reset_anchor".to_owned()));
}

#[test]
fn current_cycle_cost_rejects_post_cycle_start_history_clear_for_isolated_account() {
    let claude_primary = MockAccountRuntime::new(
        "claude",
        "Claude",
        Some("claude-main-00000000"),
        false,
        true,
        false,
    );
    let claude = MockAccountRuntime::new(
        "claude@abcd1234",
        "Claude",
        Some("claude-iso-abcd1234"),
        true,
        false,
        true,
    );
    let harness = TestHarness::new(vec![claude_primary, claude]);
    let engine = harness.engine(CollectorSources::default());

    let t_1000 = Utc.with_ymd_and_hms(2026, 9, 10, 10, 0, 0).unwrap();
    let t_1005 = t_1000 + Duration::minutes(5);
    let t_1010 = t_1000 + Duration::minutes(10);
    let t_1100 = t_1000 + Duration::hours(1);
    let reset_1500 = t_1000 + Duration::hours(5);

    // User clears analytics history at 10:05 after consuming 1% between 10:00 and 10:05.
    engine
        .clear_historical_data_at(t_1005.timestamp_millis())
        .unwrap();

    // First post-clear observation at 10:10 sees 1.0% (within 15m of 10:00 and <= pool_step),
    // followed by post-clear isolated usage and 30.0% at 11:00.
    let observe_iso = |at: chrono::DateTime<Utc>, pct: f64| {
        let snap = ProviderSnapshot {
            provider_id: "claude@abcd1234".to_owned(),
            plan: Some("Max".to_owned()),
            quotas: vec![QuotaWindow {
                id: "session".to_owned(),
                label: "Session".to_owned(),
                used_percent: pct,
                resets_at: Some(reset_1500),
                period_seconds: 18_000,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "claude@abcd1234",
            Some("claude-iso-abcd1234"),
            &snap,
        )
        .unwrap();
        harness
            .storage
            .save_snapshot_for_identity(&snap, Some("claude-iso-abcd1234"))
            .unwrap();
    };

    observe_iso(t_1010, 1.0);
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track,
                   isolated_account_id, isolated_identity_key,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (
                   'ev-post-clear', ?1, 'claude', 'isolated',
                   'claude@abcd1234', 'claude-iso-abcd1234',
                   'seed', 'session_weekly', 'claude-sonnet-4-5', 'standard',
                   100000, 0, 0, 10000, 0, 1, 14.5
                 )",
                rusqlite::params![(t_1010 + Duration::minutes(15)).timestamp_millis()],
            )?;
            Ok(())
        })
        .unwrap();
    observe_iso(t_1100, 30.0);

    let cap = engine
        .query_capacity_analytics_at(
            &CapacityAnalyticsQuery::default(),
            t_1100 + Duration::minutes(1),
        )
        .unwrap();
    let pool = cap
        .pools
        .iter()
        .find(|p| p.provider_id == "claude@abcd1234" && p.quota_id == "session")
        .expect("isolated claude session pool");
    assert_eq!(
        pool.current_cycle_cost_usd, None,
        "post-cycle-start history clear with >0% first observation must not report truncated post-clear cost as full-cycle cost"
    );
}

#[test]
fn schema_v4_migrates_persisted_antigravity_gemini4_pools_and_attributes_capacity() {
    let raw_dir = tempdir().unwrap();
    let db_path = raw_dir.path().join("upgrade-v3-to-v4.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        schema::initialize(&conn).unwrap();
        conn.execute(
            "UPDATE analytics_meta SET int_value = 3 WHERE key = 'analytics_schema_version'",
            [],
        )
        .unwrap();

        for (uid, source_key, model) in [
            (
                "agy-carbon",
                "shared:antigravity:carbon.db",
                "gemini-4-carbon",
            ),
            ("agy-neon", "shared:antigravity:neon.db", "gemini-4-neon"),
            (
                "agy-hydrogen",
                "shared:antigravity:hydrogen.db",
                "gemini-4-hydrogen-tiered-high",
            ),
            ("agy-argon", "shared:antigravity:argon.db", "gemini-4-argon"),
            (
                "agy-opaque",
                "shared:antigravity:opaque.db",
                "model_placeholder_m99",
            ),
        ] {
            conn.execute(
                "INSERT INTO analytics_ingested_files (
                   source_key, physical_path, size, modified_nanos, event_count, ingested_at_ms
                 ) VALUES (?1, ?1, 1024, 9999, 1, 1000)",
                rusqlite::params![source_key],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (?1, 2000, 'antigravity', 'shared', NULL, ?2, 'antigravity_other', ?3, 'standard', 1000, 0, 0, 500, 0, 1, 1.25)",
                rusqlite::params![uid, source_key, model],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO analytics_usage_events (
               event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
               source_key, quota_pool, model, reasoning_effort,
               uncached_input_tokens, cache_write_tokens, cache_read_tokens,
               output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
             ) VALUES ('claude-v3', 2000, 'claude', 'shared', NULL, 'claude:s', 'session_weekly', 'claude-opus-5-5', 'standard', 1000, 0, 0, 500, 0, 1, 2.0)",
            [],
        )
        .unwrap();

        schema::initialize(&conn).unwrap();

        let version: i64 = conn
            .query_row(
                "SELECT int_value FROM analytics_meta WHERE key = 'analytics_schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(version, schema::ANALYTICS_SCHEMA_VERSION);

        for uid in ["agy-carbon", "agy-neon", "agy-hydrogen", "agy-argon"] {
            let pool: String = conn
                .query_row(
                    "SELECT quota_pool FROM analytics_usage_events WHERE event_uid = ?1",
                    [uid],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                pool, "gemini_pro",
                "{uid} must migrate in-place to gemini_pro"
            );
        }

        let carbon_wm_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM analytics_ingested_files WHERE source_key = 'shared:antigravity:carbon.db'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            carbon_wm_count, 1,
            "already-reclassified Gemini 4 DB watermarks should remain intact"
        );

        let opaque_wm_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM analytics_ingested_files WHERE source_key = 'shared:antigravity:opaque.db'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            opaque_wm_count, 0,
            "opaque Antigravity DB watermarks still in antigravity_other must be invalidated for display_name rescan"
        );

        let claude_pool: String = conn
            .query_row(
                "SELECT quota_pool FROM analytics_usage_events WHERE event_uid = 'claude-v3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(claude_pool, "session_weekly");
    }

    let agy = MockAccountRuntime::new(
        "antigravity",
        "Antigravity",
        Some("agy-v4-11111111"),
        true,
        true,
        false,
    );
    let harness = TestHarness::new(vec![agy]);
    let t0 = Utc.with_ymd_and_hms(2026, 12, 2, 0, 0, 0).unwrap();
    let resets_week = t0 + Duration::days(6);
    let resets_5h = t0 + Duration::hours(4);

    crate::analytics::timeline::reconcile_active_accounts(
        &harness.storage,
        &harness.registry,
        (t0 - Duration::hours(1)).timestamp_millis(),
    )
    .unwrap();

    let observe_agy = |at: chrono::DateTime<Utc>, week_used: f64, session_used: f64| {
        let snap = ProviderSnapshot {
            provider_id: "antigravity".to_owned(),
            plan: Some("AI Ultra".to_owned()),
            quotas: vec![
                QuotaWindow {
                    id: "geminiWeekly".to_owned(),
                    label: "Gemini · Week".to_owned(),
                    used_percent: week_used,
                    resets_at: Some(resets_week),
                    period_seconds: 604_800,
                    format: QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
                QuotaWindow {
                    id: "geminiPro".to_owned(),
                    label: "Gemini · 5h".to_owned(),
                    used_percent: session_used,
                    resets_at: Some(resets_5h),
                    period_seconds: 18_000,
                    format: QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
            ],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: at,
        };
        record_snapshot_observations(
            &harness.storage,
            "antigravity",
            Some("agy-v4-11111111"),
            &snap,
        )
        .unwrap();
        harness
            .storage
            .save_snapshot_for_identity(&snap, Some("agy-v4-11111111"))
            .unwrap();
    };

    observe_agy(t0, 0.0, 0.0);
    harness
        .storage
        .with_connection(|conn| {
            conn.execute(
                "UPDATE analytics_meta SET int_value = 3 WHERE key = 'analytics_schema_version'",
                [],
            )?;
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (
                   'ev-gemini4-carbon', ?1, 'antigravity', 'shared', NULL,
                   'shared:antigravity:live.db', 'antigravity_other', 'gemini-4-carbon', 'high',
                   200000, 0, 0, 50000, 0, 1, 25.0
                 )",
                rusqlite::params![(t0 + Duration::minutes(30)).timestamp_millis()],
            )?;
            schema::initialize(conn)?;
            Ok(())
        })
        .unwrap();
    observe_agy(t0 + Duration::hours(1), 25.0, 50.0);

    let engine = harness.engine(CollectorSources::default());
    let cap = engine
        .query_capacity_analytics_at(
            &CapacityAnalyticsQuery::default(),
            t0 + Duration::hours(1) + Duration::minutes(5),
        )
        .unwrap();
    let weekly_pool = cap
        .pools
        .iter()
        .find(|p| p.provider_id == "antigravity" && p.quota_id == "geminiWeekly")
        .expect("geminiWeekly pool");
    assert_eq!(weekly_pool.high_confidence_count, 1);
    assert!((weekly_pool.median_high_confidence_cap_100_usd.unwrap() - 100.0).abs() < 1e-6);
    assert!((weekly_pool.current_cycle_cost_usd.unwrap() - 25.0).abs() < 1e-6);

    let session_pool = cap
        .pools
        .iter()
        .find(|p| p.provider_id == "antigravity" && p.quota_id == "geminiPro")
        .expect("geminiPro pool");
    assert_eq!(session_pool.high_confidence_count, 1);
    assert!((session_pool.median_high_confidence_cap_100_usd.unwrap() - 50.0).abs() < 1e-6);
    assert!((session_pool.current_cycle_cost_usd.unwrap() - 25.0).abs() < 1e-6);
}

#[test]
fn token_analytics_trend_series_zero_fills_continuous_ua_buckets_across_presets() {
    let claude =
        MockAccountRuntime::new("claude", "Claude", Some("claude-ua-1"), true, true, false);
    let harness = TestHarness::new(vec![claude]);
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 6, 30, 0).unwrap();

    harness
        .storage
        .with_connection(|conn| {
            schema::initialize(conn)?;
            conn.execute(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (
                   'ev-sparse-1', ?1, 'claude', 'isolated', 'claude',
                   'isolated:claude', 'session_weekly', 'claude-sonnet-4-5', 'standard',
                   10000, 0, 40000, 5000, 0, 2, 1.5
                 ), (
                   'ev-boundary-exact', ?2, 'claude', 'isolated', 'claude',
                   'isolated:claude', 'session_weekly', 'claude-sonnet-4-5', 'standard',
                   2000, 0, 8000, 1000, 0, 1, 0.5
                 )",
                rusqlite::params![
                    (now - Duration::minutes(40)).timestamp_millis(),
                    now.timestamp_millis()
                ],
            )?;
            Ok(())
        })
        .unwrap();

    let engine = harness.engine(CollectorSources::default());
    let query_for = |preset: AnalyticsTimePreset| {
        engine
            .query_token_analytics_at(
                &TokenAnalyticsQuery {
                    preset,
                    ..TokenAnalyticsQuery::default()
                },
                now,
            )
            .unwrap()
    };

    let r_5h = query_for(AnalyticsTimePreset::Current5h);
    assert!(
        (20..=21).contains(&r_5h.trend_series.len()),
        "5h should build 20-21 15m slots, got {}",
        r_5h.trend_series.len()
    );
    assert_eq!(
        r_5h.trend_series.last().unwrap().bucket_start_ms,
        now.timestamp_millis(),
        "exact 15m boundary event at window_end_ms lands in its own boundary slot"
    );
    assert_eq!(r_5h.trend_series.last().unwrap().total_tokens, 11_000);
    assert_eq!(
        r_5h.trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_5h.summary.total_tokens
    );

    let r_today = query_for(AnalyticsTimePreset::Today);
    assert_eq!(
        r_today.trend_series.len(),
        24,
        "today should build 24 hourly slots"
    );
    assert_eq!(
        r_today
            .trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_today.summary.total_tokens
    );

    let r_7d = query_for(AnalyticsTimePreset::Days7);
    assert!(
        (28..=29).contains(&r_7d.trend_series.len()),
        "7d should build 28-29 6h slots, got {}",
        r_7d.trend_series.len()
    );
    assert_eq!(
        r_7d.daily_series.len(),
        1,
        "sparse daily_series remains intact for CSV export"
    );
    assert_eq!(
        r_7d.trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_7d.summary.total_tokens
    );

    let r_30d = query_for(AnalyticsTimePreset::Days30);
    assert!(
        (30..=31).contains(&r_30d.trend_series.len()),
        "30d should build 30-31 daily slots, got {}",
        r_30d.trend_series.len()
    );
    assert_eq!(
        r_30d
            .trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_30d.summary.total_tokens
    );

    let r_90d = query_for(AnalyticsTimePreset::Days90);
    assert_eq!(
        r_90d.trend_series.len(),
        13,
        "90d should build 13 weekly slots"
    );
    assert_eq!(
        r_90d
            .trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_90d.summary.total_tokens
    );

    let r_365d = query_for(AnalyticsTimePreset::Days365);
    assert!(
        (12..=13).contains(&r_365d.trend_series.len()),
        "365d should build 12-13 monthly slots, got {}",
        r_365d.trend_series.len()
    );
    assert_eq!(
        r_365d
            .trend_series
            .iter()
            .map(|p| p.total_tokens)
            .sum::<u64>(),
        r_365d.summary.total_tokens
    );
}

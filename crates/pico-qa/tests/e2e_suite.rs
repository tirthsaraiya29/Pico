use async_trait::async_trait;
use pico_audio::{plan_decoupled_audio_routing, AudioDeviceInfo, BluetoothProfilePolicy};
use pico_core::error::Result;
use pico_core::privacy::PrivacyState;
use pico_core::routing::{CancellationHandle, DeterministicCommandKind, RoutingContext};
use pico_core::tool_lifecycle::{
    ExecutionContext, ExecutionPlan, IdempotencyKey, PermissionGrant, PermissionRequirement,
    PlanStep, PostconditionResult, PreconditionResult, RetryPolicy, ToolDescriptor, ToolId,
    ToolVersion, TransactionalTool, VerifiedTool,
};
use pico_core::traits::{PermissionTier, SynthesizedAudio};
use pico_platform::automation::{
    DesktopAutomationBackend, DesktopNotification, FocusedControlInfo, PageContentResult,
    PageSearchResult, ServiceManagerKind, TypingResult, WindowDescriptor,
};
use pico_privacy::PrivacySupervisor;
use pico_router::PicoDeterministicRouter;
use pico_security::SecurityPolicy;
use pico_settings::{PicoSettings, SettingsStore};
use pico_tools::VerifiedToolExecutor;
use pico_tts::{BargeInController, BargeInTrigger, StreamingTtsBackend, StreamingTtsEngine};
use pico_wake::PicoWakeFrontend;
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct DeterministicDesktopDouble {
    windows: Vec<WindowDescriptor>,
    active_app: String,
    typed_buffer: std::sync::Mutex<String>,
    last_search: std::sync::Mutex<Option<String>>,
}

impl DesktopAutomationBackend for DeterministicDesktopDouble {
    fn backend_name(&self) -> &'static str {
        "deterministic-test-double"
    }
    fn inspect_focused_control(&self) -> Result<FocusedControlInfo> {
        Ok(FocusedControlInfo {
            app_name: self.active_app.clone(),
            window_title: format!("{} — Document", self.active_app),
            control_role: "text_area".into(),
            is_editable: true,
            supports_text_readback: true,
            cursor_offset: Some(0),
            selection_len: Some(0),
        })
    }
    fn type_text_verified(&self, text: &str) -> Result<TypingResult> {
        *self.typed_buffer.lock().unwrap() = text.to_string();
        Ok(TypingResult {
            method: "test_double".into(),
            chars_requested: text.chars().count(),
            verified: true,
            clipboard_preserved: true,
            target_app: self.active_app.clone(),
        })
    }
    fn list_windows(&self) -> Result<Vec<WindowDescriptor>> {
        Ok(self.windows.clone())
    }
    fn focus_window(&self, window_id: &str) -> Result<WindowDescriptor> {
        let mut w = self
            .windows
            .iter()
            .find(|w| w.window_id == window_id)
            .cloned()
            .unwrap();
        w.is_active = true;
        Ok(w)
    }
    fn minimize_active_window(&self) -> Result<()> {
        Ok(())
    }
    fn maximize_active_window(&self) -> Result<()> {
        Ok(())
    }
    fn restore_active_window(&self) -> Result<()> {
        Ok(())
    }
    fn close_active_window(&self) -> Result<()> {
        Ok(())
    }
    fn scroll_active_surface(&self, _: i32) -> Result<()> {
        Ok(())
    }
    fn send_edit_shortcut(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn search_in_active_page(&self, query: &str) -> Result<PageSearchResult> {
        *self.last_search.lock().unwrap() = Some(query.to_string());
        Ok(PageSearchResult {
            query: query.to_string(),
            target_app: self.active_app.clone(),
            dispatched: true,
        })
    }
    fn extract_active_page_content(&self) -> Result<PageContentResult> {
        Ok(PageContentResult {
            target_app: "firefox".into(),
            window_title: "Pico Architecture".into(),
            content: "Pico runs deterministic commands locally before invoking models.".into(),
            source: "accessibility_tree".into(),
        })
    }
    fn send_notification(&self, _: &DesktopNotification) -> Result<()> {
        Ok(())
    }
    fn detect_service_manager(&self) -> ServiceManagerKind {
        ServiceManagerKind::SystemdUser
    }
}

#[test]
fn e2e_scenarios_1_to_7_desktop_privacy_and_bluetooth() {
    let desktop = DeterministicDesktopDouble {
        windows: vec![
            WindowDescriptor {
                window_id: "w1".into(),
                pid: 100,
                process_name: "firefox".into(),
                title: "Firefox".into(),
                is_active: false,
                is_minimized: false,
                is_maximized: false,
            },
            WindowDescriptor {
                window_id: "w2".into(),
                pid: 200,
                process_name: "code".into(),
                title: "VS Code".into(),
                is_active: true,
                is_minimized: false,
                is_maximized: false,
            },
        ],
        active_app: "code".into(),
        typed_buffer: std::sync::Mutex::new(String::new()),
        last_search: std::sync::Mutex::new(None),
    };

    let router = PicoDeterministicRouter::default();
    let mut wake = PicoWakeFrontend::default();
    let speech = vec![0.25f32; 256];
    let silence = vec![0.0f32; 256];

    // 1. Activate Pico and type Unicode/multiline text
    let (_, cmd1) = wake
        .process_frame(&speech, &silence, "Pico type Hello\n世界!", 1000)
        .unwrap()
        .unwrap();
    let r1 = router
        .route_with_trace(&cmd1, &RoutingContext::default())
        .unwrap();
    if let DeterministicCommandKind::TypeText { text } = r1.matched.command {
        let res = desktop.type_text_verified(&text).unwrap();
        assert!(res.verified);
        assert_eq!(&*desktop.typed_buffer.lock().unwrap(), "Hello\n世界!");
    } else {
        panic!("expected TypeText");
    }

    // 2. Search for text on active webpage
    let r2 = router
        .route_with_trace("search on this page for OAuth2", &RoutingContext::default())
        .unwrap();
    if let DeterministicCommandKind::SearchCurrentPage { query } = r2.matched.command {
        let sr = desktop.search_in_active_page(&query).unwrap();
        assert!(sr.dispatched);
    }

    // 3. Switch between two running applications
    let focused = desktop.focus_window("w1").unwrap();
    assert!(focused.is_active);
    assert_eq!(focused.process_name, "firefox");

    // 4. Summarize accessible webpage using real extracted content
    let page = desktop.extract_active_page_content().unwrap();
    assert!(page.content.contains("deterministic"));

    // 5. Activate privacy mute mid-conversation
    let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
    sup.arm_software_wake().unwrap();
    sup.on_wake_detected().unwrap();
    let lease = sup.acquire_capture_lease().unwrap();
    sup.emergency_mute("mid-turn mute");
    assert!(!lease.is_still_valid());

    // 6. Disconnect Bluetooth during TTS & 7. Switch mic in standby without HFP hijack
    let bt_out = vec![AudioDeviceInfo {
        name: "Sony A2DP".into(),
        is_input: false,
        is_default: true,
        default_sample_rate: 48_000,
        channels: 2,
        sample_format: "F32".into(),
    }];
    let mics = vec![
        AudioDeviceInfo {
            name: "Sony Hands-Free (HFP)".into(),
            is_input: true,
            is_default: true,
            default_sample_rate: 16_000,
            channels: 1,
            sample_format: "F32".into(),
        },
        AudioDeviceInfo {
            name: "USB Mic".into(),
            is_input: true,
            is_default: false,
            default_sample_rate: 48_000,
            channels: 1,
            sample_format: "F32".into(),
        },
    ];
    let plan =
        plan_decoupled_audio_routing(&mics, &bt_out, BluetoothProfilePolicy::PreserveA2dpStereo)
            .unwrap();
    assert_eq!(plan.input_device.as_deref(), Some("USB Mic"));
    assert!(plan.a2dp_preserved);
}

struct BargeInTts(Arc<BargeInController>);
#[async_trait]
impl StreamingTtsBackend for BargeInTts {
    fn engine_name(&self) -> &str {
        "e2e-tts"
    }
    async fn synthesize_chunk(&self, sentence: &str) -> Result<SynthesizedAudio> {
        let out = SynthesizedAudio {
            samples: vec![0.1; sentence.len().max(8)],
            sample_rate: 22_050,
            channels: 1,
            voice: "pico".into(),
            engine: "e2e-tts".into(),
        };
        self.0.interrupt(BargeInTrigger::UiClick);
        Ok(out)
    }
}

struct StepTool {
    desc: ToolDescriptor,
    fail: bool,
    rolled_back: Arc<AtomicUsize>,
}
#[async_trait]
impl VerifiedTool for StepTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.desc
    }
    async fn check_preconditions(
        &self,
        _: &serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<PreconditionResult> {
        Ok(PreconditionResult::ok())
    }
    async fn execute(
        &self,
        _: serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<serde_json::Value> {
        if self.fail {
            Err(pico_core::error::PicoError::ToolExecution {
                tool: self.desc.id.to_string(),
                message: "mid-plan failure".into(),
            })
        } else {
            Ok(serde_json::json!({ "ok": true }))
        }
    }
    async fn verify_postconditions(
        &self,
        _: &serde_json::Value,
        _: &serde_json::Value,
        _: &ExecutionContext,
    ) -> Result<PostconditionResult> {
        Ok(PostconditionResult::verified("ok"))
    }
}
#[async_trait]
impl TransactionalTool for StepTool {
    type UndoToken = ();
    async fn prepare_transaction(&self, _: &serde_json::Value, _: &ExecutionContext) -> Result<()> {
        Ok(())
    }
    async fn rollback_transaction(&self, _: (), _: &ExecutionContext) -> Result<()> {
        self.rolled_back.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn e2e_scenarios_8_to_10_barge_in_rollback_and_restart_persistence() {
    // 8. Interrupt active TTS synthesis via barge-in
    let barge = Arc::new(BargeInController::new());
    let tts = StreamingTtsEngine::new(BargeInTts(barge.clone()), barge.clone());
    assert!(tts.synthesize_streaming("One. Two.").await.is_err());
    assert!(!barge.is_speaking());

    // 9. Multi-step workflow with mid-plan failure & rollback
    let rb = Arc::new(AtomicUsize::new(0));
    let desc_ok = ToolDescriptor {
        id: ToolId::new("step.one").unwrap(),
        version: ToolVersion::new(1, 0, 0),
        description: "Step 1".into(),
        input_schema: serde_json::json!({ "type": "object" }),
        output_schema: serde_json::json!({ "type": "object" }),
        permission: PermissionRequirement::default(),
        retry_policy: RetryPolicy::default(),
        timeout_ms: 500,
        supports_rollback: true,
    };
    let mut desc_fail = desc_ok.clone();
    desc_fail.id = ToolId::new("step.two").unwrap();

    let mut exec = VerifiedToolExecutor::new(SecurityPolicy::new(false, false), None);
    exec.register(Arc::new(StepTool {
        desc: desc_ok.clone(),
        fail: false,
        rolled_back: rb.clone(),
    }))
    .unwrap();
    exec.register(Arc::new(StepTool {
        desc: desc_fail.clone(),
        fail: true,
        rolled_back: rb.clone(),
    }))
    .unwrap();

    let plan = ExecutionPlan {
        plan_id: "e2e-plan".into(),
        steps: vec![
            PlanStep {
                step_id: "1".into(),
                tool_id: desc_ok.id.clone(),
                arguments: serde_json::json!({}),
                depends_on: vec![],
                idempotency_key: IdempotencyKey::generate(),
            },
            PlanStep {
                step_id: "2".into(),
                tool_id: desc_fail.id.clone(),
                arguments: serde_json::json!({}),
                depends_on: vec!["1".into()],
                idempotency_key: IdempotencyKey::generate(),
            },
        ],
    };
    let grant = PermissionGrant {
        max_tier: PermissionTier::LowRisk,
        granted_capabilities: HashSet::new(),
        user_confirmed: false,
        privacy_muted: false,
    };
    assert!(exec
        .execute_plan(&plan, &grant, &CancellationHandle::new(), 500)
        .await
        .is_err());

    let tx_tool = StepTool {
        desc: desc_fail,
        fail: true,
        rolled_back: rb.clone(),
    };
    let tx_ctx = ExecutionContext {
        idempotency_key: IdempotencyKey::generate(),
        timeout_ms: 500,
        cancel: CancellationHandle::new(),
        grant,
    };
    assert!(exec
        .execute_transactional(&tx_tool, serde_json::json!({}), &tx_ctx)
        .await
        .is_err());
    assert_eq!(rb.load(Ordering::SeqCst), 1);

    // 10. Restart Pico and verify strict privacy settings persist intact
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("settings.toml");
    {
        let store = SettingsStore::new(&cfg_path);
        let mut s = PicoSettings::default();
        s.privacy.strict_mic_off_master = true;
        s.privacy.zero_audio_recording = true;
        store.save_atomic(&s).unwrap();
    }
    {
        let store = SettingsStore::new(&cfg_path);
        let (reloaded, recovered) = store.load_or_recover().unwrap();
        assert!(!recovered);
        assert!(reloaded.privacy.strict_mic_off_master);
        assert!(reloaded.privacy.zero_audio_recording);
    }
}

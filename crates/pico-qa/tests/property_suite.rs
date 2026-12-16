use pico_core::privacy::{PrivacyState, PrivacyStateMachine, PrivacyTransitionReason};
use pico_core::routing::{
    validate_decision_output_schema, DeterministicCommandKind, RoutingContext,
};
use pico_core::tool_lifecycle::{
    validate_json_schema, ExecutionReceipt, IdempotencyGuard, IdempotencyKey, ReceiptStatus,
    ToolId, ToolVersion,
};
use pico_qa::SplitMix64;
use pico_router::PicoDeterministicRouter;
use pico_ui::HaloController;

#[test]
fn property_privacy_and_halo_never_reach_invalid_state_under_arbitrary_events() {
    let mut rng = SplitMix64::new(0x5eed_cafe_1234);
    let targets = [
        PrivacyState::MicOff,
        PrivacyState::HardwareWakeArmed,
        PrivacyState::SoftwareWakeArmed,
        PrivacyState::Listening,
        PrivacyState::Processing,
        PrivacyState::Speaking,
        PrivacyState::EmergencyMuted,
        PrivacyState::Error,
    ];

    for _ in 0..300 {
        let sm = PrivacyStateMachine::new(PrivacyState::MicOff);
        let mut halo = HaloController::default();

        for _ in 0..25 {
            let next = targets[rng.gen_range(targets.len())];
            let was_muted = sm.current_state() == PrivacyState::EmergencyMuted;
            let res = sm.transition_to(next, PrivacyTransitionReason::UserCommand);

            if was_muted && next != PrivacyState::EmergencyMuted {
                assert!(
                    res.is_err(),
                    "EmergencyMuted must never exit via transition_to"
                );
                assert_eq!(sm.current_state(), PrivacyState::EmergencyMuted);
            }
            if next == PrivacyState::EmergencyMuted {
                assert!(res.is_ok());
                assert_eq!(sm.current_state(), PrivacyState::EmergencyMuted);
                assert!(!sm.allows_audio_capture());
            }

            if sm.current_state() == PrivacyState::EmergencyMuted && rng.gen_range(4) == 0 {
                sm.clear_emergency_mute().unwrap();
                assert_eq!(sm.current_state(), PrivacyState::MicOff);
            }

            halo.update_from_privacy(sm.current_state(), 0.4, None);
            assert!(!halo.steal_keyboard_focus());
        }
    }
}

#[test]
fn property_deterministic_router_roundtrips_arbitrary_unicode_without_panics_or_leaks() {
    let mut rng = SplitMix64::new(0xdead_beef_9999);
    let router = PicoDeterministicRouter::default();
    let ctx = RoutingContext::default();

    for _ in 0..300 {
        let payload = rng.gen_unicode_text(80).trim().to_string();
        if payload.is_empty() {
            continue;
        }
        let cmd = format!("type {}", payload);
        let dec = router.route_with_trace(&cmd, &ctx).unwrap();
        assert_eq!(
            dec.matched.command,
            DeterministicCommandKind::TypeText {
                text: payload.clone()
            }
        );
        if payload.len() >= 6 {
            assert!(!dec.trace.redacted_summary.contains(&payload));
        }
    }
}

#[test]
fn property_schema_validator_and_idempotency_guard_behave_deterministically() {
    let mut rng = SplitMix64::new(0x1122_3344_5566);
    let schema = serde_json::json!({
        "type": "object",
        "required": ["count"],
        "properties": { "count": { "type": "integer" } }
    });

    for _ in 0..250 {
        let val = match rng.gen_range(4) {
            0 => serde_json::json!({ "count": (rng.next_u64() as i64) }),
            1 => serde_json::json!({ "count": "not-an-int" }),
            2 => serde_json::json!({}),
            _ => serde_json::json!([1, 2, 3]),
        };
        let ok = validate_json_schema(&schema, &val).is_ok();
        let expected_ok = val
            .as_object()
            .and_then(|o| o.get("count"))
            .is_some_and(|v| v.as_i64().is_some());
        assert_eq!(ok, expected_ok);

        let conf = (rng.next_u64() % 200) as f32 / 100.0;
        let dec_json = serde_json::json!({
            "selected_tool_id": "t",
            "arguments": {},
            "confidence": conf
        });
        let dec_ok = validate_decision_output_schema(&dec_json, 0.65).is_ok();
        assert_eq!(dec_ok, (0.65..=1.0).contains(&conf));
    }

    let guard = IdempotencyGuard::new(32);
    for i in 0..64 {
        let k = IdempotencyKey::new(format!("key-{}", i)).unwrap();
        guard.record(ExecutionReceipt {
            receipt_id: format!("r-{}", i),
            tool_id: ToolId::new("test.tool").unwrap(),
            tool_version: ToolVersion::new(1, 0, 0),
            idempotency_key: k.clone(),
            status: ReceiptStatus::Succeeded,
            preconditions_passed: true,
            postconditions_passed: true,
            redacted_summary: "ok".into(),
            duration_ms: 1,
            timestamp_ms: i,
        });
        assert!(guard.get_recorded(&k).is_some());
    }
    // Bounded eviction keeps capacity at 32
    assert!(guard
        .get_recorded(&IdempotencyKey::new("key-0").unwrap())
        .is_none());
    assert!(guard
        .get_recorded(&IdempotencyKey::new("key-63").unwrap())
        .is_some());
}

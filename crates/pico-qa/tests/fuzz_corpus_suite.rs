use pico_audio::{decode_wav_bytes_to_f32, spsc_ring_buffer};
use pico_core::ipc::decode_ipc_envelope;
use pico_core::routing::{validate_decision_output_schema, RoutingContext};
use pico_qa::SplitMix64;
use pico_router::PicoDeterministicRouter;
use pico_settings::{PicoSettings, SettingsStore};

#[test]
fn fuzz_corpus_ipc_frame_and_auth_parser() {
    let mut rng = SplitMix64::new(0xf001);
    for _ in 0..500 {
        let bytes = rng.gen_bytes(512);
        let text = String::from_utf8_lossy(&bytes);
        let _ = decode_ipc_envelope(&text);
    }
    let oversized = "a".repeat(pico_core::ipc::MAX_IPC_FRAME_BYTES + 8);
    assert!(decode_ipc_envelope(&oversized).is_err());
}

#[test]
fn fuzz_corpus_decision_json_and_tool_schema_parser() {
    let mut rng = SplitMix64::new(0xf002);
    for _ in 0..500 {
        let bytes = rng.gen_bytes(256);
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            let _ = validate_decision_output_schema(&val, 0.65);
        }
    }
    let adversarial = serde_json::json!({
        "selected_tool_id": "x",
        "arguments": [1, 2, 3],
        "confidence": 0.99
    });
    assert!(validate_decision_output_schema(&adversarial, 0.65).is_err());
}

#[test]
fn fuzz_corpus_settings_loader_and_corruption_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut rng = SplitMix64::new(0xf003);
    for i in 0..100 {
        let path = dir.path().join(format!("cfg_{}.toml", i));
        let bytes = rng.gen_bytes(256);
        std::fs::write(&path, &bytes).unwrap();
        let store = SettingsStore::new(&path);
        let (cfg, _) = store.load_or_recover().unwrap();
        assert_eq!(cfg, PicoSettings::default());
    }
}

#[test]
fn fuzz_corpus_audio_wav_and_ring_buffer_framing() {
    let mut rng = SplitMix64::new(0xf004);
    for _ in 0..500 {
        let bytes = rng.gen_bytes(512);
        let _ = decode_wav_bytes_to_f32(&bytes);
        let (prod, cons) = spsc_ring_buffer(64);
        let samples: Vec<f32> = bytes.iter().map(|&b| (b as f32 / 128.0) - 1.0).collect();
        let _ = prod.push_slice(&samples);
        let mut out = vec![0.0f32; 64];
        let _ = cons.pop_slice(&mut out);
    }
}

#[test]
fn fuzz_corpus_command_grammar_and_normalizer() {
    let mut rng = SplitMix64::new(0xf005);
    let router = PicoDeterministicRouter::default();
    let ctx = RoutingContext::default();
    for _ in 0..500 {
        let s = rng.gen_unicode_text(120);
        let _ = router.route_with_trace(&s, &ctx);
    }
}

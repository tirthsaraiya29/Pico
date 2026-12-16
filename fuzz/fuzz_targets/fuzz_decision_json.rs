#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = pico_core::routing::validate_decision_output_schema(&val, 0.65);
    }
});

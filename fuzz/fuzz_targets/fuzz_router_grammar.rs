#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let router = pico_router::PicoDeterministicRouter::default();
        let _ = router.route_with_trace(s, &pico_core::routing::RoutingContext::default());
    }
});

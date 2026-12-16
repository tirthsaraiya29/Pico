use pico_core::routing::RoutingContext;
use pico_router::PicoDeterministicRouter;
use std::time::Instant;

#[test]
fn benchmark_deterministic_router_10k_utterances_latency() {
    let router = PicoDeterministicRouter::default();
    let ctx = RoutingContext::default();
    let inputs = [
        "mute microphone",
        "type Hello Pico 2.0",
        "switch to firefox",
        "scroll down",
        "search on this page for rust",
    ];
    let n = 10_000usize;
    let start = Instant::now();
    for i in 0..n {
        let dec = router.route_with_trace(inputs[i % inputs.len()], &ctx);
        assert!(dec.is_some());
    }
    let elapsed = start.elapsed();
    let avg_us = elapsed.as_micros() as f64 / n as f64;
    println!(
        "Deterministic router: {} calls in {:?} (avg {:.2} us/call)",
        n, elapsed, avg_us
    );
    assert!(
        avg_us < 250.0,
        "Router latency regression: {:.2} us",
        avg_us
    );
}

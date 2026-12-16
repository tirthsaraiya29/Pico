#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = pico_audio::decode_wav_bytes_to_f32(data);
    let (prod, cons) = pico_audio::spsc_ring_buffer(64);
    let floats: Vec<f32> = data.iter().map(|&b| (b as f32 / 128.0) - 1.0).collect();
    let _ = prod.push_slice(&floats);
    let mut out = vec![0.0f32; 64];
    let _ = cons.pop_slice(&mut out);
});

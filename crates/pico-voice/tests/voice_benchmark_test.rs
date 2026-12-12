use pico_core::config::{VoiceConfig, WakeWordConfig};
use pico_voice::{PlatformSpeechRecognizer, WakeWordSpotter};
use std::path::Path;
use std::time::Instant;

fn levenshtein<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[a.len()][b.len()]
}

fn word_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_words: Vec<String> = reference
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let hyp_words: Vec<String> = hypothesis
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    if ref_words.is_empty() {
        return 0.0;
    }
    levenshtein(&ref_words, &hyp_words) as f64 / ref_words.len() as f64
}

fn char_error_rate(reference: &str, hypothesis: &str) -> f64 {
    let ref_chars: Vec<char> = reference
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let hyp_chars: Vec<char> = hypothesis
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    if ref_chars.is_empty() {
        return 0.0;
    }
    levenshtein(&ref_chars, &hyp_chars) as f64 / ref_chars.len() as f64
}

#[tokio::test]
async fn benchmark_stt_and_wakeword_when_models_present() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().unwrap().parent().unwrap();
    let trans_path = repo_root.join("models/moonshine-tiny-en-int8/test_wavs/trans.txt");
    if !trans_path.is_file() {
        eprintln!("Skipping STT benchmark: bundled test_wavs/trans.txt not present.");
        return;
    }

    let trans_raw = std::fs::read_to_string(&trans_path).unwrap();
    let mut cases: Vec<(std::path::PathBuf, String)> = Vec::new();
    for line in trans_raw.lines() {
        if let Some((file, ref_text)) = line.split_once(' ') {
            let wav = repo_root
                .join("models/moonshine-tiny-en-int8/test_wavs")
                .join(file);
            if wav.is_file() {
                cases.push((wav, ref_text.trim().to_string()));
            }
        }
    }
    assert!(!cases.is_empty());

    for engine in ["parakeet", "moonshine"] {
        let model_exists = if engine == "parakeet" {
            repo_root
                .join("models/parakeet-tdt-0.6b-v2-int8/encoder.int8.onnx")
                .is_file()
        } else {
            repo_root
                .join("models/moonshine-tiny-en-int8/encode.int8.onnx")
                .is_file()
        };
        if !model_exists {
            continue;
        }

        let cfg = VoiceConfig {
            stt_engine: engine.into(),
            ..VoiceConfig::default()
        };
        let recognizer = PlatformSpeechRecognizer::from_config(&cfg);
        let mut total_wer = 0.0;
        let mut total_cer = 0.0;
        let mut total_ms = 0u128;

        for (wav, ref_text) in &cases {
            let t0 = Instant::now();
            let hyp = recognizer.transcribe_wav_file(wav).await.unwrap();
            let elapsed_ms = t0.elapsed().as_millis();
            let wer = word_error_rate(ref_text, &hyp);
            let cer = char_error_rate(ref_text, &hyp);
            total_wer += wer;
            total_cer += cer;
            total_ms += elapsed_ms;
            eprintln!(
                "[STT:{engine}] {} | WER={:.3} CER={:.3} {}ms | hyp={:?}",
                wav.file_name().unwrap().to_string_lossy(),
                wer,
                cer,
                elapsed_ms,
                hyp
            );
            assert!(
                wer < 0.35,
                "{engine} WER too high on {}: {wer:.3} (hyp={hyp:?})",
                wav.display()
            );
        }

        let n = cases.len() as f64;
        eprintln!(
            "[STT:{engine}] AVG WER={:.3} AVG CER={:.3} AVG_MS={:.1} backend={}",
            total_wer / n,
            total_cer / n,
            total_ms as f64 / n,
            recognizer.active_backend_name()
        );
    }

    // Wake-word negative evaluation on silence + non-wake speech
    let kws_dir = repo_root.join("data/wakeword/sherpa-kws");
    if kws_dir.join(".pico-model").is_file() {
        let mut spotter = WakeWordSpotter::load(&WakeWordConfig {
            enabled: true,
            phrase: "Pico".into(),
            model_path: kws_dir.clone(),
            threshold: 0.25,
            ..WakeWordConfig::default()
        })
        .unwrap();

        let silence = vec![0i16; 512];
        let mut false_accepts = 0usize;
        for _ in 0..100 {
            if spotter.process(&silence).is_some() {
                false_accepts += 1;
            }
        }
        assert_eq!(
            false_accepts, 0,
            "WakeWordSpotter false-triggered on silence"
        );

        // Feed non-wake speech (0.wav) in 512-sample (32ms) chunks
        let speech_f32 = pico_voice::stt::load_wav_mono_16k(&cases[0].0).unwrap();
        let speech_i16: Vec<i16> = speech_f32
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
        let t0 = Instant::now();
        for chunk in speech_i16.chunks(512) {
            if spotter.process(chunk).is_some() {
                false_accepts += 1;
            }
        }
        eprintln!(
            "[KWS] negative speech duration={:.2}s false_accepts={} dropped_frames={} elapsed={:?}",
            speech_i16.len() as f64 / 16_000.0,
            false_accepts,
            spotter.dropped_frames(),
            t0.elapsed()
        );
        assert_eq!(
            false_accepts, 0,
            "WakeWordSpotter false-triggered on non-wake speech"
        );

        // Positive wake-word test on real human speech from 0.wav ("yellow lamps")
        let mut pos_sp = WakeWordSpotter::load(&WakeWordConfig {
            enabled: true,
            phrase: "yellow lamps".into(),
            model_path: kws_dir.clone(),
            threshold: 0.25,
            ..WakeWordConfig::default()
        })
        .unwrap();
        let mut pos_i16 = speech_i16.clone();
        pos_i16.extend(std::iter::repeat_n(0i16, 16_000));
        let mut hits = 0usize;
        for chunk in pos_i16.chunks(512) {
            if pos_sp.process(chunk).is_some() {
                hits += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        eprintln!(
            "[KWS:real_speech 'yellow lamps'] hits={} dropped={}",
            hits,
            pos_sp.dropped_frames()
        );
        assert!(
            hits >= 1,
            "WakeWordSpotter failed to detect 'yellow lamps' in real speech"
        );
    }
}

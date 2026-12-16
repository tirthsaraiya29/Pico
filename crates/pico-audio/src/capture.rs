use crate::resampler::AudioConverter;
use crate::ringbuf::spsc_ring_buffer;
use crate::routing::{is_bluetooth_device_name, is_hfp_hsp_mic_name, AudioRoutingPlan};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use pico_core::error::{PicoError, Result};
use pico_privacy::{CaptureLease, LeaseHookGuard};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc as tokio_mpsc;
use tracing::{error, info};

/// Lifecycle state of the underlying OS audio capture stream handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureHandleState {
    Open,
    Closed,
}

#[inline]
fn should_accept_frames(active: &AtomicBool, lease: &CaptureLease) -> bool {
    if !active.load(Ordering::Acquire) {
        return false;
    }
    if !lease.is_still_valid() {
        active.store(false, Ordering::Release);
        return false;
    }
    true
}

fn validate_capture_start(routing: &AudioRoutingPlan, lease: &CaptureLease) -> Result<()> {
    if !lease.is_still_valid() {
        return Err(PicoError::Security(
            "Microphone capture rejected: CaptureLease is invalid or privacy state forbids capture"
                .into(),
        ));
    }
    if routing.a2dp_preserved
        && routing
            .input_device
            .as_deref()
            .is_some_and(is_hfp_hsp_mic_name)
    {
        return Err(PicoError::Audio(
            "Bluetooth A2DP protection: refusing to open HFP/HSP headset microphone".into(),
        ));
    }
    Ok(())
}

struct CaptureRuntimeState {
    is_capturing: AtomicBool,
    closed: AtomicBool,
    stream_failed: AtomicBool,
    stream_id: AtomicU64,
    worker_stop: AtomicBool,
    lease: Mutex<CaptureLease>,
    revocation_guard: Mutex<Option<LeaseHookGuard>>,
}

fn bind_stream_revocation_hook(
    state: &Arc<CaptureRuntimeState>,
    lease: &CaptureLease,
    active_cb: Arc<AtomicBool>,
    worker_thread: Option<std::thread::Thread>,
) {
    let hook_state = Arc::clone(state);
    let hook = Arc::new(move || {
        active_cb.store(false, Ordering::Release);
        hook_state.is_capturing.store(false, Ordering::Release);
        hook_state.closed.store(true, Ordering::Release);
        hook_state.worker_stop.store(true, Ordering::Release);
        let sid = hook_state.stream_id.swap(0, Ordering::AcqRel);
        if sid != 0 {
            crate::host_com::destroy_stream_async(sid);
        }
        if let Some(ref th) = worker_thread {
            th.unpark();
        }
    });
    let guard = lease.register_revocation_hook(hook);
    *state
        .revocation_guard
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = guard;
}

/// Captures live audio on OS thread using a zero-lock, zero-allocation SPSC ring buffer
/// inside the hardware callback and converts on a dedicated consumer worker to 16 kHz mono PCM i16.
///
/// Every capture stream is bound to an active [`CaptureLease`] issued by `PrivacySupervisor`
/// and an [`AudioRoutingPlan`] that preserves Bluetooth A2DP stereo output.
pub struct AudioCapture {
    state: Arc<CaptureRuntimeState>,
    routing: AudioRoutingPlan,
    sample_sender: tokio_mpsc::Sender<Vec<i16>>,
    worker_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl AudioCapture {
    /// Starts live hardware capture bound to an active [`CaptureLease`] and [`AudioRoutingPlan`].
    pub fn start(
        routing: &AudioRoutingPlan,
        lease: CaptureLease,
        sample_sender: tokio_mpsc::Sender<Vec<i16>>,
    ) -> Result<Self> {
        validate_capture_start(routing, &lease)?;

        let state = Arc::new(CaptureRuntimeState {
            is_capturing: AtomicBool::new(false),
            closed: AtomicBool::new(true),
            stream_failed: AtomicBool::new(false),
            stream_id: AtomicU64::new(0),
            worker_stop: AtomicBool::new(false),
            lease: Mutex::new(lease.clone()),
            revocation_guard: Mutex::new(None),
        });

        let capture = Self {
            state,
            routing: routing.clone(),
            sample_sender,
            worker_handle: Mutex::new(None),
        };
        capture.spawn_stream_and_worker(lease)?;
        Ok(capture)
    }

    fn spawn_stream_and_worker(&self, lease: CaptureLease) -> Result<()> {
        validate_capture_start(&self.routing, &lease)?;

        let dev_name_opt = self.routing.input_device.clone();
        let preserve_a2dp = self.routing.a2dp_preserved;
        let lease_cb = lease.clone();
        let lease_epoch = lease.epoch();
        let is_capturing = Arc::new(AtomicBool::new(true));
        let active_cb = Arc::clone(&is_capturing);
        let stream_failed = Arc::new(AtomicBool::new(false));
        let failed_cb = Arc::clone(&stream_failed);

        let (stream_id, (sample_rate, channels, consumer)) =
            crate::host_com::spawn_stream(move |host| {
                let device = if let Some(ref target_name) = dev_name_opt {
                    let needle = target_name.to_lowercase();
                    let matched = host.input_devices().ok().and_then(|mut devs| {
                        devs.find(|device| device.to_string().to_lowercase().contains(&needle))
                    });
                    match matched {
                        Some(dev) => Some(dev),
                        None if preserve_a2dp => host.default_input_device().filter(|d| {
                            let name = d.to_string();
                            !is_hfp_hsp_mic_name(&name) && !is_bluetooth_device_name(&name)
                        }),
                        None => host.default_input_device(),
                    }
                } else {
                    host.default_input_device().filter(|d| {
                        if !preserve_a2dp {
                            return true;
                        }
                        let name = d.to_string();
                        !is_hfp_hsp_mic_name(&name)
                    })
                };

                let Some(device) = device else {
                    return Err(PicoError::Audio(
                        "No eligible audio input device found".to_string(),
                    ));
                };

                let dev_name = device.to_string();
                if preserve_a2dp && is_hfp_hsp_mic_name(&dev_name) {
                    return Err(PicoError::Audio(format!(
                        "Bluetooth A2DP protection: refusing to open HFP/HSP microphone '{}'",
                        dev_name
                    )));
                }

                let default_config = device
                    .default_input_config()
                    .map_err(|e| PicoError::Audio(format!("Failed to get input config: {}", e)))?;

                let sample_format = default_config.sample_format();
                let sample_rate = default_config.sample_rate();
                let channels = default_config.channels();
                let config: cpal::StreamConfig = default_config.into();

                // Capture RT callback writes raw normalized f32 directly into lock-free ring (no alloc/mutex)
                let ring_cap = (sample_rate as usize * channels as usize * 4).max(16384);
                let (producer, consumer) = spsc_ring_buffer::<f32>(ring_cap);
                let error_active_cb = Arc::clone(&active_cb);
                let err_fn = move |err| {
                    failed_cb.store(true, Ordering::Release);
                    error_active_cb.store(false, Ordering::Release);
                    error!("Audio capture stream error: {}", err);
                };

                let stream = match sample_format {
                    cpal::SampleFormat::F32 => {
                        let cb_active = Arc::clone(&active_cb);
                        let cb_lease = lease_cb.clone();
                        device.build_input_stream(
                            config,
                            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                                if should_accept_frames(&cb_active, &cb_lease) {
                                    let _ = producer.push_slice(data);
                                }
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::I16 => {
                        let cb_active = Arc::clone(&active_cb);
                        let cb_lease = lease_cb.clone();
                        device.build_input_stream(
                            config,
                            move |data: &[i16], _: &cpal::InputCallbackInfo| {
                                if should_accept_frames(&cb_active, &cb_lease) {
                                    let mut tmp = [0.0f32; 512];
                                    for ch in data.chunks(512) {
                                        for (dst, &s) in tmp.iter_mut().zip(ch.iter()) {
                                            *dst = (s as f32) / 32768.0;
                                        }
                                        let _ = producer.push_slice(&tmp[..ch.len()]);
                                    }
                                }
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::I32 => {
                        let cb_active = Arc::clone(&active_cb);
                        let cb_lease = lease_cb.clone();
                        device.build_input_stream(
                            config,
                            move |data: &[i32], _: &cpal::InputCallbackInfo| {
                                if should_accept_frames(&cb_active, &cb_lease) {
                                    let mut tmp = [0.0f32; 512];
                                    for ch in data.chunks(512) {
                                        for (dst, &s) in tmp.iter_mut().zip(ch.iter()) {
                                            *dst = (s as f32) / 2_147_483_648.0;
                                        }
                                        let _ = producer.push_slice(&tmp[..ch.len()]);
                                    }
                                }
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::U8 => {
                        let cb_active = Arc::clone(&active_cb);
                        let cb_lease = lease_cb.clone();
                        device.build_input_stream(
                            config,
                            move |data: &[u8], _: &cpal::InputCallbackInfo| {
                                if should_accept_frames(&cb_active, &cb_lease) {
                                    let mut tmp = [0.0f32; 512];
                                    for ch in data.chunks(512) {
                                        for (dst, &s) in tmp.iter_mut().zip(ch.iter()) {
                                            *dst = (s as f32 - 128.0) / 128.0;
                                        }
                                        let _ = producer.push_slice(&tmp[..ch.len()]);
                                    }
                                }
                            },
                            err_fn,
                            None,
                        )
                    }
                    cpal::SampleFormat::U16 => {
                        let cb_active = Arc::clone(&active_cb);
                        let cb_lease = lease_cb.clone();
                        device.build_input_stream(
                            config,
                            move |data: &[u16], _: &cpal::InputCallbackInfo| {
                                if should_accept_frames(&cb_active, &cb_lease) {
                                    let mut tmp = [0.0f32; 512];
                                    for ch in data.chunks(512) {
                                        for (dst, &s) in tmp.iter_mut().zip(ch.iter()) {
                                            *dst = (s as f32 - 32768.0) / 32768.0;
                                        }
                                        let _ = producer.push_slice(&tmp[..ch.len()]);
                                    }
                                }
                            },
                            err_fn,
                            None,
                        )
                    }
                    other => {
                        return Err(PicoError::Audio(format!(
                            "Unsupported audio input sample format: {:?}",
                            other
                        )));
                    }
                }
                .map_err(|e| {
                    PicoError::Audio(format!("Failed to build audio input stream: {}", e))
                })?;

                stream.play().map_err(|e| {
                    PicoError::Audio(format!("Failed to play audio input stream: {}", e))
                })?;
                info!(
                    device = %dev_name,
                    sample_rate,
                    channels,
                    format = ?sample_format,
                    a2dp_preserved = preserve_a2dp,
                    lease_epoch,
                    "Hardware audio capture initialized (lock-free SPSC + CaptureLease)"
                );
                Ok((stream, (sample_rate, channels, consumer)))
            })?;

        self.state.stream_id.store(stream_id, Ordering::Release);
        self.state.closed.store(false, Ordering::Release);
        self.state.worker_stop.store(false, Ordering::Release);
        self.state.stream_failed.store(false, Ordering::Release);
        self.state.is_capturing.store(true, Ordering::Release);

        let state = Arc::clone(&self.state);
        let sample_sender = self.sample_sender.clone();
        let worker_lease = lease.clone();
        let worker_active_cb = Arc::clone(&is_capturing);

        let worker_handle = std::thread::spawn(move || {
            let mut converter = AudioConverter::new(sample_rate, channels);
            let frame_samples = ((sample_rate as usize / 50).max(128)) * (channels as usize);
            let mut raw_buf = vec![0.0f32; frame_samples];

            while !state.worker_stop.load(Ordering::Acquire) {
                if !worker_lease.is_still_valid() || stream_failed.load(Ordering::Acquire) {
                    state.is_capturing.store(false, Ordering::Release);
                    state.closed.store(true, Ordering::Release);
                    while consumer.pop_slice(&mut raw_buf) > 0 {}
                    let sid = state.stream_id.swap(0, Ordering::AcqRel);
                    if sid != 0 {
                        if let Err(err) = crate::host_com::destroy_stream_sync(sid) {
                            error!(
                                "Failed to destroy revoked audio capture stream {}: {}",
                                sid, err
                            );
                        }
                    }
                    break;
                }

                if !is_capturing.load(Ordering::Acquire)
                    || !state.is_capturing.load(Ordering::Acquire)
                {
                    std::thread::park_timeout(std::time::Duration::from_millis(15));
                    continue;
                }

                let popped = consumer.pop_slice(&mut raw_buf);
                if popped == 0 {
                    std::thread::park_timeout(std::time::Duration::from_millis(5));
                    continue;
                }

                let pcm_16k = converter.convert_f32_to_16k_i16(&raw_buf[..popped]);
                if !pcm_16k.is_empty() && worker_lease.is_still_valid() {
                    let _ = sample_sender.try_send(pcm_16k);
                }
            }
        });

        bind_stream_revocation_hook(
            &self.state,
            &lease,
            worker_active_cb,
            Some(worker_handle.thread().clone()),
        );

        let mut handle_guard = self.worker_handle.lock().unwrap_or_else(|e| e.into_inner());
        *handle_guard = Some(worker_handle);
        Ok(())
    }

    /// Destroys the underlying OS capture handle and recreates it only when `new_lease` is valid.
    pub fn recreate_with_lease(&self, new_lease: CaptureLease) -> Result<()> {
        validate_capture_start(&self.routing, &new_lease)?;
        self.stop();
        {
            let mut guard = self.state.lease.lock().unwrap_or_else(|e| e.into_inner());
            *guard = new_lease.clone();
        }
        self.spawn_stream_and_worker(new_lease)
    }

    /// Pauses by explicitly destroying the OS capture handle, or recreates it on resume only
    /// if the held [`CaptureLease`] remains valid.
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        if self.state.stream_failed.load(Ordering::Acquire) {
            return Err(PicoError::Audio("Audio capture stream has failed".into()));
        }
        if paused {
            self.stop();
            return Ok(());
        }
        let lease = self
            .state
            .lease
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !lease.is_still_valid() {
            return Err(PicoError::Security(
                "Cannot resume audio capture: CaptureLease is revoked or privacy state forbids capture"
                    .into(),
            ));
        }
        if self.state.stream_id.load(Ordering::Acquire) == 0 {
            self.recreate_with_lease(lease)?;
        } else {
            self.state.is_capturing.store(true, Ordering::Release);
        }
        Ok(())
    }

    pub fn has_failed(&self) -> bool {
        self.state.stream_failed.load(Ordering::Acquire)
    }

    pub fn has_live_stream(&self) -> bool {
        let sid = self.state.stream_id.load(Ordering::Acquire);
        sid != 0 && crate::host_com::is_stream_active(sid)
    }

    /// Returns whether the OS capture stream handle is currently open or closed.
    pub fn handle_state(&self) -> CaptureHandleState {
        if self.state.closed.load(Ordering::Acquire) || !self.has_live_stream() {
            return CaptureHandleState::Closed;
        }
        let lease_valid = self
            .state
            .lease
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_still_valid();
        if lease_valid {
            CaptureHandleState::Open
        } else {
            CaptureHandleState::Closed
        }
    }

    pub fn is_capturing(&self) -> bool {
        self.handle_state() == CaptureHandleState::Open
            && self.state.is_capturing.load(Ordering::Acquire)
    }

    pub fn routing_plan(&self) -> &AudioRoutingPlan {
        &self.routing
    }

    /// Immediately stops capture, halts the worker, and destroys the OS CPAL capture handle.
    pub fn stop(&self) {
        self.state.is_capturing.store(false, Ordering::Release);
        self.state.closed.store(true, Ordering::Release);
        self.state.worker_stop.store(true, Ordering::Release);
        drop(
            self.state
                .revocation_guard
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
        let sid = self.state.stream_id.swap(0, Ordering::AcqRel);
        if sid != 0 {
            if let Err(error) = crate::host_com::destroy_stream_sync(sid) {
                error!(
                    "Failed to destroy hardware audio capture stream {}: {}",
                    sid, error
                );
            }
        }
        let handle = self
            .worker_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = handle {
            handle.thread().unpark();
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::AudioBackendKind;
    use pico_core::privacy::PrivacyState;
    use pico_privacy::PrivacySupervisor;

    fn test_routing_plan(input_device: Option<String>, a2dp_preserved: bool) -> AudioRoutingPlan {
        AudioRoutingPlan {
            backend: AudioBackendKind::Headless,
            input_device,
            output_device: None,
            input_sample_rate: 16_000,
            output_sample_rate: 48_000,
            a2dp_preserved,
        }
    }

    #[tokio::test]
    async fn capture_rejects_micoff_and_emergency_muted_leases() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        assert!(sup.acquire_capture_lease().is_err());

        sup.arm_software_wake().unwrap();
        let valid_then_micoff = sup.acquire_capture_lease().unwrap();
        sup.enforce_mic_off().unwrap();

        let (tx, _rx) = tokio_mpsc::channel(4);
        let plan = test_routing_plan(None, true);
        let err = AudioCapture::start(&plan, valid_then_micoff, tx)
            .err()
            .expect("revoked MicOff lease must fail");
        assert!(matches!(err, PicoError::Security(_)));

        sup.trigger_hotkey_listen().unwrap();
        let valid_then_emergency = sup.acquire_capture_lease().unwrap();
        sup.emergency_mute("voice mute command");

        let (tx2, _rx2) = tokio_mpsc::channel(4);
        let err2 = AudioCapture::start(&plan, valid_then_emergency, tx2)
            .err()
            .expect("revoked EmergencyMuted lease must fail");
        assert!(matches!(err2, PicoError::Security(_)));
    }

    #[tokio::test]
    async fn capture_refuses_hfp_mic_when_a2dp_preserved() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        sup.trigger_hotkey_listen().unwrap();
        let lease = sup.acquire_capture_lease().unwrap();

        let (tx, _rx) = tokio_mpsc::channel(4);
        let hfp_plan = test_routing_plan(Some("WH-1000XM5 Hands-Free (HFP)".into()), true);
        let err = AudioCapture::start(&hfp_plan, lease, tx)
            .err()
            .expect("HFP mic must be refused when A2DP is preserved");
        assert!(matches!(err, PicoError::Audio(_)));
    }

    #[test]
    fn frame_gate_halts_immediately_when_lease_epoch_expires() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        sup.arm_software_wake().unwrap();
        let lease = sup.acquire_capture_lease().unwrap();
        let active = AtomicBool::new(true);

        assert!(should_accept_frames(&active, &lease));
        sup.enforce_mic_off().unwrap();
        assert!(!should_accept_frames(&active, &lease));
        assert!(!active.load(Ordering::Acquire));

        // Even re-arming does not resurrect the old epoch lease.
        sup.arm_software_wake().unwrap();
        active.store(true, Ordering::Release);
        assert!(!should_accept_frames(&active, &lease));
    }

    #[tokio::test]
    async fn live_capture_handle_is_destroyed_on_stop_micoff_and_emergency_mute() {
        let Ok(inputs) = crate::devices::AudioDeviceManager::list_input_devices() else {
            return;
        };
        let Some(non_hfp) = inputs
            .into_iter()
            .find(|d| !is_hfp_hsp_mic_name(&d.name) && !is_bluetooth_device_name(&d.name))
        else {
            return;
        };

        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        sup.arm_software_wake().unwrap();
        let lease1 = sup.acquire_capture_lease().unwrap();
        let plan = test_routing_plan(Some(non_hfp.name), true);
        let (tx, _rx) = tokio_mpsc::channel(16);

        let Ok(capture) = AudioCapture::start(&plan, lease1, tx) else {
            return;
        };
        assert!(capture.has_live_stream());
        assert!(capture.is_capturing());

        // Stop destroys the OS handle immediately.
        capture.stop();
        assert!(!capture.has_live_stream());
        assert!(!capture.is_capturing());

        // Recreate with a new valid lease works.
        let lease2 = sup.acquire_capture_lease().unwrap();
        capture.recreate_with_lease(lease2).unwrap();
        assert!(capture.has_live_stream());

        // MicOff revokes the lease and worker destroys the OS handle automatically.
        sup.enforce_mic_off().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while capture.has_live_stream() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!capture.has_live_stream());
        assert!(!capture.is_capturing());

        // Resuming without a fresh valid lease must fail.
        assert!(capture.set_paused(false).is_err());

        // Emergency mute also destroys a freshly created stream.
        sup.trigger_hotkey_listen().unwrap();
        let lease3 = sup.acquire_capture_lease().unwrap();
        capture.recreate_with_lease(lease3).unwrap();
        assert!(capture.has_live_stream());
        sup.emergency_mute("test emergency mute");
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while capture.has_live_stream() && std::time::Instant::now() < deadline2 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!capture.has_live_stream());
        assert_eq!(capture.handle_state(), CaptureHandleState::Closed);
    }

    #[test]
    fn revoking_capture_lease_physically_drops_host_stream_and_closes_handle() {
        let sup = PrivacySupervisor::new(PrivacyState::MicOff, true);
        sup.arm_software_wake().unwrap();
        let lease = sup.acquire_capture_lease().unwrap();

        let dropped_micoff = Arc::new(AtomicBool::new(false));
        let sid = crate::host_com::spawn_mock_stream_for_test(Arc::clone(&dropped_micoff)).unwrap();
        assert!(crate::host_com::is_stream_active(sid));

        let cb_active = Arc::new(AtomicBool::new(true));
        let state = Arc::new(CaptureRuntimeState {
            is_capturing: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            stream_failed: AtomicBool::new(false),
            stream_id: AtomicU64::new(sid),
            worker_stop: AtomicBool::new(false),
            lease: Mutex::new(lease.clone()),
            revocation_guard: Mutex::new(None),
        });
        bind_stream_revocation_hook(&state, &lease, Arc::clone(&cb_active), None);

        // Enforce MicOff -> host_com stream is dropped immediately (not just samples discarded).
        sup.enforce_mic_off().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !dropped_micoff.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(dropped_micoff.load(Ordering::Acquire));
        assert!(!crate::host_com::is_stream_active(sid));
        assert!(state.closed.load(Ordering::Acquire));
        assert!(!cb_active.load(Ordering::Acquire));
        assert_eq!(state.stream_id.load(Ordering::Acquire), 0);

        // Verify the same immediate teardown on EmergencyMuted.
        sup.trigger_hotkey_listen().unwrap();
        let lease2 = sup.acquire_capture_lease().unwrap();
        let dropped_emergency = Arc::new(AtomicBool::new(false));
        let sid2 =
            crate::host_com::spawn_mock_stream_for_test(Arc::clone(&dropped_emergency)).unwrap();
        let cb_active2 = Arc::new(AtomicBool::new(true));
        let state2 = Arc::new(CaptureRuntimeState {
            is_capturing: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            stream_failed: AtomicBool::new(false),
            stream_id: AtomicU64::new(sid2),
            worker_stop: AtomicBool::new(false),
            lease: Mutex::new(lease2.clone()),
            revocation_guard: Mutex::new(None),
        });
        bind_stream_revocation_hook(&state2, &lease2, Arc::clone(&cb_active2), None);

        sup.emergency_mute("hotkey emergency mute");
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !dropped_emergency.load(Ordering::Acquire) && std::time::Instant::now() < deadline2 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(dropped_emergency.load(Ordering::Acquire));
        assert!(!crate::host_com::is_stream_active(sid2));
        assert!(state2.closed.load(Ordering::Acquire));
        assert!(!cb_active2.load(Ordering::Acquire));
    }
}

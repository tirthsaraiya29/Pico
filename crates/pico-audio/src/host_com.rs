#[cfg(test)]
use cpal::traits::StreamTrait;
use cpal::Host;
use pico_core::error::{PicoError, Result};
use std::collections::HashMap;
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
use std::sync::Arc;
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

#[cfg(test)]
struct MockStreamHandle {
    dropped: Arc<AtomicBool>,
}

#[cfg(test)]
impl Drop for MockStreamHandle {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

struct HostState {
    host: Host,
    streams: HashMap<u64, cpal::Stream>,
    #[cfg(test)]
    mock_streams: HashMap<u64, MockStreamHandle>,
}

type HostJob = Box<dyn FnOnce(&mut HostState) + Send>;

static HOST_TX: OnceLock<mpsc::Sender<HostJob>> = OnceLock::new();
static NEXT_STREAM_ID: AtomicU64 = AtomicU64::new(1);

fn sender() -> &'static mpsc::Sender<HostJob> {
    HOST_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<HostJob>();
        // Keep one persistent thread owning `cpal::default_host()` for the process lifetime so
        // COM STA initialization (`ENUMERATOR` in WASAPI) never leaks across exited thread apartments.
        std::thread::Builder::new()
            .name("pico-audio-cpal-host".into())
            .spawn(move || {
                let mut state = HostState {
                    host: cpal::default_host(),
                    streams: HashMap::new(),
                    #[cfg(test)]
                    mock_streams: HashMap::new(),
                };
                while let Ok(job) = rx.recv() {
                    job(&mut state);
                }
            })
            .expect("Failed to spawn pico-audio cpal host worker");
        tx
    })
}

pub(crate) fn with_host<F, R>(f: F) -> Result<R>
where
    F: FnOnce(&Host) -> Result<R> + Send + 'static,
    R: Send + 'static,
{
    let (done_tx, done_rx) = mpsc::channel();
    sender()
        .send(Box::new(move |state: &mut HostState| {
            let _ = done_tx.send(f(&state.host));
        }))
        .map_err(|_| PicoError::Audio("Audio host worker terminated".into()))?;
    done_rx
        .recv()
        .map_err(|_| PicoError::Audio("Audio host worker dropped response".into()))?
}

pub(crate) fn spawn_stream<F, R>(f: F) -> Result<(u64, R)>
where
    F: FnOnce(&Host) -> Result<(cpal::Stream, R)> + Send + 'static,
    R: Send + 'static,
{
    let (done_tx, done_rx) = mpsc::channel();
    sender()
        .send(Box::new(move |state: &mut HostState| {
            let res = f(&state.host).map(|(stream, extra)| {
                let id = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
                state.streams.insert(id, stream);
                (id, extra)
            });
            let _ = done_tx.send(res);
        }))
        .map_err(|_| PicoError::Audio("Audio host worker terminated".into()))?;
    done_rx
        .recv()
        .map_err(|_| PicoError::Audio("Audio host worker dropped response".into()))?
}

#[cfg(test)]
pub(crate) fn spawn_mock_stream_for_test(dropped: Arc<AtomicBool>) -> Result<u64> {
    let (done_tx, done_rx) = mpsc::channel();
    sender()
        .send(Box::new(move |state: &mut HostState| {
            let id = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
            state.mock_streams.insert(id, MockStreamHandle { dropped });
            let _ = done_tx.send(id);
        }))
        .map_err(|_| PicoError::Audio("Audio host worker terminated".into()))?;
    done_rx
        .recv()
        .map_err(|_| PicoError::Audio("Audio host worker dropped response".into()))
}

#[cfg(test)]
pub(crate) fn set_stream_paused(stream_id: u64, paused: bool) -> Result<()> {
    if stream_id == 0 {
        return Err(PicoError::Audio("Invalid audio stream ID".into()));
    }
    let (response_tx, response_rx) = mpsc::sync_channel(1);
    sender()
        .send(Box::new(move |state| {
            let result = match state.streams.get(&stream_id) {
                Some(stream) => {
                    let operation = if paused {
                        stream.pause()
                    } else {
                        stream.play()
                    };
                    operation.map_err(|error| {
                        PicoError::Audio(format!(
                            "Failed to {} audio stream {}: {}",
                            if paused { "pause" } else { "resume" },
                            stream_id,
                            error
                        ))
                    })
                }
                None if state.mock_streams.contains_key(&stream_id) => Ok(()),
                None => Err(PicoError::Audio(format!(
                    "Audio stream {} does not exist",
                    stream_id
                ))),
            };
            let _ = response_tx.send(result);
        }))
        .map_err(|_| PicoError::Audio("Audio host thread is unavailable".into()))?;
    response_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| {
            PicoError::Audio(format!(
                "Timed out waiting for audio stream state change: {}",
                error
            ))
        })?
}

/// Immediately schedules non-blocking removal & Drop of `stream_id` inside the CPAL host worker.
/// Safe to invoke synchronously from `PrivacySupervisor` lease revocation hooks.
pub(crate) fn destroy_stream_async(stream_id: u64) {
    if stream_id == 0 {
        return;
    }
    if let Some(tx) = HOST_TX.get() {
        let _ = tx.send(Box::new(move |state: &mut HostState| {
            let removed = state.streams.remove(&stream_id);
            drop(removed);
            #[cfg(test)]
            {
                let mock_removed = state.mock_streams.remove(&stream_id);
                drop(mock_removed);
            }
        }));
    }
}
pub(crate) fn destroy_stream_sync(stream_id: u64) -> Result<bool> {
    if stream_id == 0 {
        return Ok(false);
    }
    let Some(tx) = HOST_TX.get() else {
        return Ok(false);
    };
    let (response_tx, response_rx) = mpsc::sync_channel(1);
    tx.send(Box::new(move |state: &mut HostState| {
        let removed = state.streams.remove(&stream_id);
        drop(removed);
        #[cfg(test)]
        {
            let mock_removed = state.mock_streams.remove(&stream_id);
            drop(mock_removed);
        }
        let _ = response_tx.send(true);
    }))
    .map_err(|_| PicoError::Audio("Audio host thread is unavailable".into()))?;
    response_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| {
            PicoError::Audio(format!(
                "Timed out waiting for audio stream {} destruction: {}",
                stream_id, error
            ))
        })
}

pub fn is_stream_active(stream_id: u64) -> bool {
    if stream_id == 0 {
        return false;
    }
    let Some(tx) = HOST_TX.get() else {
        return false;
    };
    let (response_tx, response_rx) = mpsc::sync_channel(1);
    if tx
        .send(Box::new(move |state: &mut HostState| {
            #[cfg(test)]
            let active = state.streams.contains_key(&stream_id)
                || state.mock_streams.contains_key(&stream_id);
            #[cfg(not(test))]
            let active = state.streams.contains_key(&stream_id);
            let _ = response_tx.send(active);
        }))
        .is_err()
    {
        return false;
    }
    response_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or(false)
}

pub(crate) fn drop_stream(stream_id: u64) {
    let _ = destroy_stream_sync(stream_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pausing_unknown_stream_returns_a_bounded_error() {
        let error = set_stream_paused(u64::MAX, true).unwrap_err();
        assert!(matches!(error, PicoError::Audio(_)));
    }
}

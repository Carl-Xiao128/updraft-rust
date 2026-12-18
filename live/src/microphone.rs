//! The microphone, as 16-bit mono sound at the rate the service hears.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Mono samples at `from` Hz to 16-bit little-endian bytes at `to` Hz (straight-line between samples).
pub fn resample(mono: &[f32], from: u32, to: u32) -> Vec<u8> {
    if mono.is_empty() || from == 0 {
        return Vec::new();
    }
    let count = (mono.len() as u64 * to as u64 / from as u64) as usize;
    let mut out = Vec::with_capacity(count * 2);
    for i in 0..count {
        let at = i as f64 * from as f64 / to as f64;
        let (a, part) = (at as usize, at.fract() as f32);
        let b = (a + 1).min(mono.len() - 1);
        let sample = mono[a] + (mono[b] - mono[a]) * part;
        out.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// Listen on its own thread until `quit` is set; `on_chunk` gets about 40 ms of sound at a time.
/// Returns why it could not start, if it could not.
pub fn listen(rate: u32, quit: Arc<AtomicBool>, on_chunk: impl Fn(Vec<u8>) + Send + 'static) -> Result<(), String> {
    let (ready, started) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("updraft-mic".into())
        .spawn(move || {
            // the stream must stay on the thread that made it
            let stream = (|| {
                let device = cpal::default_host().default_input_device().ok_or("no microphone was found")?;
                let config = device.default_input_config().map_err(|e| format!("the microphone gave no format: {e}"))?;
                let (from, channels) = (config.sample_rate(), config.channels() as usize);
                let mut pending: Vec<f32> = Vec::new();
                let block = from as usize / 25;
                let stream = device
                    .build_input_stream(
                        config.config(),
                        move |data: &[f32], _: &cpal::InputCallbackInfo| {
                            pending.extend(data.chunks(channels.max(1)).map(|frame| frame.iter().sum::<f32>() / frame.len() as f32));
                            while pending.len() >= block {
                                let chunk: Vec<f32> = pending.drain(..block).collect();
                                on_chunk(resample(&chunk, from, rate));
                            }
                        },
                        |_| {},
                        None,
                    )
                    .map_err(|e| format!("the microphone could not be opened: {e}"))?;
                stream.play().map_err(|e| format!("the microphone could not be started: {e}"))?;
                Ok::<_, String>(stream)
            })();
            match stream {
                Ok(stream) => {
                    let _ = ready.send(Ok(()));
                    while !quit.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(stream);
                }
                Err(why) => {
                    let _ = ready.send(Err(why));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    started.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Err("the microphone did not start in time".into()))
}

#[cfg(test)]
mod tests {
    use super::resample;

    #[test]
    fn halves_and_keeps_the_rate() {
        let sound: Vec<f32> = (0..480).map(|i| (i as f32 / 480.0) - 0.5).collect();
        assert_eq!(resample(&sound, 48_000, 24_000).len(), 240 * 2);
        assert_eq!(resample(&sound, 24_000, 24_000).len(), 480 * 2);
        assert_eq!(resample(&sound, 44_100, 24_000).len(), 261 * 2);
        assert!(resample(&[], 48_000, 24_000).is_empty());
        let loud = resample(&[2.0, -2.0], 24_000, 24_000);
        assert_eq!(loud, [0xff, 0x7f, 0x01, 0x80]);
    }
}

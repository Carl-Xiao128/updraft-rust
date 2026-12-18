//! The model's voice on the speakers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Text as the services send sound: base64 to bytes. Anything that is not base64 is skipped.
pub fn unbase64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut held) = (0u32, 0);
    for c in text.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | six as u32;
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    out
}

/// 16-bit mono at `from` to samples at `to`, by straight lines between neighbours.
pub fn to_samples(pcm: &[u8], from: u32, to: u32) -> Vec<f32> {
    let sound: Vec<f32> = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    if from == to || sound.is_empty() {
        return sound;
    }
    let count = (sound.len() as u64 * to as u64 / from as u64) as usize;
    (0..count)
        .map(|i| {
            let at = i as f64 * from as f64 / to as f64;
            let (low, part) = (at as usize, (at - at.floor()) as f32);
            let next = sound[(low + 1).min(sound.len() - 1)];
            sound[low.min(sound.len() - 1)] * (1.0 - part) + next * part
        })
        .collect()
}

pub struct Player {
    waiting: Arc<Mutex<VecDeque<f32>>>,
    /// The speakers' own rate; 0 until they have been opened.
    rate: Arc<AtomicU32>,
    opened: AtomicBool,
    /// Samples the speakers have taken so far.
    played: Arc<AtomicU64>,
    quit: Arc<AtomicBool>,
    /// When the sound now waiting will have been played, a little padded.
    until: Mutex<Option<Instant>>,
}

impl Player {
    pub fn new(quit: Arc<AtomicBool>) -> Player {
        Player { waiting: Arc::default(), rate: Arc::default(), opened: AtomicBool::new(false), played: Arc::default(), quit, until: Mutex::new(None) }
    }

    /// Open the speakers once, on a thread that keeps them for as long as the session lives.
    fn open(&self) -> Result<(), String> {
        let (waiting, rate, played, quit) = (self.waiting.clone(), self.rate.clone(), self.played.clone(), self.quit.clone());
        let (ready, started) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("updraft-voice".into())
            .spawn(move || {
                let stream = (|| {
                    let device = cpal::default_host().default_output_device().ok_or("no speakers were found")?;
                    let config = device.default_output_config().map_err(|e| format!("the speakers gave no format: {e}"))?;
                    let channels = config.channels() as usize;
                    rate.store(config.sample_rate(), Ordering::SeqCst);
                    let stream = device
                        .build_output_stream(
                            config.config(),
                            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                                let mut waiting = waiting.lock().unwrap();
                                for frame in out.chunks_mut(channels.max(1)) {
                                    let sample = waiting.pop_front();
                                    played.fetch_add(sample.is_some() as u64, Ordering::Relaxed);
                                    frame.fill(sample.unwrap_or(0.0));
                                }
                            },
                            |_| {},
                            None,
                        )
                        .map_err(|e| format!("the speakers could not be opened: {e}"))?;
                    stream.play().map_err(|e| format!("the speakers could not be started: {e}"))?;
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
        started.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| Err("the speakers did not start in time".into()))
    }

    /// Queue sound: 16-bit mono at `from`.
    pub fn feed(&self, pcm: &[u8], from: u32) -> Result<(), String> {
        if !self.opened.swap(true, Ordering::SeqCst) {
            self.open()?;
        }
        let rate = self.rate.load(Ordering::SeqCst);
        if rate == 0 {
            return Ok(()); // the speakers never opened: said once already
        }
        let mut waiting = self.waiting.lock().unwrap();
        waiting.extend(to_samples(pcm, from, rate));
        let left = Duration::from_secs_f64(waiting.len() as f64 / rate as f64 + 0.4);
        *self.until.lock().unwrap() = Some(Instant::now() + left);
        Ok(())
    }

    /// Seconds of voice the speakers have taken.
    pub fn seconds_played(&self) -> f64 {
        match self.rate.load(Ordering::SeqCst) {
            0 => 0.0,
            rate => self.played.load(Ordering::Relaxed) as f64 / rate as f64,
        }
    }

    pub fn playing(&self) -> bool {
        self.until.lock().unwrap().is_some_and(|until| Instant::now() < until)
    }

    /// Silence, now: the person talked over it, or asked to stop.
    pub fn clear(&self) {
        self.waiting.lock().unwrap().clear();
        *self.until.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_comes_back_as_bytes() {
        assert_eq!(unbase64("aGVsbG8="), b"hello");
        assert_eq!(unbase64("aGVs\nbG8h"), b"hello!");
        assert_eq!(unbase64(""), b"");
        assert_eq!(unbase64(&updraft_core::frame::base64(&[0, 255, 7, 128, 64])), [0, 255, 7, 128, 64]);
    }

    #[test]
    fn sound_is_stretched_to_the_speakers_rate() {
        let pcm: Vec<u8> = [0i16, 16384, -16384, 0].iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(to_samples(&pcm, 24_000, 24_000), [0.0, 0.5, -0.5, 0.0]);
        let doubled = to_samples(&pcm, 24_000, 48_000);
        assert_eq!(doubled.len(), 8);
        assert_eq!(&doubled[..3], [0.0, 0.25, 0.5]);
        assert!(to_samples(&[], 24_000, 48_000).is_empty());
    }
}

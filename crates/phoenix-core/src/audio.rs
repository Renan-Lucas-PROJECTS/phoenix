//! A fixed-voice software mixer. No threads: the platform calls
//! [`Mixer::mix`] from its main loop to top up its output queue, so the game
//! state is never shared with an audio callback.

use crate::math;

/// 16-bit little-endian PCM, interleaved when stereo. Stored as bytes so
/// baked data (`include_bytes!`) needs no cast.
#[derive(Clone, Copy, Debug)]
pub struct Sound<'a> {
    pub rate: u32,
    pub channels: u8,
    pub pcm: &'a [u8],
    /// Loop start in frames (used when the voice loops).
    pub loop_start: u32,
}

impl<'a> Sound<'a> {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.pcm.len() / (2 * self.channels as usize)
        }
    }

    pub fn duration(&self) -> f32 {
        if self.rate == 0 {
            0.0
        } else {
            self.frames() as f32 / self.rate as f32
        }
    }

    /// Frame `i` as (left, right) in [-1, 1]; silence past the end.
    #[inline]
    fn frame(&self, i: usize) -> (f32, f32) {
        const K: f32 = 1.0 / 32768.0;
        let at = |s: usize| match self.pcm.get(s * 2..s * 2 + 2) {
            Some(b) => i16::from_le_bytes([b[0], b[1]]) as f32 * K,
            None => 0.0,
        };
        match self.channels {
            1 => {
                let v = at(i);
                (v, v)
            }
            2 => (at(i * 2), at(i * 2 + 1)),
            _ => (0.0, 0.0),
        }
    }
}

/// Identifies a playing voice; stale after the voice ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceId {
    slot: u16,
    generation: u16,
}

#[derive(Clone, Copy)]
struct Voice<'a> {
    sound: Sound<'a>,
    /// Position in source frames. f64: an f32 loses the fraction after
    /// ~1 minute of 44.1 kHz audio and the pitch starts to wander.
    pos: f64,
    gain: f32,
    target: f32,
    looping: bool,
    /// Stop when the fade reaches zero.
    stop_at_zero: bool,
    /// Gain change per second while fading.
    fade_rate: f32,
}

pub struct Mixer<'a, const N: usize> {
    rate: u32,
    voices: [Option<Voice<'a>>; N],
    generation: [u16; N],
    pub master: f32,
    /// While set, `mix` outputs silence and no voice advances.
    pub paused: bool,
}

/// Converts decibels to a linear gain (Godot `db_to_linear`).
pub fn db_to_linear(db: f32) -> f32 {
    math::exp(db * 0.115_129_25)
}

impl<'a, const N: usize> Mixer<'a, N> {
    /// `rate` is the output sample rate (stereo, interleaved).
    pub fn new(rate: u32) -> Self {
        Mixer {
            rate,
            voices: [None; N],
            generation: [0; N],
            master: 1.0,
            paused: false,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Starts `sound`; returns `None` when every voice is busy.
    pub fn play(&mut self, sound: Sound<'a>, gain: f32, looping: bool) -> Option<VoiceId> {
        let slot = self.voices.iter().position(|v| v.is_none())?;
        self.voices[slot] = Some(Voice {
            sound,
            pos: 0.0,
            gain,
            target: gain,
            looping,
            stop_at_zero: false,
            fade_rate: 0.0,
        });
        self.generation[slot] = self.generation[slot].wrapping_add(1);
        Some(VoiceId {
            slot: slot as u16,
            generation: self.generation[slot],
        })
    }

    fn voice_mut(&mut self, id: VoiceId) -> Option<&mut Voice<'a>> {
        let s = id.slot as usize;
        if self.generation.get(s).copied() != Some(id.generation) {
            return None;
        }
        self.voices.get_mut(s)?.as_mut()
    }

    pub fn is_playing(&self, id: VoiceId) -> bool {
        let s = id.slot as usize;
        self.generation.get(s).copied() == Some(id.generation)
            && self.voices.get(s).is_some_and(|v| v.is_some())
    }

    /// Playback position of `id`, in seconds of its sound (`None` once the
    /// voice has ended). Rhythm games sync their clock to this.
    pub fn position(&self, id: VoiceId) -> Option<f32> {
        let s = id.slot as usize;
        if self.generation.get(s).copied() != Some(id.generation) {
            return None;
        }
        let v = self.voices.get(s)?.as_ref()?;
        Some((v.pos / v.sound.rate.max(1) as f64) as f32)
    }

    /// Moves a voice to `seconds` into its sound.
    pub fn seek(&mut self, id: VoiceId, seconds: f32) {
        if let Some(v) = self.voice_mut(id) {
            let p = seconds as f64 * v.sound.rate as f64;
            v.pos = if p > 0.0 { p } else { 0.0 };
        }
    }

    /// Sets the gain now (the change is smoothed over the next mix call).
    pub fn set_gain(&mut self, id: VoiceId, gain: f32) {
        if let Some(v) = self.voice_mut(id) {
            v.target = gain;
            v.fade_rate = 0.0;
        }
    }

    /// Fades to `gain` over `seconds`; with `stop`, the voice ends at zero.
    pub fn fade_to(&mut self, id: VoiceId, gain: f32, seconds: f32, stop: bool) {
        if let Some(v) = self.voice_mut(id) {
            v.target = gain;
            v.fade_rate = if seconds > 0.0 {
                math::abs(gain - v.gain) / seconds
            } else {
                f32::INFINITY
            };
            v.stop_at_zero = stop;
        }
    }

    pub fn stop(&mut self, id: VoiceId) {
        let s = id.slot as usize;
        if self.generation.get(s).copied() == Some(id.generation) {
            self.voices[s] = None;
        }
    }

    pub fn stop_all(&mut self) {
        self.voices = [None; N];
    }

    /// Mixes into `out` (interleaved stereo), replacing its contents.
    pub fn mix(&mut self, out: &mut [i16]) {
        if self.paused {
            out.fill(0);
            return;
        }
        let frames = out.len() / 2;
        let mut acc_l;
        let mut acc_r;
        let out_rate = self.rate as f32;
        // Per-voice state is advanced frame by frame.
        for f in 0..frames {
            acc_l = 0.0;
            acc_r = 0.0;
            for slot in self.voices.iter_mut() {
                let Some(v) = slot else { continue };
                let n = v.sound.frames();
                if n == 0 {
                    *slot = None;
                    continue;
                }
                let i = v.pos as usize;
                if i >= n {
                    if v.looping {
                        let ls = (v.sound.loop_start as usize).min(n - 1);
                        v.pos -= (n - ls) as f64;
                    } else {
                        *slot = None;
                        continue;
                    }
                }
                let i = v.pos as usize;
                let t = (v.pos - i as f64) as f32;
                let next = if i + 1 < n {
                    i + 1
                } else if v.looping {
                    (v.sound.loop_start as usize).min(n - 1)
                } else {
                    i
                };
                let (a_l, a_r) = v.sound.frame(i);
                let (b_l, b_r) = v.sound.frame(next);
                // Gain moves toward its target: by the fade rate, or over
                // ~5 ms for an immediate change (no clicks).
                let step = if v.fade_rate > 0.0 {
                    v.fade_rate / out_rate
                } else {
                    200.0 / out_rate
                };
                if v.gain < v.target {
                    v.gain = math::min(v.target, v.gain + step);
                } else if v.gain > v.target {
                    v.gain = math::max(v.target, v.gain - step);
                }
                acc_l += (a_l + (b_l - a_l) * t) * v.gain;
                acc_r += (a_r + (b_r - a_r) * t) * v.gain;
                v.pos += v.sound.rate as f64 / out_rate as f64;
                if v.stop_at_zero && v.gain <= 0.0 && v.target <= 0.0 {
                    *slot = None;
                }
            }
            let c = |s: f32| (math::clamp(s * self.master, -1.0, 1.0) * 32767.0) as i16;
            out[f * 2] = c(acc_l);
            out[f * 2 + 1] = c(acc_r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 16384, 16384, -16384, -16384 as little-endian bytes.
    static TONE: [u8; 8] = [0x00, 0x40, 0x00, 0x40, 0x00, 0xc0, 0x00, 0xc0];

    fn sound() -> Sound<'static> {
        Sound {
            rate: 4,
            channels: 1,
            pcm: &TONE,
            loop_start: 0,
        }
    }

    #[test]
    fn long_sounds_keep_their_pitch() {
        // 3 minutes into a 44.1 kHz sound on a 48 kHz device: the position
        // must still advance by exactly 44100/48000 per output frame.
        let pcm = vec![0u8; 44_100 * 2 * 190];
        let mut m: Mixer<'_, 1> = Mixer::new(48_000);
        let id = m
            .play(
                Sound {
                    rate: 44_100,
                    channels: 1,
                    pcm: &pcm,
                    loop_start: 0,
                },
                1.0,
                false,
            )
            .unwrap();
        m.seek(id, 180.0);
        let before = m.position(id).unwrap();
        let mut out = [0i16; 2 * 4800];
        m.mix(&mut out);
        let after = m.position(id).unwrap();
        assert!(((after - before) - 0.1).abs() < 1e-4, "{}", after - before);
    }

    #[test]
    fn plays_and_ends() {
        let mut m: Mixer<2> = Mixer::new(4);
        let id = m.play(sound(), 1.0, false).unwrap();
        let mut out = [0i16; 12];
        m.mix(&mut out);
        assert_eq!(out[0], 16383);
        assert_eq!(out[4], -16383);
        assert_eq!(out[8], 0, "silence after the end");
        assert!(!m.is_playing(id));
    }

    #[test]
    fn loops_and_resamples() {
        let mut m: Mixer<1> = Mixer::new(8);
        let id = m.play(sound(), 1.0, true).unwrap();
        let mut out = [0i16; 32];
        m.mix(&mut out);
        assert!(m.is_playing(id));
        assert_eq!(out[0], 16383);
        assert_eq!(out[2], 16383, "half-speed step interpolates");
        assert!(out[2 * 4] < 0);
    }

    #[test]
    fn voices_run_out_and_ids_go_stale() {
        let mut m: Mixer<1> = Mixer::new(4);
        let a = m.play(sound(), 1.0, true).unwrap();
        assert!(m.play(sound(), 1.0, true).is_none());
        m.stop(a);
        let b = m.play(sound(), 1.0, true).unwrap();
        assert_ne!(a, b);
        m.stop(a); // stale: must not stop b
        assert!(m.is_playing(b));
    }

    #[test]
    fn fade_out_stops_the_voice() {
        let mut m: Mixer<1> = Mixer::new(100);
        let id = m
            .play(
                Sound {
                    rate: 100,
                    channels: 1,
                    pcm: &[0x10; 2000],
                    loop_start: 0,
                },
                1.0,
                true,
            )
            .unwrap();
        m.fade_to(id, 0.0, 0.1, true);
        let mut out = [0i16; 2 * 20];
        m.mix(&mut out);
        assert!(!m.is_playing(id));
        assert!(out[2] > out[2 * 8]);
        assert!((db_to_linear(-6.0) - 0.501).abs() < 0.01);
    }
}

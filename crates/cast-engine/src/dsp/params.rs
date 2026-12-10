//! Chain settings: every knob, the built-in presets, and the Intensity macro.
//!
//! Presets are JSON. Missing fields take the defaults below (the "podcast" sound), so a preset
//! file only needs the knobs it changes.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Macro that scales the "how much" of stages 3–13 together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Intensity {
    Subtle,
    #[default]
    Balanced,
    Broadcast,
}

impl Intensity {
    pub const ALL: [Intensity; 3] = [Self::Subtle, Self::Balanced, Self::Broadcast];

    pub fn amount(self) -> f32 {
        match self {
            Self::Subtle => 0.5,
            Self::Balanced => 1.0,
            Self::Broadcast => 1.5,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Subtle => "subtle",
            Self::Balanced => "balanced",
            Self::Broadcast => "broadcast",
        }
    }
}

impl fmt::Display for Intensity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Intensity {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|i| i.name().eq_ignore_ascii_case(s))
            .ok_or_else(|| format!("unknown intensity \"{s}\" (choose subtle, balanced or broadcast)"))
    }
}

/// Stage 2a: rumble filter (24 dB/octave, after the AI). Off by default: DeepFilterNet already
/// removes rumble, and on a real clip the filter cost ~0.11 DNSMOS OVRL (bench, 2026-12-09).
/// Mic Scan turns it on when it finds rumble. The presets keep their cutoffs for when it is on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Highpass {
    pub enabled: bool,
    pub hz: f32,
}

/// Stage 2b: mains hum notches at the base frequency and its harmonics.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hum {
    pub enabled: bool,
    /// 50 (Europe, most of Asia/Africa) or 60 (Americas, parts of Asia).
    pub mains_hz: f32,
    pub harmonics: u32,
}

/// Stage 3: AI noise removal strength.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Denoise {
    /// Most the AI may turn noise down, in dB. 60 or more = no limit.
    pub max_reduction_db: f32,
}

/// Stage 4: other-voices suppression (Hush, on the AI thread after the denoiser). Opt-in: it
/// adds 13 ms, and its model only hears up to 8 kHz (the band above follows its gain). Its
/// strength follows `denoise.max_reduction_db`. Also works with the engine `off` (Hush is a
/// denoiser too), but live it must be on at start then; otherwise it can be switched any time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voices {
    pub enabled: bool,
}

/// Smart idle (SPEC §2): after this much silence the AI model is skipped and the background is turned
/// down by `denoise.max_reduction_db` instead; it wakes on the first voiced block. See `idle.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idle {
    pub enabled: bool,
    pub after_ms: f32,
}

/// What Mic Scan measured about the room when it made these settings (None: not from a scan). The
/// engine compares the live room with `floor_dbfs` (auto-adapt, SPEC §6); `scan::quick_retune` uses both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Room {
    /// Background level, raw mic (before input gain), dBFS RMS.
    pub floor_dbfs: Option<f32>,
    /// Typical speech level, raw mic, dBFS RMS.
    pub speech_dbfs: Option<f32>,
}

/// Stage 7: soft downward expander (turns the gaps between words down, never chops).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Expander {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub range_db: f32,
    pub release_ms: f32,
}

/// Stage 8: plosive tamer ("p"/"b" pops): fast cut of the low band only when it spikes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plosive {
    pub enabled: bool,
    pub threshold_db: f32,
    pub max_reduction_db: f32,
    pub cutoff_hz: f32,
}

/// Stage 9: corrective EQ, each band limited to ±6 dB.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eq {
    pub enabled: bool,
    /// 150 Hz: boomy / proximity effect.
    pub boom_db: f32,
    /// 300 Hz: muddy.
    pub mud_db: f32,
    /// 800 Hz: boxy.
    pub box_db: f32,
    /// 3.5 kHz: harsh.
    pub harsh_db: f32,
    /// 10 kHz shelf: air / dull.
    pub air_db: f32,
}

/// Stage 10: split-band de-esser.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deesser {
    pub enabled: bool,
    pub threshold_db: f32,
    pub max_reduction_db: f32,
    pub freq_hz: f32,
}

/// Stage 11a: compressor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Compressor {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

/// Stage 11b: tone after the compressor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tone {
    /// Low shelf at 180 Hz.
    pub warmth_db: f32,
    /// Bell at 4 kHz.
    pub presence_db: f32,
}

/// Stage 12: breath control (turns breaths down by a set amount; never deletes them).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breath {
    pub enabled: bool,
    pub reduction_db: f32,
}

/// Stage 13: speech-only automatic gain (rides level only while you talk).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agc {
    pub enabled: bool,
    pub target_lufs: f32,
    pub max_gain_db: f32,
    pub max_cut_db: f32,
}

/// Stage 14: true-peak limiter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limiter {
    pub enabled: bool,
    pub ceiling_dbtp: f32,
    pub release_ms: f32,
}

/// Every knob of the chain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChainParams {
    pub intensity: Intensity,
    /// Stage 1: input gain staging.
    pub input_gain_db: f32,
    pub highpass: Highpass,
    pub hum: Hum,
    pub denoise: Denoise,
    pub voices: Voices,
    pub expander: Expander,
    pub plosive: Plosive,
    pub eq: Eq,
    pub deesser: Deesser,
    pub compressor: Compressor,
    pub tone: Tone,
    pub breath: Breath,
    pub agc: Agc,
    pub limiter: Limiter,
    pub idle: Idle,
    pub room: Room,
}

// Defaults = the "podcast" preset.
impl Default for Highpass {
    fn default() -> Self {
        Self { enabled: false, hz: 80.0 }
    }
}
impl Default for Hum {
    fn default() -> Self {
        Self { enabled: false, mains_hz: 50.0, harmonics: 4 }
    }
}
impl Default for Denoise {
    fn default() -> Self {
        Self { max_reduction_db: 30.0 }
    }
}
impl Default for Expander {
    fn default() -> Self {
        Self { enabled: true, threshold_db: -50.0, ratio: 2.0, range_db: 10.0, release_ms: 150.0 }
    }
}
impl Default for Plosive {
    fn default() -> Self {
        Self { enabled: true, threshold_db: -22.0, max_reduction_db: 9.0, cutoff_hz: 150.0 }
    }
}
impl Default for Eq {
    fn default() -> Self {
        Self { enabled: true, boom_db: 0.0, mud_db: -2.0, box_db: -1.5, harsh_db: 0.0, air_db: 1.5 }
    }
}
impl Default for Deesser {
    fn default() -> Self {
        Self { enabled: true, threshold_db: -32.0, max_reduction_db: 6.0, freq_hz: 5500.0 }
    }
}
impl Default for Compressor {
    fn default() -> Self {
        Self {
            enabled: true,
            threshold_db: -22.0,
            ratio: 3.0,
            knee_db: 6.0,
            attack_ms: 8.0,
            release_ms: 120.0,
            makeup_db: 3.0,
        }
    }
}
impl Default for Tone {
    fn default() -> Self {
        Self { warmth_db: 1.5, presence_db: 2.0 }
    }
}
impl Default for Breath {
    fn default() -> Self {
        Self { enabled: true, reduction_db: 6.0 }
    }
}
impl Default for Agc {
    fn default() -> Self {
        Self { enabled: true, target_lufs: -16.0, max_gain_db: 9.0, max_cut_db: 6.0 }
    }
}
impl Default for Idle {
    fn default() -> Self {
        Self { enabled: true, after_ms: crate::idle::IDLE_AFTER_MS }
    }
}
impl Default for Limiter {
    fn default() -> Self {
        Self { enabled: true, ceiling_dbtp: -1.0, release_ms: 60.0 }
    }
}
impl Default for ChainParams {
    fn default() -> Self {
        Self {
            intensity: Intensity::Balanced,
            input_gain_db: 0.0,
            highpass: Highpass::default(),
            hum: Hum::default(),
            denoise: Denoise::default(),
            voices: Voices::default(),
            expander: Expander::default(),
            plosive: Plosive::default(),
            eq: Eq::default(),
            deesser: Deesser::default(),
            compressor: Compressor::default(),
            tone: Tone::default(),
            breath: Breath::default(),
            agc: Agc::default(),
            limiter: Limiter::default(),
            idle: Idle::default(),
            room: Room::default(),
        }
    }
}

pub const PRESET_NAMES: [&str; 6] = ["podcast", "natural", "gaming", "streamer", "meeting", "off"];

impl ChainParams {
    /// A built-in preset by name.
    pub fn preset(name: &str) -> Option<Self> {
        let mut p = Self::default();
        match name.to_ascii_lowercase().as_str() {
            "podcast" => {}
            "natural" => {
                p.expander.enabled = false;
                p.highpass.hz = 70.0;
                p.eq = Eq { enabled: false, ..Eq::default() };
                p.deesser.max_reduction_db = 4.0;
                p.compressor = Compressor { threshold_db: -24.0, ratio: 2.0, makeup_db: 2.0, ..Compressor::default() };
                p.tone = Tone { warmth_db: 0.0, presence_db: 0.0 };
                p.breath.enabled = false;
                p.agc.target_lufs = -18.0;
            }
            "gaming" => {
                p.highpass.hz = 100.0;
                p.denoise.max_reduction_db = 45.0;
                p.expander = Expander { threshold_db: -45.0, range_db: 15.0, ..Expander::default() };
                p.tone = Tone { warmth_db: 0.0, presence_db: 2.5 };
                p.breath.enabled = false;
                p.agc.target_lufs = -18.0;
            }
            "streamer" => {
                p.compressor = Compressor { ratio: 4.0, makeup_db: 4.0, ..Compressor::default() };
                p.tone = Tone { warmth_db: 2.0, presence_db: 3.0 };
                p.agc.target_lufs = -14.0;
            }
            "meeting" => {
                p.highpass.hz = 100.0;
                p.eq = Eq { boom_db: -2.0, harsh_db: 0.0, air_db: 0.0, ..Eq::default() };
                p.compressor = Compressor { ratio: 2.5, ..Compressor::default() };
                p.tone = Tone { warmth_db: 0.0, presence_db: 2.5 };
                p.agc.target_lufs = -18.0;
            }
            "off" => {
                p.highpass.enabled = false;
                p.expander.enabled = false;
                p.plosive.enabled = false;
                p.eq.enabled = false;
                p.deesser.enabled = false;
                p.compressor.enabled = false;
                p.tone = Tone { warmth_db: 0.0, presence_db: 0.0 };
                p.breath.enabled = false;
                p.agc.enabled = false;
                p.limiter.enabled = false;
            }
            _ => return None,
        }
        Some(p)
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The values the stages actually use: Intensity applied, everything clamped to safe ranges.
    pub fn effective(&self) -> Self {
        let m = self.intensity.amount();
        let mut p = *self;

        p.input_gain_db = p.input_gain_db.clamp(-24.0, 24.0);
        p.highpass.hz = p.highpass.hz.clamp(20.0, 200.0);
        p.hum.mains_hz = if p.hum.mains_hz >= 55.0 { 60.0 } else { 50.0 };
        p.hum.harmonics = p.hum.harmonics.clamp(1, 8);

        let reduction = (p.denoise.max_reduction_db * m).max(0.0);
        p.denoise.max_reduction_db = if reduction >= 60.0 { 100.0 } else { reduction };

        p.expander.ratio = p.expander.ratio.clamp(1.0, 4.0);
        p.expander.range_db = (p.expander.range_db * m).clamp(0.0, 30.0);
        p.expander.release_ms = p.expander.release_ms.clamp(20.0, 1000.0);

        p.plosive.max_reduction_db = (p.plosive.max_reduction_db * m).clamp(0.0, 18.0);
        p.plosive.cutoff_hz = p.plosive.cutoff_hz.clamp(60.0, 300.0);

        for g in [&mut p.eq.boom_db, &mut p.eq.mud_db, &mut p.eq.box_db, &mut p.eq.harsh_db, &mut p.eq.air_db] {
            *g = (*g * m).clamp(-6.0, 6.0);
        }

        p.deesser.max_reduction_db = (p.deesser.max_reduction_db * m).clamp(0.0, 12.0);
        p.deesser.freq_hz = p.deesser.freq_hz.clamp(3000.0, 10_000.0);

        p.compressor.ratio = (1.0 + (p.compressor.ratio.max(1.0) - 1.0) * m).min(10.0);
        p.compressor.knee_db = p.compressor.knee_db.clamp(0.0, 12.0);
        p.compressor.attack_ms = p.compressor.attack_ms.clamp(0.5, 100.0);
        p.compressor.release_ms = p.compressor.release_ms.clamp(20.0, 1000.0);
        p.compressor.makeup_db = p.compressor.makeup_db.clamp(-12.0, 12.0);

        p.tone.warmth_db = (p.tone.warmth_db * m).clamp(-6.0, 6.0);
        p.tone.presence_db = (p.tone.presence_db * m).clamp(-6.0, 6.0);

        p.breath.reduction_db = (p.breath.reduction_db * m).clamp(0.0, 20.0);

        p.agc.target_lufs = p.agc.target_lufs.clamp(-30.0, -10.0);
        p.agc.max_gain_db = (p.agc.max_gain_db * m).clamp(0.0, 18.0);
        p.agc.max_cut_db = p.agc.max_cut_db.clamp(0.0, 18.0);

        p.limiter.ceiling_dbtp = p.limiter.ceiling_dbtp.clamp(-12.0, 0.0);
        p.limiter.release_ms = p.limiter.release_ms.clamp(10.0, 500.0);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_round_trips_through_json() {
        for name in PRESET_NAMES {
            let p = ChainParams::preset(name).unwrap();
            assert_eq!(ChainParams::from_json(&p.to_json()).unwrap(), p, "{name}");
        }
        assert!(ChainParams::preset("nope").is_none());
    }

    #[test]
    fn partial_json_fills_in_defaults() {
        let p = ChainParams::from_json(r#"{ "intensity": "broadcast", "compressor": { "ratio": 5 } }"#).unwrap();
        assert_eq!(p.intensity, Intensity::Broadcast);
        assert_eq!(p.compressor.ratio, 5.0);
        assert_eq!(p.compressor.threshold_db, Compressor::default().threshold_db);
        assert_eq!(p.limiter, Limiter::default());
        assert!(!p.voices.enabled, "voice suppression is opt-in");
        let v = ChainParams::from_json(r#"{ "voices": { "enabled": true } }"#).unwrap();
        assert!(v.voices.enabled);
        assert!(ChainParams::from_json("{ not json").is_err());
    }

    #[test]
    fn intensity_scales_and_clamps() {
        let mut p = ChainParams::default();
        p.eq.air_db = 5.0;
        p.intensity = Intensity::Subtle;
        let subtle = p.effective();
        p.intensity = Intensity::Broadcast;
        let broadcast = p.effective();
        assert!(subtle.compressor.ratio < broadcast.compressor.ratio);
        assert_eq!(subtle.compressor.ratio, 2.0);
        assert_eq!(subtle.eq.air_db, 2.5);
        assert_eq!(broadcast.eq.air_db, 6.0, "EQ is capped at ±6 dB");
        assert_eq!(subtle.denoise.max_reduction_db, 15.0);
        assert_eq!(broadcast.denoise.max_reduction_db, 45.0);
        assert_eq!(broadcast.agc.target_lufs, p.agc.target_lufs, "targets are not scaled");
    }
}

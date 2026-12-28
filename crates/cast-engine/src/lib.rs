//! Cast audio engine.
//!
//! Real mic -> 10 ms blocks at 48 kHz mono -> input gain -> AI denoiser
//! (own thread, with a watchdog; then optional other-voices suppression) -> post-chain (high-pass, hum ... true-peak limiter) -> output device
//! (the virtual "Cast Mic" cable). The audio callbacks never allocate, lock, log or wait for the AI.

mod ai;
mod bypass;
pub mod capture;
mod convert;
mod denoise;
mod devices;
mod dpdfnet;
pub mod dnsmos;
pub mod dsp;
pub mod idle;
mod engine;
pub mod metrics;
mod monitor;
pub mod offline;
pub mod profiles;
pub mod preview;
mod processor;
pub mod listen;
mod resample;
pub mod scan;
mod seam;
mod stats;
mod voices;
#[cfg(windows)]
pub mod winaudio;

pub use denoise::{DeepFilter, Denoiser, EngineKind, RnNoise};
pub use devices::{find_virtual_output, list_devices, DeviceInfo};
pub use dsp::params::{ChainParams, Intensity, PRESET_NAMES};
pub use engine::{Engine, EngineConfig};
pub use monitor::MonitorConfig;
pub use processor::{Passthrough, Processor};
pub use stats::{to_dbfs, Stats, StatsSnapshot};

/// Internal sample rate. Everything inside the engine (and every AI model) runs at this rate.
pub const SAMPLE_RATE: u32 = 48_000;
/// One processing block: 10 ms at 48 kHz.
pub const BLOCK_SIZE: usize = 480;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

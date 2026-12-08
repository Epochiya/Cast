//! Cast audio engine.
//!
//! Real mic -> 10 ms blocks at 48 kHz mono -> AI denoiser (own thread, with a watchdog)
//! -> [`Processor`] -> lock-free ring -> output device (the virtual "Cast Mic" cable).
//! The audio callbacks never allocate, lock, log or wait for the AI.

mod ai;
mod denoise;
mod devices;
mod engine;
mod processor;
mod stats;

pub use denoise::{DeepFilter, Denoiser, EngineKind, RnNoise};
pub use devices::{find_virtual_output, list_devices, DeviceInfo};
pub use engine::{Engine, EngineConfig};
pub use processor::{Passthrough, Processor};
pub use stats::{to_dbfs, Stats, StatsSnapshot};

/// Internal sample rate. Everything inside the engine (and every AI model) runs at this rate.
pub const SAMPLE_RATE: u32 = 48_000;
/// One processing block: 10 ms at 48 kHz.
pub const BLOCK_SIZE: usize = 480;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, Host, SampleFormat, SupportedStreamConfig};

use crate::{Result, SAMPLE_RATE};

/// Names of virtual-cable playback endpoints Cast can write into, lowercase.
/// The app reads the other end of the cable as "Cast Mic".
const VIRTUAL_OUTPUT_HINTS: &[&str] = &["cable input", "cast mic", "virtual audio driver"];

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub is_default: bool,
    /// The device's shared-mode format, e.g. "48000 Hz, 2 ch, f32".
    pub format: String,
    /// Whether the device can run at Cast's internal 48 kHz.
    pub supports_48k: bool,
    /// The shared-mode sample rate Windows runs the device at, if it could be read.
    pub sample_rate: Option<u32>,
}

/// All (inputs, outputs) on the default host (WASAPI on Windows).
pub fn list_devices() -> Result<(Vec<DeviceInfo>, Vec<DeviceInfo>)> {
    let host = cpal::default_host();
    let default_in = host.default_input_device().and_then(|d| d.name().ok());
    let default_out = host.default_output_device().and_then(|d| d.name().ok());

    let mut inputs = Vec::new();
    for d in host.input_devices()? {
        let name = d.name().unwrap_or_else(|_| "<unnamed>".into());
        let config = d.default_input_config();
        let sample_rate = config.as_ref().ok().map(|c| c.sample_rate().0);
        let format = config.map(|c| describe(&c)).unwrap_or_else(|e| format!("unavailable ({e})"));
        let supports_48k = pick_config(&d, true).is_ok();
        let is_default = default_in.as_deref() == Some(&name);
        inputs.push(DeviceInfo { is_default, name, format, supports_48k, sample_rate });
    }
    let mut outputs = Vec::new();
    for d in host.output_devices()? {
        let name = d.name().unwrap_or_else(|_| "<unnamed>".into());
        let config = d.default_output_config();
        let sample_rate = config.as_ref().ok().map(|c| c.sample_rate().0);
        let format = config.map(|c| describe(&c)).unwrap_or_else(|e| format!("unavailable ({e})"));
        let supports_48k = pick_config(&d, false).is_ok();
        let is_default = default_out.as_deref() == Some(&name);
        outputs.push(DeviceInfo { is_default, name, format, supports_48k, sample_rate });
    }
    Ok((inputs, outputs))
}

/// First output that looks like a virtual cable Cast should write into.
pub fn find_virtual_output() -> Option<String> {
    let host = cpal::default_host();
    let devices = host.output_devices().ok()?;
    devices.filter_map(|d| d.name().ok()).find(|n| {
        let n = n.to_lowercase();
        VIRTUAL_OUTPUT_HINTS.iter().any(|h| n.contains(h))
    })
}

fn describe(c: &SupportedStreamConfig) -> String {
    format!("{} Hz, {} ch, {}", c.sample_rate().0, c.channels(), c.sample_format())
}

/// `None` = system default. Otherwise the first device whose name contains `query` (any case).
pub(crate) fn find_device(host: &Host, query: Option<&str>, input: bool) -> Result<Device> {
    let kind = if input { "input" } else { "output" };
    let Some(query) = query else {
        let d = if input { host.default_input_device() } else { host.default_output_device() };
        return d.ok_or_else(|| format!("no default {kind} device").into());
    };
    let q = query.to_lowercase();
    let mut devices: Box<dyn Iterator<Item = Device>> =
        if input { Box::new(host.input_devices()?) } else { Box::new(host.output_devices()?) };
    devices
        .find(|d| d.name().map(|n| n.to_lowercase().contains(&q)).unwrap_or(false))
        .ok_or_else(|| format!("no {kind} device matching \"{query}\" (run `cast list`)").into())
}

/// A 48 kHz config in a sample format we handle, preferring f32 and the fewest channels.
pub(crate) fn pick_config(device: &Device, input: bool) -> Result<SupportedStreamConfig> {
    let rate = cpal::SampleRate(SAMPLE_RATE);
    let ranges: Vec<_> =
        if input { device.supported_input_configs()?.collect() } else { device.supported_output_configs()?.collect() };
    let rank = |f: SampleFormat| match f {
        SampleFormat::F32 => Some(0),
        SampleFormat::I16 => Some(1),
        SampleFormat::I32 => Some(2),
        _ => None,
    };
    ranges
        .into_iter()
        .filter(|r| r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
        .filter_map(|r| rank(r.sample_format()).map(|k| (k, r)))
        .min_by_key(|(k, r)| (*k, r.channels()))
        .map(|(_, r)| r.with_sample_rate(rate))
        .ok_or_else(|| {
            let name = device.name().unwrap_or_default();
            format!(
                "\"{name}\" can't run at 48 kHz. Set it to 48000 Hz in Windows Sound settings \
                 (device Properties > Advanced). Resampling comes in a later step."
            )
            .into()
        })
}

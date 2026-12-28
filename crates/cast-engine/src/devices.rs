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
    /// Whether Cast can open the device. (Any rate will do: see convert.rs.)
    pub usable: bool,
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
        let usable = pick_config(&d, true).is_ok();
        let is_default = default_in.as_deref() == Some(&name);
        inputs.push(DeviceInfo { is_default, name, format, usable, sample_rate });
    }
    let mut outputs = Vec::new();
    for d in host.output_devices()? {
        let name = d.name().unwrap_or_else(|_| "<unnamed>".into());
        let config = d.default_output_config();
        let sample_rate = config.as_ref().ok().map(|c| c.sample_rate().0);
        let format = config.map(|c| describe(&c)).unwrap_or_else(|e| format!("unavailable ({e})"));
        let usable = pick_config(&d, false).is_ok();
        let is_default = default_out.as_deref() == Some(&name);
        outputs.push(DeviceInfo { is_default, name, format, usable, sample_rate });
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

/// Where to play sound for the user's own ears: the output `query` names, else whatever Windows plays
/// through. Never the virtual cable, which only carries the mic: if that is the Windows default (its
/// installer can do that), the first real output instead.
pub(crate) fn find_listening_device(host: &Host, query: Option<&str>) -> Result<Device> {
    if let Some(device) = query.and_then(|q| find_device(host, Some(q), false).ok()) {
        return Ok(device);
    }
    let default = host.default_output_device();
    let virtual_cable = |d: &Device| d.name().is_ok_and(|n| is_virtual_output(&n));
    if let Some(d) = default.filter(|d| !virtual_cable(d)) {
        return Ok(d);
    }
    let mut others = host.output_devices()?.filter(|d| !virtual_cable(d) && pick_config(d, false).is_ok());
    others.next().ok_or_else(|| "No speakers or headphones found.".into())
}

fn is_virtual_output(name: &str) -> bool {
    let name = name.to_lowercase();
    VIRTUAL_OUTPUT_HINTS.iter().any(|h| name.contains(h)) || name.contains("vb-audio")
}

fn describe(c: &SupportedStreamConfig) -> String {
    format!("{} Hz, {} ch, {}", c.sample_rate().0, c.channels(), c.sample_format())
}

/// `None` = system default. Otherwise the device `query` names (see `match_name`).
pub(crate) fn find_device(host: &Host, query: Option<&str>, input: bool) -> Result<Device> {
    let kind = if input { "input" } else { "output" };
    let Some(query) = query else {
        let d = if input { host.default_input_device() } else { host.default_output_device() };
        return d.ok_or_else(|| format!("no default {kind} device").into());
    };
    let mut devices: Vec<Device> = if input { host.input_devices()?.collect() } else { host.output_devices()?.collect() };
    let names: Vec<String> = devices.iter().map(|d| d.name().unwrap_or_default()).collect();
    match match_name(&names, query) {
        Some(i) => Ok(devices.swap_remove(i)),
        None => {
            let what = if input { "microphone" } else { "sound output" };
            Err(format!("Can't find the {what} \"{query}\". Is it plugged in? If so, pick it again from the list.").into())
        }
    }
}

/// The first name that contains `query` (any case). If none does, the first that does once the number
/// Windows puts in front is ignored: a USB mic in another port goes from "Microphone (7- X)" to
/// "Microphone (8- X)".
pub(crate) fn match_name<S: AsRef<str>>(names: &[S], query: &str) -> Option<usize> {
    let find = |f: fn(&str) -> String| {
        let q = f(query);
        names.iter().position(|n| f(n.as_ref()).contains(&q))
    };
    find(|s| s.to_lowercase()).or_else(|| find(|s| without_number(&s.to_lowercase())))
}

/// "microphone (7- x)" -> "microphone (x)".
fn without_number(name: &str) -> String {
    let (before, rest) = match name.find('(') {
        Some(i) => name.split_at(i + 1),
        None => ("", name),
    };
    let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    match after.strip_prefix("- ") {
        Some(after) if after.len() + 2 < rest.len() => format!("{before}{after}"),
        _ => name.to_string(),
    }
}

/// A config in a sample format we handle, preferring f32 and the fewest channels: at 48 kHz if the device
/// can, else at the rate it is set to in Windows, which convert.rs turns into 48 kHz.
pub(crate) fn pick_config(device: &Device, input: bool) -> Result<SupportedStreamConfig> {
    let ranges: Vec<_> =
        if input { device.supported_input_configs()?.collect() } else { device.supported_output_configs()?.collect() };
    let rank = |f: SampleFormat| match f {
        SampleFormat::F32 => Some(0),
        SampleFormat::I16 => Some(1),
        SampleFormat::I32 => Some(2),
        _ => None,
    };
    let at = |rate: cpal::SampleRate| {
        ranges
            .iter()
            .filter(|r| r.min_sample_rate() <= rate && rate <= r.max_sample_rate())
            .filter_map(|r| rank(r.sample_format()).map(|k| (k, *r)))
            .min_by_key(|(k, r)| (*k, r.channels()))
            .map(|(_, r)| r.with_sample_rate(rate))
    };
    if let Some(config) = at(cpal::SampleRate(SAMPLE_RATE)) {
        return Ok(config);
    }
    let own = if input { device.default_input_config()? } else { device.default_output_config()? };
    at(own.sample_rate()).ok_or_else(|| {
        let name = device.name().unwrap_or_default();
        format!("Cast can't use \"{name}\": it only offers sound in a format Cast doesn't know.").into()
    })
}

#[cfg(test)]
mod tests {
    use super::{is_virtual_output, match_name};

    #[test]
    fn the_cable_is_never_for_listening() {
        assert!(is_virtual_output("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_virtual_output("CABLE In 16ch (VB-Audio Virtual Cable)"));
        assert!(!is_virtual_output("Speakers (2- Realtek(R) Audio)"));
    }

    #[test]
    fn a_mic_windows_renumbered_is_still_found() {
        let now = ["Microphone (Realtek(R) Audio)", "Microphone (8- Fantech Leviosa)"];
        assert_eq!(match_name(&now, "Microphone (7- Fantech Leviosa)"), Some(1));
        assert_eq!(match_name(&now, "Microphone (Fantech Leviosa)"), Some(1));
        assert_eq!(match_name(&["Microphone (Fantech Leviosa)"], "Microphone (2- Fantech Leviosa)"), Some(0));
    }

    #[test]
    fn the_exact_name_wins_and_other_devices_do_not_match() {
        let two = ["Microphone (7- Fantech Leviosa)", "Microphone (8- Fantech Leviosa)"];
        assert_eq!(match_name(&two, "Microphone (8- Fantech Leviosa)"), Some(1));
        assert_eq!(match_name(&two, "leviosa"), Some(0));
        assert_eq!(match_name(&two, "Microphone (7- Blue Yeti)"), None);
        assert_eq!(match_name(&["Line (1080p Cam)"], "Line (720p Cam)"), None);
    }
}

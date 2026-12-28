//! "Hear yourself" after a Mic Scan: play a clip raw or through different styles, switching at the same
//! spot. The clip is the scan's speech, or a few seconds the user records here. Both live in memory
//! only and are dropped by `preview_clear`, when the user leaves the Scan screen.
//!
//! The player holds an audio stream (which can't move between threads), so it lives on its own
//! thread like the engine; styles are rendered on a worker, one at a time. Progress goes to the UI as
//! `preview`, `preview-clip` and `record` events.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cast_engine::preview::{ab_buffers, AbPair, Player};
use cast_engine::{ChainParams, EngineKind};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

/// The longest recording, and the shortest worth playing.
const RECORD_SECS: f32 = 10.0;
const MIN_SAMPLES: usize = 48_000;
/// Every style is played at this loudness, so louder doesn't pass for better.
const LISTEN_LUFS: f32 = -20.0;
const BARS: usize = 56;

enum PCmd {
    /// A new clip. Drops everything rendered from the one before it.
    SetClip(Vec<f32>),
    Play { processed: bool, params: Box<ChainParams>, next: Vec<ChainParams>, output: Option<String> },
    /// From the worker: the clip's number, the style, and the result.
    Rendered(u64, String, Result<AbPair, String>),
    Stop,
    Clear,
}

pub struct Preview {
    tx: Mutex<Option<Sender<PCmd>>>,
}

impl Default for Preview {
    fn default() -> Self {
        Self::new()
    }
}

impl Preview {
    pub fn new() -> Self {
        Self { tx: Mutex::new(None) }
    }

    pub fn attach(&self, app: AppHandle, models: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let worker = tx.clone();
        thread::Builder::new()
            .name("cast-preview".into())
            .spawn(move || preview_thread(app, rx, worker, models))
            .expect("spawn preview thread");
        if let Ok(mut slot) = self.tx.lock() {
            *slot = Some(tx);
        }
    }

    fn send(&self, cmd: PCmd) -> Result<(), String> {
        let slot = self.tx.lock().map_err(|_| "preview lock poisoned".to_string())?;
        slot.as_ref().ok_or("preview not running")?.send(cmd).map_err(|_| "preview stopped".to_string())
    }

    /// Called by the scan when it finishes.
    pub fn set_clip(&self, speech: Vec<f32>) {
        let _ = self.send(PCmd::SetClip(speech));
    }

    /// Forget the clip and everything made from it.
    pub fn clear(&self) {
        let _ = self.send(PCmd::Clear);
    }
}

#[derive(Serialize, Clone, Default)]
struct PreviewState {
    /// The wanted style is still being rendered (a few seconds the first time).
    loading: bool,
    playing: bool,
    processed: bool,
    position: f32,
    duration: f32,
    error: Option<String>,
}

/// What's rendered from the current clip, and what still has to be. Audio-free, so it's unit-tested.
#[derive(Default)]
struct Shelf {
    clip: u64,
    done: Vec<(String, AbPair)>,
    todo: VecDeque<(String, ChainParams)>,
    working: bool,
}

impl Shelf {
    fn reset(&mut self) {
        self.clip += 1; // a render still running belongs to the old clip: `finish` drops it
        self.done.clear();
        self.todo.clear();
    }
    fn get(&self, key: &str) -> Option<&AbPair> {
        self.done.iter().find(|(k, _)| k == key).map(|(_, p)| p)
    }
    /// `first` is wanted now; `rest` may be next.
    fn want(&mut self, first: ChainParams, rest: Vec<ChainParams>) {
        self.todo.clear();
        for p in std::iter::once(first).chain(rest) {
            let key = p.to_json();
            if self.get(&key).is_none() && !self.todo.iter().any(|(k, _)| *k == key) {
                self.todo.push_back((key, p));
            }
        }
    }
    /// The next render to start, if none is running.
    fn next_job(&mut self) -> Option<(String, ChainParams)> {
        if self.working {
            return None;
        }
        while let Some(job) = self.todo.pop_front() {
            if self.get(&job.0).is_none() {
                self.working = true;
                return Some(job);
            }
        }
        None
    }
    fn finish(&mut self, clip: u64, key: String, pair: Option<AbPair>) {
        self.working = false;
        if let (true, Some(pair)) = (clip == self.clip, pair) {
            self.done.push((key, pair));
        }
    }
}

/// The clip's loudness over time, 0 to 1, for the picture of it.
fn bars(clip: &[f32]) -> Vec<f32> {
    let peaks: Vec<f32> =
        clip.chunks(clip.len().div_ceil(BARS).max(1)).map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs()))).collect();
    let top = peaks.iter().fold(1e-4f32, |m, &v| m.max(v));
    peaks.iter().map(|v| v / top).collect()
}

fn preview_thread(app: AppHandle, rx: Receiver<PCmd>, worker: Sender<PCmd>, models: PathBuf) {
    let mut clip: Arc<Vec<f32>> = Arc::default();
    let mut shelf = Shelf::default();
    let mut player: Option<Player> = None;
    // What to play as soon as it is rendered: style, side, output.
    let mut wanted: Option<(String, bool, Option<String>)> = None;
    let mut processed = false;
    let emit = |s: PreviewState| {
        let _ = app.emit("preview", s);
    };

    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(PCmd::SetClip(audio)) => {
                player = None;
                wanted = None;
                shelf.reset();
                let _ = app.emit("preview-clip", bars(&audio));
                clip = Arc::new(audio);
                emit(PreviewState::default());
            }
            Ok(PCmd::Clear) => {
                player = None;
                wanted = None;
                shelf.reset();
                clip = Arc::default();
            }
            Ok(PCmd::Play { processed: side, params, next, output }) => {
                if clip.is_empty() {
                    emit(PreviewState { error: Some("Run a scan first.".into()), ..Default::default() });
                    continue;
                }
                wanted = Some((params.to_json(), side, output));
                shelf.want(*params, next);
            }
            Ok(PCmd::Rendered(from, key, result)) => {
                let failed = result.as_ref().err().cloned();
                shelf.finish(from, key.clone(), result.ok());
                if let (Some(e), true) = (failed, wanted.as_ref().is_some_and(|w| w.0 == key)) {
                    wanted = None;
                    emit(PreviewState { error: Some(e), ..Default::default() });
                }
            }
            Ok(PCmd::Stop) => {
                player = None;
                wanted = None;
                emit(PreviewState { processed, ..Default::default() });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if let Some(pair) = wanted.as_ref().and_then(|w| shelf.get(&w.0)) {
            let (_, side, output) = wanted.clone().unwrap_or_default();
            wanted = None;
            processed = side;
            let buffer = if side { pair.processed.clone() } else { pair.raw.clone() };
            match &player {
                // Already playing: flip at the same spot.
                Some(pl) if !pl.finished() => pl.switch(buffer),
                // Start (or restart after it ended). A device that is gone falls back to the default.
                _ => match Player::play(buffer.clone(), output.as_deref()).or_else(|_| Player::play(buffer, None)) {
                    Ok(pl) => player = Some(pl),
                    Err(e) => {
                        player = None;
                        emit(PreviewState { error: Some(e.to_string()), ..Default::default() });
                    }
                },
            }
        }
        if let Some((key, params)) = shelf.next_job() {
            let (clip, from, models, tx) = (clip.clone(), shelf.clip, models.clone(), worker.clone());
            thread::spawn(move || {
                let pair = ab_buffers(&clip, &params, EngineKind::DeepFilter, &models)
                    .map(|p| p.leveled(LISTEN_LUFS))
                    .map_err(|e| e.to_string());
                let _ = tx.send(PCmd::Rendered(from, key, pair));
            });
        }

        if let Some(pl) = &player {
            let done = pl.finished();
            emit(PreviewState {
                loading: wanted.is_some(),
                playing: !done,
                processed,
                position: pl.position_secs(),
                duration: pl.duration_secs(),
                ..Default::default()
            });
            if done {
                player = None;
            }
        } else if wanted.is_some() {
            emit(PreviewState { loading: true, processed, ..Default::default() });
        }
    }
}

/// Play the clip: `processed` = through `params`, else raw. Switching while playing keeps the position.
/// `next` are the styles the user may try after this one: they are made ready in the background.
#[tauri::command]
pub fn preview_play(
    preview: State<'_, Preview>,
    processed: bool,
    params: ChainParams,
    next: Vec<ChainParams>,
    output: Option<String>,
) -> Result<(), String> {
    preview.send(PCmd::Play { processed, params: Box::new(params), next, output })
}

#[tauri::command]
pub fn preview_stop(preview: State<'_, Preview>) -> Result<(), String> {
    preview.send(PCmd::Stop)
}

/// Stops a recording and forgets the clip.
#[tauri::command]
pub fn preview_clear(preview: State<'_, Preview>) {
    TURN.fetch_add(1, Relaxed);
    preview.clear();
}

// ---- recording ----

/// Which recording is the current one; a cancelled one is not.
static TURN: AtomicU64 = AtomicU64::new(0);
/// The recording that was told to stop early and keep what it has.
static ENOUGH: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Clone, Default)]
struct RecordState {
    /// Seconds left; None once it is over.
    left: Option<f32>,
    error: Option<String>,
}

/// Records up to 10 s of the raw mic, in memory, as the clip to play.
#[tauri::command]
pub fn record_start(app: AppHandle, preview: State<'_, Preview>, input: Option<String>) -> Result<(), String> {
    crate::terms::check()?;
    preview.send(PCmd::Stop)?; // the mic must not hear the playback
    let turn = TURN.fetch_add(1, Relaxed) + 1;
    thread::spawn(move || {
        let current = || TURN.load(Relaxed) == turn;
        let take = cast_engine::capture::capture_until(input.as_deref(), RECORD_SECS, |done| {
            if current() {
                let _ = app.emit("record", RecordState { left: Some((RECORD_SECS - done).max(0.0)), error: None });
            }
            current() && ENOUGH.load(Relaxed) != turn
        });
        if !current() {
            return;
        }
        let error = match take {
            Ok((audio, _)) if audio.len() >= MIN_SAMPLES => {
                app.state::<Preview>().set_clip(audio);
                None
            }
            Ok(_) => Some("That was too short. Record at least a second.".to_string()),
            Err(e) => Some(e.to_string()),
        };
        let _ = app.emit("record", RecordState { left: None, error });
    });
    Ok(())
}

/// Ends the recording early and keeps it.
#[tauri::command]
pub fn record_stop() {
    ENOUGH.store(TURN.load(Relaxed), Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> AbPair {
        AbPair { raw: Arc::default(), processed: Arc::default(), delay_samples: 0, raw_gain_db: 0.0 }
    }
    fn style(name: &str) -> ChainParams {
        ChainParams::preset(name).unwrap()
    }

    #[test]
    fn renders_one_at_a_time_the_wanted_style_first_and_each_once() {
        let mut s = Shelf::default();
        s.want(style("gaming"), vec![style("podcast"), style("gaming")]);
        let (first, _) = s.next_job().unwrap();
        assert_eq!(first, style("gaming").to_json());
        assert!(s.next_job().is_none(), "one at a time");
        s.finish(s.clip, first.clone(), Some(pair()));
        assert!(s.get(&first).is_some());
        assert_eq!(s.next_job().unwrap().0, style("podcast").to_json());
        s.finish(s.clip, style("podcast").to_json(), Some(pair()));
        s.want(style("podcast"), vec![style("gaming")]);
        assert!(s.next_job().is_none(), "both are ready");
    }

    #[test]
    fn a_render_of_a_cleared_clip_is_dropped() {
        let mut s = Shelf::default();
        s.want(style("gaming"), vec![]);
        let (key, _) = s.next_job().unwrap();
        let old = s.clip;
        s.reset();
        s.finish(old, key.clone(), Some(pair()));
        assert!(s.get(&key).is_none());
        s.want(style("gaming"), vec![]);
        assert!(s.next_job().is_some(), "and the worker is free again");
    }

    #[test]
    fn bars_are_scaled_to_the_loudest() {
        let clip: Vec<f32> = (0..5600).map(|i| if i < 2800 { 0.1 } else { -0.2 }).collect();
        let b = bars(&clip);
        assert_eq!(b.len(), BARS);
        assert!((b[0] - 0.5).abs() < 1e-3 && (b[BARS - 1] - 1.0).abs() < 1e-3);
        assert!(bars(&[]).is_empty());
    }
}

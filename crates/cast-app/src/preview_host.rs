//! Mic Scan A/B preview: play the scan's speech raw or through Cast, switching at the same spot.
//! The player holds an audio stream (which can't move between threads), so it lives on its own
//! thread like the engine. Progress goes to the UI as `preview` events.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use cast_engine::preview::{ab_buffers, AbPair, Player};
use cast_engine::{ChainParams, EngineKind};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

enum PCmd {
    /// A new scan: its speech and the settings it produced. Drops any previous A/B pair.
    SetClip(Vec<f32>, Box<ChainParams>),
    Play { processed: bool },
    Stop,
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
        thread::Builder::new()
            .name("cast-preview".into())
            .spawn(move || preview_thread(app, rx, models))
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
    pub fn set_clip(&self, speech: Vec<f32>, params: ChainParams) {
        let _ = self.send(PCmd::SetClip(speech, Box::new(params)));
    }
}

#[derive(Serialize, Clone, Default)]
struct PreviewState {
    /// Rendering the processed side (first play after a scan takes a few seconds).
    loading: bool,
    playing: bool,
    processed: bool,
    position: f32,
    duration: f32,
    error: Option<String>,
}

fn preview_thread(app: AppHandle, rx: Receiver<PCmd>, models: PathBuf) {
    let mut clip: Option<(Vec<f32>, ChainParams)> = None;
    let mut pair: Option<AbPair> = None;
    let mut player: Option<Player> = None;
    let mut processed = false;
    let emit = |s: PreviewState| {
        let _ = app.emit("preview", s);
    };

    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(PCmd::SetClip(audio, params)) => {
                let params = *params;
                player = None;
                pair = None;
                clip = Some((audio, params));
                emit(PreviewState::default());
            }
            Ok(PCmd::Play { processed: want }) => {
                processed = want;
                if pair.is_none() {
                    let Some((audio, params)) = &clip else {
                        emit(PreviewState { error: Some("Run a scan first.".into()), ..Default::default() });
                        continue;
                    };
                    emit(PreviewState { loading: true, processed, ..Default::default() });
                    match ab_buffers(audio, params, EngineKind::DeepFilter, &models) {
                        Ok(p) => pair = Some(p),
                        Err(e) => {
                            emit(PreviewState { error: Some(e.to_string()), ..Default::default() });
                            continue;
                        }
                    }
                }
                let Some(p) = &pair else { continue };
                let buffer = if processed { p.processed.clone() } else { p.raw.clone() };
                match &player {
                    // Already playing: flip sides at the same spot.
                    Some(pl) if !pl.finished() => pl.switch(buffer),
                    // Start (or restart after it ended) on the Windows default output.
                    _ => match Player::play(buffer, None) {
                        Ok(pl) => player = Some(pl),
                        Err(e) => {
                            player = None;
                            emit(PreviewState { error: Some(e.to_string()), ..Default::default() });
                        }
                    },
                }
            }
            Ok(PCmd::Stop) => {
                player = None;
                emit(PreviewState { processed, ..Default::default() });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if let Some(pl) = &player {
            let done = pl.finished();
            emit(PreviewState {
                playing: !done,
                processed,
                position: pl.position_secs(),
                duration: pl.duration_secs(),
                ..Default::default()
            });
            if done {
                player = None;
            }
        }
    }
}

/// Play the scan's speech: `processed` = through Cast, else raw. Switching while playing keeps
/// the position.
#[tauri::command]
pub fn preview_play(preview: State<'_, Preview>, processed: bool) -> Result<(), String> {
    preview.send(PCmd::Play { processed })
}

#[tauri::command]
pub fn preview_stop(preview: State<'_, Preview>) -> Result<(), String> {
    preview.send(PCmd::Stop)
}

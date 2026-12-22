//! The sound of a video. Only exists while it can be heard.

use std::{
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::{BSTR, implement},
};

/// Sound further off than this is moved back to the picture.
const TOLERANCE: f64 = 0.12;
const CHECK_EVERY: Duration = Duration::from_secs(2);

#[implement(IMFMediaEngineNotify)]
struct Notify(Sender<MF_MEDIA_ENGINE_EVENT>);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> windows::core::Result<()> {
        let _ = self.0.send(MF_MEDIA_ENGINE_EVENT(event as i32));
        Ok(())
    }
}

pub struct Sound {
    engine: IMFMediaEngine,
    events: Receiver<MF_MEDIA_ENGINE_EVENT>,
    loaded: bool,
    checked: Instant,
}

impl Sound {
    /// `volume` is between 0 and 1.
    pub fn open(path: &Path, volume: f64, speed: f64) -> Result<Self> {
        let (sender, events) = channel();
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.context("no sound attributes")?;
            let notify: IMFMediaEngineNotify = Notify(sender).into();
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let engine = factory.CreateInstance(MF_MEDIA_ENGINE_AUDIOONLY.0 as u32, &attributes)?;
            engine.SetLoop(true)?;
            // Loading a file resets the current rate to the default one.
            engine.SetDefaultPlaybackRate(speed)?;
            engine.SetVolume(volume)?;
            engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
            Ok(Self { engine, events, loaded: false, checked: Instant::now() })
        }
    }

    pub fn set_volume(&self, volume: f64) {
        unsafe {
            let _ = self.engine.SetVolume(volume);
        }
    }

    /// Keeps the sound with the picture. Files without sound simply stay silent.
    pub fn follow(&mut self, position: f64) {
        let mut started = false;
        for event in self.events.try_iter() {
            started |= event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA;
        }
        unsafe {
            if started {
                self.loaded = true;
                self.checked = Instant::now();
                let _ = self.engine.SetCurrentTime(position);
                let _ = self.engine.Play();
            } else if self.loaded && self.checked.elapsed() > CHECK_EVERY {
                self.checked = Instant::now();
                let length = self.engine.GetDuration();
                let off = (self.engine.GetCurrentTime() - position).abs();
                // Near the end, one of the two may already have started over.
                if off > TOLERANCE && (length - off).abs() > 1.0 {
                    let _ = self.engine.SetCurrentTime(position);
                }
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

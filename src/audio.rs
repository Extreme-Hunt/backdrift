//! Lets shaders react to what the speakers play, in the same form as on Shadertoy.

use std::f32::consts::PI;

use anyhow::{Context, Result};
use windows::Win32::{
    Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
    System::Com::*,
};

/// Width of the texture: frequencies in the first row, the wave itself in the second.
pub const WIDTH: usize = 512;
const WINDOW: usize = 2048;
/// How slowly the frequencies fall back, and the loudness range they show. As in browsers.
const SMOOTHING: f32 = 0.8;
const DECIBELS: (f32, f32) = (-100.0, -30.0);

/// Listens for as long as it exists.
pub struct Listener {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    samples: Vec<f32>,
    smooth: Vec<f32>,
}

impl Listener {
    pub fn new() -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            // Windows converts whatever the speakers use to this.
            let (channels, rate) = (2, 48000);
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: channels,
                nSamplesPerSec: rate,
                nAvgBytesPerSec: rate * channels as u32 * 4,
                nBlockAlign: channels * 4,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            // In units of 100 ns: long enough for the slowest frame rate.
            let buffer = 2_000_000;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, buffer, 0, &format, None)?;
            let capture = client.GetService().context("the sound cannot be read")?;
            client.Start()?;
            let (samples, smooth) = (vec![0.0; WINDOW], vec![0.0; WIDTH]);
            Ok(Self { client, capture, channels: channels as usize, samples, smooth })
        }
    }

    /// Takes in what was played since the last call. Fails when the speakers were changed.
    fn listen(&mut self) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                self.capture.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                let total = count as usize * self.channels;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    self.samples.resize(self.samples.len() + count as usize, 0.0);
                } else {
                    let data = std::slice::from_raw_parts(data as *const f32, total);
                    let mono = data
                        .chunks_exact(self.channels)
                        .map(|frame| frame.iter().sum::<f32>() / self.channels as f32);
                    self.samples.extend(mono);
                }
                self.capture.ReleaseBuffer(count)?;
            }
        }
        self.samples.drain(..self.samples.len() - WINDOW);
        Ok(())
    }

    /// Both rows of the texture, one after the other.
    pub fn picture(&mut self) -> Result<Vec<u8>> {
        self.listen()?;
        let mut picture = spectrum(&self.samples, &mut self.smooth);
        let wave = self.samples[WINDOW - WIDTH..].iter();
        picture.extend(wave.map(|sample| ((sample.clamp(-1.0, 1.0) + 1.0) * 127.5) as u8));
        Ok(picture)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// Music for previews: loud low notes, and some peaks above them.
pub fn example() -> Vec<u8> {
    let notes = (0..WIDTH).map(|index| {
        let place = index as f32 / WIDTH as f32;
        let peaks = (place * 90.0).sin() * (place * 37.0).cos();
        (255.0 * (0.25 + 0.60 * (-place * 4.0).exp() + 0.22 * peaks)).clamp(0.0, 255.0) as u8
    });
    let wave = (0..WIDTH).map(|index| (127.5 + 80.0 * (index as f32 * 0.05).sin()) as u8);
    notes.chain(wave).collect()
}

fn spectrum(samples: &[f32], smooth: &mut [f32]) -> Vec<u8> {
    let count = samples.len() as f32;
    let mut real: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let place = 2.0 * PI * index as f32 / count;
            sample * (0.42 - 0.5 * place.cos() + 0.08 * (2.0 * place).cos())
        })
        .collect();
    let mut imaginary = vec![0.0; samples.len()];
    fourier(&mut real, &mut imaginary);
    let (low, high) = DECIBELS;
    let bins = real.iter().zip(&imaginary).zip(smooth);
    bins.map(|((real, imaginary), smooth)| {
        let strength = real.hypot(*imaginary) / count;
        *smooth = *smooth * SMOOTHING + strength * (1.0 - SMOOTHING);
        let loudness = 20.0 * smooth.max(1e-10).log10();
        ((loudness - low) / (high - low) * 255.0).clamp(0.0, 255.0) as u8
    })
    .collect()
}

/// Splits a wave into its frequencies, in place. The length has to be a power of two.
fn fourier(real: &mut [f32], imaginary: &mut [f32]) {
    let count = real.len();
    let bits = count.trailing_zeros();
    for index in 0..count {
        let mirrored = index.reverse_bits() >> (usize::BITS - bits);
        if mirrored > index {
            real.swap(index, mirrored);
            imaginary.swap(index, mirrored);
        }
    }
    let mut half = 1;
    while half < count {
        for step in 0..half {
            let (sin, cos) = (-PI * step as f32 / half as f32).sin_cos();
            for first in (step..count).step_by(half * 2) {
                let second = first + half;
                let turned = (
                    real[second] * cos - imaginary[second] * sin,
                    real[second] * sin + imaginary[second] * cos,
                );
                real[second] = real[first] - turned.0;
                imaginary[second] = imaginary[first] - turned.1;
                real[first] += turned.0;
                imaginary[first] += turned.1;
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_shows_up_at_its_own_frequency() {
        let tone = |index| (2.0 * PI * 100.0 * index as f32 / WINDOW as f32).sin();
        let samples: Vec<f32> = (0..WINDOW).map(tone).collect();
        let bins = spectrum(&samples, &mut [0.0; WIDTH]);
        let loudest = (0..WIDTH).max_by_key(|index| (bins[*index], usize::MAX - index)).unwrap();
        assert!((98..=102).contains(&loudest), "{loudest}");
        assert_eq!(bins[300], 0);
    }

    #[test]
    fn silence_is_black() {
        assert_eq!(spectrum(&[0.0; WINDOW], &mut [0.0; WIDTH]), [0; WIDTH]);
    }
}

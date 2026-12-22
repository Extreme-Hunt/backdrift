//! Decodes the pictures of a video file on the graphics card, over and over, on its own thread.
//! Never touches the sound: an open audio stream would keep the PC from going to sleep.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
};

use anyhow::{Context, Result, anyhow, bail};
use windows::{
    Win32::{
        Graphics::{Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, StructuredStorage::PROPVARIANT},
    },
    core::{GUID, HSTRING, Interface},
};

use crate::{gpu::Gpu, player::permanent, wait::Wake};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Frames decoded ahead of time.
const AHEAD: usize = 2;
/// Media Foundation counts time in units of 100 ns.
const SECOND: f64 = 1e7;

#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    /// Size of the picture before rotation, in pixels.
    pub size: (u32, u32),
    /// Width of a pixel divided by its height.
    pub pixel_shape: f64,
    /// Clockwise quarter turns needed to show the picture upright.
    pub turns: u32,
    pub is_bt709: bool,
    pub is_full_range: bool,
    /// Rows in memory, which can be more than are visible.
    decoded_height: u32,
    subtype: GUID,
}

impl Format {
    /// Size as it should look.
    pub fn upright_size(&self) -> (u32, u32) {
        let width = (self.size.0 as f64 * self.pixel_shape).round().max(1.0) as u32;
        if self.turns % 2 == 1 { (self.size.1, width) } else { (width, self.size.1) }
    }
}

pub struct Frame {
    /// Seconds since the decoder started. Keeps counting when the video starts over.
    pub time: f64,
    /// Seconds since the beginning of the video.
    pub position: f64,
    pub format: Arc<Format>,
    pub texture: ID3D11Texture2D,
    pub slice: u32,
    /// Keeps the decoder from reusing the texture.
    _sample: IMFSample,
}
// Media Foundation samples are free-threaded, and the device is set to be thread-safe.
unsafe impl Send for Frame {}

struct Job {
    gpu: Gpu,
    path: PathBuf,
    start: f64,
    wake: Arc<Wake>,
}
unsafe impl Send for Job {}

/// Starts decoding at `start` seconds and signals `wake` for each result. Dropping the receiver
/// stops the decoder.
pub fn start(
    gpu: &Gpu,
    path: &Path,
    start: f64,
    wake: &Arc<Wake>,
) -> Result<Receiver<Result<Frame>>> {
    let (sender, receiver) = sync_channel(AHEAD);
    let job = Job { gpu: gpu.clone(), path: path.into(), start, wake: wake.clone() };
    std::thread::Builder::new().name("decoder".into()).spawn(move || {
        let job = job;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Err(error) = decode(&job, &sender) {
            let _ = sender.send(Err(error));
        }
        drop(sender);
        job.wake.signal();
    })?;
    Ok(receiver)
}

fn decode(job: &Job, frames: &SyncSender<Result<Frame>>) -> Result<()> {
    if !job.path.is_file() {
        bail!("the file does not exist");
    }
    let reader = open(job)?;
    let native = unsafe { reader.GetNativeMediaType(VIDEO, 0)? };
    let mut format = Arc::new(choose_format(&reader, &native)?);
    if job.start > 0.0 {
        seek(&reader, job.start)?;
    }
    // Time of this round's beginning, and the end of the last frame in this round.
    let (mut offset, mut end) = (-job.start, None);
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        unsafe {
            reader
                .ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))
                .context("the video could not be decoded")?;
        }
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            job.gpu.check()?;
            bail!("the video could not be decoded");
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            format = Arc::new(read_format(&reader, &native, format.subtype)?);
        }
        if let Some(sample) = sample {
            let position = time as f64 / SECOND;
            let length = unsafe { sample.GetSampleDuration() }.unwrap_or(0).max(1) as f64 / SECOND;
            end = Some(position + length);
            // Seeking lands on an earlier key frame.
            if offset + position + length / 2.0 >= 0.0 {
                let (texture, slice) = texture_of(&job.gpu, &sample, &format)?;
                let time = offset + position;
                let format = format.clone();
                let frame = Frame { time, position, format, texture, slice, _sample: sample };
                if frames.send(Ok(frame)).is_err() {
                    return Ok(());
                }
                job.wake.signal();
            }
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            let Some(end) = end.take() else {
                return Err(permanent("this video has no pictures in it"));
            };
            offset += end;
            seek(&reader, 0.0)?;
        }
    }
}

fn open(job: &Job) -> Result<IMFSourceReader> {
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.context("no video device manager")?;
        manager.ResetDevice(&job.gpu.device, token)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes = attributes.context("no video attributes")?;
        attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(job.path.as_os_str()), &attributes)
            .map_err(|error| cannot_play(&error))?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader
            .SetStreamSelection(VIDEO, true)
            .map_err(|_| permanent("this file has no video in it"))?;
        Ok(reader)
    }
}

fn cannot_play(error: &windows::core::Error) -> anyhow::Error {
    crate::log::write(&format!("video error: {error}"));
    permanent(
        "Windows cannot play this video. It may be damaged, or need a codec from the Microsoft \
         Store (HEVC, AV1 or VP9 Video Extensions). H.264 MP4 files are the safest choice",
    )
}

/// Asks the decoder for the pixel format graphics cards decode to: 8 bits, or 10 for HDR videos.
fn choose_format(reader: &IMFSourceReader, native: &IMFMediaType) -> Result<Format> {
    let mut last = None;
    for subtype in [MFVideoFormat_NV12, MFVideoFormat_P010] {
        unsafe {
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            match reader.SetCurrentMediaType(VIDEO, None, &wanted) {
                Ok(()) => return read_format(reader, native, subtype),
                Err(error) => last = Some(error),
            }
        }
    }
    Err(last.map_or_else(|| anyhow!("no format"), |error| cannot_play(&error)))
}

fn read_format(reader: &IMFSourceReader, native: &IMFMediaType, subtype: GUID) -> Result<Format> {
    unsafe {
        let current = reader.GetCurrentMediaType(VIDEO)?;
        let pair = |media: &IMFMediaType, key| {
            media.GetUINT64(key).ok().map(|value| ((value >> 32) as u32, value as u32))
        };
        let number = |key| current.GetUINT32(key).or_else(|_| native.GetUINT32(key)).ok();
        let decoded = pair(&current, &MF_MT_FRAME_SIZE).context("the video has no size")?;
        // Decoders round sizes up to whole blocks; the file knows how much of that is picture.
        let visible = pair(native, &MF_MT_FRAME_SIZE).unwrap_or(decoded);
        let size = (visible.0.min(decoded.0), visible.1.min(decoded.1));
        if size.0 == 0 || size.1 == 0 {
            return Err(permanent("this file has no video in it"));
        }
        let shape = pair(&current, &MF_MT_PIXEL_ASPECT_RATIO).filter(|s| s.0 > 0 && s.1 > 0);
        let matrix = number(&MF_MT_YUV_MATRIX).unwrap_or(0) as i32;
        Ok(Format {
            size,
            pixel_shape: shape.map_or(1.0, |shape| shape.0 as f64 / shape.1 as f64),
            turns: number(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90 % 4,
            is_bt709: match matrix {
                0 => size.1 >= 720,
                other => other != MFVideoTransferMatrix_BT601.0,
            },
            is_full_range: number(&MF_MT_VIDEO_NOMINAL_RANGE)
                == Some(MFNominalRange_0_255.0 as u32),
            decoded_height: decoded.1,
            subtype,
        })
    }
}

fn seek(reader: &IMFSourceReader, seconds: f64) -> Result<()> {
    let position = PROPVARIANT::from((seconds * SECOND) as i64);
    unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &position) }
        .context("this video cannot be rewound")
}

fn texture_of(gpu: &Gpu, sample: &IMFSample, format: &Format) -> Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let buffer = sample.GetBufferByIndex(0)?;
        if let Ok(buffer) = buffer.cast::<IMFDXGIBuffer>() {
            let mut texture: Option<ID3D11Texture2D> = None;
            buffer.GetResource(&ID3D11Texture2D::IID, &mut texture as *mut _ as _)?;
            return Ok((texture.context("no picture")?, buffer.GetSubresourceIndex()?));
        }
        upload(gpu, &buffer, format)
    }
}

/// For codecs that the graphics card does not support, which are decoded in normal memory.
fn upload(gpu: &Gpu, buffer: &IMFMediaBuffer, format: &Format) -> Result<(ID3D11Texture2D, u32)> {
    unsafe {
        let buffer: IMF2DBuffer2 = buffer.cast()?;
        let is_10_bit = format.subtype == MFVideoFormat_P010;
        let description = D3D11_TEXTURE2D_DESC {
            // These pixel formats need even sizes.
            Width: format.size.0.next_multiple_of(2),
            Height: format.size.1.next_multiple_of(2),
            MipLevels: 1,
            ArraySize: 1,
            Format: if is_10_bit { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 },
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BindFlags: D3D11_BIND_DECODER.0 as u32,
            ..Default::default()
        };
        let (mut start, mut pitch) = (std::ptr::null_mut(), 0);
        let (mut whole, mut length) = (std::ptr::null_mut(), 0);
        let read = MF2DBuffer_LockFlags_Read;
        buffer.Lock2DSize(read, &mut start, &mut pitch, &mut whole, &mut length)?;
        let bytes_per_row = description.Width * if is_10_bit { 2 } else { 1 };
        // The colours come directly after all rows of brightness.
        let rows = format.decoded_height.next_multiple_of(2).max(description.Height);
        let result = (|| {
            let needed = pitch.max(0) as u64 * (rows + description.Height / 2) as u64;
            if start != whole || (pitch as i64) < bytes_per_row as i64 || needed > length as u64 {
                bail!("unsupported picture layout");
            }
            let mut texture = None;
            gpu.device.CreateTexture2D(&description, None, Some(&mut texture))?;
            let texture = texture.context("no texture")?;
            let mut staging = description;
            staging.Usage = D3D11_USAGE_STAGING;
            staging.BindFlags = 0;
            staging.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE.0 as u32;
            let mut copy = None;
            gpu.device.CreateTexture2D(&staging, None, Some(&mut copy))?;
            let copy = copy.context("no texture")?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&copy, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))?;
            let (from, to) = (start as *const u8, mapped.pData as *mut u8);
            for (source, target, count) in
                [(0, 0, description.Height), (rows, description.Height, description.Height / 2)]
            {
                for row in 0..count {
                    std::ptr::copy_nonoverlapping(
                        from.add(((source + row) * pitch as u32) as usize),
                        to.add(((target + row) * mapped.RowPitch) as usize),
                        bytes_per_row as usize,
                    );
                }
            }
            gpu.context.Unmap(&copy, 0);
            gpu.context.CopyResource(&texture, &copy);
            Ok((texture, 0))
        })();
        let _ = buffer.Unlock2D();
        result
    }
}

//! Shows decoded video frames at the right moment, in the right place.

use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::DXGI_RATIONAL},
    },
    core::Interface,
};

use crate::{
    coverage::Rect,
    decode::{self, Format, Frame},
    fit::Layout,
    gpu::Gpu,
    wait::Wake,
};

/// When the video falls further behind than this, it continues from there instead of catching up.
const TOO_LATE: Duration = Duration::from_millis(250);

pub enum Next {
    Draw(Frame),
    /// The next frame is due after this time.
    In(Duration),
    /// The decoder is still busy. It signals `wake`.
    NotReady,
}

pub struct Video {
    frames: Receiver<Result<Frame>>,
    waiting: Option<Frame>,
    /// This moment belongs to this frame time. Empty while standing still.
    clock: Option<(Instant, f64)>,
    speed: f64,
    pub position: f64,
}

impl Video {
    pub fn open(gpu: &Gpu, path: &Path, start: f64, speed: f64, wake: &Arc<Wake>) -> Result<Self> {
        let frames = decode::start(gpu, path, start, wake)?;
        Ok(Self { frames, waiting: None, clock: None, speed, position: start })
    }

    /// The format, once the first frame has been decoded.
    pub fn format(&mut self) -> Result<Option<Arc<Format>>> {
        self.fetch()?;
        Ok(self.waiting.as_ref().map(|frame| frame.format.clone()))
    }

    fn fetch(&mut self) -> Result<()> {
        if self.waiting.is_none() {
            match self.frames.try_recv() {
                Ok(frame) => self.waiting = Some(frame?),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => bail!("the video decoder stopped"),
            }
        }
        Ok(())
    }

    /// `tolerance`: how much too early a frame may be shown.
    pub fn next(&mut self, now: Instant, tolerance: Duration) -> Result<Next> {
        loop {
            self.fetch()?;
            let Some(frame) = &self.waiting else { return Ok(Next::NotReady) };
            let (moment, time) = *self.clock.get_or_insert((now, frame.time));
            let due = moment + Duration::from_secs_f64((frame.time - time).max(0.0) / self.speed);
            if due > now + tolerance {
                return Ok(Next::In(due - now - tolerance));
            }
            let late = now.saturating_duration_since(due);
            if late > TOO_LATE {
                self.clock = Some((now, frame.time));
            }
            let Some(frame) = self.waiting.take() else { continue };
            self.position = frame.position;
            // Skips frames whose successor is due as well.
            self.fetch()?;
            if late <= TOO_LATE
                && let Some(following) = &self.waiting
                && moment + Duration::from_secs_f64((following.time - time).max(0.0) / self.speed)
                    <= now
            {
                continue;
            }
            return Ok(Next::Draw(frame));
        }
    }

    /// Stands still. The next call to `next` continues where it was.
    pub fn pause(&mut self) {
        self.clock = None;
    }
}

/// Crops, scales and converts frames in one step, with the video part of the graphics card.
pub struct Painter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    processors: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    output: ID3D11VideoProcessorOutputView,
    pub format: Arc<Format>,
}

impl Painter {
    pub fn new(
        gpu: &Gpu,
        format: Arc<Format>,
        layout: &Layout,
        target: &ID3D11Texture2D,
    ) -> Result<Self> {
        let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: format.size.0,
            InputHeight: format.size.1,
            OutputFrameRate: rate,
            OutputWidth: layout.surface.0,
            OutputHeight: layout.surface.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        unsafe {
            let device: ID3D11VideoDevice = gpu.device.cast()?;
            let context: ID3D11VideoContext = gpu.context.cast()?;
            let processors = device.CreateVideoProcessorEnumerator(&content)?;
            let processor = device.CreateVideoProcessor(&processors, 0)?;
            let description = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut output = None;
            device.CreateVideoProcessorOutputView(
                target,
                &processors,
                &description,
                Some(&mut output),
            )?;

            let source = source_area(&format, layout.source);
            let whole = RECT {
                left: 0,
                top: 0,
                right: layout.surface.0 as i32,
                bottom: layout.surface.1 as i32,
            };
            context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&whole));
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            context.VideoProcessorSetStreamDestRect(
                &processor,
                0,
                true,
                Some(&layout.target.into()),
            );
            context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // Drivers may "improve" pictures otherwise, which changes the colours.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            if format.turns > 0 {
                let rotation = D3D11_VIDEO_PROCESSOR_ROTATION(format.turns as i32);
                context.VideoProcessorSetStreamRotation(&processor, 0, true, rotation);
            }
            // Bit 2: BT.709 colours. Bits 4 and 5: 1 for limited range, 2 for full range.
            let range = if format.is_full_range { 2 } else { 1 };
            let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (format.is_bt709 as u32) << 2 | range << 4,
            };
            context.VideoProcessorSetStreamColorSpace(&processor, 0, &input);
            let rgb = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 };
            context.VideoProcessorSetOutputColorSpace(&processor, &rgb);
            let output = output.context("no output view")?;
            Ok(Self { device, context, processors, processor, output, format })
        }
    }

    pub fn paint(&self, frame: &Frame) -> Result<()> {
        let mut description = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        description.Anonymous.Texture2D.ArraySlice = frame.slice;
        unsafe {
            let mut input = None;
            self.device.CreateVideoProcessorInputView(
                &frame.texture,
                &self.processors,
                &description,
                Some(&mut input),
            )?;
            let mut stream =
                D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), ..Default::default() };
            stream.pInputSurface = std::mem::ManuallyDrop::new(input);
            let streams = [stream];
            let result = self.context.VideoProcessorBlt(&self.processor, &self.output, 0, &streams);
            let [mut stream] = streams;
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(())
    }
}

/// Translates an area of the upright picture to the picture as stored. Areas are always centred,
/// so only the axes matter and not the direction of the turn.
fn source_area(format: &Format, upright: Rect) -> RECT {
    let area = if format.turns % 2 == 1 {
        Rect { left: upright.top, top: upright.left, right: upright.bottom, bottom: upright.right }
    } else {
        upright
    };
    RECT {
        left: (area.left as f64 / format.pixel_shape).round() as i32,
        top: area.top,
        right: ((area.right as f64 / format.pixel_shape).round() as i32).min(format.size.0 as i32),
        bottom: area.bottom,
    }
}

impl From<Rect> for RECT {
    fn from(r: Rect) -> Self {
        RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

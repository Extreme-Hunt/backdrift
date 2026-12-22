//! Still images and animated GIFs, read with the image support built into Windows.

use std::{path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Graphics::{Direct3D11::*, Imaging::*},
        System::{Com::*, Variant::VT_UI1},
    },
    core::{GUID, HSTRING, Interface, PCWSTR, w},
};

use crate::{
    coverage::Rect,
    fit::{Fit, Layout, layout},
    gpu::Gpu,
    player::permanent,
};

/// Larger pictures than this would need gigabytes of memory.
const MAX_PIXELS: u64 = 200_000_000;

fn open(path: &Path) -> Result<(IWICImagingFactory, IWICBitmapDecoder)> {
    if !path.is_file() {
        bail!("the file does not exist");
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(|error| {
                permanent(format!("this image cannot be read ({})", error.message()))
            })?;
        Ok((factory, decoder))
    }
}

fn number(reader: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut value = Default::default();
        reader.GetMetadataByName(name, &mut value).ok()?;
        if value.vt() == VT_UI1 {
            return Some(value.Anonymous.Anonymous.Anonymous.bVal as u32);
        }
        u16::try_from(&value).ok().map(u32::from)
    }
}

fn as_bgra(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<IWICBitmapSource> {
    unsafe {
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        Ok(converter.cast()?)
    }
}

fn size_of(source: &IWICBitmapSource) -> Result<(u32, u32)> {
    let (mut width, mut height) = (0, 0);
    unsafe { source.GetSize(&mut width, &mut height)? };
    if width == 0 || height == 0 || width as u64 * height as u64 > MAX_PIXELS {
        return Err(permanent("this image is too large"));
    }
    Ok((width, height))
}

/// Pixels in blue, green, red, alpha order, placed on a surface.
pub struct Pixels {
    pub layout: Layout,
    data: Vec<u8>,
    row: u32,
}

impl Pixels {
    pub fn draw(&self, gpu: &Gpu, target: &ID3D11Texture2D) -> Result<()> {
        draw(gpu, target, &self.layout, &self.data, self.row, 0)
    }
}

/// Reads an image at exactly the size it is shown in.
pub fn still(path: &Path, monitor: (u32, u32), fit: Fit) -> Result<Pixels> {
    let (factory, decoder) = open(path)?;
    unsafe {
        let frame = decoder.GetFrame(0)?;
        let mut source: IWICBitmapSource = frame.cast()?;
        size_of(&source)?;
        // Phones store photos sideways, with a note on how to turn them.
        let orientation = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|reader| number(&reader, w!("System.Photo.Orientation")));
        let turn = match orientation {
            Some(3) => WICBitmapTransformRotate180,
            Some(6) => WICBitmapTransformRotate90,
            Some(8) => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        if turn != WICBitmapTransformRotate0 {
            // Turning reads the pixels out of order, which is only quick from memory.
            let memory = factory.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?;
            let rotator = factory.CreateBitmapFlipRotator()?;
            rotator.Initialize(&memory, turn)?;
            source = rotator.cast()?;
        }
        let layout = layout(size_of(&source)?, monitor, fit);
        let clipper = factory.CreateBitmapClipper()?;
        let area = WICRect {
            X: layout.source.left,
            Y: layout.source.top,
            Width: layout.source.width(),
            Height: layout.source.height(),
        };
        clipper.Initialize(&source, &area)?;
        let scaler = factory.CreateBitmapScaler()?;
        let (width, height) = (layout.target.width() as u32, layout.target.height() as u32);
        scaler.Initialize(&clipper, width, height, WICBitmapInterpolationModeFant)?;
        let pixels = as_bgra(&factory, &scaler.cast()?)?;
        let row = width * 4;
        let mut data = vec![0; row as usize * height as usize];
        pixels
            .CopyPixels(std::ptr::null(), row, &mut data)
            .map_err(|error| permanent(format!("this image is damaged ({})", error.message())))?;
        Ok(Pixels { layout, data, row })
    }
}

/// Saves pixels in blue, green, red, alpha order as a JPEG of at most `width` pixels wide.
pub fn save_jpeg(path: &Path, pixels: &[u8], size: (u32, u32), width: u32) -> Result<()> {
    save(path, pixels, size, width, &GUID_ContainerFormatJpeg)
}

#[cfg(test)]
pub fn save_bitmap(path: &Path, pixels: &[u8], size: (u32, u32)) -> Result<()> {
    save(path, pixels, size, size.0, &GUID_ContainerFormatBmp)
}

fn save(path: &Path, pixels: &[u8], size: (u32, u32), width: u32, container: &GUID) -> Result<()> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let format = &GUID_WICPixelFormat32bppBGR;
        let bitmap = factory.CreateBitmapFromMemory(size.0, size.1, format, size.0 * 4, pixels)?;
        let new = (width.min(size.0), (size.1 * width.min(size.0) / size.0).max(1));
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&bitmap, new.0, new.1, WICBitmapInterpolationModeFant)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(container, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.context("no frame")?;
        frame.Initialize(None)?;
        frame.SetSize(new.0, new.1)?;
        frame.WriteSource(&scaler, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(())
}

/// Width, height and pixels.
type Decoded = ((u32, u32), Vec<u8>);

/// Reads an image as red, green, blue, alpha.
pub fn read_rgba(path: &Path) -> Result<Decoded> {
    let (factory, decoder) = open(path)?;
    let (size, mut data) = first_frame(&factory, &decoder)?;
    data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    Ok((size, data))
}

/// Reads the contents of an image file as blue, green, red, alpha.
pub fn decode_bgra(file: &[u8]) -> Result<Decoded> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(file)?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        )?;
        first_frame(&factory, &decoder)
    }
}

fn first_frame(factory: &IWICImagingFactory, decoder: &IWICBitmapDecoder) -> Result<Decoded> {
    unsafe {
        let pixels = as_bgra(factory, &decoder.GetFrame(0)?.cast()?)?;
        let size = size_of(&pixels)?;
        let mut data = vec![0; size.0 as usize * size.1 as usize * 4];
        pixels.CopyPixels(std::ptr::null(), size.0 * 4, &mut data)?;
        Ok((size, data))
    }
}

/// Copies pixels to `target`, starting at byte `first`, with black around them.
fn draw(
    gpu: &Gpu,
    target: &ID3D11Texture2D,
    layout: &Layout,
    data: &[u8],
    row: u32,
    first: usize,
) -> Result<()> {
    let area = layout.target;
    let needed = first + (area.height() as usize - 1) * row as usize + area.width() as usize * 4;
    if data.len() < needed {
        bail!("the image has fewer pixels than expected");
    }
    let place = D3D11_BOX {
        left: area.left as u32,
        top: area.top as u32,
        front: 0,
        right: area.right as u32,
        bottom: area.bottom as u32,
        back: 1,
    };
    unsafe {
        let mut view = None;
        gpu.device.CreateRenderTargetView(target, None, Some(&mut view))?;
        gpu.context.ClearRenderTargetView(view.as_ref().context("no view")?, &[0.0, 0.0, 0.0, 1.0]);
        let start = data[first..].as_ptr() as _;
        gpu.context.UpdateSubresource(target, 0, Some(&place), start, row, 0);
    }
    Ok(())
}

/// An animated GIF. Only changes are stored in the file, so frames are drawn over each other.
pub struct Animation {
    factory: IWICImagingFactory,
    decoder: IWICBitmapDecoder,
    count: u32,
    next: u32,
    canvas: Vec<u8>,
    size: (u32, u32),
    /// What to undo before the next frame.
    leftover: Leftover,
    pub layout: Layout,
}

enum Leftover {
    Nothing,
    Clear(Rect),
    Restore(Vec<u8>),
}

impl Animation {
    pub fn open(path: &Path, monitor: (u32, u32), fit: Fit) -> Result<Self> {
        let (factory, decoder) = open(path)?;
        unsafe {
            let count = decoder.GetFrameCount()?;
            let reader = decoder.GetMetadataQueryReader().ok();
            let screen = |name| reader.as_ref().and_then(|reader| number(reader, name));
            let size = match (screen(w!("/logscrdesc/Width")), screen(w!("/logscrdesc/Height"))) {
                (Some(width), Some(height)) if width > 0 && height > 0 => (width, height),
                _ => size_of(&decoder.GetFrame(0)?.cast()?)?,
            };
            if count == 0 || size.0 as u64 * size.1 as u64 > MAX_PIXELS {
                return Err(permanent("this GIF cannot be shown"));
            }
            // Pixels are copied one to one, so only the shape of the monitor matters.
            let scale =
                (size.0.max(size.1) as f64 / monitor.0.min(monitor.1).max(1) as f64).max(1.0);
            let shape = (monitor.0 as f64 * scale, monitor.1 as f64 * scale);
            let layout = layout(size, (shape.0.ceil() as u32, shape.1.ceil() as u32), fit);
            let canvas = vec![0; size.0 as usize * size.1 as usize * 4];
            let leftover = Leftover::Nothing;
            Ok(Self { factory, decoder, count, next: 0, canvas, size, leftover, layout })
        }
    }

    pub fn is_animated(&self) -> bool {
        self.count > 1
    }

    /// Draws the next frame and returns how long to show it.
    pub fn draw(&mut self, gpu: &Gpu, target: &ID3D11Texture2D) -> Result<Duration> {
        let delay = self.advance()?;
        let row = self.size.0 * 4;
        let source = self.layout.source;
        let first = source.top as usize * row as usize + source.left as usize * 4;
        draw(gpu, target, &self.layout, &self.canvas, row, first)?;
        Ok(delay)
    }

    fn advance(&mut self) -> Result<Duration> {
        if self.next == 0 {
            self.canvas.fill(0);
            self.leftover = Leftover::Nothing;
        }
        match std::mem::replace(&mut self.leftover, Leftover::Nothing) {
            Leftover::Nothing => {}
            Leftover::Clear(area) => {
                for y in area.top..area.bottom {
                    let start = (y as usize * self.size.0 as usize + area.left as usize) * 4;
                    self.canvas[start..start + area.width() as usize * 4].fill(0);
                }
            }
            Leftover::Restore(canvas) => self.canvas = canvas,
        }
        unsafe {
            let frame = self.decoder.GetFrame(self.next)?;
            self.next = (self.next + 1) % self.count;
            let reader = frame.GetMetadataQueryReader().ok();
            let value = |name| reader.as_ref().and_then(|r| number(r, name)).unwrap_or(0);
            let (left, top) = (value(w!("/imgdesc/Left")), value(w!("/imgdesc/Top")));
            let pixels = as_bgra(&self.factory, &frame.cast()?)?;
            let (width, height) = size_of(&pixels)?;
            let row = width as usize * 4;
            let mut data = vec![0; row * height as usize];
            pixels.CopyPixels(std::ptr::null(), row as u32, &mut data)?;

            let right = (left + width).min(self.size.0);
            let bottom = (top + height).min(self.size.1);
            let disposal = value(w!("/grctlext/Disposal"));
            if disposal == 3 {
                self.leftover = Leftover::Restore(self.canvas.clone());
            } else if disposal == 2 && left < right && top < bottom {
                self.leftover = Leftover::Clear(Rect {
                    left: left as i32,
                    top: top as i32,
                    right: right as i32,
                    bottom: bottom as i32,
                });
            }
            for y in top..bottom {
                for x in left..right {
                    let from = (y - top) as usize * row + (x - left) as usize * 4;
                    if data[from + 3] != 0 {
                        let to = (y as usize * self.size.0 as usize + x as usize) * 4;
                        self.canvas[to..to + 4].copy_from_slice(&data[from..from + 4]);
                    }
                }
            }
            // In hundredths of a second. Browsers also slow down frames that claim to take 0 or 1.
            let delay = value(w!("/grctlext/Delay"));
            Ok(Duration::from_millis(if delay < 2 { 100 } else { delay as u64 * 10 }))
        }
    }
}

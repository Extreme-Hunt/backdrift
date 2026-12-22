//! Draws a small picture of any wallpaper, without showing it.

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Result, bail};

use crate::{
    coverage::Rect,
    decode,
    fit::{Fit, layout},
    gpu::Gpu,
    picture::{self, Animation},
    player::Kind,
    shader::Shader,
    video::Painter,
    wait::{Wake, wait},
    web,
};

pub const SIZE: (u32, u32) = (480, 270);
/// Many videos fade in from black, so look at up to this many frames for a brighter one.
const FRAMES: usize = 150;
const DARK: u64 = 24;

/// Saves a preview of `source` as a JPEG.
pub fn create(source: &Path, target: &Path) -> Result<()> {
    let Some(kind) = Kind::of(source) else { bail!("this type of file is not supported") };
    if kind == Kind::Web {
        let picture = target.with_extension("png");
        // Twice the size, because pages are not made for tiny screens.
        let result = web::picture(source, (SIZE.0 * 2, SIZE.1 * 2), &picture)
            .and_then(|()| create(&picture, target));
        let _ = std::fs::remove_file(&picture);
        return result;
    }
    let gpu = Gpu::new(kind == Kind::Video)?;
    let (pixels, size) = match kind {
        Kind::Image => {
            let pixels = picture::still(source, SIZE, Fit::Fill)?;
            let size = pixels.layout.surface;
            let canvas = gpu.canvas(size)?;
            pixels.draw(&gpu, &canvas)?;
            (gpu.read(&canvas, size)?, size)
        }
        Kind::Gif => {
            let mut gif = Animation::open(source, SIZE, Fit::Fill)?;
            let size = gif.layout.surface;
            let canvas = gpu.canvas(size)?;
            gif.draw(&gpu, &canvas)?;
            (gpu.read(&canvas, size)?, size)
        }
        Kind::Shader => {
            let screen = Rect { left: 0, top: 0, right: SIZE.0 as i32, bottom: SIZE.1 as i32 };
            let mut shader = Shader::open(&gpu, source, SIZE, screen, &Default::default())?;
            shader.skip(10.0);
            shader.use_example_sound();
            let canvas = gpu.canvas(SIZE)?;
            // Extra passes need a few frames to build something up.
            for _ in 0..30 {
                shader.draw(&gpu, &canvas, 1.0)?;
            }
            (gpu.read(&canvas, SIZE)?, SIZE)
        }
        Kind::Video => video(&gpu, source)?,
        Kind::Web => unreachable!("handled above"),
    };
    picture::save_jpeg(target, &pixels, size, SIZE.0)
}

fn video(gpu: &Gpu, source: &Path) -> Result<(Vec<u8>, (u32, u32))> {
    let wake = Arc::new(Wake::new()?);
    let frames = decode::start(gpu, source, 0.0, &wake)?;
    let mut painter: Option<(Painter, _, _)> = None;
    let mut best = None;
    for index in 0..FRAMES {
        let frame = loop {
            if let Ok(frame) = frames.try_recv() {
                break frame?;
            }
            if wait(&[wake.0], Duration::from_secs(10).as_millis() as u32).is_none() {
                bail!("the video takes too long to open");
            }
        };
        if index % 15 != 0 {
            continue;
        }
        if painter.as_ref().is_none_or(|(painter, ..)| painter.format != frame.format) {
            let layout = layout(frame.format.upright_size(), SIZE, Fit::Fill);
            let canvas = gpu.canvas(layout.surface)?;
            let new = Painter::new(gpu, frame.format.clone(), &layout, &canvas)?;
            painter = Some((new, canvas, layout.surface));
        }
        let Some((painter, canvas, size)) = &painter else { continue };
        painter.paint(&frame)?;
        let pixels = gpu.read(canvas, *size)?;
        let brightness =
            pixels.iter().map(|value| *value as u64).sum::<u64>() / pixels.len().max(1) as u64;
        if best.as_ref().is_none_or(|(most, _)| brightness > *most) {
            best = Some((brightness, (pixels, *size)));
        }
        // The alpha channel alone accounts for a quarter of 255.
        if brightness > 64 + DARK {
            break;
        }
    }
    best.map(|(_, picture)| picture).ok_or_else(|| anyhow::anyhow!("the video has no pictures"))
}

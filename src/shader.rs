//! Runs Shadertoy shaders, with their textures and extra passes: GLSL is translated to HLSL with
//! naga.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, bail};
use naga::{ShaderStage, back::hlsl, front::glsl, valid};
use windows::{
    Win32::{
        Foundation::POINT,
        Graphics::{
            Direct3D::{Fxc::*, *},
            Direct3D11::*,
            Dxgi::Common::*,
        },
        System::SystemInformation::GetLocalTime,
        UI::WindowsAndMessaging::GetCursorPos,
    },
    core::PCSTR,
};

use crate::{
    audio::{self, Listener},
    coverage::Rect,
    gpu::Gpu,
    picture,
    player::permanent,
    recipe::{self, Channel, Control, ControlKind, MAX_CONTROLS, MAX_PASSES, Recipe, Source},
};

const PRELUDE: &str = "#version 450 core
layout(location = 0) out vec4 backdrift_color;
layout(set = 0, binding = 0) uniform Globals {
    vec3 iResolution;
    float iTime;
    vec4 iMouse;
    vec4 iDate;
    float iTimeDelta;
    float iFrameRate;
    int iFrame;
    vec3 iChannelResolution[4];
    vec4 iChannelTime;
    vec4 backdrift_controls[32];
};
layout(set = 0, binding = 0) uniform texture2D backdrift_picture0;
layout(set = 0, binding = 1) uniform texture2D backdrift_picture1;
layout(set = 0, binding = 2) uniform texture2D backdrift_picture2;
layout(set = 0, binding = 3) uniform texture2D backdrift_picture3;
layout(set = 0, binding = 0) uniform sampler backdrift_sampler0;
layout(set = 0, binding = 1) uniform sampler backdrift_sampler1;
layout(set = 0, binding = 2) uniform sampler backdrift_sampler2;
layout(set = 0, binding = 3) uniform sampler backdrift_sampler3;
#define iChannel0 sampler2D(backdrift_picture0, backdrift_sampler0)
#define iChannel1 sampler2D(backdrift_picture1, backdrift_sampler1)
#define iChannel2 sampler2D(backdrift_picture2, backdrift_sampler2)
#define iChannel3 sampler2D(backdrift_picture3, backdrift_sampler3)
";

/// Shadertoy counts rows from the bottom, screens from the top.
const MAIN: &str = "
void main() {
    vec4 color = vec4(0.0);
    mainImage(color, vec2(gl_FragCoord.x, iResolution.y - gl_FragCoord.y));
    backdrift_color = vec4(color.rgb, 1.0);
}
";

/// Extra passes are only read by other passes, so they stay the way they are.
const PASS_MAIN: &str = "
void main() {
    vec4 color = vec4(0.0);
    mainImage(color, gl_FragCoord.xy);
    backdrift_color = color;
}
";

const VERTEX: &str = "float4 main(uint i : SV_VertexID) : SV_Position {
    // Clockwise, or it would be culled as a back face.
    return float4(i == 2 ? 3.0 : -1.0, i == 1 ? 3.0 : -1.0, 0.0, 1.0);
}";

/// Matches the `Globals` block in `PRELUDE`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Globals {
    resolution: [f32; 3],
    time: f32,
    mouse: [f32; 4],
    date: [f32; 4],
    time_delta: f32,
    frame_rate: f32,
    frame: i32,
    _padding: f32,
    channel_resolution: [[f32; 4]; 4],
    channel_time: [f32; 4],
    controls: [[f32; 4]; MAX_CONTROLS],
}

/// The source without its comments, for looking up which features it uses.
fn without_comments(source: &str) -> String {
    let (mut code, mut rest) = (String::new(), source);
    while let Some(start) = rest.find("//").into_iter().chain(rest.find("/*")).min() {
        code.push_str(&rest[..start]);
        let end = if rest[start..].starts_with("//") { "\n" } else { "*/" };
        let length = rest[start + 2..].find(end).map(|found| start + 2 + found + end.len());
        rest = &rest[length.unwrap_or(rest.len())..];
        code.push('\n');
    }
    code + rest
}

fn define(index: usize, control: &Control) -> String {
    let value = format!("backdrift_controls[{index}]");
    let value = match control.kind {
        ControlKind::Number { whole: true, .. } => format!("int({value}.x)"),
        ControlKind::Number { .. } => format!("{value}.x"),
        ControlKind::Switch => format!("({value}.x != 0.0)"),
        ControlKind::Color => format!("{value}.xyz"),
    };
    format!("#define {} {value}\n", control.name)
}

/// `controls` are those of the main shader, which all passes share.
fn translate(recipe: &Recipe, controls: &[Control], main: &str) -> Result<(String, String)> {
    let code = without_comments(&recipe.code);
    for (index, channel) in recipe.channels.iter().enumerate() {
        if channel.is_none() && code.contains(&format!("iChannel{index}")) {
            return Err(permanent(format!(
                "this shader uses iChannel{index}, but does not say what it is. Add a line such as \
                 #iChannel{index} \"file://picture.png\""
            )));
        }
    }
    if !code.contains("mainImage") {
        return Err(permanent("this is not a Shadertoy shader: it has no mainImage function"));
    }
    let defines: String =
        controls.iter().enumerate().map(|(index, control)| define(index, control)).collect();
    let before = format!("{PRELUDE}{defines}");
    let full = format!("{before}{}\n{main}", recipe.code);
    // Describes a mistake by its place in the user's file.
    let mistake = |message: String, line: Option<u32>| {
        let line = line.and_then(|line| line.checked_sub(before.lines().count() as u32));
        match line.filter(|line| (1..=recipe.code.lines().count() as u32).contains(line)) {
            Some(line) => permanent(format!("line {line}: {message}")),
            None => permanent(message),
        }
    };
    let module = glsl::Frontend::default()
        .parse(&glsl::Options::from(ShaderStage::Fragment), &full)
        .map_err(|problems| match problems.errors.first() {
            Some(first) => {
                let line = first.location(&full).map(|place| place.line_number);
                mistake(first.kind.to_string(), line)
            }
            None => permanent("the shader could not be read"),
        })?;
    // The same numbers mean different things to textures, samplers and buffers in Direct3D 11.
    let info = valid::Validator::new(
        valid::ValidationFlags::all() - valid::ValidationFlags::BINDINGS,
        valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|problem| {
        let line = problem.location(&full).map(|place| place.line_number);
        let problem = problem.into_inner();
        // The outer error only says "entry point is invalid"; the innermost one says why.
        let mut cause: &dyn std::error::Error = &problem;
        while let Some(inner) = cause.source() {
            cause = inner;
        }
        mistake(cause.to_string(), line)
    })?;

    let options = hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_0,
        fake_missing_bindings: true,
        force_loop_bounding: false,
        ..Default::default()
    };
    let pipeline = hlsl::PipelineOptions::default();
    let mut text = String::new();
    let reflection = hlsl::Writer::new(&mut text, &options, &pipeline)
        .write(&module, &info, None)
        .map_err(|error| permanent(format!("this shader uses something unsupported: {error}")))?;
    let entry = reflection.entry_point_names.into_iter().next().context("no entry point")??;
    Ok((plain_samplers(&text), entry))
}

/// Naga looks up samplers in a table that only exists in Direct3D 12. Gives each its own number.
fn plain_samplers(hlsl: &str) -> String {
    let mut result = String::with_capacity(hlsl.len());
    for line in hlsl.lines() {
        let is_table = ["SamplerState nagaSamplerHeap", "SamplerComparisonState nagaComparison"];
        if is_table.iter().any(|start| line.starts_with(start))
            || line.starts_with("StructuredBuffer<uint> nagaGroup0SamplerIndexArray")
        {
            continue;
        }
        let sampler = line.strip_prefix("static const SamplerState ").and_then(|rest| {
            let (name, index) =
                rest.split_once(" = nagaSamplerHeap[nagaGroup0SamplerIndexArray[")?;
            Some(format!("SamplerState {name} : register(s{});", index.split_once(']')?.0))
        });
        result.push_str(sampler.as_deref().unwrap_or(line));
        result.push('\n');
    }
    result
}

fn compile(source: &str, entry: &str, target: PCSTR) -> Result<Vec<u8>> {
    let entry = std::ffi::CString::new(entry)?;
    let (mut code, mut errors) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr() as _,
            source.len(),
            None,
            None,
            None,
            PCSTR(entry.as_ptr() as _),
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    let bytes = |blob: &ID3DBlob| unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
            .to_vec()
    };
    if let Err(error) = result {
        let details = errors.as_ref().map(bytes).unwrap_or_default();
        return Err(permanent(format!("{error} {}", String::from_utf8_lossy(&details))));
    }
    Ok(bytes(code.as_ref().context("the shader compiler returned nothing")?))
}

/// Something a pass reads from.
enum Input {
    Picture {
        view: ID3D11ShaderResourceView,
        size: (u32, u32),
    },
    /// The latest picture of this pass, or the previous one if it has not been drawn yet.
    Pass(usize),
    Audio,
}

struct Pass {
    pixel: ID3D11PixelShader,
    inputs: [Option<Input>; 4],
    samplers: [Option<ID3D11SamplerState>; 4],
    /// Empty for the main shader, which draws on the wallpaper itself.
    buffers: Option<Buffers>,
}

/// Two pictures that take turns, so that a pass can read what it drew before.
struct Buffers {
    targets: [Option<ID3D11RenderTargetView>; 2],
    views: [Option<ID3D11ShaderResourceView>; 2],
    latest: usize,
}

pub struct Shader {
    vertex: ID3D11VertexShader,
    constants: ID3D11Buffer,
    /// In drawing order; the main shader comes last.
    passes: Vec<Pass>,
    controls: Vec<Control>,
    values: [[f32; 4]; MAX_CONTROLS],
    sound: Option<ID3D11Texture2D>,
    sound_view: Option<ID3D11ShaderResourceView>,
    listener: Option<Listener>,
    example: bool,
    view: Option<ID3D11RenderTargetView>,
    size: (u32, u32),
    screen: Rect,
    /// Wallpaper time, which stands still while paused.
    time: f64,
    last: Option<Instant>,
    frame: i32,
}

/// Collects the passes of a shader while it is being opened.
struct Builder<'a> {
    gpu: &'a Gpu,
    size: (u32, u32),
    controls: Vec<Control>,
    /// Place of each pass file in the drawing order. Passes that are still being opened have none.
    known: Vec<(PathBuf, Option<usize>)>,
    passes: Vec<Pass>,
    /// Passes that read another one that comes later: (reader, channel, file).
    backwards: Vec<(usize, usize, PathBuf)>,
}

impl Builder<'_> {
    fn add(&mut self, path: &Path, recipe: &Recipe, is_main: bool) -> Result<usize> {
        if self.known.len() >= MAX_PASSES {
            return Err(permanent(format!("a shader can have at most {MAX_PASSES} passes")));
        }
        let entry = self.known.len();
        self.known.push((path.into(), None));
        let mut inputs = [const { None }; 4];
        let mut samplers = [const { None }; 4];
        let mut waiting = Vec::new();
        for (index, channel) in recipe.channels.iter().enumerate() {
            let Some(channel) = channel else { continue };
            samplers[index] = Some(sampler(self.gpu, channel)?);
            inputs[index] = match &channel.source {
                Source::Image(file) => Some(load_picture(self.gpu, file)?),
                Source::Audio => Some(Input::Audio),
                Source::Myself => {
                    waiting.push((index, path.to_path_buf()));
                    None
                }
                Source::Pass(file) => {
                    match self.known.iter().find(|(known, _)| known == file).map(|(_, at)| *at) {
                        Some(Some(place)) => Some(Input::Pass(place)),
                        Some(None) => {
                            waiting.push((index, file.clone()));
                            None
                        }
                        None => {
                            let name = file.file_name().unwrap_or_default().display().to_string();
                            let place = recipe::load(file)
                                .and_then(|recipe| self.add(file, &recipe, false))
                                .map_err(|error| permanent(format!("{name}: {error:#}")))?;
                            Some(Input::Pass(place))
                        }
                    }
                }
            };
        }
        let main = if is_main { MAIN } else { PASS_MAIN };
        let (hlsl, name) = translate(recipe, &self.controls, main)?;
        let code = compile(&hlsl, &name, windows::core::s!("ps_5_0"))?;
        let mut pixel = None;
        unsafe { self.gpu.device.CreatePixelShader(&code, None, Some(&mut pixel))? };
        let pixel = pixel.context("no shader")?;
        let buffers = if is_main { None } else { Some(Buffers::new(self.gpu, self.size)?) };
        let place = self.passes.len();
        self.passes.push(Pass { pixel, inputs, samplers, buffers });
        self.known[entry].1 = Some(place);
        self.backwards.extend(waiting.into_iter().map(|(index, file)| (place, index, file)));
        Ok(place)
    }
}

impl Buffers {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        let mut buffers = Self { targets: [None, None], views: [None, None], latest: 0 };
        for index in 0..2 {
            let texture = texture(gpu, size, DXGI_FORMAT_R32G32B32A32_FLOAT, bind, None)?;
            unsafe {
                let target = &mut buffers.targets[index];
                gpu.device.CreateRenderTargetView(&texture, None, Some(target))?;
                let view = &mut buffers.views[index];
                gpu.device.CreateShaderResourceView(&texture, None, Some(view))?;
                if let Some(target) = &buffers.targets[index] {
                    gpu.context.ClearRenderTargetView(target, &[0.0; 4]);
                }
            }
        }
        Ok(buffers)
    }
}

fn texture(
    gpu: &Gpu,
    size: (u32, u32),
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
    pixels: Option<&[u8]>,
) -> Result<ID3D11Texture2D> {
    // Pictures get smaller versions of themselves, or they would flicker when shrunk.
    let is_picture = format == DXGI_FORMAT_R8G8B8A8_UNORM;
    let mipmaps = if is_picture { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 };
    let description = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: if is_picture { 0 } else { 1 },
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BindFlags: bind.0 as u32,
        MiscFlags: mipmaps,
        ..Default::default()
    };
    let mut texture = None;
    unsafe {
        gpu.device.CreateTexture2D(&description, None, Some(&mut texture))?;
        let texture = texture.context("no texture")?;
        if let Some(pixels) = pixels {
            let row = pixels.len() as u32 / size.1;
            gpu.context.UpdateSubresource(&texture, 0, None, pixels.as_ptr() as _, row, 0);
        }
        Ok(texture)
    }
}

fn load_picture(gpu: &Gpu, path: &Path) -> Result<Input> {
    let name = path.file_name().unwrap_or_default().display();
    let (size, pixels) = picture::read_rgba(path).with_context(|| format!("texture {name}"))?;
    let limit = D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION;
    if size.0 > limit || size.1 > limit {
        bail!("the texture {name} is too large");
    }
    // Shaders expect the bottom row first.
    let row = size.0 as usize * 4;
    let flipped: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
    let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    let texture = texture(gpu, size, DXGI_FORMAT_R8G8B8A8_UNORM, bind, Some(&flipped))?;
    let mut view = None;
    unsafe {
        gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        let view = view.context("no texture view")?;
        gpu.context.GenerateMips(&view);
        Ok(Input::Picture { view, size })
    }
}

fn sampler(gpu: &Gpu, channel: &Channel) -> Result<ID3D11SamplerState> {
    let edge =
        if channel.repeat { D3D11_TEXTURE_ADDRESS_WRAP } else { D3D11_TEXTURE_ADDRESS_CLAMP };
    let description = D3D11_SAMPLER_DESC {
        Filter: if channel.sharp {
            D3D11_FILTER_MIN_MAG_MIP_POINT
        } else {
            D3D11_FILTER_MIN_MAG_MIP_LINEAR
        },
        AddressU: edge,
        AddressV: edge,
        AddressW: edge,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler = None;
    unsafe { gpu.device.CreateSamplerState(&description, Some(&mut sampler))? };
    sampler.context("no sampler")
}

impl Shader {
    /// `values`: what the user changed, by the name of the control.
    pub fn open(
        gpu: &Gpu,
        path: &Path,
        size: (u32, u32),
        screen: Rect,
        values: &BTreeMap<String, [f32; 4]>,
    ) -> Result<Self> {
        let recipe = recipe::load(path)?;
        let controls = recipe::controls(path)?;
        let mut builder = Builder {
            gpu,
            size,
            controls,
            known: Vec::new(),
            passes: Vec::new(),
            backwards: Vec::new(),
        };
        let main = builder.add(path, &recipe, true)?;
        let Builder { controls, known, mut passes, backwards, .. } = builder;
        for (reader, channel, file) in backwards {
            let place = known.iter().find(|(known, _)| *known == file).and_then(|(_, at)| *at);
            passes[reader].inputs[channel] = place.map(Input::Pass);
            // The main shader has no picture of its own unless something reads it.
            if place == Some(main) && passes[main].buffers.is_none() {
                return Err(permanent(
                    "the main shader cannot read itself. Move that part to a file of its own and \
                     use it with #iChannel0 \"file://buffer.glsl\"",
                ));
            }
        }
        let vertex_code = compile(VERTEX, "main", windows::core::s!("vs_5_0"))?;
        let description = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Globals>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (mut vertex, mut constants, mut sound_view) = (None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(&vertex_code, None, Some(&mut vertex))?;
            gpu.device.CreateBuffer(&description, None, Some(&mut constants))?;
        }
        let hears =
            |pass: &Pass| pass.inputs.iter().any(|input| matches!(input, Some(Input::Audio)));
        let sound = if passes.iter().any(hears) {
            let size = (audio::WIDTH as u32, 2);
            let bind = D3D11_BIND_SHADER_RESOURCE;
            let texture = texture(gpu, size, DXGI_FORMAT_R8_UNORM, bind, None)?;
            unsafe {
                gpu.device.CreateShaderResourceView(&texture, None, Some(&mut sound_view))?;
            }
            Some(texture)
        } else {
            None
        };
        let mut shader = Self {
            vertex: vertex.context("no shader")?,
            constants: constants.context("no buffer")?,
            passes,
            controls,
            values: [[0.0; 4]; MAX_CONTROLS],
            sound,
            sound_view,
            listener: None,
            example: false,
            view: None,
            size,
            screen,
            time: 0.0,
            last: None,
            frame: 0,
        };
        shader.set_values(values);
        Ok(shader)
    }

    pub fn set_values(&mut self, values: &BTreeMap<String, [f32; 4]>) {
        for (value, control) in self.values.iter_mut().zip(&self.controls) {
            *value = *values.get(&control.name).unwrap_or(&control.initial);
        }
    }

    /// Hears example music instead of the PC, for previews.
    pub fn use_example_sound(&mut self) {
        self.example = true;
    }

    /// Jumps ahead, because many shaders start out black.
    pub fn skip(&mut self, seconds: f64) {
        self.time += seconds;
    }

    /// Also stops listening, which would keep the PC awake.
    pub fn pause(&mut self) {
        self.last = None;
        self.listener = None;
    }

    pub fn draw(&mut self, gpu: &Gpu, target: &ID3D11Texture2D, speed: f64) -> Result<()> {
        let now = Instant::now();
        let delta = self.last.map_or(0.0, |last| (now - last).as_secs_f64() * speed);
        self.last = Some(now);
        self.time += delta;
        self.hear(gpu);
        let globals = self.globals(delta);
        self.frame = self.frame.wrapping_add(1);
        if self.view.is_none() {
            unsafe { gpu.device.CreateRenderTargetView(target, None, Some(&mut self.view))? };
        }
        let viewport = D3D11_VIEWPORT {
            Width: self.size.0 as f32,
            Height: self.size.1 as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let context = &gpu.context;
        unsafe {
            context.RSSetViewports(Some(&[viewport]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vertex, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
        }
        for index in 0..self.passes.len() {
            let mut globals = globals;
            let views = self.views(index, &mut globals);
            let pass = &mut self.passes[index];
            let goal = match &mut pass.buffers {
                Some(buffers) => {
                    buffers.latest = 1 - buffers.latest;
                    &buffers.targets[buffers.latest]
                }
                None => &self.view,
            };
            unsafe {
                // A picture cannot be read and drawn on at the same time, so let go of it first.
                context.PSSetShaderResources(0, Some(&[const { None }; 4]));
                context.OMSetRenderTargets(Some(std::slice::from_ref(goal)), None);
                context.PSSetShaderResources(0, Some(&views));
                context.PSSetSamplers(0, Some(&pass.samplers));
                let data = &globals as *const _ as _;
                context.UpdateSubresource(&self.constants, 0, None, data, 0, 0);
                context.PSSetShader(&pass.pixel, None);
                context.Draw(3, 0);
            }
        }
        Ok(())
    }

    fn views(&self, pass: usize, globals: &mut Globals) -> [Option<ID3D11ShaderResourceView>; 4] {
        std::array::from_fn(|channel| {
            let (view, size) = match self.passes[pass].inputs[channel].as_ref()? {
                Input::Picture { view, size } => (Some(view.clone()), *size),
                Input::Audio => (self.sound_view.clone(), (audio::WIDTH as u32, 2)),
                Input::Pass(other) => {
                    let buffers = self.passes[*other].buffers.as_ref()?;
                    (buffers.views[buffers.latest].clone(), self.size)
                }
            };
            globals.channel_resolution[channel] = [size.0 as f32, size.1 as f32, 1.0, 0.0];
            view
        })
    }

    /// Updates the sound texture. Without any speakers, it simply stays black.
    fn hear(&mut self, gpu: &Gpu) {
        let Some(texture) = &self.sound else { return };
        let show = |rows: &[u8]| unsafe {
            let row = audio::WIDTH as u32;
            gpu.context.UpdateSubresource(texture, 0, None, rows.as_ptr() as _, row, 0);
        };
        if self.example {
            return show(&audio::example());
        }
        // Trying again takes a while, so not on every frame.
        if self.listener.is_none() && self.frame % 60 == 0 {
            self.listener = Listener::new().ok();
        }
        match self.listener.as_mut().map(Listener::picture) {
            Some(Ok(rows)) => show(&rows),
            Some(Err(_)) => self.listener = None,
            None => {}
        }
    }

    fn globals(&self, delta: f64) -> Globals {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let mut cursor = POINT::default();
        let clock = unsafe {
            let _ = GetCursorPos(&mut cursor);
            GetLocalTime()
        };
        let across = (cursor.x - self.screen.left) as f32 / self.screen.width() as f32;
        let down = (cursor.y - self.screen.top) as f32 / self.screen.height() as f32;
        let seconds = clock.wHour as f32 * 3600.0
            + clock.wMinute as f32 * 60.0
            + clock.wSecond as f32
            + clock.wMilliseconds as f32 / 1000.0;
        Globals {
            resolution: [width, height, 1.0],
            time: self.time as f32,
            mouse: [
                across.clamp(0.0, 1.0) * width,
                (1.0 - down.clamp(0.0, 1.0)) * height,
                0.0,
                0.0,
            ],
            date: [clock.wYear as f32, clock.wMonth as f32 - 1.0, clock.wDay as f32, seconds],
            time_delta: delta as f32,
            frame_rate: if delta > 0.0 { (1.0 / delta) as f32 } else { 0.0 },
            frame: self.frame,
            channel_time: [self.time as f32; 4],
            controls: self.values,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(source: &str) -> Result<Vec<u8>> {
        let recipe = Recipe { code: source.into(), ..Recipe::default() };
        let (hlsl, entry) = translate(&recipe, &[], MAIN)?;
        compile(&hlsl, &entry, windows::core::s!("ps_5_0"))
    }

    #[test]
    fn bundled_wallpapers_draw_something() {
        let gpu = software();
        let screen = Rect { left: 0, top: 0, right: 64, bottom: 36 };
        for file in std::fs::read_dir("assets/wallpapers").unwrap() {
            let path = file.unwrap().path();
            if crate::config::is_part(&path) {
                continue;
            }
            let name = path.display();
            let mut shader = Shader::open(&gpu, &path, (64, 36), screen, &BTreeMap::new()).unwrap();
            let canvas = gpu.canvas((64, 36)).unwrap();
            shader.skip(10.0);
            shader.draw(&gpu, &canvas, 1.0).unwrap();
            let pixels = gpu.read(&canvas, (64, 36)).unwrap();
            let brightest = pixels.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1])).max();
            assert!(brightest > Some(10), "{name} is black");
        }
    }

    #[test]
    fn default_shadertoy_shader_compiles() {
        build(
            "void mainImage( out vec4 fragColor, in vec2 fragCoord ) {
                vec2 uv = fragCoord/iResolution.xy;
                vec3 col = 0.5 + 0.5*cos(iTime+uv.xyx+vec3(0,2,4));
                fragColor = vec4(col,1.0);
            }",
        )
        .unwrap();
    }

    #[test]
    fn every_input_is_available() {
        build(
            "void mainImage(out vec4 c, vec2 p) {
                c = iMouse + iDate + vec4(iTimeDelta, iFrameRate, float(iFrame), iResolution.z);
            }",
        )
        .unwrap();
    }

    fn error(source: &str) -> String {
        build(source).unwrap_err().to_string()
    }

    #[test]
    fn mistakes_point_to_the_line_in_the_file() {
        let unknown = "// one\nvoid mainImage(out vec4 c, vec2 p) {\n    c = vec4(nope);\n}";
        let text = error(unknown);
        assert!(text.starts_with("line 3: ") && text.contains("nope"), "{text}");
        let syntax = error("void mainImage(out vec4 c, vec2 p) {\n    c = ;\n}");
        assert!(syntax.starts_with("line 2: "), "{syntax}");
    }

    #[test]
    fn unsupported_shaders_explain_themselves() {
        assert!(
            error("void mainImage(out vec4 c, vec2 p) { c = texture(iChannel0, p); }")
                .contains("iChannel")
        );
        assert!(error("void main() {}").contains("mainImage"));
    }

    #[test]
    fn comments_do_not_count_as_features() {
        build("// no iChannel0\n/* iChannel1 */ void mainImage(out vec4 c, vec2 p) { c = vec4(1.0 / 2.0); }")
            .unwrap();
    }

    #[test]
    fn files_with_odd_bytes_can_be_read() {
        let file = crate::config::test_dir("shader").join("odd.glsl");
        std::fs::write(
            &file,
            b"\xEF\xBB\xBF// caf\xE9\nvoid mainImage(out vec4 c, vec2 p) { c = vec4(1); }",
        )
        .unwrap();
        build(&recipe::load(&file).unwrap().code).unwrap();
    }

    fn software() -> Gpu {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .unwrap();
        }
        Gpu { device: device.unwrap(), context: context.unwrap() }
    }

    /// Draws frames with the software renderer and returns the last one's pixels as
    /// [blue, green, red, alpha]. The first file is the shader itself.
    fn render(
        files: &[(&str, &str)],
        size: (u32, u32),
        frames: usize,
        values: &[(&str, [f32; 4])],
    ) -> Vec<[u8; 4]> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let folder = crate::config::test_dir(&format!("render-{number}"));
        for (name, text) in files {
            std::fs::write(folder.join(name), text).unwrap();
        }
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, Default::default());
        }
        // A picture of two by two: red and green above, blue and white below.
        let picture = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
        picture::save_bitmap(&folder.join("four.bmp"), &picture, (2, 2)).unwrap();
        let gpu = software();
        let screen = Rect { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
        let values = values.iter().map(|(name, value)| (name.to_string(), *value)).collect();
        let path = folder.join(files[0].0);
        let mut shader = Shader::open(&gpu, &path, size, screen, &values).unwrap();
        let canvas = gpu.canvas(size).unwrap();
        for _ in 0..frames {
            shader.draw(&gpu, &canvas, 1.0).unwrap();
        }
        gpu.read(&canvas, size).unwrap().as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn textures_are_the_right_way_up() {
        let source = "#iChannel0 \"file://four.bmp\"
            #iChannel0::MagFilter \"Nearest\"
            void mainImage(out vec4 c, vec2 p) { c = texture(iChannel0, p / iResolution.xy); }";
        let pixels = render(&[("a.glsl", source)], (2, 2), 1, &[]);
        let expected = [[0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255], [255, 255, 255, 255]];
        assert_eq!(pixels, expected);
    }

    #[test]
    fn passes_remember_the_previous_frame() {
        // Counts frames in a buffer: 5 of them, in steps of a tenth.
        let main = "#iChannel1 \"file://count.glsl\"
            void mainImage(out vec4 c, vec2 p) { c = texelFetch(iChannel1, ivec2(p), 0) / 10.0; }";
        let count = "#iChannel0 \"self\"
            void mainImage(out vec4 c, vec2 p) {
                c = texelFetch(iChannel0, ivec2(p), 0) + vec4(1.0, p.y, 0.0, 1.0);
            }";
        let pixels = render(&[("a.glsl", main), ("count.glsl", count)], (1, 2), 5, &[]);
        assert_eq!(
            pixels,
            [[0, 191, 128, 255], [0, 64, 128, 255]].map(|p: [u8; 4]| {
                // The upper row has p.y = 1.5, the lower one 0.5: 0.75 and 0.25 after five frames.
                p
            })
        );
    }

    #[test]
    fn passes_can_read_each_other() {
        let main = "#iChannel0 \"file://b.glsl\"
            void mainImage(out vec4 c, vec2 p) { c = texture(iChannel0, vec2(0.5)) / 10.0; }";
        let one = "#iChannel0 \"file://c.glsl\"
            void mainImage(out vec4 c, vec2 p) { c = texture(iChannel0, vec2(0.5)) + 1.0; }";
        let two = "#iChannel0 \"file://b.glsl\"
            void mainImage(out vec4 c, vec2 p) { c = texture(iChannel0, vec2(0.5)) + 1.0; }";
        let files = [("a.glsl", main), ("b.glsl", one), ("c.glsl", two)];
        let pixels = render(&files, (1, 1), 2, &[]);
        assert_eq!(pixels[0], [102, 102, 102, 255], "two rounds of two");
    }

    #[test]
    fn controls_reach_the_shader() {
        let source = "#iUniform float Red = 0.0 in { 0.0, 1.0 }
            #iUniform bool Green = true
            #iUniform color3 Tint = color3(0.0, 0.0, 1.0)
            void mainImage(out vec4 c, vec2 p) { c = vec4(Red, Green ? 1.0 : 0.0, Tint.b, 1.0); }";
        let pixels = render(&[("a.glsl", source)], (1, 1), 1, &[("Red", [1.0, 0.0, 0.0, 0.0])]);
        assert_eq!(pixels[0], [255, 255, 255, 255]);
    }

    #[test]
    fn draws_every_pixel_the_right_way_up() {
        // Red grows to the right, green grows upwards, blue proves that the last input arrives.
        let source = "void mainImage(out vec4 c, vec2 p) {
                c = vec4(p / iResolution.xy, iFrame == 0 && iDate.x > 2000.0 ? 1.0 : 0.0, 1.0);
            }";
        let pixels = render(&[("a.glsl", source)], (2, 2), 1, &[]);
        let (low, high) = (64, 191);
        assert_eq!(
            pixels,
            [
                [255, high, low, 255],
                [255, high, high, 255],
                [255, low, low, 255],
                [255, low, high, 255]
            ]
        );
    }
}

//! Direct3D device and the swap chain that shows a wallpaper in its window.

use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl Gpu {
    pub fn new(video: bool) -> Result<Self> {
        let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if video {
            flags |= D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        }
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context("no Direct3D 11 graphics card is available")?;
        }
        let (device, context) = (device.unwrap(), context.unwrap());
        if video {
            // The media engine uses the device from its own threads.
            let threads: ID3D11Multithread = context.cast()?;
            unsafe {
                let _ = threads.SetMultithreadProtected(true);
            }
        }
        Ok(Self { device, context })
    }

    /// Fails if the graphics card was reset or removed.
    pub fn check(&self) -> Result<()> {
        unsafe { self.device.GetDeviceRemovedReason() }.context("the graphics card was reset")
    }

    /// True if our own work made the graphics card hang.
    pub fn is_hung(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason() }
            .is_err_and(|error| error.code() == DXGI_ERROR_DEVICE_HUNG)
    }

    /// An empty picture to draw on.
    pub fn canvas(&self, size: (u32, u32)) -> Result<ID3D11Texture2D> {
        self.texture(size, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0)
    }

    fn texture(
        &self,
        size: (u32, u32),
        usage: D3D11_USAGE,
        bind: u32,
        access: u32,
    ) -> Result<ID3D11Texture2D> {
        let description = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: access,
            ..Default::default()
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&description, None, Some(&mut texture))? };
        texture.context("no texture")
    }

    /// The pixels of a canvas, in blue, green, red, alpha order.
    pub fn read(&self, canvas: &ID3D11Texture2D, size: (u32, u32)) -> Result<Vec<u8>> {
        let copy = self.texture(size, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)?;
        let row = size.0 as usize * 4;
        let mut pixels = Vec::with_capacity(row * size.1 as usize);
        unsafe {
            self.context.CopyResource(&copy, canvas);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..size.1 as usize {
                let start = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                pixels.extend_from_slice(std::slice::from_raw_parts(start, row));
            }
            self.context.Unmap(&copy, 0);
        }
        Ok(pixels)
    }

    /// Lets the driver release memory it does not need while we are paused.
    pub fn trim(&self) {
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            if let Ok(device) = self.device.cast::<IDXGIDevice3>() {
                device.Trim();
            }
        }
    }
}

pub struct Surface {
    swap_chain: IDXGISwapChain1,
    pub target: ID3D11Texture2D,
    /// Signalled when the compositor is ready for another frame.
    pub ready: HANDLE,
}

impl Surface {
    /// `size` may be smaller than the window; the compositor stretches it for free.
    pub fn new(gpu: &Gpu, window: HWND, size: (u32, u32)) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.0,
                Height: size.1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap_chain = factory
                .CreateSwapChainForHwnd(&gpu.device, window, &description, None, None)
                .context("could not create the drawing surface")?;
            let _ = factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER);
            let waitable: IDXGISwapChain2 = swap_chain.cast()?;
            waitable.SetMaximumFrameLatency(1)?;
            let ready = waitable.GetFrameLatencyWaitableObject();
            let target = swap_chain.GetBuffer(0)?;
            Ok(Self { swap_chain, target, ready })
        }
    }

    /// Shows the frame for at least `interval` screen refreshes.
    pub fn present(&self, interval: u32) -> Result<()> {
        unsafe { self.swap_chain.Present(interval, DXGI_PRESENT(0)).ok()? };
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.ready);
        }
    }
}

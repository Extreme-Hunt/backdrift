# First version

Goal: a free, open source live wallpaper app for Windows that costs as close to nothing as possible.

## Design
- Main thread: tray icon, native menu, settings, visibility checks (every 500 ms).
- One player thread per monitor: own D3D11 device, own window behind the icons, paced by the swap chain.
  Paused players block on an event and use no CPU.
- Video: Media Foundation media engine, hardware decoding, frames stay on the GPU. The swap chain is no
  bigger than the video, and the compositor stretches it.
- Shaders: Shadertoy-style GLSL -> naga -> HLSL -> D3D11, with frame rate and resolution limits.
- Pause when open windows cover the monitor, when locked, when the display is off, optionally on battery.
- Changing wallpaper starts the new player first and retires the old one after the first frame.

## Not in this version
Web wallpapers, scene editor, Workshop files, textures/multipass shaders, library window.

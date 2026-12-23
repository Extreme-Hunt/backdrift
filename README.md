# Backdrift

Lightweight live wallpapers for Windows. Free, open source, written in Rust.

![The library window with some of the built-in wallpapers](assets/library.png)

- Plays videos, images, GIFs, [Shadertoy](https://www.shadertoy.com) shaders and, optionally, web pages behind your desktop icons.
- Decodes video on the graphics card. The app itself contains no browser engine.
- Pauses when windows cover the desktop, the PC is locked, the screen is off, or a program you choose is running.
- Playlists that change every so many minutes, or with the time of day.
- A different wallpaper on each monitor, and settings for each wallpaper: size, speed, volume, frame rate.

## Install

Download one of these from the [releases page](https://github.com/Extreme-Hunt/backdrift/releases):

- **Installer**, `backdrift-<version>-windows-x64.msi`: installs for you only, without administrator rights, in `%LOCALAPPDATA%\Programs\Backdrift`. To update, run the installer of the newer version. It closes Backdrift first.
- **Portable**, `backdrift-<version>-windows-x64-portable.zip`: unpack all of it to a folder of its own and start `backdrift.exe`. Its settings and wallpapers are in the same places as with the installer.

To check a download, compare it with `SHA256SUMS.txt`, or run `gh attestation verify <file> --repo Extreme-Hunt/backdrift` with the [GitHub CLI](https://cli.github.com). That shows it was built by this project on GitHub.

The downloads are not signed, so Windows may say that it protected your PC. If you got them from the page above, choose *More info* and *Run anyway*. The app is in English only.

## Use

The library window shows your wallpapers; **Add** or drag files into it for more. Closing the window leaves the wallpaper running. Its icon near the clock opens the library again, and right-clicking it gives a short menu.

Your library is the folder `Videos\Backdrift`. Files that you put there appear by themselves. *Add > Folder...* does the same for a folder of your own, including the folders inside it, up to 5000 wallpapers. Files that you add stay where they are, and Backdrift never deletes them. *Delete* is only for files in its own folder and moves them to the Recycle Bin. On a drive without one, it deletes nothing. Deleted a built-in wallpaper? *Settings > Folders* brings it back as it was.

```
backdrift                              start and open the library
backdrift start                        start in the background
backdrift <file>                       show a wallpaper or playlist on every monitor
backdrift set <file> [--monitor <n>]   same, or on one monitor
backdrift next                         skip to the next wallpaper of a playlist
backdrift sound on | off
backdrift pause | resume | quit        control the running app
```

Commands return 0 on success. PowerShell only waits for the result with `Start-Process -Wait`.

- **Codecs:** H.264 MP4 files are the safest choice. HEVC, AV1 and VP9 (most `.webm` files) may need an extension from the Microsoft Store; the HEVC one usually costs money. Windows N editions need Microsoft's Media Feature Pack, or videos do not play at all.
- **Windows slideshow:** it waits while Backdrift covers the desktop, because its next picture would be visible for a moment. Backdrift sets its interval to 25 days and puts yours back when you quit. *Settings* has a switch for this.
- **Memory:** after a long pause, a 4K video can use more memory than before it. It does not keep growing.
- **Problems:** see `backdrift.log` and `library.log` in `%APPDATA%\backdrift`. They contain file paths, so check them before sharing.
- **Remove:** uninstall it in Windows Settings, or turn off *Start with Windows*, quit and delete the files. Your wallpapers stay in `Videos\Backdrift` and your settings in `%APPDATA%\backdrift` until you delete those folders.

## Shaders

Save the code of a Shadertoy shader as a `.glsl` file. Check its license before you share it.

Textures, extra passes and values that you can adjust in the library work the same way as in the [Shader Toy extension](https://github.com/stevensona/shader-toy) for VS Code:

```glsl
#iChannel0 "file://noise.png"         // a picture next to the shader
#iChannel1 "file://Rain.water.glsl"   // another pass, drawn first
#iChannel2 "self"                     // what this pass drew in the last frame
#iChannel3 "audio"                    // what the PC is playing
#iChannel0::WrapMode "Repeat"
#include "common.glsl"
#iUniform float Speed = 1.0 in { 0.0, 4.0 }
#iUniform color3 Sky = color3(0.1, 0.2, 0.4)
```

`int` and `bool` values work too. Name a pass after its shader, like `Rain.water.glsl` for `Rain.glsl`, to keep it out of the library. Cube maps, video textures, the keyboard, and channels passed to functions as `sampler2D` do not work.

## Web pages

These need the optional files `backdrift-web.exe` and `WebView2Loader.dll` next to `backdrift.exe`, and Microsoft Edge WebView2, which is part of Windows 11. Add the `.html` file of a page to the library. A page:

- can read the files in its own folder, but nothing else on the PC;
- can use the internet, so only use pages you trust. It does not run before you add it yourself or show it on the desktop;
- cannot see what other pages saved;
- cannot open windows, start other programs, download files, or use the camera, microphone or location;
- does not react to the mouse.

A browser engine uses far more memory than the other wallpapers, about 250 MB in our test.

## Marketplaces

**Browse** shows wallpapers that other people share in marketplaces. It is empty until you add one, by web address or as a folder on your PC, or turn on Wikimedia Commons: free videos and photos from the library behind Wikipedia, without an account. Backdrift only accepts videos, images and shaders. It cannot judge what is in them, so add marketplaces you trust.

To make your own, put wallpapers in a folder and run

    backdrift pack <folder>

This writes `marketplace.json` and previews. Fill in `author` and `license` for each wallpaper, and optionally `page` (an https address) and `tags`. Run it again after every change: it keeps what you filled in. Then put the folder on any https site, for example a GitHub repository, and share its address. You can try it first by adding the folder itself.

Files may also be elsewhere, with a `url` next to their `name`, `size` and `sha256`. Other passes of a shader must be named after it, like `Rain.water.glsl`; pictures for shaders do not work here yet.

## Privacy

Backdrift has no account, statistics or advertising, and does not look for updates. It uses the internet only for **Browse**, when you open it, and web pages that you use as a wallpaper can do so themselves. As with any website, a marketplace and the sites it keeps its files on can then see your IP address, which files you load, and the version of Backdrift, with the address of this project. Wikimedia Commons also gets the words you search for there. What you type in the search field of *Library* stays on your PC.

On your PC, `%APPDATA%\backdrift` has your settings, the list of your files and marketplaces, who made your downloads, previews, and the logs.

## Themes

*Settings > Theme* has a few. *New theme* starts with the colours you have now, and lets you make your own from three colours and save it under a name; you can change and delete those later. They are saved in `%APPDATA%\backdrift\theme.json`.

## Build

```
rustup toolchain install stable-x86_64-pc-windows-gnu --component clippy,rustfmt
rustup override set stable-x86_64-pc-windows-gnu
cargo build --release --workspace
```

The first two lines choose the Rust GNU toolchain, only for this folder. It also needs `windres` on PATH, for example from MSYS2. Visual Studio is not needed. To try web pages, also copy `WebView2Loader.dll` from the `webview2-com-sys` library.

[docs/release.md](docs/release.md) explains how the downloads are made. To work on it without touching your own settings and wallpapers, set `BACKDRIFT_DIR` to an empty folder. That copy runs next to the installed one and cannot start with Windows.

```
$env:BACKDRIFT_DIR = "C:\Temp\backdrift-test"
cargo run --release
cargo test --workspace
cargo clippy --workspace --all-targets
```

## Status

Early version, x64 only. Developed on Windows 11 with one monitor. Several monitors, Windows 10 and older versions of Windows 11 have not been tested yet.

## License

[MIT](LICENSE). The downloads contain the licenses of the libraries used. Backdrift has nothing to do with Shadertoy, Wikimedia or Microsoft.

# Todo
Active plan: [Roadmap](plans/2026-12-22-roadmap.md)
Done: [First version](plans/2026-12-22-first-version.md), [Review fixes](plans/2026-12-22-review-fixes.md)
- [x] Videos, images, GIFs, shaders; settings per wallpaper; playlists; rules per app
- [x] Library window
- [x] Shader textures, passes, sound input, adjustable values
- [x] Web pages as an optional add-on
- [x] Zip, installer, license notices
- [x] Add whole folders, delete from the library
- [x] [Marketplaces, themes, new shaders](plans/2026-12-22-marketplaces-themes.md), library in Videos
- [x] [Built-in wallpapers, Windows slideshow, three 2D shaders, UI review](plans/2026-12-22-built-in-and-review.md)
- [x] [Fixes after the second review](plans/2026-12-22-review-round-two.md)
- [ ] [Wikimedia Commons](plans/2026-12-22-wikimedia-commons.md): built. Test video downloads once the project is public, because Wikimedia wants a contact address
- [ ] Marketplaces later: web pages, updates of downloaded wallpapers
- [x] [Installer (.msi), portable zip and releases like ReasonCraft](plans/2026-12-23-packaging.md)
- [ ] Make the first release: [how](release.md)
- [ ] [A separate player, and one place for desktop situations](plans/2026-12-24-separate-player.md): waiting for approval
- [ ] Shared decoder for monitors with the same video (needs a second monitor)
- [ ] Test several monitors, Windows 10, above 60 Hz, HDR video, a real Explorer restart, lock, battery
- [ ] Try the library with a real screen reader

## Review
Checked in the running app on one 5120x1440 monitor at 60 Hz:
- Colours, sizes and rotation of all kinds; frame pacing of videos; video from both graphics and normal memory.
- Pausing when covered and for a chosen program, by counting processor cycles.
- Web pages by colours on the real screen: shown, still while paused, moving again, gone after quitting. Popups, other files, location and leaving the page are blocked.
- WebView2 sometimes needs seconds to start (seen: up to 10 s). The old wallpaper stays until the page is ready.
- Adding a folder and a file through Windows' own dialog (in a test copy, because another program replaces it on the test PC), 3000 pictures, a file that arrives later, deleting a playing video and a shader with its parts.
- Second review: a damaged `library.json`, a broken video, a web page before and after choosing it, a download with its maker, moving through the window with the Tab key, deleting with and without a Recycle Bin (`subst` drive). Not tested: badges with several monitors, new fonts with real Thai or Hindi names, a driver update while a picture is up, the new GitHub workflow.
- The slideshow of Windows waits while a wallpaper is up. Tested with the installed app: held, still held after a crash, another interval chosen meanwhile, and the interval of the user back after quitting.

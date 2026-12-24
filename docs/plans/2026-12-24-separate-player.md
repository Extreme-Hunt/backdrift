# A separate player, and one place for desktop situations
Status: waiting for approval. For the version after 0.1.0.

## Why
- Players are threads of the app near the clock. A crash in a video decoder or graphics driver takes everything down, and the slideshow of Windows stays on hold until the app runs again.
- What to do when the desktop is covered, the PC is locked, or no wallpaper is on is spread over `app.rs`, `watch.rs` and `slideshow.rs`. The missing fade of the slideshow came from that.

## Part 1: situations in one place
Goes first: it is small, and makes part 2 safer.
- New `src/situation.rs`, plain logic without Windows calls. In: per monitor whether a wallpaper is up and how much of it is visible; away, paused, battery, chosen program, settings. Out: per monitor whether it plays; whether the slideshow waits; whether new slides are pushed to the back; the status text.
- `App::update_playback`, `update_slideshow` and `status` only carry out the result.
- Test: a table with every combination that matters, including "no wallpaper".

## Part 2: each wallpaper in its own process
- `backdrift.exe --play` runs one wallpaper on one monitor. The same program, so there is no extra file to install. Web pages already work like this (`src/web.rs`).
- `Options`, `Command` and `Event` stay as they are, and travel as lines of JSON over standard input and output. The end of the input means stop.
- `Player` in the app keeps its functions (`start`, `send`, `stop`), so `slot.rs` with its retries hardly changes.
- The job object of `web.rs` moves to its own module: no player stays behind when the app ends.
- A player that crashes counts as a failure. During its first 5 seconds the wallpaper is blocked at once, as now; later it is tried again with the existing delays. The others keep playing.
- `guard.rs` stays: a bad shader can also freeze the whole PC, and then only a file remembers it.
- `backdrift-web.exe` is started by the app itself, not by a player, so there is one process less.

## Checks
- Before and after, with the same video, shader and picture: memory, processor, time until the first frame, frame pacing. More than 15 MB extra per wallpaper, or measurably more processor use while playing: stop and discuss.
- In a test copy: end a player by force while playing and while starting, end the app by force, a damaged video, a shader that hangs the graphics card, Explorer restart, quit, `setup close`.
- `packaging/try.ps1` also ends a player by force on GitHub's PC, and expects the wallpaper to come back.

## Not solved
- If the app near the clock itself is ended by force, the slideshow stays on hold until the next start, as now. That should become rare, because nothing risky runs there any more.
- One decoder for the same video on several monitors is not part of this. It would need one player for several monitors, which this set-up still allows.

# Review fixes

## Reliability
- `slot.rs`: plain logic for replacing, failing and retrying a wallpaper, tested without a desktop.
  Temporary failures retry after 1, 5, then every 30 seconds. Broken files do not retry.
- `guard.rs`: a marker names wallpapers that have not yet run for 5 seconds. If it is still there at
  the next start, they crashed the app and stay blocked until the user picks them again.
- Shader threads get a large stack; panics and endless starts are reported as failures.
- Settings: accept a BOM, set a damaged file aside and continue, flush before replacing.
- Monitors are identified by device path. A pick changes one monitor only.
- A monitor change restarts only the monitors that changed.
- One monitor per video plays sound.

## User experience
- Starting the app again opens the menu; the first run explains where it is.
- Shader errors name the right line. The tooltip says why playback is paused.
- Unique menu shortcuts. Failed commands print an error and return a failure code.
- Size-limited log file.

## Performance
- High-resolution timer for video frames and for shaders above 120 Hz.
- A video that stays paused for 30 seconds is closed and later resumes where it was.

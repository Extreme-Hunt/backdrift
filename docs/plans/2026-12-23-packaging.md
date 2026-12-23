# Packaging like ReasonCraft
Goal: downloads made, checked and drafted the same way as ReasonCraft 0.2.1.

Taken over: MSI with WiX 5.0.2 (pinned by checksum), portable zip, names, `release` branch with a draft, trials, install test on a clean PC, build provenance, changelog, release guide.

Left out: Linux and macOS (Backdrift is for Windows only), x86 and ARM (nothing to test them on), signing and its separate jobs (there is no certificate), installing for all users (settings and starting with Windows are per user).

Different: Backdrift is always running, so the app closes itself for the installer (`src/setup.rs`), and the test updates and removes a running copy. The NSIS installer is gone; it was never published.

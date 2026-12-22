# Marketplaces, themes, new shaders

## Marketplaces
- A marketplace is a `marketplace.json` with files next to it: on any https address, or in a folder (to try your own).
- `src/net.rs`: downloads with WinHTTP, so no new libraries. Only https, or http on this PC for testing.
- `src/market.rs`: reads and checks lists, downloads, and `backdrift pack <folder>` to make a list.
- Library window: a Browse tab. Nothing is contacted before it is opened.
- The starter gallery is the folder `gallery/`, installed next to the program. Later it can move to a repository.

Safety: only videos, images and shaders; plain file names only; size limits; SHA-256 must match; files are complete
before they enter the library; previews are decoded in the separate preview process. Web pages are left out.

## Themes
- Three colours (background, accent, text) and corners. Everything else is derived, with a minimum contrast.
- Presets, "Like Windows" (light or dark), and one of your own. Saved in `theme.json`.

## Shaders
Original work, MIT. The adventure ones only borrow the chunky look of old games: no names, logos or artwork.

## Later
Wikimedia Commons, web pages, updates of downloaded wallpapers.

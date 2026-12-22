# Wikimedia Commons in Browse
Free videos and photos without an account, next to the marketplaces that people add themselves.

- Off until the user turns it on. Saved as the marketplace `commons.wikimedia.org`.
- Without search words: topics, which are collections that people on Commons keep. These load quickly. With words: Commons' own search, which is often too busy, so it is tried again a few times.
- Videos: the copy up to 1440p that Commons makes itself (webm), because the originals can be enormous or in a format that Windows does not play. Pictures: at most 3840 wide.
- Commons gives no SHA-256 for these copies. They only come from Wikimedia's own servers over https, and must be as long as the server said.
- Shows the maker, the license and the page.

`CONTACT` in `src/net.rs` is the address of the project on GitHub, which must be public. Wikimedia wants a web page or email address of the makers in the name of the app. Without it, it answers many video downloads with error 429 and "Your request does not comply with our robot policy".

Its other rules that we follow: at most two downloads at a time, standard sizes of pictures, and waiting when it asks for that.

Not built, because their rules are against it (read on 2026-12-22):
- Pexels: "You may not copy or replicate core functionality of Pexels (including making Pexels content available as a wallpaper app)."
- Pixabay: its terms name wallpapers as "Standalone" use, and forbid "a similar or competing service".

Open: Shadertoy. Its rules could not be read automatically.

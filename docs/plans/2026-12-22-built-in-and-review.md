# Built-in wallpapers, Windows slideshow, new shaders, UI review

- Our own shaders are part of the library, not a marketplace. New ones appear once after an update;
  deleted ones stay deleted until the user restores them (`src/builtin.rs`, `Config::given`).
- Browse only shows marketplaces that the user added, grouped, with an explanation when there are none.
- The slideshow of Windows puts a new picture on top of the wallpaper. React to that window at once
  instead of waiting for the next regular check (`src/watch.rs`).
- "New theme" starts from the theme in use.
- Three medieval wallpapers that are not 3D: pixel art, anime, smooth layers.
- Afterwards: review of the whole window with the flawless-ui-ux skill, and fix what it finds.

//! o2cord: its own themes, written into the themes folder at start so updates
//! bring them. One per family, colours only. Made by `tools/make-themes.mjs`.

use std::path::Path;

use phoenix_themes::{
   load_config,
   save_config,
};

const THEMES: &[(&str, &str)] = &[
   ("o2cord-retro.theme.css", include_str!("../themes/o2cord-retro.theme.css")),
   ("o2cord-vhs.theme.css", include_str!("../themes/o2cord-vhs.theme.css")),
   ("o2cord-lite.theme.css", include_str!("../themes/o2cord-lite.theme.css")),
];

/// Build 2 had a file per colour set: its name's end, the theme that holds it
/// now, that theme's setting and the option.
const MOVED: &[(&str, &str, &str, &str)] = &[
   ("retro-amber", "o2cord-retro", "profile", "Default_Amber"),
   ("retro-green", "o2cord-retro", "profile", "Monochrome_Green"),
   ("retro-apple", "o2cord-retro", "profile", "Apple_II"),
   ("retro-red", "o2cord-retro", "profile", "Red_Phosphor"),
   ("retro-blue", "o2cord-retro", "profile", "Deep_Blue"),
   ("retro-cyan", "o2cord-retro", "profile", "Neon_Cyan"),
   ("retro-plasma", "o2cord-retro", "profile", "Plasma"),
   ("retro-c64", "o2cord-retro", "profile", "Commodore_64"),
   ("retro-vga", "o2cord-retro", "profile", "IBM_VGA"),
   ("vhs-tape", "o2cord-vhs", "grade", "Home_tape"),
   ("vhs-night", "o2cord-vhs", "grade", "Night_tape"),
   ("vhs-bluescreen", "o2cord-vhs", "grade", "Blue_screen"),
   ("splatink-sisters", "o2cord-splatink", "ink", "Pink_and_lime"),
   ("splatink-orange-blue", "o2cord-splatink", "ink", "Orange_and_blue"),
   ("splatink-purple-yellow", "o2cord-splatink", "ink", "Purple_and_yellow"),
   ("splatink-teal-red", "o2cord-splatink", "ink", "Turquoise_and_red"),
];

pub fn write(home: &Path) {
   let folder = home.join("themes");
   if let Err(err) = std::fs::create_dir_all(&folder) {
      log::warn!("o2themes: {}: {err}", folder.display());
      return;
   }
   for (file, css) in THEMES {
      let path = folder.join(file);
      if std::fs::read_to_string(&path).is_ok_and(|have| have == *css) {
         continue;
      }
      if let Err(err) = std::fs::write(&path, css) {
         log::warn!("o2themes: {file}: {err}");
      }
   }
   move_old(home, &folder);
}

/// Removes build 2's files and keeps the one that was on, as a setting.
fn move_old(home: &Path, folder: &Path) {
   let settings = home.join("themes.json");
   let mut config = load_config(&settings);
   let mut moved = false;
   for (old, theme, param, option) in MOVED {
      let old = format!("o2cord-{old}.theme.css");
      let new = format!("{theme}.theme.css");
      // SplatInk is only in the folders it was put in.
      if !folder.join(&new).is_file() {
         continue;
      }
      if config.active.as_deref() == Some(old.as_str()) {
         config.settings.entry(new.clone()).or_default().insert((*param).to_owned(), (*option).into());
         config.active = Some(new);
         moved = true;
      }
      let _ = std::fs::remove_file(folder.join(old));
   }
   if moved && let Err(err) = save_config(&settings, &config) {
      log::warn!("o2themes: themes.json: {err}");
   }
}

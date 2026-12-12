//! o2cord: its own themes, written into the themes folder at start so updates bring them.
//! Colours only. Made by `tools/make-themes.mjs`.

const THEMES: &[(&str, &str)] = &[
   ("o2cord-retro-amber.theme.css", include_str!("../themes/o2cord-retro-amber.theme.css")),
   ("o2cord-retro-apple.theme.css", include_str!("../themes/o2cord-retro-apple.theme.css")),
   ("o2cord-retro-blue.theme.css", include_str!("../themes/o2cord-retro-blue.theme.css")),
   ("o2cord-retro-c64.theme.css", include_str!("../themes/o2cord-retro-c64.theme.css")),
   ("o2cord-retro-cyan.theme.css", include_str!("../themes/o2cord-retro-cyan.theme.css")),
   ("o2cord-retro-green.theme.css", include_str!("../themes/o2cord-retro-green.theme.css")),
   ("o2cord-retro-plasma.theme.css", include_str!("../themes/o2cord-retro-plasma.theme.css")),
   ("o2cord-retro-red.theme.css", include_str!("../themes/o2cord-retro-red.theme.css")),
   ("o2cord-retro-vga.theme.css", include_str!("../themes/o2cord-retro-vga.theme.css")),
   ("o2cord-vhs-bluescreen.theme.css", include_str!("../themes/o2cord-vhs-bluescreen.theme.css")),
   ("o2cord-vhs-night.theme.css", include_str!("../themes/o2cord-vhs-night.theme.css")),
   ("o2cord-vhs-tape.theme.css", include_str!("../themes/o2cord-vhs-tape.theme.css")),
];

pub fn write() {
   let folder = crate::looks::themes_dir();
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
}

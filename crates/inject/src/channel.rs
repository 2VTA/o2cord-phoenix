//! Discord's own Stable, PTB and Canary installs on Windows, shared by the
//! launcher, `crates/loader` and `crates/runtime-desktop` (which include this
//! file), so all three pick the same install and the same Sunbird home.
//!
//! Discord's updater unpacks each build into `<root>\phoenix-<version>` beside
//! `<root>\Update.exe`, and Phoenix keeps that install's data in
//! `<root>\phoenix` (it sets `LIBDISCORD_DATA_DIR` there when unset).

use std::path::{
   Path,
   PathBuf,
};

/// Prefix of the build folders Discord's updater unpacks.
const BUILD_PREFIX: &str = "phoenix-";

/// The version in a build folder's name, `phoenix-2.0.101223`.
pub fn build_version(name: &str) -> Option<Vec<u32>> {
   name
      .strip_prefix(BUILD_PREFIX)?
      .split('.')
      .map(|part| part.parse().ok())
      .collect()
}

/// The channel install holding `build` when Discord's updater manages it.
/// The versioned name and the updater beside it mark one, so a lone folder
/// named like a build is not one.
pub fn root(build: &Path) -> Option<&Path> {
   build_version(build.file_name()?.to_str()?)?;
   build
      .parent()
      .filter(|root| root.join("Update.exe").is_file())
}

/// Phoenix's data folder for `build`, the parent of Sunbird's home.
///
/// o2cord: newer builds keep it beside the install, in `<root>-PhoenixData`
/// (seen on 2.0.101493); older ones in `<root>\phoenix`. A data folder given
/// in `LIBDISCORD_DATA_DIR` wins, as it does for Discord itself.
pub fn data_dir(build: &Path) -> Option<PathBuf> {
   if let Some(dir) = std::env::var_os("LIBDISCORD_DATA_DIR").filter(|dir| !dir.is_empty()) {
      return Some(PathBuf::from(dir));
   }
   let root = root(build)?;
   let old = root.join("phoenix");
   if old.is_dir() {
      return Some(old);
   }
   let mut name = root.file_name()?.to_os_string();
   name.push("-PhoenixData");
   Some(root.with_file_name(name))
}

//! o2cord: the developer's account, which alone sees the buttons that add files
//! or switch everything at once.

const DEVELOPER: u64 = 719_085_334_989_897_750;

/// Whether to show the buttons that add, delete and switch everything: the
/// developer's account with Debug on.
pub fn shows_tools() -> bool {
   is_dev() && crate::config::load().debug_tools
}

/// Whether the account on screen is the developer's.
pub fn is_dev() -> bool {
   phoenix_runtime::account::current_user() == Some(DEVELOPER)
}

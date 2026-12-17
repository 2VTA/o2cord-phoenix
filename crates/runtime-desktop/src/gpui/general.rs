//! The General and Updater tabs: Sunbird's own switches and its update state.

use std::sync::{
   Arc,
   OnceLock,
};

use phoenix_runtime::update::{
   self,
   Channel,
};

use super::{
   Action,
   BtnSize,
   BtnVariant,
   Builder,
   ChannelStep,
   RawDiv,
   RELEASE,
};
#[cfg(any(windows, target_os = "linux"))]
use std::sync::PoisonError;
#[cfg(any(windows, target_os = "linux"))]
use super::{
   DiscordStep,
   SELECT_FN_VTBL,
   UI_STATE,
   fraction,
   native_select,
   register_action,
};

pub(super) const SERVER_INVITE: &str = "https://discord.gg/f9xG4eTHb9";

pub(super) fn render_tab(b: &Builder, mut root: RawDiv) -> RawDiv {
   root = heading(b, root, "Privacy");
   root = b.push_div(root, privacy_card(b));
   root = heading(b, root, "Developer");
   root = b.push_div(root, developer_card(b));
   root = heading(b, root, "About");
   root = b.push_div(root, startup_card(b));
   root
}

/// o2cord: the Updates page.
pub(super) fn o2_updates_card(b: &Builder) -> RawDiv {
   use crate::o2update::{
      BUILD,
      Status,
      named,
   };
   let now = format!("This is {}{}.", if BUILD < 10 { "" } else { "o2cord " }, named(BUILD));
   let (title, button, variant, action) = match crate::o2update::status() {
      Status::Idle => (now, "Check for updates", BtnVariant::Primary, Action::O2CheckUpdate),
      Status::Checking => {
         ("Checking...".to_owned(), "Working...", BtnVariant::Secondary, Action::O2CheckUpdate)
      },
      Status::Current => {
         (format!("{now} It is the newest one."), "Check again", BtnVariant::Secondary, Action::O2CheckUpdate)
      },
      Status::Available(release) => {
         (
            format!("o2cord {} is out. {}", named(release.build), release.notes),
            "Update now",
            BtnVariant::Primary,
            Action::O2InstallUpdate,
         )
      },
      Status::Installing => {
         ("Downloading and checking...".to_owned(), "Working...", BtnVariant::Secondary, Action::O2CheckUpdate)
      },
      Status::Ready(build) => {
         (
            format!("o2cord {} is installed. Restart to use it.", named(build)),
            "Restart Discord",
            BtnVariant::Primary,
            Action::O2Restart,
         )
      },
      Status::Failed(why) => (why, "Try again", BtnVariant::Primary, Action::O2CheckUpdate),
   };
   let mut card = b.card(12.0, 16.0, 8.0, 0.20);
   card = b.push_div(
      card,
      b.action_row("o2cord-updates", "o2cord Updates", &title, button, variant, BtnSize::Medium, action),
   );
   card = b.push_div(card, b.divider());
   // Always here, so a change that needs a restart never leaves you looking for one.
   card = b.push_div(
      card,
      b.action_row(
         "o2cord-restart",
         "Restart Discord",
         "Closes Discord and opens it again with o2cord. Your plugin choices are kept.",
         "Restart Discord",
         BtnVariant::Secondary,
         BtnSize::Medium,
         Action::O2Restart,
      ),
   );
   card = b.push_div(card, b.divider());
   card = b.push_div(
      card,
      b.text_block(
         "Where updates come from",
         "Only from o2cord's own releases on GitHub. Every file is checked before it is used, \
          and nothing about your account is sent.",
      ),
   );
   card
}

/// A muted heading above a card, so a long tab reads as groups.
fn heading(b: &Builder, mut root: RawDiv, title: &str) -> RawDiv {
   if let Some(label) = b.text_line_weighted(title, b.theme.muted, 13.0, Some(600.0)) {
      root = b.push_div(root, label);
   }
   root
}

/// Discord's staff switches, Sunbird's developer mode, and the runtime
/// controls.
fn developer_card(b: &Builder) -> RawDiv {
   let mut dev_card = b.card(12.0, 16.0, 8.0, 0.20);
   dev_card = b.push_div(
      dev_card,
      b.action_row(
         "sunbird-open-devtools",
         "Runtime Console & DevTools",
         &format!(
            "Evaluate JavaScript in QuickJS and view live runtime logs ({}).",
            phoenix_ui_desktop::DEVTOOLS_SHORTCUT
         ),
         "Open DevTools",
         BtnVariant::Secondary,
         BtnSize::Medium,
         Action::OpenDevTools,
      ),
   );
   dev_card = b.push_div(dev_card, b.divider());
   let (desc, button, action) = if crate::safe_mode::reason().is_some() {
      (
         "Plugins are off for this start. Restart to load them again.",
         "Restart Normally",
         Action::RestartSunbird,
      )
   } else {
      (
         "Restart Discord with every plugin off for one start, to find one that crashes or \
          freezes it. Your plugin choices are kept.",
         "Restart Without Plugins",
         Action::RestartWithoutPlugins,
      )
   };
   dev_card = b.push_div(
      dev_card,
      b.action_row(
         "sunbird-safe-mode",
         "Safe Mode",
         desc,
         button,
         BtnVariant::Secondary,
         BtnSize::Medium,
         action,
      ),
   );
   dev_card
}

/// Discord's reports, and how many were kept here since it started.
fn privacy_card(b: &Builder) -> RawDiv {
   let on = crate::config::load().no_tracking;
   let (events, lookups) = crate::no_tracking::kept();
   let mut card = b.card(12.0, 16.0, 8.0, 0.20);
   card = b.push_div(
      card,
      b.switch_row(
         "o2cord-no-tracking",
         "No Tracking",
         Some(
            "Discord's usage events, performance counters and crash reports never leave this \
             computer. Crash reports follow this switch after a restart.",
         ),
         on,
         Action::SetStartupSetting(|config, on| {
            config.no_tracking = on;
            crate::no_tracking::set(on);
         }),
      ),
   );
   if on {
      card = b.push_div(card, b.divider());
      card = b.push_div(
         card,
         b.text_block(
            &format!("{events} reports stopped"),
            &format!(
               "Since Discord started. {lookups} attempts to reach a report server were refused."
            ),
         ),
      );
   }
   card
}

/// What this is built on, the server, and what failed to hook.
fn startup_card(b: &Builder) -> RawDiv {
   let mut start_card = b.card(12.0, 16.0, 8.0, 0.20);
   start_card = b.push_div(start_card, server_row(b));
   start_card = b.push_div(start_card, b.divider());
   start_card = b.push_div(
      start_card,
      b.text_block(
         "Built on Sunbird",
         "o2cord for Phoenix is made from Sunbird, an open source project (EUPL-1.2), without \
          its servers, staff unlock or access bypass.",
      ),
   );
   let failed = crate::health::snapshot().feature_failures();
   if !failed.is_empty() {
      let names = failed
         .iter()
         .map(|patch| patch.name)
         .collect::<Vec<_>>()
         .join(", ");
      start_card = b.push_div(start_card, b.divider());
      start_card = b.push_div(
         start_card,
         b.text_block(
            "Patch Health",
            &format!(
               "Some features did not hook on this Discord build and are off: {names}. The rest \
                works."
            ),
         ),
      );
   }
   start_card
}

/// Sunbird's own update check, Discord's own update on Windows and Linux, then the
/// server invite.
pub(super) fn updater_card(b: &Builder) -> RawDiv {
   let (desc, button, variant, action) = update_state();
   let mut card = b.card(10.0, 16.0, 8.0, 0.20);
   card = b.push_div(
      card,
      b.action_row(
         "sunbird-updates",
         "o2cord Updates",
         &desc,
         button,
         variant,
         BtnSize::Medium,
         action,
      ),
   );
   card = b.push_div(b.push_div(card, b.divider()), channel_row(b));
   #[cfg(any(windows, target_os = "linux"))]
   {
      // A switch to prerelease shows its download under the switch.
      if !matches!(crate::channel_gate::gate(), crate::channel_gate::Gate::Staging(_)) {
         card = b.push_div(b.push_div(card, b.divider()), discord_row(b));
      }
      if crate::config::load().developer_mode {
         card = b.push_div(b.push_div(card, b.divider()), discord_manifest_row(b));
      }
   }
   #[cfg(target_os = "macos")]
   if let Some(row) = discord_info_row(b) {
      card = b.push_div(b.push_div(card, b.divider()), row);
   }
   card = b.push_div(b.push_div(card, b.divider()), server_row(b));
   card
}

/// The Stable/Prerelease switch. The launcher fetches the chosen channel's
/// loader when it next starts Discord, and this run keeps the channel it
/// started with until then, so a switch shows a restart. A switch to
/// prerelease waits for the Discord build prerelease needs
/// (`channel_gate`), and the switch stays off meanwhile.
fn channel_row(b: &Builder) -> RawDiv {
   use crate::channel_gate::Gate;

   let chosen = crate::config::load().channel;
   let active = update::channel();
   let gate = crate::channel_gate::gate();
   let desc = match (&gate, chosen, active) {
      (Gate::Checking, ..) => "Checking which Discord build Prerelease needs...".to_owned(),
      (_, Channel::Stable, Channel::Stable) => {
         "Get o2cord builds from the prerelease branch before they reach a release. They can \
          break: if one won't start, run o2cord's installer or launcher with --channel stable."
            .to_owned()
      },
      (_, Channel::Prerelease, Channel::Prerelease) => {
         format!(
            "On the prerelease channel (build {}). Turn this off to go back to Stable.",
            update::VERSION
         )
      },
      _ => {
         format!(
            "On {} until Discord restarts, then {}.",
            active.label(),
            chosen.label()
         )
      },
   };
   let switch = b.switch_row(
      "sunbird-prerelease",
      "Prerelease Channel",
      Some(&desc),
      chosen == Channel::Prerelease,
      Action::SetPrerelease,
   );
   let mut stack = b.v_stack(8.0);
   stack = b.push_div(stack, switch);
   stack = channel_prompt(b, stack, &gate);
   if chosen == active {
      return stack;
   }
   // A Discord staged for the switch goes in through the launcher's own
   // restart, which a stale launcher wouldn't do.
   #[cfg(any(windows, target_os = "linux"))]
   let restart = if matches!(
      crate::discord_update::state(),
      crate::discord_update::State::Ready(_)
   ) {
      Action::DiscordUpdate(DiscordStep::Restart)
   } else {
      Action::RestartSunbird
   };
   #[cfg(not(any(windows, target_os = "linux")))]
   let restart = Action::RestartSunbird;
   b.push_div(
      stack,
      b.action_row(
         "sunbird-channel-restart",
         "Restart Needed",
         &format!(
            "The launcher fetches o2cord from {} when it starts Discord again.",
            chosen.label()
         ),
         "Restart Discord",
         BtnVariant::Primary,
         BtnSize::Medium,
         restart,
      ),
   )
}

/// What a switch to prerelease waits on or found, under the switch.
fn channel_prompt(b: &Builder, mut stack: RawDiv, gate: &crate::channel_gate::Gate) -> RawDiv {
   use crate::channel_gate::Gate;

   match gate {
      Gate::Offer(pin) => {
         let (title, body) = crate::channel_gate::offer_text(pin);
         stack = b.push_div(stack, b.text_block(&title, &body));
         let mut buttons = b.h_row(8.0, false);
         buttons = b.push_button(
            buttons,
            "sunbird-channel-download",
            "Download",
            BtnVariant::Primary,
            BtnSize::Medium,
            Action::ChannelStep(ChannelStep::Download),
         );
         buttons = b.push_button(
            buttons,
            "sunbird-channel-cancel",
            "Cancel",
            BtnVariant::Secondary,
            BtnSize::Medium,
            Action::ChannelStep(ChannelStep::Cancel),
         );
         stack = b.push_div(stack, buttons);
      },
      #[cfg(any(windows, target_os = "linux"))]
      Gate::Staging(pin) => {
         let (line, fraction) =
            crate::discord_update::describe(&crate::discord_update::state());
         stack = b.push_div(
            stack,
            b.action_row(
               "sunbird-channel-staging",
               &format!("Downloading Discord {} for Prerelease", pin.version),
               &line,
               "Cancel",
               BtnVariant::Secondary,
               BtnSize::Medium,
               Action::ChannelStep(ChannelStep::Cancel),
            ),
         );
         stack = b.push_div(stack, b.progress_bar(fraction.unwrap_or(0.0)));
      },
      Gate::Refused(why) => {
         stack = b.push_div(stack, b.text_block("Channel not switched", why));
      },
      Gate::Note(note) => {
         stack = b.push_div(stack, b.text_block("Discord", note));
      },
      _ => {},
   }
   stack
}

/// Asks for explicit confirmation before enabling Sunbird Developer Mode.
pub(super) fn confirm_developer_mode() {
   use crate::modal::{
      ModalButton,
      ModalSection,
      PageModalSpec,
   };

   let page_id = Arc::new(OnceLock::<u64>::new());
   let close_id = Arc::clone(&page_id);
   let id = crate::modal::open_page(PageModalSpec {
      title:    "Enable o2cord Developer Mode?".to_owned(),
      sections: vec![
         ModalSection::Text {
            title: Some("No support while enabled".to_owned()),
            text:  "Developer Mode unlocks unsupported tools such as installing unverified or \
                    older Discord builds from manifests. Builds installed this way can break \
                    o2cord patches or crash Discord.\n\nYou will not receive support while \
                    Developer Mode is enabled."
               .to_owned(),
         },
         ModalSection::Footer(vec![ModalButton {
            label:    "Enable Developer Mode".to_owned(),
            icon:     None,
            size:     None,
            danger:   true,
            primary:  false,
            on_press: Arc::new(move || {
               if let Some(&id) = close_id.get() {
                  crate::modal::close_page(id);
               }
               crate::config::update(|config| config.developer_mode = true);
               std::thread::spawn(crate::config::save_or_report);
               log::warn!("sunbird developer mode enabled");
               crate::settings::refresh();
            }),
         }]),
      ],
      frames:   Vec::new(),
   });
   let _ = page_id.set(id);
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn run_discord_step(step: DiscordStep) {
   use crate::discord_update as discord;
   match step {
      DiscordStep::Check => discord::check(),
      DiscordStep::Download => discord::download(),
      DiscordStep::Cancel => discord::cancel(),
      DiscordStep::Restart => discord::restart(),
      DiscordStep::RefreshManifests => discord::refresh_manifests(),
      DiscordStep::SelectManifest(index) => {
         UI_STATE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .manifest_open = false;
         discord::select_manifest(index);
      },
      DiscordStep::ToggleManifestMenu => {
         let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
         ui.manifest_open = !ui.manifest_open;
         drop(ui);
         crate::settings::refresh();
      },
      DiscordStep::InstallSelected => discord::install_selected_manifest(),
      DiscordStep::CustomManifest => open_custom_manifest_prompt(),
   }
}

/// Developer-mode inline select and controls to install any Discord
/// build from live manifests or a custom channel/version.
#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_row(b: &Builder) -> RawDiv {
   use crate::discord_update::{
      self as discord,
      ManifestState,
   };

   let state = discord::manifests();
   if matches!(state, ManifestState::Unchecked) {
      discord::refresh_manifests();
   }
   let busy = discord::busy();
   let mut stack = b.v_stack(10.0);

   match state {
      ManifestState::Unchecked | ManifestState::Loading => {
         b.push_div(
            stack,
            b.action_row(
               "sunbird-discord-manifest-loading",
               "Discord Manifest Builds",
               "Fetching live Discord manifests (canary, development, ptb, stable) and o2cord's \
                pinned build...",
               "Loading...",
               BtnVariant::Secondary,
               BtnSize::Medium,
               Action::DiscordUpdate(DiscordStep::RefreshManifests),
            ),
         )
      },
      ManifestState::Loaded { catalog, selected } => {
         let desc = "Developer Mode: select any Discord build from live manifests (including \
                     downgrades and channel switches) or enter a custom channel and version.";
         stack = b.push_div(stack, b.text_block("Discord Manifest Builds", desc));
         let actions = discord_manifest_actions(b, !catalog.entries.is_empty(), busy);
         if catalog.entries.is_empty() {
            return b.push_div(stack, actions);
         }
         discord_manifest_picker(b, stack, &catalog.entries, selected, actions)
      },
   }
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_actions(b: &Builder, has_entries: bool, busy: bool) -> RawDiv {
   let mut actions = b.h_row(8.0, true);
   if has_entries {
      let install_label = if busy { "Working..." } else { "Install" };
      actions = b.push_button(
         actions,
         "sunbird-discord-manifest-install",
         install_label,
         BtnVariant::Primary,
         BtnSize::Medium,
         Action::DiscordUpdate(DiscordStep::InstallSelected),
      );
   }
   actions = b.push_button(
      actions,
      "sunbird-discord-manifest-custom",
      "Custom...",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::DiscordUpdate(DiscordStep::CustomManifest),
   );
   b.push_button(
      actions,
      "sunbird-discord-manifest-refresh",
      "Refresh",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::DiscordUpdate(DiscordStep::RefreshManifests),
   )
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_picker(
   b: &Builder,
   mut stack: RawDiv,
   entries: &[crate::discord_update::ManifestEntry],
   selected: usize,
   actions: RawDiv,
) -> RawDiv {
   let chosen = selected.min(entries.len().saturating_sub(1));
   let names: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
   let choose = register_action(Action::Choose(
      (0..entries.len())
         .map(|idx| Action::DiscordUpdate(DiscordStep::SelectManifest(idx)))
         .collect(),
   ));

   let mut controls = b.h_row(12.0, true);
   if b.sym.div_push_any.is_some()
      && let Some(mut select) = native_select(
         "sunbird-discord-manifest-select",
         &names,
         Some(chosen),
         &raw const SELECT_FN_VTBL,
         choose,
      )
   {
      let mut wrap = b.raw_div();
      b.style_div(&mut wrap, |s| s.length(s.at.size[0], fraction(0.55)));
      if b.push_any(&mut wrap, &mut select) {
         controls = b.push_div(controls, wrap);
         controls = b.push_div(controls, actions);
         return b.push_div(stack, controls);
      }
   }

   let open = UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .manifest_open;
   let labels: Vec<(&str, bool)> = names
      .iter()
      .enumerate()
      .map(|(idx, &label)| (label, idx == chosen))
      .collect();
   let current_label = names.get(chosen).copied().unwrap_or("Select build");
   let (picker, menu) = b.dropdown(current_label, open, &labels, false, |div, at| {
      let action = at.map_or(
         Action::DiscordUpdate(DiscordStep::ToggleManifestMenu),
         |idx| Action::DiscordUpdate(DiscordStep::SelectManifest(idx)),
      );
      b.clickable(div, action)
   });
   controls = b.push_div(controls, picker);
   controls = b.push_div(controls, actions);
   stack = b.push_div(stack, controls);
   if let Some(menu) = menu {
      stack = b.push_div(stack, menu);
   }
   stack
}

#[cfg(any(windows, target_os = "linux"))]
fn open_custom_manifest_prompt() {
   use crate::modal::Prompt;

   if crate::discord_update::busy() {
      phoenix_ui_desktop::toast("A Discord download is already in progress.");
      return;
   }
   let known = crate::discord_update::known_manifests();
   crate::modal::open_prompt(Prompt {
      title:     "Channel & version (e.g. canary 2.0.100809 or development 2.0.1)".to_owned(),
      on_submit: Arc::new(move |text| {
         match crate::discord_update::parse_custom_manifest(&text, &known) {
            Ok(entry) => crate::discord_update::install_manifest(entry),
            Err(err) => phoenix_ui_desktop::toast(&err),
         }
      }),
   });
}

/// Discord's own update: the pinned build, downloaded only on a press, with
/// a bar while it downloads.
#[cfg(any(windows, target_os = "linux"))]
fn discord_row(b: &Builder) -> RawDiv {
   use crate::discord_update::{
      self as discord,
      State,
   };
   let state = discord::state();
   if matches!(state, State::Unchecked) {
      discord::check();
   }
   let (line, fraction) = discord::describe(&state);
   let (label, variant, step) = match state {
      State::Unchecked | State::Checking => {
         ("Checking...", BtnVariant::Secondary, DiscordStep::Check)
      },
      State::Current => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      #[cfg(target_os = "linux")]
      State::Unmanaged => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      #[cfg(windows)]
      State::ChannelInstall => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      State::Available(_) => ("Download", BtnVariant::Primary, DiscordStep::Download),
      State::Downloading { .. } => ("Cancel", BtnVariant::Secondary, DiscordStep::Cancel),
      State::Unpacking(_) => ("Working...", BtnVariant::Secondary, DiscordStep::Check),
      State::Ready(_) => ("Restart Discord", BtnVariant::Primary, DiscordStep::Restart),
      State::Failed(_) => ("Try Again", BtnVariant::Secondary, DiscordStep::Check),
   };
   let row = b.action_row(
      "sunbird-discord-update",
      "Discord",
      &line,
      label,
      variant,
      BtnSize::Medium,
      Action::DiscordUpdate(step),
   );
   let Some(fraction) = fraction else {
      return row;
   };
   let mut stack = b.v_stack(8.0);
   stack = b.push_div(stack, row);
   b.push_div(stack, b.progress_bar(fraction))
}

/// The installed Discord and the builds Sunbird is tested with. Discord's
/// own updater keeps it current on macOS, so there is nothing to download.
#[cfg(target_os = "macos")]
fn discord_info_row(b: &Builder) -> Option<RawDiv> {
   static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

   let Some(pins) = crate::discord_pins::last() else {
      if !FETCHING.swap(true, std::sync::atomic::Ordering::Relaxed) {
         std::thread::spawn(|| {
            if crate::discord_pins::fetch().is_ok() {
               crate::settings::refresh();
            }
         });
      }
      return None;
   };
   let line = pins.summary(crate::discord_version::installed().as_deref());
   (!line.is_empty()).then(|| b.text_block("Discord", &line))
}

fn server_row(b: &Builder) -> RawDiv {
   b.action_row(
      "sunbird-join-server",
      "o2cord Discord Server",
      "Get help, report bugs, and follow new releases.",
      "Join Server",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::JoinServer,
   )
}

fn update_state() -> (String, &'static str, BtnVariant, Action) {
   let status = update::status();
   if update::busy() {
      return (
         status.unwrap_or_else(|| "Checking for updates...".to_owned()),
         "Working...",
         BtnVariant::Secondary,
         Action::CheckUpdates,
      );
   }
   if let Some(found) = update::found() {
      if let Some(version) = &found.loader
         && crate::update_is_staged(&found)
      {
         return (
            format!("o2cord {version} is ready. Restart to apply it."),
            "Restart o2cord",
            BtnVariant::Primary,
            Action::RestartSunbird,
         );
      }
      if let Some(version) = &found.loader
         && let Some(why) = crate::managed::kept(version)
         && !crate::loader_is_installed(version)
      {
         return (
            status.unwrap_or_else(|| {
               format!(
                  "o2cord {version} was installed, but the restart did not load it: {}.",
                  why.describe()
               )
            }),
            "Apply Updates",
            BtnVariant::Primary,
            Action::ApplyUpdates,
         );
      }
      if !found.plugins.is_empty() {
         let plugins = found.plugins.join(", ");
         let desc = found.loader.as_ref().map_or_else(
            || {
               development_note().map_or_else(
                  || format!("Plugin updates ready: {plugins}"),
                  |note| format!("Plugin updates ready: {plugins} · {note}"),
               )
            },
            |version| {
               let hint = if crate::loader_is_installed(version) {
                  " (restart to apply)"
               } else if crate::recovery::installs_loader() {
                  ""
               } else {
                  " (restart to update)"
               };
               format!("Plugin updates ready: {plugins} · o2cord {version} available{hint}")
            },
         );
         return (
            desc,
            "Apply Updates",
            BtnVariant::Primary,
            Action::ApplyUpdates,
         );
      }
      if let Some(version) = found.loader {
         if crate::recovery::installs_loader() {
            return (
               status.unwrap_or_else(|| format!("o2cord {version} is available.")),
               "Apply Updates",
               BtnVariant::Primary,
               Action::ApplyUpdates,
            );
         }
         return (
            format!("o2cord {version} is available — restart o2cord to update."),
            "Check for Updates",
            BtnVariant::Secondary,
            Action::CheckUpdates,
         );
      }
   }
   (
      status.unwrap_or_else(|| {
         development_note().map_or_else(
            || {
               format!(
                  "o2cord {RELEASE} is up to date (build {}).",
                  update::VERSION
               )
            },
            |note| format!("{note}. o2cord {RELEASE} (build {}).", update::VERSION),
         )
      }),
      "Check for Updates",
      BtnVariant::Secondary,
      Action::CheckUpdates,
   )
}

/// The update page's line for a development build, which never takes the
/// site's loader.
fn development_note() -> Option<String> {
   crate::managed::loader().updates().development_note()
}

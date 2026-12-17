//! o2cord: the debug o2 window, opened by its button among the title buttons.
//! It holds the developer's private plugins, what adds and deletes plugins and
//! themes, and what o2cord's own window of the name has.
//!
//! It is drawn here and not by a plugin: a plugin cannot list or switch the
//! others from inside the engine it runs in.

use std::sync::{
   Arc,
   LazyLock,
   Mutex,
   MutexGuard,
   PoisonError,
   atomic::{
      AtomicU64,
      Ordering,
   },
};

use phoenix_runtime::{
   Align,
   DialogSize,
   PageEvent,
   PageKind,
   PageNode,
   PluginInfo,
   Space,
   TextStyle,
   tried::{
      self,
      Tried,
   },
};

use crate::modal::{
   self,
   ModalSection,
   PageModalSpec,
};

const BACK: u32 = 0x0B_0B0B;
const TEXT: u32 = 0xE8_E8E8;
const DIM: u32 = 0x8A_8A8A;
const LINE: u32 = 0x33_3333;
const OVER: u32 = 0x24_2424;
const RED: u32 = 0xF2_5C5C;

/// Where Callie listens, in o2cord's own server.
const CALLIE: &str = "/channels/1538034368751083550/messages";
const ACCESS: &str =
   "https://raw.githubusercontent.com/2VTA/o2cord/main/update-package/public/debug-access.json";
const FRAMES: [(&str, &str, &str); 5] = [
   ("ink", "Ink", "ink splats burst over the card, then an edge that drips"),
   ("terminal", "Terminal", "black & white retro, running light, scan line"),
   ("chibi", "Chibi", "orange & pink glowing edge, the headphones girl"),
   ("smoke", "Smoke", "black with silver corners and rising smoke"),
   ("none", "No frame", "plain profile card"),
];
/// What can be tried: its kind, what it is called, what it does and the plugin
/// that shows it.
const TOOLS: [(&str, &str, &str, &str); 3] = [
   ("badge", "badge", "an image badge on somebody's profile, on this PC", "o2cord-badges"),
   ("nameplate", "nameplate", "a picture behind a username, on this PC", "o2cord-nameplates"),
   ("background", "ussro2", "a profile and call background, on this PC", "o2cord-banners"),
];
const TEMPLATE: &str = r#"// @title MyPlugin
// @description What it does.
// @version 0.1.0
// @author Ryder

phoenix.log.info("my-plugin is on");
phoenix.onUnload(() => phoenix.log.info("my-plugin is off"));
"#;

/// The window's name space among the pages'.
const SPACE: u64 = 1 << 30;
/// The window that is open.
static PAGE: AtomicU64 = AtomicU64::new(0);

/// What is typed and said in the window.
#[derive(Default)]
struct State {
   /// The tool that is open.
   tool:   Option<usize>,
   user:   String,
   name:   String,
   image:  String,
   plugin: String,
   theme:  String,
   hide:   String,
   grant:  String,
   /// Raised to change the fields' text, which they keep by their key.
   turn:   u32,
   /// Said under a section, by its name.
   said:   Option<(&'static str, String)>,
   access: Option<Vec<String>>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

fn state() -> MutexGuard<'static, State> {
   STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn say(section: &'static str, text: impl Into<String>) {
   state().said = Some((section, text.into()));
   refresh();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
   User,
   Name,
   Image,
   Plugin,
   Theme,
   Hide,
   Grant,
}

impl Field {
   const ALL: [Self; 7] = [
      Self::User,
      Self::Name,
      Self::Image,
      Self::Plugin,
      Self::Theme,
      Self::Hide,
      Self::Grant,
   ];

   const fn of(self, state: &mut State) -> &mut String {
      match self {
         Self::User => &mut state.user,
         Self::Name => &mut state.name,
         Self::Image => &mut state.image,
         Self::Plugin => &mut state.plugin,
         Self::Theme => &mut state.theme,
         Self::Hide => &mut state.hide,
         Self::Grant => &mut state.grant,
      }
   }

   const fn hint(self) -> &'static str {
      match self {
         Self::User | Self::Grant => "user id",
         Self::Name => "badge name",
         Self::Image => "picture link (https://...) or [file]",
         Self::Plugin => "https://.../plugin.js",
         Self::Theme => "https://.../name.theme.css",
         Self::Hide => "plugin name",
      }
   }
}

/// What a press does.
#[derive(Clone)]
enum Act {
   Switch(String),
   Tool(usize),
   MyId,
   Picture,
   Save,
   Show(usize),
   Edit(usize),
   Forget(usize),
   PluginFile,
   PluginUrl,
   PluginFolder,
   Template,
   Reload,
   Restart,
   All(bool),
   Uninstall(String),
   Hide,
   Unhide(String),
   ThemeFile,
   ThemeUrl,
   ThemeFolder,
   Theme(String, bool),
   ThemeDelete(String),
   Frame(&'static str),
   Grant,
   Revoke(String),
}

/// Opens the window, on the developer's account only.
pub fn open() {
   if !crate::o2dev::is_dev() {
      return;
   }
   state().said = None;
   PAGE.store(modal::open_page(spec()), Ordering::Release);
   std::thread::spawn(|| {
      if let Ok(body) = phoenix_runtime::fetch::get(ACCESS) {
         state().access = Some(ids(&body));
         refresh();
      }
   });
}

/// Draws the window again with what changed, when it is the one that is open.
pub fn refresh() {
   let page = PAGE.load(Ordering::Acquire);
   if page != 0 {
      modal::replace_page(page, spec());
   }
}

fn ids(body: &[u8]) -> Vec<String> {
   let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
   value["users"]
      .as_array()
      .into_iter()
      .flatten()
      .filter_map(|id| id.as_str().filter(|id| is_id(id)).map(str::to_owned))
      .collect()
}

fn is_id(text: &str) -> bool {
   (17..=20).contains(&text.len()) && text.bytes().all(|digit| digit.is_ascii_digit())
}

/// Posts `command` where Callie reads it, as the account that pressed.
fn tell_callie(command: &str) -> Result<(), String> {
   let body = serde_json::json!({ "content": command }).to_string();
   let headers = vec![("Content-Type".to_owned(), "application/json".to_owned())];
   let answer = phoenix_runtime::discord::send("POST", CALLIE, headers, body.into_bytes())
      .map_err(|err| err.to_string())?;
   if (200..300).contains(&answer.status) {
      Ok(())
   } else {
      Err(format!("HTTP {}", answer.status))
   }
}

/// Runs `act`, which may ask for a file or the network, so on a thread of its
/// own.
#[expect(clippy::too_many_lines, reason = "one arm per button")]
fn run(act: Act) {
   use phoenix_runtime as runtime;

   use crate::gpui;

   const TEST: &str = "test plugins";

   match act {
      Act::Switch(name) => {
         let on = runtime::plugins()
            .iter()
            .any(|plugin| plugin.name == name && plugin.state.is_on());
         runtime::set_enabled(&name, !on);
         refresh();
      },
      Act::Tool(tool) => {
         let mut state = state();
         state.tool = (state.tool != Some(tool)).then_some(tool);
         state.said = None;
         drop(state);
         refresh();
      },
      Act::MyId => {
         let me = runtime::account::current_user();
         let mut state = state();
         state.user = me.map(|id| id.to_string()).unwrap_or_default();
         state.turn += 1;
         drop(state);
         refresh();
      },
      Act::Picture => {
         if let Some(path) = crate::server_look::ask("Choose a picture") {
            match crate::own_pictures::keep_file(&path) {
               Ok(address) => {
                  let mut state = state();
                  state.image = address;
                  state.turn += 1;
                  drop(state);
                  say("tools", "picture chosen, press [save]");
               },
               Err(err) => say("tools", err),
            }
         }
      },
      Act::Save => save(),
      Act::Show(at) => {
         let mut kind = String::new();
         tried::change(|kept| {
            if let Some(one) = kept.tried.get_mut(at) {
               one.on = !one.on;
               kind.clone_from(&one.kind);
            }
         });
         shown_again(&kind);
      },
      Act::Edit(at) => {
         if let Some(one) = tried::kept().tried.get(at) {
            let mut state = state();
            state.tool = TOOLS.iter().position(|(kind, ..)| *kind == one.kind);
            state.user.clone_from(&one.user);
            state.name.clone_from(&one.name);
            state.image.clone_from(&one.image);
            state.turn += 1;
            drop(state);
            refresh();
         }
      },
      Act::Forget(at) => {
         let mut kind = String::new();
         tried::change(|kept| {
            if at < kept.tried.len() {
               kind = kept.tried.remove(at).kind;
            }
         });
         shown_again(&kind);
      },
      Act::PluginFile => {
         if let Some((file, bytes)) = phoenix_ui_desktop::pick_plugin_file() {
            let done = runtime::install_file(&file, bytes);
            say(
               TEST,
               done.map_or_else(|err| format!("not added: {err}"), |done| done.to_string()),
            );
            crate::settings::refresh();
         }
      },
      Act::PluginUrl => {
         let url = state().plugin.trim().to_owned();
         if !url.starts_with("https://") {
            return say(TEST, "the link must start with https://");
         }
         say(TEST, "downloading...");
         let done = runtime::install(&url);
         say(
            TEST,
            done.map_or_else(|err| format!("not added: {err}"), |done| done.to_string()),
         );
         crate::settings::refresh();
      },
      Act::PluginFolder => gpui::plugins::open_folder(),
      Act::Template => {
         if let Some(path) = crate::server_look::ask_where("my-plugin.js") {
            let done = std::fs::write(&path, TEMPLATE);
            say(
               TEST,
               done.map_or_else(
                  |err| format!("not saved: {err}"),
                  |()| format!("saved {}, edit it, then [file]", path.display()),
               ),
            );
         }
      },
      Act::Reload => {
         runtime::reload_all();
         say(TEST, "every plugin was loaded again");
      },
      Act::Restart => {
         if let Err(err) = crate::o2update::restart() {
            say(TEST, format!("couldn't restart: {err}"));
         }
      },
      Act::All(on) => {
         gpui::set_all_plugins(on);
         say("plugins", if on { "every plugin is on" } else { "every plugin is off" });
      },
      Act::Uninstall(name) => {
         let done = runtime::uninstall(&name);
         say(
            TEST,
            done.map_or_else(|err| format!("{name}: {err}"), |_| format!("{name} deleted")),
         );
         crate::settings::refresh();
      },
      Act::Hide => hide(),
      Act::Unhide(name) => {
         tried::change(|kept| kept.hidden.retain(|hidden| *hidden != name));
         say(TEST, format!("{name} is in the Plugins page again"));
         crate::settings::refresh();
      },
      Act::ThemeFile => gpui::themes::import_file(),
      Act::ThemeUrl => {
         let url = state().theme.trim().to_owned();
         gpui::themes::import_url(&url);
      },
      Act::ThemeFolder => gpui::themes::open_folder(),
      Act::Theme(file, on) => gpui::themes::toggle(file, on),
      Act::ThemeDelete(file) => gpui::themes::delete(file),
      Act::Frame(id) => {
         let command = format!("-profile-frame {id}");
         match tell_callie(&command) {
            Ok(()) => {
               tried::change(|kept| id.clone_into(&mut kept.frame));
               say("profile frame", format!("sent to Callie: {id}, everybody sees it soon"));
            },
            Err(err) => {
               say("profile frame", format!("couldn't post in #callie ({err}), send: {command}"));
            },
         }
      },
      Act::Grant => {
         let id = state().grant.trim().to_owned();
         access("add", &id);
      },
      Act::Revoke(id) => access("remove", &id),
   }
}

/// Leaves the plugin whose name is typed out of the Plugins page.
fn hide() {
   let asked = state().hide.trim().to_lowercase();
   let found = phoenix_runtime::plugins().into_iter().find(|plugin| {
      plugin.name.to_lowercase() == asked
         || plugin
            .header
            .title
            .as_ref()
            .is_some_and(|title| title.to_lowercase() == asked)
   });
   let Some(plugin) = found else {
      return say("test plugins", format!("no plugin called \"{asked}\""));
   };
   tried::change(|kept| {
      if !kept.hidden.contains(&plugin.name) {
         kept.hidden.push(plugin.name.clone());
      }
   });
   let mut state = state();
   state.hide.clear();
   state.turn += 1;
   drop(state);
   say(
      "test plugins",
      format!("{} is left out of the Plugins page on this PC", plugin.name),
   );
   crate::settings::refresh();
}

/// Asks Callie to change who else has the window.
fn access(verb: &str, id: &str) {
   if !is_id(id) {
      return say("access", "that isn't a user id (17 to 20 digits)");
   }
   let command = format!("-debug-access {verb} {id}");
   if let Err(err) = tell_callie(&command) {
      return say("access", format!("couldn't post in #callie ({err}), send: {command}"));
   }
   let mut state = state();
   let list = state.access.get_or_insert_default();
   list.retain(|known| known != id);
   if verb == "add" {
      list.push(id.to_owned());
      state.grant.clear();
      state.turn += 1;
   }
   drop(state);
   say("access", format!("sent to Callie: {verb} {id}, it counts after they restart"));
}

/// Keeps what the open tool's fields hold.
fn save() {
   let (tool, user, name, image) = {
      let state = state();
      (state.tool, state.user.trim().to_owned(), state.name.trim().to_owned(), state.image.trim().to_owned())
   };
   let Some((kind, ..)) = tool.and_then(|tool| TOOLS.get(tool)) else {
      return;
   };
   let badge = *kind == "badge";
   if !is_id(&user) {
      return say("tools", "put a user id first (17 to 20 digits)");
   }
   if !image.starts_with("https://") {
      return say("tools", "put a picture link (https://...) or press [file]");
   }
   if badge && name.is_empty() {
      return say("tools", "a badge needs a name");
   }
   let one = Tried {
      kind: (*kind).to_owned(),
      user,
      name: if badge { name } else { String::new() },
      image,
      on: true,
   };
   tried::change(|kept| {
      // Somebody has many badges, and one of the others.
      kept
         .tried
         .retain(|known| known.kind != one.kind || known.user != one.user || known.name != one.name);
      kept.tried.push(one);
   });
   let mut state = state();
   state.name.clear();
   state.image.clear();
   state.turn += 1;
   drop(state);
   shown_again(kind);
   say("tools", "saved, only this PC sees it");
}

/// Has the plugin that shows `kind` read what is tried again.
fn shown_again(kind: &str) {
   if let Some((.., plugin)) = TOOLS.iter().find(|(known, ..)| *known == kind) {
      phoenix_runtime::reload(plugin);
   }
   refresh();
}

/// The keys of what is pressed and typed in, clear of the ones counted up.
const PRESSES: u32 = 1 << 20;
const FIELDS: u32 = 1 << 24;

/// Gives every node a key of its own, and keeps what the presses do.
#[derive(Default)]
struct Keys {
   last: u32,
   acts: Vec<Act>,
}

impl Keys {
   fn node(&mut self, kind: PageKind, children: Vec<PageNode>) -> PageNode {
      self.last += 1;
      PageNode {
         key: self.last,
         kind,
         children,
      }
   }

   fn text(&mut self, text: impl Into<String>, color: u32, px: u8, bold: bool) -> PageNode {
      let kind = PageKind::Text {
         text:  text.into(),
         style: TextStyle::Mono { px, bold },
         color: Some(color),
      };
      self.node(kind, Vec::new())
   }

   fn boxed(&mut self, look: Look, children: Vec<PageNode>) -> PageNode {
      let kind = PageKind::Card {
         width:   look.width,
         height:  look.height,
         padding: look.padding,
         gap:     look.gap,
         align:   look.align,
         radius:  look.radius,
         color:   look.color,
         row:     look.row,
         press:   look.press,
         picked:  false,
         border:  look.border,
         hover:   look.hover,
         opens:   look.opens,
      };
      self.node(kind, children)
   }

   /// A line across, one pixel high.
   fn rule(&mut self) -> PageNode {
      let look = Look {
         height: Some(1),
         color: Some(LINE),
         ..Look::default()
      };
      self.boxed(look, Vec::new())
   }

   /// The key of something whose press does `act`.
   fn press(&mut self, act: Act) -> u32 {
      let key = PRESSES + u32::try_from(self.acts.len()).unwrap_or_default();
      self.acts.push(act);
      key
   }

   /// A `[word]` to press.
   fn word(&mut self, word: &str, red: bool, opens: Option<String>) -> PageNode {
      let label = self.text(format!("[{word}]"), if red { RED } else { DIM }, 11, false);
      self.boxed(
         Look {
            width: Some(0),
            padding: 3,
            radius: 3,
            press: true,
            color: Some(BACK),
            hover: Some(OVER),
            opens,
            ..Look::default()
         },
         vec![label],
      )
   }

   fn act(&mut self, word: &str, act: Act) -> PageNode {
      let red = matches!(
         act,
         Act::Forget(_) | Act::Uninstall(_) | Act::ThemeDelete(_) | Act::Revoke(_)
      );
      let mut button = self.word(word, red, None);
      button.key = self.press(act);
      button
   }

   /// The settings of plugin `name`.
   fn cfg(&mut self, name: &str) -> PageNode {
      self.word("cfg", false, Some(name.to_owned()))
   }

   fn pill(&mut self, on: bool, act: Act) -> PageNode {
      let state = self.text(if on { "ON" } else { "OFF" }, if on { BACK } else { DIM }, 11, true);
      let mut pill = self.boxed(
         Look {
            width: Some(38),
            padding: 2,
            align: Align::Center,
            radius: 3,
            color: on.then_some(TEXT),
            border: Some(if on { TEXT } else { LINE }),
            press: true,
            ..Look::default()
         },
         vec![state],
      );
      pill.key = self.press(act);
      pill
   }

   fn field(&mut self, field: Field) -> PageNode {
      let (turn, text) = {
         let mut state = state();
         (state.turn, field.of(&mut state).clone())
      };
      let kind = PageKind::Input {
         text,
         placeholder: field.hint().to_owned(),
         search: false,
         multiline: false,
         rows: None,
      };
      let mut node = self.node(kind, Vec::new());
      node.key = FIELDS + turn % 10_000 * 16 + field as u32;
      node
   }

   /// A row: what it is, what it does and what can be done with it.
   fn row(&mut self, title: &str, about: &str, buttons: Vec<PageNode>) -> PageNode {
      let mut parts = vec![self.text("$", DIM, 13, false)];
      let name = self.text(title, TEXT, 13, true);
      let about = self.text(short(about), DIM, 11, false);
      parts.push(self.boxed(Look::default(), vec![name, about]));
      parts.extend(buttons);
      let look = Look {
         padding: 9,
         ..line()
      };
      self.boxed(look, parts)
   }

   /// A row that asks for something.
   fn asks(&mut self, word: &str, field: Field, buttons: Vec<PageNode>) -> PageNode {
      let word = self.text(word, DIM, 13, false);
      let look = Look {
         width: Some(62),
         ..Look::default()
      };
      let mut parts = vec![self.text("$", DIM, 13, false), self.boxed(look, vec![word]), self.field(field)];
      parts.extend(buttons);
      let look = Look {
         padding: 9,
         ..line()
      };
      self.boxed(look, parts)
   }

   /// `[ name ]`, what there is of it, its rows and what was said last.
   fn section(&mut self, name: &'static str, count: &str, rows: Vec<PageNode>) -> PageNode {
      let label = vec![
         self.text(format!("[ {name} ]"), TEXT, 13, false),
         self.text(count, DIM, 11, false),
      ];
      let mut list = Vec::new();
      for row in rows {
         if !list.is_empty() {
            list.push(self.rule());
         }
         list.push(row);
      }
      let mut parts = vec![
         self.boxed(line(), label),
         self.boxed(
            Look {
               padding: 1,
               radius: 4,
               border: Some(LINE),
               ..Look::default()
            },
            list,
         ),
      ];
      let said = state().said.clone();
      if let Some((_, said)) = said.filter(|(section, _)| *section == name) {
         parts.push(self.text(format!("> {said}"), DIM, 11, false));
      }
      let look = Look {
         gap: Space::Sm,
         ..Look::default()
      };
      self.boxed(look, parts)
   }
}

/// A card's looks, plain unless said.
struct Look {
   width:   Option<u32>,
   height:  Option<u32>,
   padding: u32,
   gap:     Space,
   align:   Align,
   radius:  u32,
   color:   Option<u32>,
   border:  Option<u32>,
   row:     bool,
   press:   bool,
   opens:   Option<String>,
   /// Its color while pointed at.
   hover:   Option<u32>,
}

impl Default for Look {
   fn default() -> Self {
      Self {
         width:   None,
         height:  None,
         padding: 0,
         gap:     Space::None,
         align:   Align::Stretch,
         radius:  0,
         color:   None,
         border:  None,
         row:     false,
         press:   false,
         opens:   None,
         hover:   None,
      }
   }
}

fn line() -> Look {
   Look {
      row: true,
      gap: Space::Sm,
      align: Align::Center,
      ..Look::default()
   }
}

/// `text` cut to what a row holds.
fn short(text: &str) -> String {
   const LONGEST: usize = 64;
   match text.char_indices().nth(LONGEST) {
      Some((at, _)) => format!("{}…", text[..at].trim_end()),
      None => text.to_owned(),
   }
}

fn plugin_row(keys: &mut Keys, plugin: &PluginInfo, deletes: bool) -> PageNode {
   let header = &plugin.header;
   let mut buttons = vec![keys.pill(plugin.state.is_on(), Act::Switch(plugin.name.clone()))];
   if !plugin.settings.is_empty() {
      buttons.push(keys.cfg(&plugin.name));
   }
   if deletes {
      buttons.push(keys.act("del", Act::Uninstall(plugin.name.clone())));
   }
   keys.row(
      header.title.as_ref().unwrap_or(&plugin.name),
      header.description.as_deref().unwrap_or_default(),
      buttons,
   )
}

fn tools(keys: &mut Keys, plugins: &[PluginInfo]) -> PageNode {
   let mut rows = Vec::new();
   let open = state().tool;
   for (tool, (kind, name, about, _)) in TOOLS.iter().enumerate() {
      let is_open = open == Some(tool);
      let button = keys.act(if is_open { "close" } else { "open" }, Act::Tool(tool));
      rows.push(keys.row(&format!("{:02} {name}", tool + 1), about, vec![button]));
      if is_open {
         let mine = keys.act("my id", Act::MyId);
         rows.push(keys.asks("who", Field::User, vec![mine]));
         if *kind == "badge" {
            rows.push(keys.asks("name", Field::Name, Vec::new()));
         }
         let buttons = vec![keys.act("file", Act::Picture), keys.act("save", Act::Save)];
         rows.push(keys.asks("picture", Field::Image, buttons));
      }
   }
   // These two have windows of their own.
   for (number, plugin, name, about) in [
      (4, "o2cord-profiles", "profile_img", "ProfileTheme's picture and its place"),
      (5, "o2cord-boosted-servers", "role_icon", "right-click a role or a server for its picture"),
   ] {
      if plugins.iter().any(|known| known.name == plugin) {
         let button = keys.cfg(plugin);
         rows.push(keys.row(&format!("{number:02} {name}"), about, vec![button]));
      }
   }
   keys.section("tools", "", rows)
}

fn saved(keys: &mut Keys) -> PageNode {
   let kept = tried::kept().tried;
   let mut rows = Vec::new();
   for (at, one) in kept.iter().enumerate() {
      let buttons = vec![
         keys.pill(one.on, Act::Show(at)),
         keys.act("edit", Act::Edit(at)),
         keys.act("del", Act::Forget(at)),
      ];
      let title = if one.name.is_empty() { &one.user } else { &one.name };
      rows.push(keys.row(title, &format!("{} · {}", one.kind, one.user), buttons));
   }
   if rows.is_empty() {
      rows.push(keys.row("nothing saved yet", "open a tool above", Vec::new()));
   }
   keys.section("saved", &format!("{} on this PC", kept.len()), rows)
}

fn test_plugins(keys: &mut Keys, plugins: &[PluginInfo]) -> PageNode {
   let hidden = tried::kept().hidden;
   let own: Vec<&PluginInfo> = plugins
      .iter()
      .filter(|plugin| !plugin.name.starts_with("o2cord-"))
      .collect();
   let buttons = vec![
      keys.act("file", Act::PluginFile),
      keys.act("template", Act::Template),
      keys.act("folder", Act::PluginFolder),
      keys.act("reload", Act::Reload),
      keys.act("restart", Act::Restart),
   ];
   let mut rows = vec![keys.row("plugin file (.js)", "stays on this PC", buttons)];
   let add = keys.act("add", Act::PluginUrl);
   rows.push(keys.asks("link", Field::Plugin, vec![add]));
   for plugin in &own {
      rows.push(plugin_row(keys, plugin, true));
   }
   for name in &hidden {
      let button = keys.act("show", Act::Unhide(name.clone()));
      rows.push(keys.row(name, "not in the Plugins page on this PC", vec![button]));
   }
   let hide = keys.act("hide", Act::Hide);
   rows.push(keys.asks("hide", Field::Hide, vec![hide]));
   let count = format!("{} testing · {} hidden", own.len(), hidden.len());
   keys.section("test plugins", &count, rows)
}

fn themes(keys: &mut Keys) -> PageNode {
   let active = crate::looks::active_file();
   let themes = crate::gpui_theme::list(&crate::looks::themes_dir());
   let buttons = vec![
      keys.act("file", Act::ThemeFile),
      keys.act("folder", Act::ThemeFolder),
   ];
   let mut rows = vec![keys.row("theme file (.theme.css)", "stays on this PC", buttons)];
   let add = keys.act("add", Act::ThemeUrl);
   rows.push(keys.asks("link", Field::Theme, vec![add]));
   let count = format!("{} on this PC", themes.len());
   for theme in themes {
      let on = active.as_deref() == Some(theme.file.as_str());
      let mut buttons = vec![keys.pill(on, Act::Theme(theme.file.clone(), !on))];
      // o2cord's own come back with the next start, so deleting does nothing.
      if !theme.file.starts_with("o2cord-") {
         buttons.push(keys.act("del", Act::ThemeDelete(theme.file.clone())));
      }
      rows.push(keys.row(&theme.name, &theme.file, buttons));
   }
   keys.section("themes", &count, rows)
}

fn private_plugins(keys: &mut Keys, all: &[PluginInfo]) -> PageNode {
   let private: Vec<&PluginInfo> = all.iter().filter(|plugin| plugin.header.private).collect();
   let on = private.iter().filter(|plugin| plugin.state.is_on()).count();
   let buttons = vec![
      keys.act("all on", Act::All(true)),
      keys.act("all off", Act::All(false)),
   ];
   let mut rows = vec![keys.row("every plugin", "the ones in the Plugins page too", buttons)];
   for plugin in &private {
      rows.push(plugin_row(keys, plugin, false));
   }
   keys.section("plugins", &format!("{on}/{} on", private.len()), rows)
}

fn frames(keys: &mut Keys) -> PageNode {
   let worn = tried::kept().frame;
   let mut rows = Vec::new();
   for (id, name, about) in FRAMES {
      let pill = keys.pill(worn == id, Act::Frame(id));
      rows.push(keys.row(name, about, vec![pill]));
   }
   keys.section("profile frame", "everybody on the other o2cord sees it", rows)
}

fn people(keys: &mut Keys) -> PageNode {
   let granted = state().access.clone();
   let mut rows = Vec::new();
   for id in granted.iter().flatten() {
      let button = keys.act("revoke", Act::Revoke(id.clone()));
      rows.push(keys.row(id, "has debug o2", vec![button]));
   }
   let grant = keys.act("grant", Act::Grant);
   rows.push(keys.asks("grant", Field::Grant, vec![grant]));
   let count = granted.map_or_else(
      || "reading the list...".to_owned(),
      |list| format!("{} granted", list.len()),
   );
   keys.section("access", &count, rows)
}

fn spec() -> PageModalSpec {
   const HIGH: u32 = 560;

   let all = phoenix_runtime::plugins();
   let mut keys = Keys::default();

   let version = format!("{} · desktop ·", crate::o2update::named(crate::o2update::BUILD));
   let bar = vec![
      keys.text("> debug_o2", TEXT, 13, false),
      keys.text("— o2cord", DIM, 13, false),
      keys.boxed(Look::default(), Vec::new()),
      keys.text(version, DIM, 13, false),
      keys.text("online", TEXT, 13, false),
   ];
   let sections = vec![
      tools(&mut keys, &all),
      saved(&mut keys),
      private_plugins(&mut keys, &all),
      test_plugins(&mut keys, &all),
      themes(&mut keys),
      frames(&mut keys),
      people(&mut keys),
   ];
   let look = Look {
      gap: Space::Lg,
      ..Look::default()
   };
   let body = keys.boxed(look, sections);
   let scroll = PageKind::Scroll {
      max_height: Some(HIGH),
      columns:    1,
   };
   let parts = vec![keys.boxed(line(), bar), keys.rule(), keys.node(scroll, vec![body])];
   let root = keys.boxed(
      Look {
         padding: 16,
         gap: Space::Md,
         radius: 6,
         color: Some(BACK),
         border: Some(LINE),
         ..Look::default()
      },
      parts,
   );

   let acts = keys.acts;
   PageModalSpec {
      title:    "debug o2".to_owned(),
      sections: vec![
         ModalSection::Tree {
            page: SPACE,
            root,
            on_event: Arc::new(move |event| {
               match event {
                  PageEvent::Pressed(key) => {
                     let act = key.checked_sub(PRESSES).and_then(|at| acts.get(at as usize));
                     if let Some(act) = act.cloned() {
                        std::thread::spawn(move || run(act));
                     }
                  },
                  PageEvent::Typed(key, text) => {
                     let at = key.checked_sub(FIELDS).map(|at| at as usize % 16);
                     if let Some(field) = at.and_then(|at| Field::ALL.get(at)) {
                        *field.of(&mut state()) = text;
                     }
                  },
                  _ => {},
               }
            }),
         },
         ModalSection::Dialog {
            subtitle: None,
            size:     DialogSize::Large,
         },
         ModalSection::Footer(Vec::new()),
      ],
      frames:   Vec::new(),
   }
}

#[cfg(test)]
mod tests {
   use super::{
      Field,
      ids,
      is_id,
   };

   #[test]
   fn only_account_numbers_are_ids() {
      assert!(is_id("719085334989897750"));
      assert!(!is_id("1234"));
      assert!(!is_id("71908533498989775x"));
      assert_eq!(ids(br#"{ "users": ["719085334989897750", "x", 5] }"#), ["719085334989897750"]);
      assert!(ids(b"<html>").is_empty());
   }

   #[test]
   fn a_field_is_found_by_its_number() {
      for (at, field) in Field::ALL.into_iter().enumerate() {
         assert_eq!(field as usize, at);
      }
   }
}

//! o2cord: the debug o2 window, opened by its button among the title buttons.
//! It holds the developer's private plugins and looks as o2cord's own does.
//!
//! It is drawn here and not by a plugin: a plugin cannot list or switch the
//! others from inside the engine it runs in.

use std::sync::{
   Arc,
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

/// The window's name space among the pages'.
const SPACE: u64 = 1 << 30;
/// The window that is open.
static PAGE: AtomicU64 = AtomicU64::new(0);

/// Opens the window, on the developer's account only.
pub fn open() {
   if crate::o2dev::is_dev() {
      PAGE.store(modal::open_page(spec()), Ordering::Release);
   }
}

/// Draws the open window again with what changed.
fn refresh() {
   modal::replace_page(PAGE.load(Ordering::Acquire), spec());
}

/// Gives every node a key of its own.
#[derive(Default)]
struct Keys(u32);

impl Keys {
   fn node(&mut self, kind: PageKind, children: Vec<PageNode>) -> PageNode {
      self.0 += 1;
      PageNode {
         key: self.0,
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
         hover: None,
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
   const LONGEST: usize = 52;
   match text.char_indices().nth(LONGEST) {
      Some((at, _)) => format!("{}…", text[..at].trim_end()),
      None => text.to_owned(),
   }
}

/// One plugin's row: its name, what it does, its switch and its settings.
fn row(keys: &mut Keys, plugin: &PluginInfo, switch: u32) -> PageNode {
   let header = &plugin.header;
   let title = header.title.as_ref().unwrap_or(&plugin.name);
   let mut parts = vec![keys.text("$", DIM, 13, false)];
   let name = keys.text(title.clone(), TEXT, 13, true);
   let about = keys.text(short(header.description.as_deref().unwrap_or_default()), DIM, 11, false);
   parts.push(keys.boxed(Look::default(), vec![name, about]));

   let on = plugin.state.is_on();
   let state = keys.text(if on { "ON" } else { "OFF" }, if on { BACK } else { DIM }, 11, true);
   let mut pill = keys.boxed(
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
   // Presses are told apart by this key.
   pill.key = switch;
   parts.push(pill);

   if !plugin.settings.is_empty() {
      let label = keys.text("[cfg]", DIM, 11, false);
      parts.push(keys.boxed(
         Look {
            width: Some(44),
            padding: 2,
            align: Align::Center,
            radius: 3,
            press: true,
            opens: Some(plugin.name.clone()),
            ..Look::default()
         },
         vec![label],
      ));
   }
   keys.boxed(
      Look {
         padding: 9,
         gap: Space::Md,
         ..line()
      },
      parts,
   )
}

fn spec() -> PageModalSpec {
   /// The keys of the switches, clear of the ones counted up.
   const SWITCHES: u32 = 1 << 20;

   let plugins: Vec<PluginInfo> = phoenix_runtime::plugins()
      .into_iter()
      .filter(|plugin| plugin.header.private)
      .collect();
   let keys = &mut Keys::default();

   let version = format!("{} · desktop ·", env!("CARGO_PKG_VERSION"));
   let bar = vec![
      keys.text("> debug_o2", TEXT, 13, false),
      keys.text("— o2cord", DIM, 13, false),
      keys.boxed(Look::default(), Vec::new()),
      keys.text(version, DIM, 13, false),
      keys.text("online", TEXT, 13, false),
   ];
   let on = plugins.iter().filter(|plugin| plugin.state.is_on()).count();
   let label = vec![
      keys.text("[ plugins ]", DIM, 13, false),
      keys.text(format!("{on}/{} on", plugins.len()), DIM, 13, false),
   ];

   let mut rows = Vec::new();
   for (plugin, switch) in plugins.iter().zip(SWITCHES..) {
      if !rows.is_empty() {
         rows.push(keys.rule());
      }
      rows.push(row(keys, plugin, switch));
   }
   if rows.is_empty() {
      let none = keys.text("$ no private plugins on this PC", DIM, 13, false);
      rows.push(keys.boxed(Look { padding: 9, ..line() }, vec![none]));
   }

   let parts = vec![
      keys.boxed(line(), bar),
      keys.rule(),
      keys.boxed(line(), label),
      keys.boxed(
         Look {
            padding: 1,
            radius: 4,
            border: Some(LINE),
            ..Look::default()
         },
         rows,
      ),
   ];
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

   let names: Vec<String> = plugins.into_iter().map(|plugin| plugin.name).collect();
   PageModalSpec {
      title:    "debug o2".to_owned(),
      sections: vec![
         ModalSection::Tree {
            page: SPACE,
            root,
            on_event: Arc::new(move |event| {
               let PageEvent::Pressed(key) = event else {
                  return;
               };
               let Some(name) = key.checked_sub(SWITCHES).and_then(|at| names.get(at as usize))
               else {
                  return;
               };
               let on = phoenix_runtime::plugins()
                  .iter()
                  .any(|plugin| &plugin.name == name && plugin.state.is_on());
               phoenix_runtime::set_enabled(name, !on);
               refresh();
            }),
         },
         ModalSection::Dialog {
            subtitle: None,
            size:     DialogSize::Medium,
         },
         ModalSection::Footer(Vec::new()),
      ],
   }
}

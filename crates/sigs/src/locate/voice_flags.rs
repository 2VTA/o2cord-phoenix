//! o2cord: whether somebody is shown muted and deafened, to show your own
//! voice as the others see it.
//!
//! Your own flags come from this computer, whatever Discord's servers were
//! told. A channel's row reads them out of the person's voice state; a call's
//! tiles get them from one function that is handed the two.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
};

/// Bounds on the tiles' function (163 bytes on Windows x86-64).
const SIZE: std::ops::RangeInclusive<usize> = 0x80..=0x140;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VoiceFlags {
   /// `badges(out, &state, locally_muted, _) -> out`, for a channel's row.
   pub row:  usize,
   /// `flags(cx, room, room, user, muted, deafened) -> u64`, a byte each.
   pub tile: usize,
}

pub fn voice_flags(ix: &Index<'_>) -> Found<VoiceFlags> {
   if ix.isa == Isa::Aarch64 {
      return Err("arm64 not supported yet".to_owned());
   }
   let label = ix.text(b"VOICE_CHANNEL_DEAFENED");
   let mut rows = Vec::new();
   for at in ix.text(b"vu-mute") {
      for func in ix.loaders(at..at + 1).iter() {
         for callee in func.calls() {
            if ix
               .function(callee)
               .is_some_and(|callee| callee.loads().iter().any(|load| label.contains(load)))
            {
               rows.push(callee);
            }
         }
      }
   }
   rows.sort_unstable();
   rows.dedup();

   // The one small function the call in a direct message, the call in a server
   // and one more view all ask, and nothing else does.
   let calls = |suffix: &str| {
      ix.source(suffix)
         .iter()
         .flat_map(|func| func.calls())
         .collect::<std::collections::BTreeSet<_>>()
   };
   let tiles = calls("voice/dm_call.rs")
      .intersection(&calls("voice/guild_room.rs"))
      .copied()
      .filter(|&callee| {
         ix.function(callee).is_some_and(|func| {
            SIZE.contains(&func.size())
               && func.calls().len() == 2
               && ix.call_sites(callee).len() == 3
         })
      })
      .collect();
   Ok(VoiceFlags {
      row:  crate::only(rows, "voice row badges")?,
      tile: crate::only(tiles, "voice tile flags")?,
   })
}

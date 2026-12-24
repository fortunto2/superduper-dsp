//! Piano's packs in a render. `Instrument` is an index into the packs on this
//! disk; the plugin loads them on its main thread or on a thread of its own.

use super::*;
use clack_extensions::state::PluginState;

pub(crate) const INSTRUMENT: u32 = superduper_piano::P_INSTRUMENT as u32;

pub(crate) fn is(id: &CStr) -> bool {
    id.to_bytes() == b"co.superduperai.piano"
}

/// The SFZ packs the piano would see, in its own index order.
pub(crate) fn packs() -> Vec<&'static str> {
    use superduper_synth_core::sfz::load::{default_pack_root, scan_packs};
    scan_packs(&std::env::var_os("SUPERDUPER_PIANO_ROOT").map_or_else(default_pack_root, PathBuf::from))
        .into_iter()
        .map(|e| &*Box::leak(format!("{} / {}", e.pack, e.name).into_boxed_str()))
        .collect()
}

/// Ask a new Piano for the pack the config names, if it names one. As a parameter
/// index 0 says nothing: it is the default, and a new Piano opens on Salamander
/// wherever that sits. In a saved state every index means its pack.
pub(crate) fn open(plugin: &mut Plugin, opening: &ParamSet, motion: &InstrumentMotion) -> Result<(), String> {
    let Some(first) = opening.iter().rev().find(|p| p.0 == INSTRUMENT).map(|p| p.1.round()) else { return Ok(()) };
    let count = packs().len();
    let later = motion.curves.iter().filter(|(d, _)| d.id == INSTRUMENT).flat_map(|(_, points)| points).map(|p| p.1.round());
    if let Some(missing) = later.chain([first]).find(|i| *i >= count as f64) {
        return Err(format!("piano.Instrument = {missing}: there are {count} packs, counted from 0; see `--presets piano`"));
    }
    let state = serde_json::json!({ "version": 1, "params": [first], "bypass": false }).to_string();
    let mut handle = plugin.plugin_handle();
    handle.get_extension::<PluginState>()
        .is_some_and(|ext| ext.load(&mut handle, &mut state.as_bytes()).is_ok())
        .then_some(()).ok_or_else(|| format!("piano: pack {first} was refused"))
}

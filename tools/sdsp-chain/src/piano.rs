//! Piano's packs in a render. `Instrument` is an index into the packs on this
//! disk; the plugin loads them on its main thread or on a thread of its own.

use super::*;
use clack_extensions::state::PluginState;
use superduper_synth_core::sfz::load::{default_pack_root, load_instrument, scan_packs, PackEntry};
use superduper_synth_core::sfz::Instrument;

pub(crate) const INSTRUMENT: u32 = superduper_piano::P_INSTRUMENT as u32;

pub(crate) fn is(id: &CStr) -> bool {
    id.to_bytes() == b"co.superduperai.piano"
}

fn root() -> PathBuf {
    std::env::var_os("SUPERDUPER_PIANO_ROOT").map_or_else(default_pack_root, PathBuf::from)
}

/// The SFZ packs the piano would see, in its own index order.
pub(crate) fn packs() -> Vec<&'static str> {
    scan_packs(&root())
        .into_iter()
        .map(|e| &*Box::leak(format!("{} / {}", e.pack, e.name).into_boxed_str()))
        .collect()
}

/// The pack a value of `Instrument` means. The plugin keeps it as f32, where
/// 0.49999999 is already 0.5.
pub(crate) fn index(value: f64) -> f64 {
    f64::from((value as f32).round())
}

/// Ask a new Piano for the pack the config names, if it names one, and check every
/// pack the render plays (`played`: one index per block). As a parameter index 0
/// says nothing: it is the default, and a new Piano opens on Salamander wherever
/// that sits. In a saved state every index means its pack.
///
/// Returns the first pack. The plugin decodes into the same cache, so holding it
/// until the plugin has it saves the second decode.
pub(crate) fn open(plugin: &mut Plugin, opening: &ParamSet, played: impl Iterator<Item = f64>) -> Result<Instrument, String> {
    let library = scan_packs(&root());
    let named = opening.iter().rev().find(|p| p.0 == INSTRUMENT).map(|p| index(p.1));
    let Some(first) = named.or_else(|| superduper_piano::preferred_default(&library).map(|i| i as f64)) else {
        return Err(format!("piano: no SFZ pack under {}, so it would render silence", root().display()));
    };
    let checked = |i: f64| {
        let entry = library.get(i as usize).ok_or_else(|| {
            format!("piano.Instrument = {i}: there are {} packs, counted from 0; see `--presets piano`", library.len())
        })?;
        check(entry)
    };
    let opened = checked(first)?;
    let mut others: Vec<f64> = played.filter(|i| *i != first).collect();
    others.sort_by(f64::total_cmp);
    others.dedup();
    for i in others { checked(i)?; }

    let Some(index) = named else { return Ok(opened) };
    let state = serde_json::json!({ "version": 1, "params": [index], "bypass": false }).to_string();
    let mut handle = plugin.plugin_handle();
    handle.get_extension::<PluginState>()
        .is_some_and(|ext| ext.load(&mut handle, &mut state.as_bytes()).is_ok())
        .then_some(opened).ok_or_else(|| format!("piano: pack {index} was refused"))
}

/// The plugin puts a pack it cannot load into its status line and plays silence.
fn check(entry: &PackEntry) -> Result<Instrument, String> {
    let name = format!("piano pack {} / {}", entry.pack, entry.name);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let pack = load_instrument(&entry.path, threads, None).map_err(|e| format!("{name}: {e}"))?;
    if let Some(gone) = pack.missing.first() {
        let (missing, all) = (pack.missing.len(), pack.samples.len());
        if missing == all { return Err(format!("{name}: none of its {all} samples can be read, first {gone}")); }
        eprintln!("  warning: {name}: {missing} of {all} samples cannot be read and play as silence, first {gone}");
    }
    Ok(pack)
}

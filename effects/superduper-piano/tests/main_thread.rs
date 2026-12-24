//! A host's main-thread callback leaves the wanted pack loaded. sdsp-chain
//! relies on it: it moves Instrument and calls back before its first block.

use clack_extensions::params::PluginParams;
use clack_host::events::event_types::ParamValueEvent;
use clack_host::events::io::{EventBuffer, InputEvents, OutputEvents};
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::{ClapId, Cookie};
use clack_plugin::entry::SinglePluginEntry;
use std::sync::atomic::Ordering;
use superduper_piano::{SuperDuperPiano, LOADS_COMPLETED, P_INSTRUMENT};

struct Host;
struct Quiet;
impl SharedHandler<'_> for Quiet {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}
impl HostHandlers for Host {
    type Shared<'a> = Quiet;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

/// Two one-sample packs, A and B, as the library would list them.
fn two_packs() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("sdsp-piano-main-thread-{}", std::process::id()));
    let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    for pack in ["A", "B"] {
        let dir = root.join(pack);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let mut w = hound::WavWriter::create(dir.join("s.wav"), spec).expect("wav");
        for i in 0..4800 { w.write_sample(((i as f32 * 0.05).sin() * 8000.0) as i16).expect("sample"); }
        w.finalize().expect("wav header");
        std::fs::write(dir.join("t.sfz"), "<region> sample=s.wav lokey=0 hikey=127 pitch_keycenter=60\n").expect("sfz");
    }
    root
}

#[test]
fn the_main_thread_callback_returns_with_the_wanted_pack_loaded() {
    std::env::set_var("SUPERDUPER_PIANO_ROOT", two_packs());
    let entry = PluginEntry::load_from_clack::<SinglePluginEntry<SuperDuperPiano>>(c"/in/process/piano").expect("entry");
    let host = HostInfo::new("Test", "SuperDuperAI", "https://superduperai.co", "0.1").expect("host");
    let mut plugin = PluginInstance::<Host>::new(|_| Quiet, |_| (), &entry, c"co.superduperai.piano", &host).expect("instance");
    let config = PluginAudioConfiguration { sample_rate: 48_000.0, min_frames_count: 256, max_frames_count: 256 };
    let mut audio = plugin.activate(|_, _| (), config).expect("activate");
    assert_eq!(LOADS_COMPLETED.load(Ordering::SeqCst), 1, "activate loads the default pack");

    let params = plugin.plugin_handle().get_extension::<PluginParams>().expect("params");
    let mut events = EventBuffer::new();
    events.push(&ParamValueEvent::new(0, ClapId::new(P_INSTRUMENT as u32), Pckn::match_all(), 1.0, Cookie::empty()));
    let mut replies = EventBuffer::new();
    params.flush_active(&mut audio.plugin_handle(), &InputEvents::from_buffer(&events), &mut OutputEvents::from_buffer(&mut replies));
    plugin.call_on_main_thread_callback();
    assert_eq!(LOADS_COMPLETED.load(Ordering::SeqCst), 2, "the callback returned before pack 1 was loaded");
    plugin.deactivate(audio);
}

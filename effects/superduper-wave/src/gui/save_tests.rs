//! The Save button of the user-preset row, against a scratch folder.

use super::*;

/// Save "Bass", tweak it, Save under the same name: updated. Any other
/// taken name, or none loaded: refused, the file stays.
#[test]
fn saving_the_loaded_preset_again_updates_it() {
    let base = std::env::temp_dir().join(format!("sdsp-wave-save-{}", std::process::id()));
    std::fs::remove_dir_all(&base).ok();
    let repo = crate::user_extra::WaveRepo::with_base_dir(base.clone());
    let Headless(mut st) = Headless::new(crate::PluginShared::new().shared_handle());
    let mut save = |name: &str, v: f32, loaded: bool| {
        st.shared.params[0].store(v, Ordering::Relaxed);
        st.save_name_buf = name.into();
        if !loaded { st.selected_user_preset = None; }
        save_user_preset(&mut st, &repo);
        let name = superduper_synth_core::user_preset::PresetName::new(name).unwrap();
        (repo.load(&name, PARAMS.len()).unwrap().params[0], st.last_io_msg.take().unwrap().0)
    };
    let ([a, b, c], fresh) = ([300.0, 400.0, 500.0], false);
    assert_eq!(save("Pad", a, fresh).0, a);
    assert_eq!(save("Bass", a, true).0, a);
    assert_eq!(save("Bass", b, true).0, b, "the tweak is in the file");
    let (kept, msg) = save("Pad", c, true);
    assert_eq!(kept, a);
    assert!(msg.contains("already exists"), "{msg}");
    assert_eq!(save("Bass", c, fresh).0, b, "nothing loaded: refused");
    std::fs::remove_dir_all(&base).ok();
}

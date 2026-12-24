//! The user-preset row of the window, by hand: type a name, press Save.
//! Alone in its file, hence its process: the folder comes from `HOME`.

use std::sync::atomic::Ordering;

use sdsp_test_kit::window::Window;
use superduper_kubyz::{gui::Headless, PluginShared};

/// Save "Bass", tweak it, save under the same name: updated. A new window has
/// nothing loaded, so there the taken name is refused.
#[test]
fn saving_the_loaded_preset_again_updates_it() {
    let home = std::env::temp_dir().join(format!("sdsp-kubyz-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("HOME", &home);
    let shared = PluginShared::new().shared_handle();
    let save = |w: &mut dyn FnMut(&str), f1: f32| {
        shared.params[0].store(f1, Ordering::Relaxed);
        w("Bass");
        let json = std::fs::read_to_string(home.join(".superduper-dsp/kubyz/presets/Bass.json")).unwrap();
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["params"][0].as_f64().unwrap() as f32
    };
    let window = || {
        let mut gui = Headless::new(shared.clone());
        let mut w = Window::new(move |ctx| gui.draw(ctx));
        move |name: &str| {
            w.click("name"); // the empty field shows its hint
            w.type_text(name);
            w.click("Save");
        }
    };
    let mut first = window();
    assert_eq!(save(&mut first, 300.0), 300.0);
    assert_eq!(save(&mut first, 400.0), 400.0, "the tweak is in the file");
    assert_eq!(save(&mut window(), 500.0), 400.0, "nothing loaded: refused");
    std::fs::remove_dir_all(&home).ok();
}

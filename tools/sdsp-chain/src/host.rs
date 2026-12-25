//! What this program answers when a plugin talks to its host.

use std::sync::atomic::{AtomicBool, Ordering};

use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_host::prelude::*;

/// Set when the plugin asked for a call on the main thread; answered by [`serve`].
#[derive(Default)]
pub struct TS(AtomicBool);
impl SharedHandler<'_> for TS {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.0.store(true, Ordering::Release);
    }
}
impl HostLogImpl for TS {
    fn log(&self, severity: LogSeverity, msg: &str) {
        // Plugin-side warnings are worth seeing in a render log.
        if matches!(severity, LogSeverity::Error | LogSeverity::Warning) {
            eprintln!("  [plugin {severity}] {msg}");
        }
    }
}

pub struct TH;
impl HostHandlers for TH {
    type Shared<'a> = TS;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
    fn declare_extensions(b: &mut HostExtensions<Self>, _: &Self::Shared<'_>) {
        b.register::<HostLog>();
    }
}

/// Makes the main-thread call the plugin asked for, if it did.
pub fn serve(plugin: &mut PluginInstance<TH>) {
    if plugin.access_shared_handler(|h| h.0.swap(false, Ordering::AcqRel)) {
        plugin.call_on_main_thread_callback();
    }
}

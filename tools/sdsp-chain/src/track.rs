use super::*;

impl HostLogImpl for TS {
    fn log(&self, severity: LogSeverity, msg: &str) {
        // Plugin-side warnings are worth seeing in a render log.
        if matches!(severity, LogSeverity::Error | LogSeverity::Warning) {
            eprintln!("  [plugin {severity}] {msg}");
        }
    }
}
pub(super) struct TrackName(pub(super) String);
impl<'a> MainThreadHandler<'a> for TrackName {}
impl clack_extensions::track_info::HostTrackInfoImpl for TrackName {
    fn get<'a>(&'a mut self, writer: &mut clack_extensions::track_info::TrackInfoWriter<'_, 'a>) {
        if !self.0.is_empty() {
            let mut info = clack_extensions::track_info::TrackInfo::new();
            info.set_name(Some(self.0.as_bytes()));
            writer.set(&info);
        }
    }
}

fn version() -> String {
    let release = option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build");
    format!("{} {release} b{} {}", env!("CARGO_PKG_NAME"), env!("SDSP_BUILD_NUM"), env!("SDSP_BUILD_DATE"))
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        if std::env::args().len() != 2 {
            eprintln!("--version takes no other arguments");
            std::process::exit(1);
        }
        println!("{}", version());
    } else {
        sdsp_chain::cli();
    }
}

/// The exact stamp, checked where it is known; the built program's own is in tests/version.rs.
#[test]
fn the_version_is_the_build_stamp() {
    let secs: u64 = env!("SDSP_BUILD_UNIX").parse().unwrap();
    let (num, date) = superduper_dsp_sdk_build::stamp(secs);
    let release = option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build");
    assert_eq!(version(), format!("sdsp-chain {release} b{num} {date}"));
}

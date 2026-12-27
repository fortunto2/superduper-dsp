use std::process::Command;

#[test]
fn version_and_help_need_no_files() {
    let bin = env!("CARGO_BIN_EXE_sdsp-bus");
    let out = Command::new(bin).arg("--version").output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(),
        format!("sdsp-bus {} b{} {}", option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build"),
            env!("SDSP_BUILD_NUM"), env!("SDSP_BUILD_DATE")));
    let extra = Command::new(bin).args(["--version", "song.wav"]).output().unwrap();
    assert!(!extra.status.success() && extra.stdout.is_empty());
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("--version"));
}

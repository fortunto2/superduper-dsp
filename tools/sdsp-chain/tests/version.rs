use std::process::Command;

#[test]
fn version_and_help_need_no_files() {
    let bin = env!("CARGO_BIN_EXE_sdsp-chain");
    let out = Command::new(bin).arg("--version").output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(),
        format!("sdsp-chain {} b{} {}", option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build"),
            env!("SDSP_BUILD_NUM"), env!("SDSP_BUILD_DATE")));
    let extra = Command::new(bin).args(["--version", "song.wav"]).output().unwrap();
    assert!(!extra.status.success() && extra.stdout.is_empty());
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("--version"));
}

#[test]
fn subcommand_help_succeeds_and_bad_flags_still_fail() {
    let bin = env!("CARGO_BIN_EXE_sdsp-chain");
    for (cmd, error) in [("check", 1), ("clash", 1), ("verify", 3), ("opt", 1)] {
        for flag in ["--help", "-h"] {
            let out = Command::new(bin).args([cmd, flag]).output().unwrap();
            assert!(out.status.success(), "{cmd} {flag}: {out:?}");
            assert!(out.stderr.is_empty());
            assert!(String::from_utf8(out.stdout).unwrap().starts_with(&format!("Usage: sdsp-chain {cmd} ")));
        }
        for args in [vec!["--bogus"], vec!["--help", "--bogus"]] {
            let out = Command::new(bin).arg(cmd).args(args).output().unwrap();
            assert_eq!(out.status.code(), Some(error), "{cmd}");
        }
    }
}

use super::chain_bin;
use std::process::Command;

#[test]
fn version_and_help_need_no_files() {
    let bin = &chain_bin();
    let out = Command::new(bin).arg("--version").output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    // The stamp is the program's own, not this test's: the second it was built, shortly before its file was written.
    let text = String::from_utf8(out.stdout).unwrap();
    let release = option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build");
    let written = bin.metadata().unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let known = (written - 7200..=written).any(|secs| {
        let (num, date) = superduper_dsp_sdk_build::stamp(secs);
        text.trim() == format!("sdsp-chain {release} b{num} {date}")
    });
    assert!(known, "{text}: no such build in the two hours before {written}");
    let extra = Command::new(bin).args(["--version", "song.wav"]).output().unwrap();
    assert!(!extra.status.success() && extra.stdout.is_empty());
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("--version"));
}

#[test]
fn subcommand_help_succeeds_and_bad_flags_still_fail() {
    let bin = &chain_bin();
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

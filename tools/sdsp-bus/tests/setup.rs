//! `sdsp-bus setup` on a throwaway home: only installed clients are touched,
//! the user's own entries survive, a second run changes nothing, and
//! `--uninstall` takes back exactly what setup added.
use sdsp_bus::setup::{Setup, SERVER};
use std::fs;
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sdsp-setup-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn setup(home: &Path, skills: Option<PathBuf>, uninstall: bool) -> Vec<String> {
    Setup { home: home.into(), bin: "/opt/sd/bin/sdsp-bus".into(), skills, uninstall, dry_run: false }.run()
}

fn json(p: PathBuf) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn json_clients_merge_and_uninstall() {
    let home = tmp("json");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(home.join(".cursor/mcp.json"), r#"{"mcpServers":{"other":{"command":"x"}},"keep":1}"#).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap(); // Claude Code installed, no ~/.claude.json yet

    let out = setup(&home, None, false);
    assert!(out.iter().any(|l| l.starts_with("Claude Desktop: not installed")), "{out:?}");
    assert!(!home.join("Library").exists(), "a client that is not installed must not get a config");

    let cur = json(home.join(".cursor/mcp.json"));
    assert_eq!(cur["mcpServers"][SERVER]["command"], "/opt/sd/bin/sdsp-bus");
    assert_eq!(cur["mcpServers"][SERVER]["args"], serde_json::json!(["serve", "--stdio"]));
    assert_eq!(cur["mcpServers"]["other"]["command"], "x");
    assert_eq!(cur["keep"], 1);
    assert!(home.join(".cursor/mcp.json.sdsp-bak").exists());
    assert_eq!(json(home.join(".claude.json"))["mcpServers"][SERVER]["args"][0], "serve");

    let again = setup(&home, None, false);
    assert!(again.iter().any(|l| l == "Cursor: already set"), "{again:?}");

    setup(&home, None, true);
    let cur = json(home.join(".cursor/mcp.json"));
    assert!(cur["mcpServers"].get(SERVER).is_none());
    assert_eq!(cur["mcpServers"]["other"]["command"], "x");
}

#[test]
fn the_plugins_and_the_gateway_agree_on_the_home_folder() {
    assert_eq!(superduper_dsp_sdk::home_dir(), superduper_synth_core::home_dir());
    let profile = std::env::temp_dir().join("sdsp-test-profile");
    if std::env::var_os("SDSP_PROFILE_CHILD").is_some() {
        assert_eq!(superduper_dsp_sdk::home_dir(), profile);
        return;
    }
    assert!(std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_plugins_and_the_gateway_agree_on_the_home_folder"])
        .env("SDSP_PROFILE_CHILD", "1").env_remove("HOME").env("USERPROFILE", profile)
        .status().unwrap().success());
}

#[test]
fn an_unreadable_config_is_left_alone() {
    let home = tmp("utf16");
    let utf16: Vec<u8> = "{\"mcpServers\":{}}".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let bytes = [&[0xff, 0xfe][..], &utf16].concat();
    for (dir, file) in [(".cursor", "mcp.json"), (".codex", "config.toml")] {
        fs::create_dir_all(home.join(dir)).unwrap();
        fs::write(home.join(dir).join(file), &bytes).unwrap();
    }
    let out = setup(&home, None, false);
    assert_eq!(out.iter().filter(|l| l.contains("cannot be read")).count(), 2, "{out:?}");
    assert_eq!(fs::read(home.join(".cursor/mcp.json")).unwrap(), bytes);
    assert_eq!(fs::read(home.join(".codex/config.toml")).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn a_symlinked_config_stays_a_symlink() {
    let home = tmp("dotfiles");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(home.join("managed.json"), "{}").unwrap();
    std::os::unix::fs::symlink(home.join("managed.json"), home.join(".cursor/mcp.json")).unwrap();
    setup(&home, None, false);
    assert!(home.join(".cursor/mcp.json").is_symlink());
    assert_eq!(json(home.join("managed.json"))["mcpServers"][SERVER]["args"][0], "serve");

    fs::remove_file(home.join("managed.json")).unwrap();
    let out = setup(&home, None, false);
    assert!(out.iter().any(|l| l.starts_with("Cursor: write failed")), "{out:?}");
    assert!(home.join(".cursor/mcp.json").is_symlink());
}

/// `~/.claude.json` holds tokens: 0600 became 0644 up to 0.21.2.
#[cfg(unix)]
#[test]
fn a_private_config_stays_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = tmp("mode");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(home.join(".claude.json"), "{}").unwrap();
    fs::set_permissions(home.join(".claude.json"), fs::Permissions::from_mode(0o600)).unwrap();
    setup(&home, None, false);
    assert!(json(home.join(".claude.json"))["mcpServers"][SERVER].is_object());
    assert_eq!(fs::metadata(home.join(".claude.json")).unwrap().permissions().mode() & 0o777, 0o600);
}

/// Windows sets no `HOME`: setup used to stop with "no HOME" there.
#[test]
fn setup_without_home_uses_the_windows_profile() {
    let home = tmp("profile");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_sdsp-bus"))
        .args(["setup", "--no-skills"])
        .env_remove("HOME")
        .env("USERPROFILE", &home)
        .env("SDSP_NO_STATS", "1")
        .status()
        .unwrap();
    assert!(run.success());
    assert_eq!(json(home.join(".cursor/mcp.json"))["mcpServers"][SERVER]["args"][0], "serve");
}

#[test]
fn broken_json_is_left_alone() {
    let home = tmp("broken");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::write(home.join(".cursor/mcp.json"), "{ not json").unwrap();
    let out = setup(&home, None, false);
    assert!(out.iter().any(|l| l.contains("not valid JSON")), "{out:?}");
    assert_eq!(fs::read_to_string(home.join(".cursor/mcp.json")).unwrap(), "{ not json");
}

#[test]
fn codex_toml_block() {
    let home = tmp("codex");
    fs::create_dir_all(home.join(".codex")).unwrap();
    let before = "model = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
    fs::write(home.join(".codex/config.toml"), before).unwrap();
    setup(&home, None, false);
    let t = fs::read_to_string(home.join(".codex/config.toml")).unwrap();
    assert!(t.starts_with(before), "{t}");
    assert!(t.contains("[mcp_servers.superduper-bus]\ncommand = \"/opt/sd/bin/sdsp-bus\"\nargs = [\"serve\", \"--stdio\"]\n"), "{t}");
    assert!(setup(&home, None, false).iter().any(|l| l == "Codex: already set"));
    setup(&home, None, true);
    assert_eq!(fs::read_to_string(home.join(".codex/config.toml")).unwrap().trim_end(), before.trim_end());
}

#[test]
fn skills_link_but_never_replace_yours() {
    let home = tmp("skills");
    let src = home.join("share/skills");
    for s in ["sdsp-mix", "sdsp-chain"] {
        fs::create_dir_all(src.join(s)).unwrap();
        fs::write(src.join(s).join("SKILL.md"), "---\nname: x\n---\n").unwrap();
    }
    fs::create_dir_all(home.join(".claude/skills/sdsp-mix")).unwrap(); // the user's own copy
    let out = setup(&home, Some(src.clone()), false);
    assert!(out.iter().any(|l| l == "Claude Code skills: linked sdsp-chain (yours, left alone: sdsp-mix)"), "{out:?}");
    assert!(out.iter().any(|l| l == "Codex skills: not installed, skipped"), "{out:?}");
    assert_eq!(fs::read_link(home.join(".claude/skills/sdsp-chain")).unwrap(), src.join("sdsp-chain"));
    setup(&home, Some(src.clone()), true);
    assert!(home.join(".claude/skills/sdsp-mix").is_dir());
    assert!(home.join(".claude/skills/sdsp-chain").symlink_metadata().is_err());
}

#[test]
fn stats_name_only_registered_clients() {
    use sdsp_bus::setup::{registered_clients, stats_event};
    let home = tmp("stats");
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::create_dir_all(home.join(".codex")).unwrap();
    let out = setup(&home, None, false);
    assert_eq!(registered_clients(&out), vec!["cursor", "codex"], "{out:?}");
    assert_eq!(registered_clients(&setup(&home, None, false)), vec!["cursor", "codex"]);
    let ev = stats_event(&registered_clients(&out));
    let e = &ev["events"][0];
    assert_eq!(e["source"], "superduper-dsp");
    assert_eq!(e["name"], "mcp_registered");
    assert_eq!(e["props"]["clients"], "cursor,codex");
    assert!(e.get("anon").is_none(), "no id of any kind");
    assert_eq!(stats_event(&[])["events"][0]["props"]["clients"], "none");
}

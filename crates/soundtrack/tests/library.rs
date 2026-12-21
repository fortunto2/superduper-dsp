//! `lib:` references: resolved under $STUDIO_LIBRARY before the user's
//! shared library, listed once per name, and never allowed out of the root.
use soundtrack::library::{references, resolve};

#[test]
fn lib_references_resolve_list_and_stay_inside_the_root() {
    let root = std::env::temp_dir().join(format!("ost-lib-{}", std::process::id()));
    let dir = root.join("soundtrack/templates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("my-cut.json"), "{}").unwrap();
    std::env::set_var("STUDIO_LIBRARY", &root);

    assert_eq!(
        resolve("plain/path.json").unwrap(),
        std::path::PathBuf::from("plain/path.json")
    );
    assert_eq!(
        resolve("lib:soundtrack/templates/my-cut").unwrap(),
        dir.join("my-cut.json")
    );
    assert!(references("templates").contains("lib:soundtrack/templates/my-cut"));
    for bad in [
        "lib:",
        "lib:../etc/passwd",
        "lib:/etc/passwd",
        "lib:soundtrack/../x",
    ] {
        assert!(resolve(bad).is_err(), "{bad} must be refused");
    }
    assert!(resolve("lib:soundtrack/templates/missing").is_err());
    std::fs::remove_dir_all(&root).unwrap();
}

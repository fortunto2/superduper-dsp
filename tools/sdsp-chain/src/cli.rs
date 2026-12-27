fn main() {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        if std::env::args().len() != 2 {
            eprintln!("--version takes no other arguments");
            std::process::exit(1);
        }
        let v = option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build");
        println!("{} {} b{} {}", env!("CARGO_PKG_NAME"), v, env!("SDSP_BUILD_NUM"), env!("SDSP_BUILD_DATE"));
    } else {
        sdsp_chain::cli();
    }
}

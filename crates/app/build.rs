fn main() -> std::io::Result<()> {
    // `i18n!` reads the translations, which Cargo does not know.
    println!("cargo:rerun-if-changed=locales");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new().set_icon("../../assets/icon.ico").compile()
}

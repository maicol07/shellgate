fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new().set_icon("../../assets/icon.ico").compile()
}

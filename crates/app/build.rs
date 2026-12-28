fn main() {
    // `i18n!` reads the translations, which Cargo does not know.
    println!("cargo:rerun-if-changed=locales");
}

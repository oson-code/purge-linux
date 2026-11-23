// Embeds the brand icons (simple-icons, CC0) from data/icons/brands.
use std::io::Write;

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/icons/brands");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    entries.sort();
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("brands.rs");
    let mut f = std::fs::File::create(out).unwrap();
    writeln!(f, "pub static BRANDS: &[(&str, &[u8])] = &[").unwrap();
    for p in entries
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
    {
        let slug = p.file_stem().unwrap().to_string_lossy();
        writeln!(
            f,
            "    ({slug:?}, include_bytes!({:?})),",
            p.canonicalize().unwrap()
        )
        .unwrap();
    }
    writeln!(f, "];").unwrap();
}

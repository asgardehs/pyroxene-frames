//! Puts the schemas in `schemas/` into the program, by listing them for `schemas.rs`.

use std::path::Path;

fn main() {
    println!("cargo::rerun-if-changed=schemas");
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas");
    let mut files = vec![];
    find(&folder, "", &mut files);
    files.sort();
    let list: String = files.iter().map(|f| {
        let path = folder.join(f);
        format!("({f:?}, include_str!({path:?})),\n")
    }).collect();
    let out = std::env::var("OUT_DIR").expect("Cargo sets OUT_DIR");
    std::fs::write(Path::new(&out).join("schemas.rs"), format!("&[\n{list}]\n")).expect("the list can be written");
}

fn find(folder: &Path, name: &str, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).expect("the folder can be read").flatten() {
        let name = format!("{name}{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            find(&entry.path(), &format!("{name}/"), out);
        } else if name.ends_with(".rng") {
            out.push(name);
        }
    }
}

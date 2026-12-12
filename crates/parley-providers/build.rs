use std::{env, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-changed=src");
    let mut generated = String::new();
    for kind in ["stt", "translate", "llm"] {
        let dir = root.join("src").join(kind);
        let mut adapters: Vec<_> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .map(|entry| entry.expect("adapter entry").path().join("mod.rs"))
            .filter(|path| path.is_file())
            .collect();
        adapters.sort();
        for (index, path) in adapters.iter().enumerate() {
            // A Rust literal escapes Windows paths correctly; deterministic order.
            generated.push_str(&format!(
                "#[path = {:?}] mod {kind}_{index};\n",
                path.to_str().expect("UTF-8 path")
            ));
        }
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("adapters.rs"),
        generated,
    )
    .unwrap();
}

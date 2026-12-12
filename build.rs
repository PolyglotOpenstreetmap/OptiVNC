use std::{env, fs, path::Path};

fn main() {
    // The OCR models are only used by the `macros` feature.
    if env::var_os("CARGO_FEATURE_MACROS").is_none() {
        return;
    }

    // Tell Cargo to re-run this script only when the model files change.
    println!("cargo:rerun-if-changed=assets/models/text-detection.rten");
    println!("cargo:rerun-if-changed=assets/models/text-recognition.rten");

    // OUT_DIR is  …/target/(debug|release)/build/<crate>-<hash>/out
    // Three ancestors up lands on …/target/(debug|release)/
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set");
    let target_dir = Path::new(&out_dir)
        .ancestors()
        .nth(3)
        .expect("unexpected OUT_DIR depth")
        .to_path_buf();

    let models_dst = target_dir.join("models");
    fs::create_dir_all(&models_dst).expect("cannot create models dir");

    for name in &["text-detection.rten", "text-recognition.rten"] {
        let src = Path::new("assets/models").join(name);
        if src.exists() {
            let dst = models_dst.join(name);
            fs::copy(&src, &dst).unwrap_or_else(|e| panic!("failed to copy {name}: {e}"));
        }
    }
}

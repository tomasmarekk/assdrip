use std::{
    env,
    hash::{DefaultHasher, Hash, Hasher},
    process::Command,
};

const UI: &str = "../../../../apps/assdrip/ui";

fn npm(args: &[&str]) {
    let status = Command::new("npm.cmd")
        .args(args)
        .current_dir(UI)
        .status()
        .expect("Install Node.js with npm to build the studio");
    assert!(status.success(), "Could not build the AssDrip interface");
}
fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    for file in [
        "src",
        "vendor/ui",
        "package.json",
        "package-lock.json",
        "index.html",
        "tsconfig.json",
        "vite.config.ts",
    ] {
        println!("cargo:rerun-if-changed={UI}/{file}");
    }
    let ui = std::path::Path::new(UI);
    let marker = ui.join("node_modules/.assdrip-dependencies");
    let lock = std::fs::read(ui.join("package-lock.json")).expect("Missing UI lock file");
    if !ui.join("node_modules/.bin/vite.cmd").exists()
        || std::fs::read(&marker).ok().as_ref() != Some(&lock)
    {
        npm(&["ci", "--no-fund", "--no-audit"]);
        std::fs::write(marker, lock).expect("Could not track the UI lock file");
    }
    // Vite empties its destination before writing. A concurrent check, test or
    // standalone UI build must never clear the files being embedded by rustc.
    // Keep the frontendDist stored inside the executable relative and portable.
    let mut hash = DefaultHasher::new();
    env::var_os("OUT_DIR").unwrap().hash(&mut hash);
    let dist = format!(".studio-build/{:016x}", hash.finish());
    npm(&["run", "build", "--", "--outDir", &dist]);
    let mut config = env::var("TAURI_CONFIG")
        .map(|s| serde_json::from_str::<serde_json::Value>(&s).expect("Invalid TAURI_CONFIG"))
        .unwrap_or_default();
    config["build"]["frontendDist"] = format!("{UI}/{dist}").into();
    println!("cargo:rustc-env=TAURI_CONFIG={config}");
    tauri_build::build()
}

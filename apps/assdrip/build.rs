use std::process::Command;

fn npm(args: &[&str]) {
    let status = Command::new("npm.cmd")
        .args(args)
        .current_dir("ui")
        .status()
        .expect("Install Node.js with npm to build the studio");
    assert!(status.success(), "Could not build the AssDrip interface");
}
fn main() {
    for file in [
        "src",
        "package.json",
        "package-lock.json",
        "index.html",
        "tsconfig.json",
        "vite.config.ts",
    ] {
        println!("cargo:rerun-if-changed=ui/{file}");
    }
    let marker = std::path::Path::new("ui/node_modules/.assdrip-dependencies");
    let lock = std::fs::read("ui/package-lock.json").expect("Missing UI lock file");
    if !std::path::Path::new("ui/node_modules/.bin/vite.cmd").exists()
        || std::fs::read(marker).ok().as_ref() != Some(&lock)
    {
        npm(&["ci", "--no-fund", "--no-audit"]);
        std::fs::write(marker, lock).expect("Could not track the UI lock file");
    }
    npm(&["run", "build"]);
    tauri_build::build()
}

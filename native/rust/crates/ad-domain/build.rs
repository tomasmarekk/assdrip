use std::{
    env,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    process::Command,
};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(garment_differential)");
    let root = PathBuf::from("../../../..");
    let core = root.join("core");
    let check = root.join("tests/Test-KernelABI.ps1");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    // Blood supersedes older builds in the same slot. A debug check and
    // a release build have independent outputs and may run concurrently.
    let mut slot = DefaultHasher::new();
    out.hash(&mut slot);
    println!("cargo:rerun-if-changed={}", core.display());
    println!("cargo:rerun-if-changed={}", check.display());
    for path in ["src/kernel.rs", "src/kernel", "src/bindings.rs"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=BLOOD_CC");
    let status = Command::new("blood")
        // Match the launcher even for direct Cargo builds of the host.
        .env("BLOOD_CPU", "generic")
        .current_dir(core)
        .arg("--slot")
        .arg(format!("cargo{:016x}", slot.finish()))
        .args([
            "build",
            "ad_core",
            "--release",
            "--emit",
            "cdylib",
            "--emit-header",
        ])
        .arg(out.join("ad_core.h"))
        .arg("-o")
        .arg(out.join("ad_core.dll"))
        .status()
        .expect("Install the pinned Blood compiler and put its bin directory on PATH");
    assert!(status.success(), "Blood kernel compilation failed");
    // Cargo tests and examples can call the DLL before desktop packaging.
    // A runtime revision check alone cannot catch a stale pair of constants.
    let verified = Command::new("pwsh")
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
        .arg(check)
        .arg("-Header")
        .arg(out.join("ad_core.h"))
        .status()
        .expect("Install PowerShell 7.2 or newer and put pwsh on PATH");
    assert!(verified.success(), "Blood kernel declarations do not match");
    println!("cargo:rustc-link-search=native={}", out.display());
}

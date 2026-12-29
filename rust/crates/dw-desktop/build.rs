use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "macos" {
        return;
    }
    let sources = ["src/device/TouchID.swift", "src/device/Pasteboard.swift"];
    for source in sources {
        println!("cargo:rerun-if-changed={source}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported Mac architecture: {other}"),
    };
    let target = format!("{arch}-apple-macosx14.0");
    let swift = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    assert!(swift.status.success(), "missing Swift compiler");
    let compiler = PathBuf::from(String::from_utf8(swift.stdout).unwrap().trim());
    let runtime = compiler.parent().unwrap().join("../lib/swift/macosx");
    let status = Command::new("xcrun")
        .args([
            "--sdk",
            "macosx",
            "swiftc",
            "-target",
            &target,
            "-parse-as-library",
            "-emit-library",
            "-static",
            "-O",
            "-module-name",
            "DashDevice",
        ])
        .args(sources)
        .arg("-o")
        .arg(out.join("libDashDevice.a"))
        .status()
        .unwrap();
    assert!(
        status.success(),
        "could not compile the Touch ID and pasteboard adapters"
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", runtime.display());
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=DashDevice");
    for framework in [
        "AppKit",
        "CryptoKit",
        "Foundation",
        "LocalAuthentication",
        "Security",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}

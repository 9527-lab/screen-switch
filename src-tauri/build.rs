fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_permission_flow();
    }
    tauri_build::build()
}

fn build_permission_flow() {
    use std::{env, fs, path::Path, path::PathBuf, process::Command};

    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let package = root.join("../native/macos/permission-flow");
    let scratch = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("permission-flow");
    let triple = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64-apple-macosx14.0",
        Ok("x86_64") => "x86_64-apple-macosx14.0",
        arch => panic!("unsupported macOS architecture: {arch:?}"),
    };
    for file in ["Package.swift", "Package.resolved", "Sources"] {
        println!("cargo:rerun-if-changed={}", package.join(file).display());
    }
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    let mut swift = Command::new("xcrun");
    swift
        .args(["swift", "build", "--package-path"])
        .arg(&package)
        .arg("--scratch-path")
        .arg(&scratch)
        .args([
            "-c",
            "release",
            "--triple",
            triple,
            "--force-resolved-versions",
            "--product",
            "ScreenSwitchPermissionFlow",
        ]);
    let status = swift
        .status()
        .expect("run SwiftPM (macOS builds require Xcode with Swift 6.2 or later)");
    assert!(status.success(), "SwiftPM failed to build PermissionFlow");
    let bin_path = swift.arg("--show-bin-path").output().unwrap();
    assert!(
        bin_path.status.success(),
        "SwiftPM did not report its product directory"
    );
    let build = PathBuf::from(std::str::from_utf8(&bin_path.stdout).unwrap().trim());
    // PermissionFlow resolves its string tables from the host's Contents/Resources.
    // Its bundle and MIT license are architecture-independent.
    fn copy_tree(from: &Path, to: &Path) {
        if from.is_dir() {
            fs::create_dir_all(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                copy_tree(&entry.path(), &to.join(entry.file_name()));
            }
        } else {
            let bytes = fs::read(from).unwrap();
            if fs::read(to).as_deref().ok() != Some(bytes.as_slice()) {
                fs::write(to, bytes).unwrap();
            }
        }
    }
    let resources = root.join("resources/permission-flow");
    let bundle = "PermissionFlow_PermissionFlow.bundle";
    copy_tree(&build.join(bundle), &resources.join(bundle));
    copy_tree(
        &scratch.join("checkouts/PermissionFlow/LICENSE"),
        &resources.join("PermissionFlow-LICENSE"),
    );
    let tool = Command::new("xcrun")
        .args(["--find", "swiftc"])
        .output()
        .unwrap();
    assert!(tool.status.success(), "Swift toolchain not found");
    let tool = Path::new(std::str::from_utf8(&tool.stdout).unwrap().trim());
    let libraries = tool.parent().unwrap().join("../lib/swift/macosx");
    println!("cargo:rustc-link-search=native={}", build.display());
    println!("cargo:rustc-link-search=native={}", libraries.display());
    println!("cargo:rustc-link-lib=static=ScreenSwitchPermissionFlow");
    // Use the OS Swift runtime when launched outside a development machine.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

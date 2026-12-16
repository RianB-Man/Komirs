fn main() {
    slint_build::compile("ui/app.slint").expect("gagal mengompilasi UI Slint");

    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");
    println!("cargo:rerun-if-changed=assets/icon_window.png");
    println!("cargo:rerun-if-changed=assets/icon_sidebar.png");
    println!("cargo:rerun-if-changed=assets/komirs.rc");

    #[cfg(target_os = "windows")]
    {
        let manifest_dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let assets_dir = manifest_dir.join("assets");
        let out_res = out_dir.join("komirs.res");

        let status = std::process::Command::new("rc.exe")
            .arg("/nologo")
            .arg("/fo")
            .arg(&out_res)
            .arg("komirs.rc")
            .current_dir(&assets_dir)
            .status()
            .expect("gagal menjalankan rc.exe untuk resource icon Windows");

        assert!(status.success(), "rc.exe gagal mengompilasi komirs.rc");
        println!("cargo:rustc-link-arg-bin=Komirs={}", out_res.display());
    }
}

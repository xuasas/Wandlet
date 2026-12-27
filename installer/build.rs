use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for ver in versions.into_iter().rev() {
            for arch in ["x64", "x86", "arm64"] {
                let cand = ver.join(arch).join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn compile_icon_resource(rc_path: &Path, out_res: &Path) {
    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=rc.exe not found; installer icon will not be embedded");
        return;
    };
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(out_res)
        .arg(rc_path)
        .status()
        .expect("run rc.exe");
    if !status.success() {
        panic!("rc.exe failed with status {status}");
    }
    println!("cargo:rustc-link-arg={}", out_res.display());
}

fn main() {
    println!("cargo:rerun-if-changed=assets/setup.manifest");
    println!("cargo:rerun-if-changed=assets/setup.rc");
    println!("cargo:rerun-if-changed=assets/wandlet.ico");
    println!("cargo:rerun-if-changed=../src/ui/wand_icon_sdf.rs");
    println!("cargo:rerun-if-changed=../Cargo.toml");
    println!("cargo:rerun-if-changed=../target/release/wandlet.exe");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let parent_cargo = manifest_dir.join("..").join("Cargo.toml");
    if let Ok(raw) = std::fs::read_to_string(&parent_cargo) {
        let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_default();
        if let Some(parent_ver) = raw
            .lines()
            .take(12)
            .find_map(|l| l.trim().strip_prefix("version"))
            .and_then(|rest| rest.trim_start().strip_prefix('='))
            .map(|v| v.trim().trim_matches('"'))
            && !parent_ver.is_empty()
            && parent_ver != pkg_ver
        {
            println!(
                "cargo:warning=installer version ({pkg_ver}) differs from parent crate version ({parent_ver})"
            );
        }
    }
    let payload = manifest_dir
        .join("..")
        .join("target")
        .join("release")
        .join("wandlet.exe");
    if !payload.exists() {
        panic!(
            "payload missing: build the main app first (`cargo build --release` in the repo root): {}",
            payload.display()
        );
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest = manifest_dir.join("assets").join("setup.manifest");
        let abs = manifest.canonicalize().unwrap_or(manifest);
        let raw = abs.to_string_lossy();
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{clean}");

        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
        let rc_path = manifest_dir.join("assets").join("setup.rc");
        let out_res = out_dir.join("setup.res");
        compile_icon_resource(&rc_path, &out_res);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//
//! Three things: the rpath that lets the C backends be loaded from `lib/`
//! beside the binary, the versions `about` reports (the upstream Vento
//! backend sources and the GPUI release come from the manifests, the Rust
//! compiler from the toolchain doing the build), and the FreeRDP backend
//! library, built from `backends/` because the fork's C changes (the console
//! session switch, `patch.sh freerdp`) are not in upstream's prebuilt release.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/lib:$ORIGIN/../lib");
    println!("cargo:rerun-if-changed=../linux/Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());

    build_freerdp(&manifest);

    let vento =
        package_version(&manifest.join("../linux/Cargo.toml")).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=VENTO_BACKEND_VERSION={vento}");

    let gpui =
        lock_version(&manifest.join("Cargo.lock"), "gpui").unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=GPUI_VERSION={gpui}");

    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let rust = Command::new(rustc)
        .arg("--version")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|line| {
            line.split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|line| !line.is_empty())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=VENTOX_RUSTC_VERSION={rust}");
}

/// The FreeRDP C backend, from the repository's Meson build.
///
/// `libvento_freerdp.so` from upstream's release has neither the fork's
/// `vento_freerdp_config.admin` field nor the H.264 subsystem patch, so the
/// GPUI client builds its own beside the binary. Only FreeRDP is built here;
/// LibVNC and TigerVNC still come from the release tarball (`fetch-backends.sh`).
fn build_freerdp(manifest: &Path) {
    let root = manifest
        .join("..")
        .canonicalize()
        .expect("the repository root above linux-gpui/");
    let ffmpeg = std::env::var("DEP_VENTO_VIDEO_PREFIX")
        .expect("remotedesktop-platform-linux says where its FFmpeg is");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let tree = out.join("freerdp-meson");
    let stamp = out.join("freerdp-meson-ffmpeg");

    for path in [
        root.join("meson.build"),
        root.join("meson.options"),
        root.join("backends/modules/freerdp/cpp"),
        root.join("backends/ports/freerdp"),
        root.join("backends/api/include"),
        root.join("patches/freerdp"),
        root.join("third_party/freerdp/libfreerdp/codec/h264.c"),
    ] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    for var in ["DEP_VENTO_VIDEO_PREFIX", "MESON", "PATH", "CC", "CXX"] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    let h264 = root.join("third_party/freerdp/libfreerdp/codec/h264.c");
    let patched = fs::read_to_string(&h264)
        .map(|text| text.contains("g_Subsystem_external"))
        .unwrap_or(false);
    if !patched {
        panic!(
            "third_party/freerdp has not had patches/freerdp applied; run ./patch.sh -n freerdp"
        );
    }

    let configured = tree.join("build.ninja").is_file();
    let same_ffmpeg = fs::read_to_string(&stamp)
        .map(|text| text.trim() == ffmpeg)
        .unwrap_or(false);
    if !configured || !same_ffmpeg {
        let mut setup = meson();
        setup.arg("setup");
        if configured {
            setup.arg("--wipe");
        }
        setup
            .arg(format!("-Dbackends=freerdp"))
            .arg(format!("-Dffmpeg_prefix={ffmpeg}"))
            .arg(&tree)
            .arg(&root);
        run(&mut setup, "meson setup");
        fs::write(&stamp, &ffmpeg).expect("writing the FreeRDP build stamp");
    }

    run(meson().arg("compile").arg("-C").arg(&tree), "meson compile");

    let built = tree.join("backends/modules/freerdp/cpp/libvento_freerdp.so");
    assert!(
        built.is_file(),
        "the C build did not produce {}",
        built.display()
    );
    let lib = out
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR is under target/<profile>/build/")
        .join("lib");
    fs::create_dir_all(&lib).expect("creating lib/ beside the binary");
    fs::copy(&built, lib.join("libvento_freerdp.so")).expect("installing libvento_freerdp.so");
}

fn meson() -> Command {
    let mut cmd = Command::new(std::env::var_os("MESON").unwrap_or_else(|| "meson".into()));
    for var in ["CFLAGS", "CXXFLAGS", "CPPFLAGS", "LDFLAGS"] {
        cmd.env_remove(var);
    }
    if on_path("clang") && on_path("clang++") {
        cmd.env("CC", "clang").env("CXX", "clang++");
    }
    cmd
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
        .unwrap_or(false)
}

fn run(cmd: &mut Command, what: &str) {
    let status = cmd
        .status()
        .unwrap_or_else(|e| panic!("running {what}: {e} (is Meson installed, or MESON set?)"));
    assert!(status.success(), "{what} failed ({status})");
}

fn package_version(path: &PathBuf) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line == "[package]" {
            in_package = true;
            continue;
        }
        if in_package {
            if line.starts_with('[') {
                break;
            }
            if let Some(rest) = line.strip_prefix("version = ") {
                return Some(rest.trim_matches('"').to_string());
            }
        }
    }
    None
}

fn lock_version(path: &PathBuf, crate_name: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut found = false;
    for line in text.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            found = false;
            continue;
        }
        if line == format!("name = \"{crate_name}\"") {
            found = true;
            continue;
        }
        if found && let Some(rest) = line.strip_prefix("version = ") {
            return Some(rest.trim_matches('"').to_string());
        }
    }
    None
}

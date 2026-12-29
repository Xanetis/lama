// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Xanetis

//! Embeds the Windows version resource into lama.exe: the name Windows shows
//! (media overlay tile, Task Manager, file properties) and the authorship
//! required by SPEC section 14. Also puts next to it what it is shipped with.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon/lama.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "Lama")
        .set("FileDescription", "Lama")
        .set("CompanyName", "Xan & Claude")
        .set(
            "LegalCopyright",
            "Copyright 2026 Xanetis. Made by Xan & Claude.",
        )
        .set("OriginalFilename", "lama.exe")
        .set("InternalName", "lama")
        // Program icon (assets/icon/lama_1024.png, all Windows sizes).
        .set_icon("assets/icon/lama.ico");
    if let Err(e) = res.compile() {
        // Without the resource the app still works; Windows just shows
        // "Unknown app" and no authorship in the file properties.
        println!("cargo:warning=version resource not embedded: {e}");
    }
    copy_ffmpeg_dlls();
    copy_licenses();
    // Loaded when first used, not by Windows before `main`: so a missing one
    // gets a message of ours (src/startup.rs).
    println!("cargo:rustc-env=LAMA_FFMPEG_DLLS={}", FFMPEG_DLLS.join(";"));
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        for dll in FFMPEG_DLLS {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
    }
}

/// The FFmpeg DLLs the app loads at runtime, each after those it needs.
const FFMPEG_DLLS: [&str; 4] = [
    "avutil-60.dll",
    "swresample-6.dll",
    "avcodec-62.dll",
    "avformat-62.dll",
];

/// Puts the FFmpeg DLLs next to lama.exe (target\debug, target\release), so
/// the built program starts with a double click, like the portable folder
/// it will be shipped as.
fn copy_ffmpeg_dlls() {
    let Some(ffmpeg) = std::env::var_os("FFMPEG_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(profile_dir) = profile_dir() else {
        return;
    };
    for dll in FFMPEG_DLLS {
        let from = ffmpeg.join("bin").join(dll);
        println!("cargo:rerun-if-changed={}", from.display());
        let to = profile_dir.join(dll);
        let stale = std::fs::metadata(&to)
            .and_then(|t| Ok(t.len() != std::fs::metadata(&from)?.len()))
            .unwrap_or(true);
        if stale && let Err(e) = std::fs::copy(&from, &to) {
            println!("cargo:warning=could not copy {dll}: {e}");
        }
    }
}

/// Puts LICENSE, NOTICE and licenses/ next to lama.exe as well: they must
/// go wherever it goes, and "About" opens the folder.
fn copy_licenses() {
    let Some(profile_dir) = profile_dir() else {
        return;
    };
    for name in ["LICENSE", "NOTICE", "licenses"] {
        println!("cargo:rerun-if-changed={name}");
        if let Err(e) = copy_all(Path::new(name), &profile_dir.join(name)) {
            println!("cargo:warning=could not copy {name}: {e}");
        }
    }
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() {
        return std::fs::copy(from, to).map(|_| ());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        copy_all(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Where lama.exe is built: OUT_DIR is <profile dir>\build\<crate>-<hash>\out.
fn profile_dir() -> Option<PathBuf> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR")?);
    out.ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

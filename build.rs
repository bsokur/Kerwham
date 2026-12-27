//! Compile against one externally supplied SDK. Nothing is downloaded or installed.
// The portable library and its tests require neither MSVC headers nor FFmpeg.
#[cfg(not(feature = "native"))]
fn main() {}

#[cfg(feature = "native")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs, path::PathBuf};

    println!("cargo:rerun-if-changed=src/mux.c");
    println!("cargo:rerun-if-changed=src/wasapi.cpp");
    println!("cargo:rerun-if-env-changed=KERWHAM_FFMPEG");
    if env::var("TARGET")? != "x86_64-pc-windows-msvc" {
        return Err("Kerwham M0 requires x64 Windows MSVC".into());
    }
    let sdk = PathBuf::from(
        env::var_os("KERWHAM_FFMPEG")
            .ok_or("set KERWHAM_FFMPEG to the reviewed FFmpeg 9.1 full shared SDK")?,
    );
    if !sdk.is_absolute() {
        return Err("KERWHAM_FFMPEG must be absolute".into());
    }
    println!(
        "cargo:rustc-env=KERWHAM_TOOLS={}",
        sdk.join("bin").display()
    );
    for dir in ["include", "lib", "bin"] {
        println!("cargo:rerun-if-changed={}", sdk.join(dir).display());
    }
    cc::Build::new()
        .file("src/mux.c")
        // FFmpeg's inline saturating casts in common.h trigger C4244.
        // Keep /W4 /WX on the shim, with /W2 on SDK headers only.
        .flag(format!("/external:I{}", sdk.join("include").display()))
        .flag("/external:W2")
        .flag("/std:c17")
        .flag("/utf-8")
        .warnings_into_errors(true)
        .try_compile("kerwham_mux")?;
    cc::Build::new()
        .cpp(true)
        .file("src/wasapi.cpp")
        .flag("/std:c++17")
        .flag("/utf-8")
        .flag("/EHsc")
        .warnings_into_errors(true)
        .try_compile("kerwham_wasapi")?;
    for library in ["mmdevapi", "ole32", "uuid"] {
        println!("cargo:rustc-link-lib={library}");
    }
    println!(
        "cargo:rustc-link-search=native={}",
        sdk.join("lib").display()
    );
    for library in ["avformat", "avcodec", "avutil", "swresample"] {
        println!("cargo:rustc-link-lib=dylib={library}");
    }

    // Cargo builds under profile/build/.../out. Stage the reviewed DLLs by
    // the executable and in the test search directory, without editing PATH.
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing Cargo OUT_DIR")?);
    let profile = out
        .ancestors()
        .find(|p| p.ends_with("build"))
        .and_then(|dir| dir.parent())
        .ok_or("unexpected Cargo output path")?;
    // The desktop embeds the unmodified Space Grotesk faces for process-local use.
    println!("cargo:rerun-if-changed=brand/fonts/OFL.txt");
    fs::copy("brand/fonts/OFL.txt", profile.join("SpaceGrotesk-OFL.txt"))?;
    let deps = profile.join("deps");
    fs::create_dir_all(&deps)?;
    for name in [
        "avformat-63.dll",
        "avcodec-63.dll",
        "avutil-61.dll",
        "swresample-7.dll",
    ] {
        let source = sdk.join("bin").join(name);
        for dir in [profile, deps.as_path()] {
            fs::copy(&source, dir.join(name))?;
        }
    }
    Ok(())
}

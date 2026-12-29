//! Compile against one externally supplied SDK. Nothing is downloaded or installed.
// The portable library and its tests require neither MSVC headers nor FFmpeg.
#[cfg(not(feature = "native"))]
fn main() {}

#[cfg(feature = "native")]
fn stage(source: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    use std::{
        fs,
        io::{Read, Seek},
    };

    // Repair removed or modified outputs on the next build. A running editor
    // holds read leases, so leave identical DLLs and helpers untouched.
    println!("cargo:rerun-if-changed={}", dest.display());
    let mut input = fs::File::open(source)?;
    if dest.try_exists()? {
        let mut current = fs::File::open(dest)?;
        let size = input.metadata()?.len();
        if current.metadata()?.len() == size {
            let mut a = [0; 64 * 1024];
            let mut b = [0; 64 * 1024];
            loop {
                let n = input.read(&mut a)?;
                if n == 0 {
                    return Ok(());
                }
                current.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] {
                    break;
                }
            }
        }
    }
    // Replace a stale file without truncating an in-use DLL or writing
    // through a pre-existing link. No partially staged file is executable.
    let temp = dest.with_extension(format!("{}.tmp", std::process::id()));
    input.rewind()?;
    let mut output = fs::File::create_new(&temp)?;
    let result = std::io::copy(&mut input, &mut output);
    drop(output);
    if let Err(error) = result.and_then(|_| fs::rename(&temp, dest)) {
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(feature = "native")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs, path::PathBuf};

    println!("cargo:rerun-if-changed=src/mux.c");
    println!("cargo:rerun-if-changed=src/wasapi.cpp");
    println!("cargo:rerun-if-changed=src/display.cpp");
    println!("cargo:rerun-if-changed=src/encoder/compact.h");
    println!("cargo:rerun-if-changed=src/encoder/avc_config.h");
    println!("cargo:rerun-if-changed=src/encoder/avc_headers.h");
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
        .file("src/display.cpp")
        .flag(format!("/external:I{}", sdk.join("include").display()))
        .flag("/external:W2")
        .flag("/std:c++17")
        .flag("/utf-8")
        .flag("/EHsc")
        .warnings_into_errors(true)
        .try_compile("kerwham_wasapi")?;
    for library in ["mmdevapi", "ole32", "uuid", "d3d12"] {
        println!("cargo:rustc-link-lib={library}");
    }
    println!(
        "cargo:rustc-link-search=native={}",
        sdk.join("lib").display()
    );
    for library in ["avformat", "avcodec", "avutil", "swresample"] {
        println!("cargo:rustc-link-lib=dylib={library}");
    }

    // Cargo builds under profile/build/.../out. Only test harnesses need
    // this path. The shipped editor locates its own siblings at runtime.
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing Cargo OUT_DIR")?);
    let profile = out
        .ancestors()
        .find(|p| p.ends_with("build"))
        .and_then(|dir| dir.parent())
        .ok_or("unexpected Cargo output path")?;
    println!("cargo:rustc-env=KERWHAM_TOOLS={}", profile.display());
    // The desktop embeds the unmodified Space Grotesk faces for process-local use.
    println!("cargo:rerun-if-changed=brand/fonts/OFL.txt");
    stage(
        "brand/fonts/OFL.txt".as_ref(),
        &profile.join("SpaceGrotesk-OFL.txt"),
    )?;
    let deps = profile.join("deps");
    fs::create_dir_all(&deps)?;
    for name in [
        "avformat-63.dll",
        "avcodec-63.dll",
        "avutil-61.dll",
        "swresample-7.dll",
    ] {
        stage(&sdk.join("bin").join(name), &profile.join(name))?;
        stage(&profile.join(name), &deps.join(name))?;
    }
    for name in [
        "avdevice-63.dll",
        "avfilter-12.dll",
        "swscale-10.dll",
        "ffmpeg.exe",
        "ffprobe.exe",
    ] {
        stage(&sdk.join("bin").join(name), &profile.join(name))?;
    }
    Ok(())
}

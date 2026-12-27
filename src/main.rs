//! Kerwham M0 is a Windows x64 diagnostic for one explicitly selected SDR window.

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
compile_error!("Kerwham M0 requires x86_64-pc-windows-msvc");

fn main() {
    println!("Kerwham M0. Capture is off.");
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod cli;
#[cfg(all(windows, target_arch = "x86_64"))]
mod compare;
#[cfg(all(windows, target_arch = "x86_64"))]
mod corpus;
#[cfg(all(windows, target_arch = "x86_64"))]
mod dll;

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    compare::run()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() -> std::process::ExitCode {
    eprintln!("kpse-compare requires x64 Windows and TeX Live's kpathsealibw64.dll");
    std::process::ExitCode::FAILURE
}

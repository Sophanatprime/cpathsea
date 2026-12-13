use std::{
    io,
    path::{Path, PathBuf},
};

pub fn tex_live_bin(root: &Path) -> io::Result<PathBuf> {
    let bin = root.join("bin");
    #[cfg(windows)]
    let dir = bin.join("windows");
    #[cfg(not(windows))]
    let dir = {
        let mut found = None;
        for entry in std::fs::read_dir(&bin)? {
            let path = entry?.path();
            if path.join("kpsewhich").is_file() && found.replace(path).is_some() {
                return Err(io::Error::other(format!(
                    "multiple kpsewhich installations in {}",
                    bin.display()
                )));
            }
        }
        found.unwrap_or(bin)
    };
    let exe = dir.join(format!("kpsewhich{}", std::env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("missing {}", exe.display()),
        ));
    }
    Ok(dir)
}

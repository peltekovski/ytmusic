//! Puts finished files in place without ever replacing one that is there.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Windows' classic path limit, without its closing NUL. Rust copes with longer
/// paths, but other programs that open these files may not. Kept on a Mac too, where
/// it also covers the limit of 255 per name, so that libraries can move between PCs.
const MAX_PATH_CHARS: usize = 259;
/// Room for " (999)", so numbering a copy never breaks the limit.
const COPY_ROOM: usize = 6;

/// Moves within one drive; fails if the target exists. (std's rename would replace it.)
#[cfg(windows)]
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The same with an empty file that claims the name first and is then replaced. macOS
/// can rename without replacing, but not on the exFAT sticks DJs use.
#[cfg(unix)]
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::File::create_new(to)?;
    std::fs::rename(from, to).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

fn fit(dir: &Path, stem: &str, ext: &str) -> Result<String, String> {
    let units = |s: &str| s.encode_utf16().count();
    let used = units(&dir.to_string_lossy()) + 1 + 1 + units(ext) + COPY_ROOM;
    let room = MAX_PATH_CHARS.saturating_sub(used);
    if room == 0 {
        return Err(format!(
            "The folder path is too long: max_path={MAX_PATH_CHARS} characters, requested at least {used} for {}. Choose a folder with a shorter path.",
            dir.display()
        ));
    }
    let mut s = stem.to_string();
    while units(&s) > room {
        s.pop();
    }
    Ok(s.trim_end_matches([' ', '.']).to_string())
}

/// Moves `src` into `dir` as "stem.ext", or "stem (2).ext" and so on if taken.
pub fn place(src: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf, String> {
    let fail = |what: &str, e: std::io::Error| format!("Could not {what} {}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(|e| fail("create the folder", e))?;
    let stem = fit(dir, stem, ext)?;
    let mut from = src.to_path_buf();
    let mut n = 1u32;
    loop {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let to = dir.join(name);
        match move_new(&from, &to) {
            Ok(()) => return Ok(to),
            Err(e) => match e.kind() {
                ErrorKind::AlreadyExists => n += 1,
                // Another drive: copy beside the target first, so a half-copied
                // file never carries the final name.
                ErrorKind::CrossesDevices => {
                    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
                    let part = dir.join(format!("~{id:x}.part"));
                    if let Err(e) = std::fs::copy(&from, &part) {
                        let _ = std::fs::remove_file(&part);
                        return Err(fail("save to", e));
                    }
                    from = part;
                }
                _ => {
                    if from != src {
                        let _ = std::fs::remove_file(&from);
                    }
                    return Err(fail("save to", e));
                }
            },
        }
    }
}

/// Writes a small file so that a crash leaves the old or the new one, never half.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
pub fn test_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ytmusic-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_copies_and_never_replaces() {
        let d = test_dir("place");
        let out = d.join("Плејлиста");
        for (i, want) in ["Тоше - Студена.mp3", "Тоше - Студена (2).mp3", "Тоше - Студена (3).mp3"].iter().enumerate() {
            let src = d.join("a.tmp");
            std::fs::write(&src, i.to_string()).unwrap();
            let p = place(&src, &out, "Тоше - Студена", "mp3").unwrap();
            assert_eq!(p.file_name().unwrap().to_str().unwrap(), *want);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), i.to_string());
            assert!(!src.exists());
        }
        assert_eq!(std::fs::read_to_string(out.join("Тоше - Студена.mp3")).unwrap(), "0");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn long_names_fit_and_too_deep_folders_say_so() {
        let dir = Path::new(r"D:\Music");
        let room = MAX_PATH_CHARS - 8 - 1 - 4 - COPY_ROOM;
        assert_eq!(fit(dir, &"a".repeat(room), "mp3").unwrap().len(), room);
        assert_eq!(fit(dir, &"a".repeat(room + 1), "mp3").unwrap().len(), room);
        assert_eq!(fit(dir, &"ш".repeat(400), "mp3").unwrap().chars().count(), room);
        let e = fit(Path::new(&format!(r"D:\{}", "x".repeat(250))), "a", "mp3").unwrap_err();
        assert!(e.contains("max_path=259") && e.contains("shorter"), "{e}");
    }
}

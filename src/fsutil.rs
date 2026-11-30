//! Filesystem helpers.

use std::path::Path;

/// Writes `data` to `path` only when the content differs (like
/// `cmGeneratedFileStream` with copy-if-different). Like upstream's stream
/// this is text mode: LF becomes CRLF on Windows.
pub fn write_if_different(path: &Path, data: &str) -> std::io::Result<()> {
    write_if_different_bytes(path, &crate::bytes::encode(data))
}

/// [`write_if_different`] for bytes that are already external (a copied or
/// configured file's raw content).
pub fn write_if_different_bytes(path: &Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        generated_file_stream(path, &crate::platform::text_stream_bytes(data), true)
    }
    #[cfg(not(windows))]
    {
        generated_file_stream(path, data, true)
    }
}

/// [`write_if_different`] for a stream opened in binary mode
/// (`cmGeneratedFileStream::Open(name, quiet, true)`): bytes unchanged.
pub fn write_if_different_binary(path: &Path, data: &[u8]) -> std::io::Result<()> {
    generated_file_stream(path, data, true)
}

/// Writes `data` to `path` unconditionally through a temporary file
/// (`cmGeneratedFileStream` without copy-if-different), in text mode.
pub fn write_generated(path: &Path, data: &str) -> std::io::Result<()> {
    write_generated_bytes(path, &crate::bytes::encode(data))
}

pub fn write_generated_parts(path: &Path, parts: &[&str]) -> std::io::Result<()> {
    let encoded: Vec<_> = parts
        .iter()
        .map(|part| crate::bytes::encode(part))
        .collect();
    #[cfg(windows)]
    {
        let converted: Vec<_> = encoded
            .iter()
            .map(|part| crate::platform::text_stream_bytes(part))
            .collect();
        let parts: Vec<_> = converted.iter().map(Vec::as_slice).collect();
        generated_file_stream_parts(path, &parts, false)
    }
    #[cfg(not(windows))]
    {
        let parts: Vec<_> = encoded.iter().map(|part| part.as_ref()).collect();
        generated_file_stream_parts(path, &parts, false)
    }
}

/// Raw-byte form of [`write_generated`] for data that did not pass through a
/// CMake value (for example a template with unsubstituted non-UTF-8 bytes).
pub fn write_generated_bytes(path: &Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        generated_file_stream(path, &crate::platform::text_stream_bytes(data), false)
    }
    #[cfg(not(windows))]
    {
        generated_file_stream(path, data, false)
    }
}

/// Incremental form of `cmGeneratedFileStream`: content is written to the
/// temporary file as it is produced, and the temporary replaces the target
/// only when committed successfully.  This is used for large generated
/// build files so peak memory does not scale with their full size.
pub(crate) struct GeneratedFileStream {
    path: std::path::PathBuf,
    temp: std::path::PathBuf,
    file: Option<std::io::BufWriter<std::fs::File>>,
    write_failed: bool,
}

impl GeneratedFileStream {
    pub(crate) fn create(path: &Path) -> Option<Self> {
        let mut temp = path.as_os_str().to_owned();
        temp.push(format!(".tmp{:05x}", random_suffix()));
        let temp = std::path::PathBuf::from(temp);
        let _ = std::fs::remove_file(&temp);
        if let Some(parent) = temp.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        let file = std::fs::File::create(&temp).ok()?;
        Some(Self {
            path: path.to_path_buf(),
            temp,
            file: Some(std::io::BufWriter::new(file)),
            write_failed: false,
        })
    }

    pub(crate) fn write_text(&mut self, text: &str) {
        use std::io::Write as _;
        if self.write_failed {
            return;
        }
        let encoded = crate::bytes::encode(text);
        let result = if let Some(file) = &mut self.file {
            #[cfg(windows)]
            {
                file.write_all(&crate::platform::text_stream_bytes(&encoded))
            }
            #[cfg(not(windows))]
            {
                file.write_all(encoded.as_ref())
            }
        } else {
            Ok(())
        };
        if result.is_err() {
            self.write_failed = true;
        }
    }

    pub(crate) fn finish(mut self, commit: bool) {
        use std::io::Write as _;
        if let Some(mut file) = self.file.take() {
            if file.flush().is_err() {
                self.write_failed = true;
            }
        }
        if commit && !self.write_failed {
            let _ = std::fs::rename(&self.temp, &self.path);
        }
        let _ = std::fs::remove_file(&self.temp);
    }
}

impl Drop for GeneratedFileStream {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// `strerror` text of an I/O error (no " (os error N)" suffix).
pub fn strerror(error: &std::io::Error) -> String {
    crate::platform::errno_text(error)
}

/// `cmSystemTools::RandomNumber() & 0xFFFFF` for temporary names.
fn random_suffix() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    hasher.write_u32(std::process::id());
    (hasher.finish() as u32) & 0xFFFFF
}

/// `cmGeneratedFileStream` Open + write + Close: the content goes to
/// `<name>.tmpXXXXX` (its directory created first), which then replaces
/// `name` (always, or only when the files differ). A temporary that cannot
/// be opened is reported like upstream ("Cannot open file for write" and
/// the system error) and returned as the error; a failed rename is ignored
/// as upstream ignores it. The temporary is always removed.
fn generated_file_stream(path: &Path, data: &[u8], copy_if_different: bool) -> std::io::Result<()> {
    generated_file_stream_parts(path, &[data], copy_if_different)
}

fn generated_file_stream_parts(
    path: &Path,
    parts: &[&[u8]],
    copy_if_different: bool,
) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".tmp{:05x}", random_suffix()));
    let temp = std::path::PathBuf::from(temp);
    let _ = std::fs::remove_file(&temp);
    if let Some(parent) = temp.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut file = match std::fs::File::create(&temp) {
        Ok(file) => file,
        Err(error) => {
            crate::cmcmd::error(format!(
                "Cannot open file for write: {}",
                temp.to_string_lossy()
            ));
            crate::cmcmd::error(format!(": System Error: {}", strerror(&error)));
            return Err(error);
        }
    };
    let okay = parts
        .iter()
        .try_for_each(|part| file.write_all(part))
        .and_then(|()| file.flush())
        .is_ok();
    drop(file);
    // cmSystemTools::FilesDiffer: differing sizes or bytes, or unreadable.
    let differ = || match (std::fs::read(&temp), std::fs::read(path)) {
        (Ok(new), Ok(old)) => new != old,
        _ => true,
    };
    if okay && (!copy_if_different || differ()) {
        let _ = std::fs::rename(&temp, path);
    }
    let _ = std::fs::remove_file(&temp);
    Ok(())
}

/// `cmSystemTools::CopyFileIfDifferent` with the source's bytes in hand:
/// nothing happens when the destination already has them; otherwise the
/// destination directory is created and the file written in place.
pub fn copy_if_different_bytes(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Ok(existing) = std::fs::read(path)
        && existing == data
    {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, data)
}

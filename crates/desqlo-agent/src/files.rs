use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use desqlo_proto::{Channel, FramePacket, MAX_FILE_CHUNK_BYTES, packet_kind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Structured file operation error returned to the viewer as `FILE_ERROR`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileError {
    pub code: &'static str,
    pub message: String,
}

impl FileError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn io(err: io::Error, path: &Path) -> Self {
        let code = match err.kind() {
            io::ErrorKind::NotFound => "not_found",
            io::ErrorKind::PermissionDenied => "permission_denied",
            io::ErrorKind::AlreadyExists => "already_exists",
            io::ErrorKind::NotADirectory => "not_a_directory",
            io::ErrorKind::IsADirectory => "is_a_directory",
            io::ErrorKind::DirectoryNotEmpty => "io",
            _ => "io",
        };
        Self::new(code, format!("{}: {err}", path.display()))
    }
}

#[derive(Deserialize)]
struct ListDirReq {
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
struct ReadChunkReq {
    path: String,
    offset: u64,
    len: u32,
}

#[derive(Deserialize)]
struct WriteChunkReq {
    path: String,
    offset: u64,
    #[serde(default)]
    truncate: bool,
}

#[derive(Deserialize)]
struct PathReq {
    path: String,
}

#[derive(Deserialize)]
struct DeleteReq {
    path: String,
    #[serde(default)]
    recursive: bool,
}

#[derive(Deserialize)]
struct RenameReq {
    from: String,
    to: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirEntryInfo {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<i64>,
}

/// Handles chunked file-browser requests on the `Files` channel under the agent user's
/// OS permissions.
#[derive(Debug, Clone)]
pub struct FilesHandler {
    home: PathBuf,
}

impl Default for FilesHandler {
    fn default() -> Self {
        Self::new(dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
    }
}

impl FilesHandler {
    pub fn new(home: PathBuf) -> Self {
        Self { home }
    }

    /// Processes one request packet and returns exactly one `FILE_RESPONSE` or `FILE_ERROR`.
    pub fn handle(&self, packet: &FramePacket) -> FramePacket {
        let meta: Value = packet.parse_meta().unwrap_or(Value::Null);
        let req_id = meta.get("req_id").cloned().unwrap_or(Value::Null);

        let result = if packet.channel != Channel::Files {
            Err(FileError::new("invalid_request", "not a files packet"))
        } else {
            self.dispatch(packet, meta)
        };

        match result {
            Ok((mut body, payload)) => {
                body["req_id"] = req_id;
                FramePacket::with_json(Channel::Files, packet_kind::FILE_RESPONSE, &body, payload)
                    .unwrap_or_else(|_| error_packet(Value::Null, &internal_error()))
            }
            Err(err) => error_packet(req_id, &err),
        }
    }

    fn dispatch(&self, packet: &FramePacket, meta: Value) -> Result<(Value, Vec<u8>), FileError> {
        match packet.kind {
            packet_kind::FILE_LIST_DIR => self.list_dir(parse(meta)?),
            packet_kind::FILE_READ_CHUNK => self.read_chunk(parse(meta)?),
            packet_kind::FILE_WRITE_CHUNK => self.write_chunk(parse(meta)?, &packet.payload),
            packet_kind::FILE_MKDIR => self.mkdir(parse(meta)?),
            packet_kind::FILE_DELETE => self.delete(parse(meta)?),
            packet_kind::FILE_RENAME => self.rename(parse(meta)?),
            other => Err(FileError::new(
                "invalid_request",
                format!("unknown files request kind {other}"),
            )),
        }
    }

    /// Expands `~`, requires an absolute path, rejects NUL bytes, and lexically removes
    /// `.`/`..` components (never escaping `/`).
    pub fn resolve_path(&self, raw: &str) -> Result<PathBuf, FileError> {
        if raw.contains('\0') {
            return Err(FileError::new("invalid_path", "path contains NUL byte"));
        }
        let trimmed = raw.trim();
        let expanded = if trimmed.is_empty() || trimmed == "~" {
            self.home.clone()
        } else if let Some(rest) = trimmed.strip_prefix("~/") {
            self.home.join(rest)
        } else {
            PathBuf::from(trimmed)
        };
        if !expanded.is_absolute() {
            return Err(FileError::new(
                "invalid_path",
                format!("path must be absolute: {trimmed}"),
            ));
        }

        let mut normalized = PathBuf::new();
        for component in expanded.components() {
            match component {
                Component::Prefix(p) => normalized.push(p.as_os_str()),
                Component::RootDir => normalized.push(component.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    normalized.pop();
                }
                Component::Normal(part) => normalized.push(part),
            }
        }
        Ok(normalized)
    }

    fn list_dir(&self, req: ListDirReq) -> Result<(Value, Vec<u8>), FileError> {
        let path = self.resolve_path(req.path.as_deref().unwrap_or(""))?;
        let read = fs::read_dir(&path).map_err(|e| FileError::io(e, &path))?;
        let mut entries: Vec<DirEntryInfo> = read
            .filter_map(Result::ok)
            .map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let link_meta = entry.metadata().ok();
                let is_symlink = link_meta
                    .as_ref()
                    .is_some_and(|m| m.file_type().is_symlink());
                let meta = if is_symlink {
                    fs::metadata(entry.path()).ok().or(link_meta)
                } else {
                    link_meta
                };
                DirEntryInfo {
                    name,
                    is_dir: meta.as_ref().is_some_and(|m| m.is_dir()),
                    is_symlink,
                    size: meta.as_ref().map_or(0, |m| m.len()),
                    modified: meta
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .and_then(|d| i64::try_from(d.as_secs()).ok()),
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok((
            json!({
                "path": path.to_string_lossy(),
                "parent": path.parent().map(|p| p.to_string_lossy().into_owned()),
                "entries": entries,
            }),
            Vec::new(),
        ))
    }

    fn read_chunk(&self, req: ReadChunkReq) -> Result<(Value, Vec<u8>), FileError> {
        let len = req.len as usize;
        if len > MAX_FILE_CHUNK_BYTES {
            return Err(chunk_too_large(len));
        }
        let path = self.resolve_path(&req.path)?;
        // `stat` (no open) first so FIFOs and devices are rejected without blocking.
        let meta = fs::metadata(&path).map_err(|e| FileError::io(e, &path))?;
        ensure_regular_file(&meta, &path)?;
        let mut file = open_nonblocking(OpenOptions::new().read(true), &path)?;
        // Re-check the opened handle in case the path was swapped after the `stat`.
        let meta = file.metadata().map_err(|e| FileError::io(e, &path))?;
        ensure_regular_file(&meta, &path)?;
        file.seek(SeekFrom::Start(req.offset))
            .map_err(|e| FileError::io(e, &path))?;
        let mut buf = Vec::with_capacity(len);
        file.take(len as u64)
            .read_to_end(&mut buf)
            .map_err(|e| FileError::io(e, &path))?;
        let size = meta.len();
        let eof = req.offset.saturating_add(buf.len() as u64) >= size;
        Ok((
            json!({
                "path": path.to_string_lossy(),
                "offset": req.offset,
                "len": buf.len(),
                "size": size,
                "eof": eof,
            }),
            buf,
        ))
    }

    fn write_chunk(&self, req: WriteChunkReq, data: &[u8]) -> Result<(Value, Vec<u8>), FileError> {
        if data.len() > MAX_FILE_CHUNK_BYTES {
            return Err(chunk_too_large(data.len()));
        }
        if req.truncate && req.offset != 0 {
            return Err(FileError::new(
                "invalid_request",
                "truncate is only allowed with offset 0",
            ));
        }
        let path = self.resolve_path(&req.path)?;
        match fs::metadata(&path) {
            Ok(meta) => ensure_regular_file(&meta, &path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(FileError::io(e, &path)),
        }
        let mut opts = OpenOptions::new();
        opts.write(true);
        if req.truncate {
            opts.create(true).truncate(true);
        }
        let mut file = open_nonblocking(&mut opts, &path)?;
        let meta = file.metadata().map_err(|e| FileError::io(e, &path))?;
        ensure_regular_file(&meta, &path)?;
        let current_len = meta.len();
        if req.offset > current_len {
            return Err(FileError::new(
                "invalid_request",
                format!(
                    "offset {} is beyond end of file ({current_len})",
                    req.offset
                ),
            ));
        }
        file.seek(SeekFrom::Start(req.offset))
            .map_err(|e| FileError::io(e, &path))?;
        file.write_all(data).map_err(|e| FileError::io(e, &path))?;
        let size = file.metadata().map_err(|e| FileError::io(e, &path))?.len();
        Ok((
            json!({ "path": path.to_string_lossy(), "written": data.len(), "size": size }),
            Vec::new(),
        ))
    }

    fn mkdir(&self, req: PathReq) -> Result<(Value, Vec<u8>), FileError> {
        let path = self.resolve_path(&req.path)?;
        fs::create_dir(&path).map_err(|e| FileError::io(e, &path))?;
        Ok((json!({ "path": path.to_string_lossy() }), Vec::new()))
    }

    fn delete(&self, req: DeleteReq) -> Result<(Value, Vec<u8>), FileError> {
        let path = self.resolve_path(&req.path)?;
        if self.is_protected(&path) {
            return Err(FileError::new(
                "invalid_path",
                format!("refusing to delete {}", path.display()),
            ));
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| FileError::io(e, &path))?;
        let result = if meta.is_dir() {
            if req.recursive {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_dir(&path)
            }
        } else {
            fs::remove_file(&path)
        };
        result.map_err(|e| FileError::io(e, &path))?;
        Ok((json!({ "path": path.to_string_lossy() }), Vec::new()))
    }

    /// `/`, the home directory, and every ancestor of it may never be deleted, compared both
    /// lexically and after resolving symlinks.
    fn is_protected(&self, path: &Path) -> bool {
        if path.parent().is_none() || self.home.starts_with(path) {
            return true;
        }
        let Some(target) = deletion_target(path) else {
            return false;
        };
        let home = fs::canonicalize(&self.home).unwrap_or_else(|_| self.home.clone());
        target.parent().is_none() || home.starts_with(&target) || self.home.starts_with(&target)
    }

    fn rename(&self, req: RenameReq) -> Result<(Value, Vec<u8>), FileError> {
        let from = self.resolve_path(&req.from)?;
        let to = self.resolve_path(&req.to)?;
        fs::symlink_metadata(&from).map_err(|e| FileError::io(e, &from))?;
        if fs::symlink_metadata(&to).is_ok() {
            return Err(FileError::new(
                "already_exists",
                format!("{} already exists", to.display()),
            ));
        }
        fs::rename(&from, &to).map_err(|e| FileError::io(e, &from))?;
        Ok((
            json!({ "from": from.to_string_lossy(), "to": to.to_string_lossy() }),
            Vec::new(),
        ))
    }
}

/// Rejects directories (`is_a_directory`) and FIFOs, sockets, and devices (`not_a_file`).
fn ensure_regular_file(meta: &fs::Metadata, path: &Path) -> Result<(), FileError> {
    if meta.is_dir() {
        return Err(FileError::new(
            "is_a_directory",
            format!("{} is a directory", path.display()),
        ));
    }
    if !meta.is_file() {
        return Err(FileError::new(
            "not_a_file",
            format!("{} is not a regular file", path.display()),
        ));
    }
    Ok(())
}

/// Opens with `O_NONBLOCK` on Unix so a path swapped for a FIFO after the type check cannot
/// block; the flag has no effect on regular-file reads and writes.
fn open_nonblocking(opts: &mut OpenOptions, path: &Path) -> Result<File, FileError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    opts.open(path).map_err(|e| FileError::io(e, path))
}

/// The path that deleting `path` actually removes: symlinks in the parent directories are
/// resolved, the final component is kept as-is (deleting a symlink removes only the link).
fn deletion_target(path: &Path) -> Option<PathBuf> {
    let parent = fs::canonicalize(path.parent()?).ok()?;
    Some(match path.file_name() {
        Some(name) => parent.join(name),
        None => parent,
    })
}

fn parse<T: for<'de> Deserialize<'de>>(meta: Value) -> Result<T, FileError> {
    serde_json::from_value(meta)
        .map_err(|e| FileError::new("invalid_request", format!("malformed request: {e}")))
}

fn chunk_too_large(size: usize) -> FileError {
    FileError::new(
        "chunk_too_large",
        format!("chunk of {size} bytes exceeds maximum {MAX_FILE_CHUNK_BYTES}"),
    )
}

fn internal_error() -> FileError {
    FileError::new("io", "failed to encode response")
}

fn error_packet(req_id: Value, err: &FileError) -> FramePacket {
    let meta = json!({ "req_id": req_id, "code": err.code, "message": err.message });
    FramePacket {
        channel: Channel::Files,
        kind: packet_kind::FILE_ERROR,
        meta_json: serde_json::to_vec(&meta).unwrap_or_else(|_| b"{}".to_vec()),
        payload: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_path_normalization() {
        let h = FilesHandler::new(PathBuf::from("/home/u"));
        assert_eq!(h.resolve_path("").unwrap(), PathBuf::from("/home/u"));
        assert_eq!(
            h.resolve_path("~/a/../b").unwrap(),
            PathBuf::from("/home/u/b")
        );
        assert_eq!(
            h.resolve_path("/../../etc/./x").unwrap(),
            PathBuf::from("/etc/x")
        );
        assert_eq!(h.resolve_path("rel/path").unwrap_err().code, "invalid_path");
        assert_eq!(h.resolve_path("/a\0b").unwrap_err().code, "invalid_path");
    }
}

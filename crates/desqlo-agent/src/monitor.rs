use desqlo_proto::monitor::{MAX_REPORT_BYTES, parse_runs};
use std::io::Read;

pub fn read_summary(path: &std::path::Path) -> Option<String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut raw = String::new();
    file.take(MAX_REPORT_BYTES as u64 + 1)
        .read_to_string(&mut raw)
        .ok()?;
    serde_json::to_string(&parse_runs(&raw)?).ok()
}

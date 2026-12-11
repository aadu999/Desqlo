use std::path::Path;
use std::time::{Duration, Instant};

use desqlo_agent::{FilesHandler, ShellEvent, ShellManager};
use desqlo_proto::{Channel, FramePacket, MAX_FILE_CHUNK_BYTES, packet_kind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

const CHUNK: usize = 128 * 1024;

fn request(kind: u8, meta: Value, payload: Vec<u8>) -> FramePacket {
    FramePacket::with_json(Channel::Files, kind, &meta, payload).unwrap()
}

fn meta_of(packet: &FramePacket) -> Value {
    packet.parse_meta().unwrap()
}

/// Sends a request and asserts a `FILE_RESPONSE` echoing `req_id`.
fn ok(
    handler: &FilesHandler,
    kind: u8,
    req_id: u64,
    mut meta: Value,
    payload: Vec<u8>,
) -> (Value, Vec<u8>) {
    meta["req_id"] = json!(req_id);
    let resp = handler.handle(&request(kind, meta, payload));
    assert_eq!(resp.channel, Channel::Files);
    let body = meta_of(&resp);
    assert_eq!(
        resp.kind,
        packet_kind::FILE_RESPONSE,
        "expected FILE_RESPONSE for kind {kind}, got {body}"
    );
    assert_eq!(body["req_id"], json!(req_id));
    (body, resp.payload)
}

/// Sends a request and asserts a `FILE_ERROR` with `code`, echoing `req_id`.
fn err(
    handler: &FilesHandler,
    kind: u8,
    req_id: u64,
    mut meta: Value,
    payload: Vec<u8>,
    code: &str,
) {
    meta["req_id"] = json!(req_id);
    let resp = handler.handle(&request(kind, meta, payload));
    assert_eq!(resp.channel, Channel::Files);
    let body = meta_of(&resp);
    assert_eq!(
        resp.kind,
        packet_kind::FILE_ERROR,
        "expected FILE_ERROR {code} for kind {kind}, got {body}"
    );
    assert_eq!(body["req_id"], json!(req_id), "{body}");
    assert_eq!(body["code"], json!(code), "{body}");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert!(resp.payload.is_empty());
}

fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn test_file_chunk_limit_and_error_paths() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().to_path_buf();
    let h = FilesHandler::new(root.clone());
    let mut id = 0u64;
    let mut next = || {
        id += 1;
        id
    };

    // --- 256 KiB upload in two 128 KiB chunks ---
    let mut data = vec![0u8; 2 * CHUNK];
    getrandom::fill(&mut data).unwrap();
    let file = root.join("blob.bin");

    let (body, _) = ok(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&file), "offset": 0, "truncate": true }),
        data[..CHUNK].to_vec(),
    );
    assert_eq!(body["written"], json!(CHUNK));
    assert_eq!(body["size"], json!(CHUNK));
    assert_eq!(body["path"], json!(p(&file)));

    let (body, _) = ok(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&file), "offset": CHUNK, "truncate": false }),
        data[CHUNK..].to_vec(),
    );
    assert_eq!(body["written"], json!(CHUNK));
    assert_eq!(body["size"], json!(2 * CHUNK));
    assert_eq!(std::fs::read(&file).unwrap(), data);

    // --- read back via READ_CHUNK (100_000-byte chunks to exercise a short final chunk) ---
    let read_len = 100_000usize;
    let mut downloaded = Vec::new();
    loop {
        let offset = downloaded.len();
        let (body, payload) = ok(
            &h,
            packet_kind::FILE_READ_CHUNK,
            next(),
            json!({ "path": p(&file), "offset": offset, "len": read_len }),
            Vec::new(),
        );
        assert_eq!(body["offset"], json!(offset));
        assert_eq!(body["len"], json!(payload.len()));
        assert_eq!(body["size"], json!(2 * CHUNK));
        downloaded.extend_from_slice(&payload);
        let eof = body["eof"].as_bool().unwrap();
        assert_eq!(
            eof,
            downloaded.len() == data.len(),
            "eof flag at {}",
            downloaded.len()
        );
        if eof {
            break;
        }
        assert_eq!(payload.len(), read_len);
    }
    assert_eq!(downloaded, data);
    assert_eq!(Sha256::digest(&downloaded)[..], Sha256::digest(&data)[..]);

    // Single maximum-size read returns the whole file with eof.
    let (body, payload) = ok(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&file), "offset": 0, "len": MAX_FILE_CHUNK_BYTES }),
        Vec::new(),
    );
    assert_eq!(payload, data);
    assert_eq!(body["eof"], json!(true));

    // Reading past the end yields an empty eof chunk.
    let (body, payload) = ok(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&file), "offset": 10 * CHUNK, "len": 16 }),
        Vec::new(),
    );
    assert!(payload.is_empty());
    assert_eq!(body["eof"], json!(true));

    // A max-size write chunk is accepted.
    let max_file = root.join("max.bin");
    let (body, _) = ok(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&max_file), "offset": 0, "truncate": true }),
        vec![7u8; MAX_FILE_CHUNK_BYTES],
    );
    assert_eq!(body["size"], json!(MAX_FILE_CHUNK_BYTES));

    // --- MKDIR / RENAME / LIST_DIR / DELETE ---
    let dir = root.join("Zdir");
    ok(
        &h,
        packet_kind::FILE_MKDIR,
        next(),
        json!({ "path": p(&dir) }),
        Vec::new(),
    );
    assert!(dir.is_dir());
    err(
        &h,
        packet_kind::FILE_MKDIR,
        next(),
        json!({ "path": p(&dir) }),
        Vec::new(),
        "already_exists",
    );

    let inner = dir.join("inner.txt");
    ok(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&inner), "offset": 0, "truncate": true }),
        b"hello".to_vec(),
    );
    ok(
        &h,
        packet_kind::FILE_MKDIR,
        next(),
        json!({ "path": p(&dir.join("sub")) }),
        Vec::new(),
    );

    let renamed = root.join("blob-renamed.bin");
    let (body, _) = ok(
        &h,
        packet_kind::FILE_RENAME,
        next(),
        json!({ "from": p(&file), "to": p(&renamed) }),
        Vec::new(),
    );
    assert_eq!(body["from"], json!(p(&file)));
    assert_eq!(body["to"], json!(p(&renamed)));
    assert!(!file.exists());
    assert_eq!(std::fs::read(&renamed).unwrap(), data);

    // "~" path lists the handler's home; directories come first, then case-insensitive names.
    ok(
        &h,
        packet_kind::FILE_MKDIR,
        next(),
        json!({ "path": "~/adir" }),
        Vec::new(),
    );
    let (body, _) = ok(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({ "path": "~" }),
        Vec::new(),
    );
    assert_eq!(body["path"], json!(p(&root)));
    assert_eq!(body["parent"], json!(root.parent().map(p)));
    let entries = body["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["adir", "Zdir", "blob-renamed.bin", "max.bin"]);
    let dirs: Vec<bool> = entries
        .iter()
        .map(|e| e["is_dir"].as_bool().unwrap())
        .collect();
    assert_eq!(dirs, [true, true, false, false]);
    let blob = &entries[2];
    assert_eq!(blob["size"], json!(2 * CHUNK));
    assert_eq!(blob["is_symlink"], json!(false));
    assert!(blob["modified"].as_i64().is_some_and(|m| m > 0));

    // Missing path → home dir.
    let (body, _) = ok(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({}),
        Vec::new(),
    );
    assert_eq!(body["path"], json!(p(&root)));

    let (body, _) = ok(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({ "path": p(&dir) }),
        Vec::new(),
    );
    let names: Vec<&str> = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["sub", "inner.txt"]);

    // Non-recursive delete of a non-empty dir fails; recursive succeeds.
    err(
        &h,
        packet_kind::FILE_DELETE,
        next(),
        json!({ "path": p(&dir), "recursive": false }),
        Vec::new(),
        "io",
    );
    assert!(dir.exists());
    ok(
        &h,
        packet_kind::FILE_DELETE,
        next(),
        json!({ "path": p(&dir), "recursive": true }),
        Vec::new(),
    );
    assert!(!dir.exists());
    ok(
        &h,
        packet_kind::FILE_DELETE,
        next(),
        json!({ "path": p(&max_file) }),
        Vec::new(),
    );
    assert!(!max_file.exists());
    err(
        &h,
        packet_kind::FILE_DELETE,
        next(),
        json!({ "path": p(&max_file) }),
        Vec::new(),
        "not_found",
    );

    // --- chunk limits ---
    err(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        4242,
        json!({ "path": p(&root.join("big.bin")), "offset": 0, "truncate": true }),
        vec![0u8; MAX_FILE_CHUNK_BYTES + 1],
        "chunk_too_large",
    );
    assert!(!root.join("big.bin").exists());
    err(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&renamed), "offset": 0, "len": MAX_FILE_CHUNK_BYTES + 1 }),
        Vec::new(),
        "chunk_too_large",
    );

    // --- error paths ---
    err(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({ "path": p(&root.join("does-not-exist")) }),
        Vec::new(),
        "not_found",
    );
    err(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({ "path": "relative/path" }),
        Vec::new(),
        "invalid_path",
    );
    err(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": "rel.bin", "offset": 0, "len": 1 }),
        Vec::new(),
        "invalid_path",
    );
    err(
        &h,
        packet_kind::FILE_LIST_DIR,
        next(),
        json!({ "path": p(&renamed) }),
        Vec::new(),
        "not_a_directory",
    );
    err(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&root), "offset": 0, "len": 1 }),
        Vec::new(),
        "is_a_directory",
    );
    err(
        &h,
        99,
        next(),
        json!({ "path": p(&root) }),
        Vec::new(),
        "invalid_request",
    );
    err(
        &h,
        packet_kind::FILE_RESPONSE,
        next(),
        json!({}),
        Vec::new(),
        "invalid_request",
    );
    // Well-formed JSON missing required fields keeps the req_id.
    err(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&renamed) }),
        Vec::new(),
        "invalid_request",
    );
    err(
        &h,
        packet_kind::FILE_READ_CHUNK,
        next(),
        json!({ "path": p(&renamed), "offset": -1, "len": 1 }),
        Vec::new(),
        "invalid_request",
    );

    // Non-JSON meta → invalid_request with a null req_id.
    let malformed = FramePacket {
        channel: Channel::Files,
        kind: packet_kind::FILE_LIST_DIR,
        meta_json: b"{not json".to_vec(),
        payload: Vec::new(),
    };
    let resp = h.handle(&malformed);
    assert_eq!(resp.kind, packet_kind::FILE_ERROR);
    let body = meta_of(&resp);
    assert_eq!(body["code"], json!("invalid_request"));
    assert_eq!(body["req_id"], Value::Null);

    // Wrong channel is rejected.
    let wrong = FramePacket::with_json(
        Channel::Shell,
        packet_kind::FILE_LIST_DIR,
        &json!({ "req_id": 77 }),
        Vec::new(),
    )
    .unwrap();
    let resp = h.handle(&wrong);
    assert_eq!(resp.kind, packet_kind::FILE_ERROR);
    let body = meta_of(&resp);
    assert_eq!(body["code"], json!("invalid_request"));
    assert_eq!(body["req_id"], json!(77));

    // RENAME onto an existing target.
    let other = root.join("other.txt");
    std::fs::write(&other, b"keep me").unwrap();
    err(
        &h,
        packet_kind::FILE_RENAME,
        next(),
        json!({ "from": p(&renamed), "to": p(&other) }),
        Vec::new(),
        "already_exists",
    );
    assert_eq!(std::fs::read(&other).unwrap(), b"keep me");
    assert!(renamed.exists());
    err(
        &h,
        packet_kind::FILE_RENAME,
        next(),
        json!({ "from": p(&root.join("ghost")), "to": p(&root.join("ghost2")) }),
        Vec::new(),
        "not_found",
    );

    // WRITE_CHUNK with an offset beyond EOF is rejected and leaves the file untouched.
    err(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&other), "offset": 1000, "truncate": false }),
        b"x".to_vec(),
        "invalid_request",
    );
    assert_eq!(std::fs::read(&other).unwrap(), b"keep me");
    // Continuing a non-existent upload (truncate:false) does not create the file.
    err(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&root.join("nope.bin")), "offset": 0, "truncate": false }),
        b"x".to_vec(),
        "not_found",
    );
    assert!(!root.join("nope.bin").exists());
    err(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        next(),
        json!({ "path": p(&root), "offset": 0, "truncate": true }),
        b"x".to_vec(),
        "is_a_directory",
    );

    // DELETE of the handler's home (in any spelling) and of `/` is refused.
    for path in [
        p(&root),
        "~".to_string(),
        String::new(),
        format!("{}/sub/..", p(&root)),
    ] {
        err(
            &h,
            packet_kind::FILE_DELETE,
            next(),
            json!({ "path": path, "recursive": true }),
            Vec::new(),
            "invalid_path",
        );
    }
    err(
        &h,
        packet_kind::FILE_DELETE,
        next(),
        json!({ "path": "/", "recursive": true }),
        Vec::new(),
        "invalid_path",
    );
    assert!(root.is_dir());
    assert!(renamed.exists());
}

/// Runs `f` on a helper thread, failing the test (instead of hanging it) after 5 s.
fn within_deadline<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("{what} blocked"))
}

#[cfg(unix)]
#[test]
fn test_special_files_are_rejected_without_blocking() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixListener;

    let home = tempfile::tempdir().unwrap();
    let root = home.path().to_path_buf();
    let h = FilesHandler::new(root.clone());

    // A FIFO with no writer/reader: a plain open() would block forever.
    let fifo = root.join("pipe");
    let c_path = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    let sock = root.join("sock");
    let _listener = UnixListener::bind(&sock).unwrap();
    let link_to_fifo = root.join("pipe-link");
    std::os::unix::fs::symlink(&fifo, &link_to_fifo).unwrap();

    let mut targets = vec![fifo.clone(), sock, link_to_fifo];
    if Path::new("/dev/null").exists() {
        targets.push("/dev/null".into());
    }
    for (i, target) in targets.into_iter().enumerate() {
        let h2 = h.clone();
        let t = target.clone();
        within_deadline("READ_CHUNK on a special file", move || {
            err(
                &h2,
                packet_kind::FILE_READ_CHUNK,
                100 + i as u64,
                json!({ "path": p(&t), "offset": 0, "len": 16 }),
                Vec::new(),
                "not_a_file",
            )
        });
        for truncate in [false, true] {
            let h2 = h.clone();
            let t = target.clone();
            within_deadline("WRITE_CHUNK on a special file", move || {
                err(
                    &h2,
                    packet_kind::FILE_WRITE_CHUNK,
                    200 + i as u64,
                    json!({ "path": p(&t), "offset": 0, "truncate": truncate }),
                    b"data".to_vec(),
                    "not_a_file",
                )
            });
        }
    }
    assert!(
        std::fs::symlink_metadata(&fifo)
            .unwrap()
            .file_type()
            .is_fifo()
    );

    // Regular files (also through a symlink) still work.
    let file = root.join("plain.txt");
    std::fs::write(&file, b"hello").unwrap();
    let link = root.join("plain-link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let (body, payload) = ok(
        &h,
        packet_kind::FILE_READ_CHUNK,
        1,
        json!({ "path": p(&link), "offset": 0, "len": 16 }),
        Vec::new(),
    );
    assert_eq!(payload, b"hello");
    assert_eq!(body["eof"], json!(true));
    ok(
        &h,
        packet_kind::FILE_WRITE_CHUNK,
        2,
        json!({ "path": p(&link), "offset": 5, "truncate": false }),
        b" world".to_vec(),
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"hello world");
}

#[cfg(unix)]
#[test]
fn test_list_dir_reports_symlinks() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().to_path_buf();
    let h = FilesHandler::new(root.clone());

    std::fs::write(root.join("file.txt"), vec![1u8; 10]).unwrap();
    std::fs::create_dir(root.join("dir")).unwrap();
    std::os::unix::fs::symlink(root.join("file.txt"), root.join("link-file")).unwrap();
    std::os::unix::fs::symlink(root.join("dir"), root.join("link-dir")).unwrap();
    std::os::unix::fs::symlink(root.join("missing"), root.join("link-dangling")).unwrap();

    let (body, _) = ok(
        &h,
        packet_kind::FILE_LIST_DIR,
        1,
        json!({ "path": p(&root) }),
        Vec::new(),
    );
    let entry = |name: &str| -> Value {
        body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} missing: {body}"))
            .clone()
    };
    assert_eq!(entry("file.txt")["is_symlink"], json!(false));
    assert_eq!(entry("dir")["is_symlink"], json!(false));

    let link_file = entry("link-file");
    assert_eq!(link_file["is_symlink"], json!(true));
    assert_eq!(link_file["is_dir"], json!(false));
    assert_eq!(link_file["size"], json!(10), "size of the link target");

    let link_dir = entry("link-dir");
    assert_eq!(link_dir["is_symlink"], json!(true));
    assert_eq!(link_dir["is_dir"], json!(true));

    assert_eq!(entry("link-dangling")["is_symlink"], json!(true));
    assert_eq!(entry("link-dangling")["is_dir"], json!(false));
}

#[cfg(unix)]
#[test]
fn test_delete_refuses_home_ancestors_and_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let top = tmp.path().join("top");
    let home = top.join("users").join("me");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("keep.txt"), b"x").unwrap();
    // Aliases of home's ancestors through symlinks.
    std::os::unix::fs::symlink(top.join("users"), tmp.path().join("users-alias")).unwrap();
    std::os::unix::fs::symlink(&top, tmp.path().join("top-alias")).unwrap();
    let h = FilesHandler::new(home.clone());

    let mut id = 0u64;
    for path in [
        top.join("users"),
        top.clone(),
        tmp.path().to_path_buf(),
        tmp.path().join("users-alias").join("me"),
        tmp.path().join("top-alias").join("users"),
        tmp.path().join("top-alias").join("users").join("me"),
    ] {
        id += 1;
        err(
            &h,
            packet_kind::FILE_DELETE,
            id,
            json!({ "path": p(&path), "recursive": true }),
            Vec::new(),
            "invalid_path",
        );
    }
    assert!(home.join("keep.txt").exists());

    // Home itself given through a symlinked home path is protected as well.
    let h_alias = FilesHandler::new(tmp.path().join("users-alias").join("me"));
    err(
        &h_alias,
        packet_kind::FILE_DELETE,
        100,
        json!({ "path": p(&home), "recursive": true }),
        Vec::new(),
        "invalid_path",
    );
    err(
        &h_alias,
        packet_kind::FILE_DELETE,
        101,
        json!({ "path": p(&top), "recursive": true }),
        Vec::new(),
        "invalid_path",
    );

    // Siblings and descendants of home, and a symlink pointing at home, may be deleted
    // (removing the link never touches its target).
    let sibling = top.join("users").join("other");
    std::fs::create_dir(&sibling).unwrap();
    ok(
        &h,
        packet_kind::FILE_DELETE,
        200,
        json!({ "path": p(&sibling), "recursive": true }),
        Vec::new(),
    );
    assert!(!sibling.exists());
    let home_link = tmp.path().join("home-link");
    std::os::unix::fs::symlink(&home, &home_link).unwrap();
    ok(
        &h,
        packet_kind::FILE_DELETE,
        201,
        json!({ "path": p(&home_link), "recursive": true }),
        Vec::new(),
    );
    assert!(std::fs::symlink_metadata(&home_link).is_err());
    assert!(home.join("keep.txt").exists());
    ok(
        &h,
        packet_kind::FILE_DELETE,
        202,
        json!({ "path": p(&home.join("keep.txt")) }),
        Vec::new(),
    );
}

fn process_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        // A reaped process disappears from /proc; a zombie would still be listed.
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // SAFETY: signal 0 only checks for existence/permission.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn wait_gone(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while process_alive(pid) {
        assert!(
            Instant::now() < deadline,
            "shell pid {pid} still alive after close"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Collects shell output for `shell_id` until `needle` appears, returning the decoded text.
async fn read_until(
    rx: &mut mpsc::UnboundedReceiver<ShellEvent>,
    shell_id: &str,
    needle: &str,
) -> String {
    let mut out = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = rx.recv().await {
            match event {
                ShellEvent::Data { shell_id: id, data } if id == shell_id => {
                    out.extend_from_slice(&data);
                    if String::from_utf8_lossy(&out).contains(needle) {
                        return true;
                    }
                }
                ShellEvent::Exit { shell_id: id, code } if id == shell_id => {
                    panic!("shell {id} exited early with {code:?}");
                }
                _ => {}
            }
        }
        false
    })
    .await;
    let text = String::from_utf8_lossy(&out).into_owned();
    assert!(
        matches!(result, Ok(true)),
        "did not see {needle:?} in shell output: {text:?}"
    );
    text
}

#[tokio::test]
async fn test_pty_shell_roundtrip_and_cleanup() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut shells = ShellManager::new(tx);
    assert!(shells.is_empty());

    shells.open("s1", 80, 24).unwrap();
    assert_eq!(shells.len(), 1);
    assert!(
        shells.open("s1", 80, 24).is_err(),
        "duplicate shell id must be rejected"
    );
    assert!(shells.open("", 80, 24).is_err());
    assert!(shells.open(&"x".repeat(65), 80, 24).is_err());
    assert_eq!(shells.len(), 1);

    // The echoed command line contains `DESQLO_%s_OK`, never the expanded marker, so only
    // real command output can satisfy the match (portable across bash/zsh/fish/sh).
    shells
        .write("s1", b"printf 'DESQLO_%s_OK\\n' PTY\n")
        .unwrap();
    read_until(&mut rx, "s1", "DESQLO_PTY_OK").await;

    shells.resize("s1", 120, 40).unwrap();
    shells.write("s1", b"stty size | sed 's/ /x/'\n").unwrap();
    read_until(&mut rx, "s1", "40x120").await;

    assert!(shells.write("missing", b"x").is_err());
    assert!(shells.resize("missing", 1, 1).is_err());
    assert_eq!(shells.pid("missing"), None);

    // Closing one shell kills only that shell.
    shells.open("s2", 80, 24).unwrap();
    let pid1 = shells.pid("s1").expect("s1 pid");
    let pid2 = shells.pid("s2").expect("s2 pid");
    assert_ne!(pid1, pid2);
    assert!(process_alive(pid1));
    assert!(process_alive(pid2));

    shells.close("s2");
    assert_eq!(shells.len(), 1);
    assert_eq!(shells.pid("s2"), None);
    wait_gone(pid2);
    assert!(process_alive(pid1));
    shells.close("s2"); // closing an unknown id is a no-op

    // The id can be reused once closed.
    shells.open("s2", 80, 24).unwrap();
    let pid2b = shells.pid("s2").expect("reopened s2 pid");
    assert_eq!(shells.len(), 2);

    shells.close_all();
    assert!(shells.is_empty());
    wait_gone(pid1);
    wait_gone(pid2b);

    // Every spawned shell (s1, s2, reopened s2) reports an Exit after close.
    let mut exited: Vec<String> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = rx.recv().await {
            if let ShellEvent::Exit { shell_id, .. } = event {
                exited.push(shell_id);
                if exited.len() == 3 {
                    break;
                }
            }
        }
    })
    .await;
    exited.sort();
    assert_eq!(exited, ["s1", "s2", "s2"]);
}

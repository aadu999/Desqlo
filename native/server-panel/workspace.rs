use super::*;
use data_encoding::HEXLOWER;
use serde_json::{Value, json};
use std::os::unix::process::CommandExt;
fn name_ok(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn state(dir: &Path) -> Value {
    let file = dir.join("session.json");
    if private(&file, false) {
        serde_json::from_slice(&fs::read(file).unwrap_or_default()).unwrap_or_default()
    } else {
        Value::Null
    }
}
fn base(p: &Panel) -> PathBuf {
    p.home.join(".local/share/desqlo/workspaces")
}
fn path(p: &Panel, name: &str) -> Result<PathBuf> {
    if !name_ok(name) {
        return Err("Use a lowercase name up to 32 characters with digits or hyphens.".into());
    }
    mkdir(&base(p))?;
    let dir = base(p).join(name);
    mkdir(&dir)?;
    mkdir(&dir.join("identity"))?;
    Ok(dir)
}
fn check(size: &str, tool: &str) -> Result<()> {
    if !matches!(size, "1280x720" | "1600x900" | "1920x1080")
        || !matches!(
            tool,
            "" | "codex"
                | "claude"
                | "copilot"
                | "opencode"
                | "freehand"
                | "antigravity"
                | "gemini"
        )
    {
        return Err("Choose a supported resolution and agent.".into());
    }
    Ok(())
}
pub fn action(p: &Panel, n: i32, f: &[String]) -> Result<String> {
    if !cfg!(target_os = "linux") {
        return Err("Linux workspaces require Xvfb and XFCE.".into());
    }
    if n == 43 {
        mkdir(&base(p))?;
        let mut entries = vec![];
        for item in fs::read_dir(base(p)).map_err(|e| e.to_string())?.flatten() {
            let dir = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            if name_ok(&name)
                && private(&dir, true)
                && private(&dir.join("identity/config.json"), false)
            {
                let state = state(&dir);
                entries.push(format!(
                    "{name} · {} {}",
                    state["state"].as_str().unwrap_or("Stopped"),
                    state["size"].as_str().unwrap_or("")
                ));
            }
        }
        return Ok(if entries.is_empty() {
            "No paired workspaces.".into()
        } else {
            entries.join("\n")
        });
    }
    let mut f = f.to_vec();
    if f[4] == "None" {
        f[4].clear();
    }
    let dir = path(p, &f[0])?;
    let cfg = dir.join("identity/config.json");
    match n {
        40 => enroll(&p.bin, &cfg, &f[1], &f[2], &f[0]),
        41 => {
            check(&f[3], &f[4])?;
            fingerprint(&p.bin, &cfg)?;
            for name in [
                "xvfb-run",
                "Xvfb",
                "xauth",
                "dbus-run-session",
                "xfce4-session",
            ] {
                if tools::find(&p.home, name).is_empty() {
                    return Err(format!("Install {name} first."));
                }
            }
            let mut child = clean(&mut Command::new(&p.exe))
                .args(["--workspace", &f[0], &f[3], &f[4]])
                .process_group(0)
                .spawn()
                .map_err(|e| e.to_string())?;
            thread::sleep(Duration::from_millis(250));
            if child.try_wait().ok().flatten().is_some() {
                return Err("Workspace already running or unable to start.".into());
            }
            thread::spawn(move || {
                let _ = child.wait();
            });
            Ok("Starting view-only workspace. Refresh for status.".into())
        }
        42 => {
            let s = state(&dir);
            let id = s["id"]
                .as_str()
                .filter(|x| x.len() == 24 && x.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("No running workspace.")?;
            write(&dir.join(format!("stop-{id}")), b"", false)?;
            Ok("Stop requested for this workspace session.".into())
        }
        _ => Err("Invalid action.".into()),
    }
}
pub fn run(p: &Panel, args: &[String]) -> Result<()> {
    let [name, size, tool] = args else {
        return Err("Expected workspace name, size and optional CLI.".into());
    };
    check(size, tool)?;
    let dir = path(p, name)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|_| "Workspace busy")?;
    let id = HEXLOWER.encode(&random::<12>()?);
    let home = dir.join("home");
    mkdir(&home)?;
    mkdir(&home.join("Projects"))?;
    let runtime = env::temp_dir().join(format!("desqlo-{id}"));
    fs::create_dir(&runtime).map_err(|e| e.to_string())?;
    let state = dir.join("session.json");
    let stop = dir.join(format!("stop-{id}"));
    let publish = |phase: &str| {
        write(
            &state,
            json!({"id":id,"state":phase,"size":size,"tool":tool})
                .to_string()
                .as_bytes(),
            true,
        )
    };
    let mut child = Command::new("/bin/bash")
        .arg(host_tool(&p.bin, "desqlo-virtual-desktop"))
        .arg(size)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C.UTF-8")
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("TMPDIR", &runtime)
        .env("DESQLO_AGENT_BIN", host_tool(&p.bin, "desqlo-agent"))
        .env("DESQLO_AGENT_CONFIG", dir.join("identity/config.json"))
        .env("DESQLO_NAMED_WORKSPACE", "1")
        .env("DESQLO_WORKSPACE_TOOL", tool)
        .env("DESQLO_HOST_PROFILE", "observer")
        .current_dir(home.join("Projects"))
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut ready = false;
    let _ = publish("Starting");
    while child.try_wait().is_ok_and(|s| s.is_none()) {
        if stop.exists() {
            let _ = publish("Stopping");
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGINT);
            }
            stop_group(&mut child);
            break;
        }
        if !ready && runtime.join("ready").exists() {
            ready = true;
            let _ = publish("Running");
        }
        thread::sleep(Duration::from_millis(400));
    }
    let _ = fs::remove_file(state);
    let _ = fs::remove_file(stop);
    let _ = fs::remove_dir_all(runtime);
    Ok(())
}
fn stop_group(p: &mut Child) {
    for _ in 0..80 {
        if p.try_wait().ok().flatten().is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
    unsafe {
        libc::kill(-(p.id() as i32), libc::SIGKILL);
    }
    let _ = p.wait();
}

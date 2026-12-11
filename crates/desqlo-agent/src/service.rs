use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

pub const SYSTEMD_UNIT_NAME: &str = "desqlo-agent.service";
pub const LAUNCHD_LABEL: &str = "one.desqlo.agent";

fn quote_systemd(arg: &str) -> String {
    format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `systemd --user` unit running the agent in the user's session (GUI when logged in,
/// Shell + Files otherwise).
pub fn render_systemd_unit(bin_path: &Path, config_path: &Path) -> String {
    format!(
        "[Unit]\n\
         Description=Desqlo remote access agent\n\
         After=network-online.target graphical-session.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} --config {} run\n\
         Restart=always\n\
         RestartSec=5\n\
         Environment=RUST_LOG=info\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        quote_systemd(&bin_path.to_string_lossy()),
        quote_systemd(&config_path.to_string_lossy()),
    )
}

/// `launchd` LaunchAgent plist (runs in the logged-in Aqua session).
pub fn render_launchd_plist(bin_path: &Path, config_path: &Path, log_path: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{bin}</string>
    <string>--config</string>
    <string>{config}</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
        label = LAUNCHD_LABEL,
        bin = escape_xml(&bin_path.to_string_lossy()),
        config = escape_xml(&config_path.to_string_lossy()),
        log = escape_xml(&log_path.to_string_lossy()),
    )
}

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("running {cmd:?}"))?;
    if !status.success() {
        bail!("{cmd:?} exited with {status}");
    }
    Ok(())
}

/// Canonicalizes binary and config paths so service managers never see relative `--config` args.
fn resolve_service_paths(bin_path: &Path, config_path: &Path) -> Result<(PathBuf, PathBuf)> {
    let bin = bin_path
        .canonicalize()
        .with_context(|| format!("resolving {}", bin_path.display()))?;
    let cfg = config_path
        .canonicalize()
        .with_context(|| format!("resolving {}", config_path.display()))?;
    Ok((bin, cfg))
}

/// Installs and starts the per-user service. Returns the written unit/plist path.
pub fn install_user_service(bin_path: &Path, config_path: &Path) -> Result<PathBuf> {
    let (bin_path, config_path) = resolve_service_paths(bin_path, config_path)?;

    if cfg!(target_os = "macos") {
        let home = dirs::home_dir().ok_or_else(|| anyhow!("no home directory"))?;
        let dir = home.join("Library/LaunchAgents");
        fs::create_dir_all(&dir)?;
        let plist = dir.join(format!("{LAUNCHD_LABEL}.plist"));
        let log = home.join("Library/Logs/desqlo-agent.log");
        fs::write(&plist, render_launchd_plist(&bin_path, &config_path, &log))?;
        let _ = Command::new("launchctl").arg("unload").arg(&plist).status();
        run(Command::new("launchctl").arg("load").arg("-w").arg(&plist))?;
        Ok(plist)
    } else if cfg!(target_os = "linux") {
        let dir = dirs::config_dir()
            .ok_or_else(|| anyhow!("no config directory"))?
            .join("systemd/user");
        fs::create_dir_all(&dir)?;
        let unit = dir.join(SYSTEMD_UNIT_NAME);
        fs::write(&unit, render_systemd_unit(&bin_path, &config_path))?;
        run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
        run(Command::new("systemctl").args(["--user", "enable", "--now", SYSTEMD_UNIT_NAME]))?;
        Ok(unit)
    } else {
        bail!("service installation is only supported on Linux and macOS")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_service_templates() {
        let unit = render_systemd_unit(Path::new("/opt/d q/agent"), Path::new("/c/config.json"));
        assert!(unit.contains("ExecStart=\"/opt/d q/agent\" --config \"/c/config.json\" run"));
        assert!(unit.contains("WantedBy=default.target"));

        let plist = render_launchd_plist(
            Path::new("/Applications/A&B/agent"),
            Path::new("/c.json"),
            Path::new("/log"),
        );
        assert!(plist.contains("<string>/Applications/A&amp;B/agent</string>"));
        assert!(plist.contains(LAUNCHD_LABEL));
    }

    #[test]
    fn test_resolve_service_paths_canonicalizes_relative_config() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("desqlo-agent");
        let cfg = dir.path().join("agent.json");
        fs::write(&bin, b"").unwrap();
        fs::write(&cfg, b"{}").unwrap();

        let rel_cfg = dir.path().join(".").join("agent.json");
        let (abs_bin, abs_cfg) = resolve_service_paths(&bin, &rel_cfg).unwrap();
        assert!(abs_bin.is_absolute());
        assert!(abs_cfg.is_absolute());
        assert!(!abs_cfg.to_string_lossy().contains("/./"));
    }
}

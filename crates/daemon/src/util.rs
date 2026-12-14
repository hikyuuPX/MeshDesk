//! 配置目录、token 与私有文件写入。

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// 状态目录：默认 `~/.config/meshdesk`，可用 `MESHDESK_STATE_DIR` 覆盖（测试用）。
pub fn state_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("MESHDESK_STATE_DIR") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    let dirs = directories::ProjectDirs::from("dev", "meshdesk", "meshdesk")
        .context("无法确定用户配置目录")?;
    Ok(dirs.config_dir().to_path_buf())
}

/// 读取或生成本地 API token（32 字节随机数，十六进制）。
pub fn ensure_token(dir: &Path) -> Result<String> {
    let path = dir.join("token");
    if let Ok(existing) = fs::read_to_string(&path) {
        let token = existing.trim().to_string();
        if token.len() >= 32 {
            return Ok(token);
        }
    }
    let token = random_hex(32);
    write_private(&path, token.as_bytes()).context("写入 token 失败")?;
    Ok(token)
}

/// 以 0600 权限原子写入文件（临时文件 + rename）。
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    // 不能用 `with_extension`：它会把 `config.toml` 变成 `config.tmp`。
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp_name);
    {
        let mut file = fs::File::create(&tmp).context("创建临时文件失败")?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path).context("替换目标文件失败")?;
    Ok(())
}

/// 生成 `n` 字节随机数的十六进制字符串。
pub fn random_hex(n: usize) -> String {
    use rand::RngCore;

    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    let mut out = String::with_capacity(n * 2);
    for byte in buf {
        write!(&mut out, "{byte:02x}").expect("写入 String 不会失败");
    }
    out
}

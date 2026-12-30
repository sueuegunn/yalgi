//! 設定フォルダへの読み書き。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// 設定の保存先。環境変数 `YALGI_CONFIG_DIR` で変えられる。
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("YALGI_CONFIG_DIR") {
        Some(dir) => Some(dir.into()),
        None => Some(dirs::config_dir()?.join("yalgi")),
    }
}

/// まだ無いファイルは空として読む。
pub fn read(file: &Path) -> io::Result<String> {
    match fs::read_to_string(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

pub fn write(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    // 書いている途中で終了しても、前の内容が壊れないようにする
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(temporary, file)
}

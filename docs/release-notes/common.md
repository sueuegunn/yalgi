## インストール

**Windows**: `yalgi_*_windows_x64.zip` を展開し、中の `yalgi.exe` を好きな場所に置いて開いてください。インストーラーはありません。
署名がないため、初回は「Windows によって PC が保護されました」と出ます。「詳細情報」→「実行」で進めます。

**macOS**（12 以降）: `yalgi_*_macos_universal.dmg` を開き、yalgi を「アプリケーション」に入れてください。
署名と公証がないため、初回は「壊れている」「開けません」と出ます。ターミナルで次を実行してから開いてください。

```sh
xattr -cr /Applications/yalgi.app
```

更新するときは、`yalgi.exe` か yalgi.app を置き換えるだけです。設定は Windows では `%APPDATA%\yalgi`、macOS では `~/Library/Application Support/yalgi` にあり、そのまま残ります。

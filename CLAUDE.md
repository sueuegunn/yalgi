# yalgi

- Windows と macOS の両方で動かす。手元で macOS を試せないときは、GitHub Actions の「検査」の結果と、そこに付く画面の画像で確かめる

## リリース

- バージョンを上げるコミットで、`Cargo.toml` と `Cargo.lock` の版を変え、`docs/release-notes/v<バージョン>.md` に変更点を書く。ないとリリースのワークフローが失敗する
- 変更点は使う人の目線で書く。インストール方法は `docs/release-notes/common.md` にあり、ワークフローが後ろに付ける
- `v<バージョン>` のタグを push すると、GitHub Actions が Windows の zip と macOS の dmg を作って下書きのリリースに置く。公開は GitHub の画面から手で行う

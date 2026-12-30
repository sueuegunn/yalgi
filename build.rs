fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // GPUI は、番号 1 のアイコンをウィンドウに使う。Windows 以外では何もしない
    embed_resource::compile("assets/icon.rc", embed_resource::NONE).manifest_optional().unwrap();
}

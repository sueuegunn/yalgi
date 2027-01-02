#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod add_view;
mod app_view;
mod branch_tree;
mod columns;
mod date;
mod fonts;
mod git;
mod graph;
mod graph_paint;
mod history;
mod history_view;
mod lines;
mod overview;
mod remote_tags;
mod repo_list;
mod scrollbar;
mod settings;
mod storage;
mod text_field;
mod toolbar;
mod workspace;

use std::{path::PathBuf, time::Instant};

use app_view::AppView;
use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions, prelude::*, px,
    size,
};

actions!(yalgi, [Quit]);

/// 使い方: `yalgi [一覧に追加して開くリポジトリのパス] [--bench 結果の出力先]`
fn main() {
    let started = Instant::now();
    let mut path = None;
    let mut bench = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            bench = args.next().map(PathBuf::from);
        } else {
            path = Some(PathBuf::from(arg));
        }
    }

    // 全コミットを 1 度ずつ読むので、libgit2 のキャッシュ (最大 256MB) は効かずにメモリだけ使う。
    // SAFETY: まだほかのスレッドを作っておらず、libgit2 も使っていない。
    unsafe { git2::opts::enable_caching(false) };

    gpui_platform::application().run(move |cx: &mut App| {
        // macOS では、メニューがないと Cmd+Q で終了できない
        if cfg!(target_os = "macos") {
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus([Menu::new("yalgi").items([MenuItem::action("Quit yalgi", Quit)])]);
        }
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        let options = WindowOptions {
            // これより狭いと、コミットメッセージがほとんど読めない
            window_min_size: Some(size(px(960.), px(480.))),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("yalgi".into()), ..Default::default() }),
            ..Default::default()
        };
        // 計測では、普段使っている一覧を読みも書きもしない
        let config = if bench.is_some() { None } else { storage::config_dir() };
        cx.open_window(options, move |window, cx| cx.new(|cx| AppView::new(config, path, started, bench, window, cx)))
            .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

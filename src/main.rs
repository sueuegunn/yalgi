#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod date;
mod date_field;
mod graph;
mod graph_paint;
mod history;
mod history_view;

use std::{path::PathBuf, time::Instant};

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use history_view::HistoryView;

/// 使い方: `yalgi [リポジトリのパス] [--bench 結果の出力先]`
fn main() {
    let started = Instant::now();
    let mut path = PathBuf::from(".");
    let mut bench = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            bench = args.next().map(PathBuf::from);
        } else {
            path = arg.into();
        }
    }

    // 全コミットを 1 度ずつ読むので、libgit2 のキャッシュ (最大 256MB) は効かずにメモリだけ使う。
    // SAFETY: まだほかのスレッドを作っておらず、libgit2 も使っていない。
    unsafe { git2::opts::enable_caching(false) };

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("yalgi - {}", path.display()).into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(options, move |_, cx| cx.new(|cx| HistoryView::new(path, started, bench, cx))).detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}

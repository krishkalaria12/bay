//! Run headless GPUI from main, as required by AppKit. Support test discovery by nextest.
#[path = "../src/hosted.rs"]
#[allow(dead_code)]
mod hosted;
#[path = "integration/auxiliary_windows.rs"]
mod mock;

fn main() {
    if std::env::args().any(|arg| arg == "--ignored") {
        return;
    }
    if std::env::args().any(|arg| arg == "--list") {
        println!("hosted_loading_pill: test");
        return;
    }
    gpui_platform::headless().run(|cx| {
        std::panic::set_hook(Box::new({
            let default = std::panic::take_hook();
            move |error| {
                default(error);
                std::process::exit(1)
            }
        }));
        cx.spawn(async move |cx| {
            mock::loading_pill::check(cx);
            std::process::exit(0);
        })
        .detach();
    });
}

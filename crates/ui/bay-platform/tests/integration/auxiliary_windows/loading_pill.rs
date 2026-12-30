//! Drive only requested refreshes through the Chromium adapter. The renderer
//! supplies sized RGBA buffers without touching a GPU or a native window.
use super::*;

thread_local! {
    static PILLS: RefCell<HashMap<u64, (u64, ffi::LoadingPill)>> = RefCell::new(HashMap::new());
    static SCALE: Cell<f32> = const { Cell::new(1.) };
    static PENDING: Cell<bool> = const { Cell::new(false) };
    static FRAMES: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<u64> = const { Cell::new(0) };
}
unsafe extern "C" fn dimensions(
    _: *mut c_void,
    _: *mut ffi::Window,
    state: *mut ffi::WindowState,
) -> i32 {
    unsafe {
        (*state).content_width = 1920.;
        (*state).content_height = 1080.;
        (*state).scale_factor = SCALE.get();
        (*state).flags = ffi::WINDOW_ACTIVE | ffi::WINDOW_VISIBLE;
    }
    1
}
unsafe extern "C" fn detach_window(_: *mut c_void, window: *mut ffi::Window) {
    PILLS.with_borrow_mut(HashMap::clear);
    native_detach(window.addr());
}
unsafe extern "C" fn request(_: *mut c_void, _: *mut ffi::Window) {
    PENDING.set(true);
}
unsafe extern "C" fn mount(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: ffi::Str,
    reply: ffi::MountFn,
    context: *mut c_void,
) {
    let id = NEXT.get();
    NEXT.set(id + 1);
    unsafe { reply(context, id as u64, 0, ffi::Str::new("")) };
}
unsafe extern "C" fn submit(
    _: *mut c_void,
    _: *mut ffi::Window,
    _: u64,
    frame: *const ffi::Frame,
) -> i32 {
    FRAMES.set(FRAMES.get() + 1);
    BYTES.set(BYTES.get() + unsafe { (*frame).rgba_bytes } as u64);
    0
}

unsafe extern "C" fn pill(
    _: *mut c_void,
    _: *mut ffi::Window,
    view: u64,
    lease: u64,
    style: *const ffi::LoadingPill,
) -> u64 {
    PILLS.with_borrow_mut(|all| {
        if style.is_null() {
            if all.get(&view).is_some_and(|(current, _)| *current == lease) {
                all.remove(&view);
            }
            return 0;
        }
        let id = NEXT.get();
        NEXT.set(id + 1);
        all.insert(view, (id as u64, unsafe { style.read() }));
        id as u64
    })
}

struct Panes {
    pages: Vec<gpui::NativeView>,
    loading: bool,
}
impl gpui::Render for Panes {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::prelude::*;
        gpui::div()
            .size_full()
            .flex()
            .children(self.pages.iter().enumerate().map(|(i, page)| {
                let mut pane = gpui::div()
                    .id(i)
                    .relative()
                    .flex_1()
                    .h_full()
                    .child(bay_widgets::rounded_page(page.clone(), 12., 12.));
                if self.loading {
                    let color = gpui::rgba(0x33445599);
                    if cx.reduce_motion() || !adapter::animate_loading_pill(page, color, window) {
                        pane = pane.child(bay_widgets::loading_pill::drawn(color));
                    }
                }
                pane
            }))
    }
}
pub fn check(cx: &mut gpui::AsyncApp) {
    use gpui::AppContext as _;
    for (scale, pages, ticks, reduced, legacy) in [
        (1., 1, 180, false, false),
        (2., 2, 180, false, false),
        (1., 2, 10_800, false, false),
        (1., 1, 180, true, false),
        (1., 1, 180, false, true),
    ] {
        setup_with(|api| {
            api.page_loading_pill = Some(pill);
            if legacy {
                api.struct_size = std::mem::offset_of!(ffi::HostApi, page_loading_pill) as u32;
            }
            api.window_request_frame = Some(request);
            api.window_detach = Some(detach_window);
            api.frame_submit = Some(submit);
            api.page_mount = Some(mount);
            api.window_get_state = Some(dimensions);
        });
        SCALE.set(scale);
        cx.update(|cx| {
            cx.set_reduce_motion(reduced);
            cx.set_interface_scale(1.);
        });
        let (chrome, adapter, backend) = backend(false);
        let delegate = NATIVE.with_borrow(|all| all[&chrome.native().addr()].delegate);
        let window = cx.update(|cx| {
            let options = gpui::WindowOptions {
                low_power_frame_interval: None,
                thermal_frame_interval: None,
                ..Default::default()
            };
            cx.open_platform_window(options, backend, |window, cx| {
                adapter::register(window.window_handle(), &adapter);
                let pages = (0..pages)
                    .map(|i| {
                        let page = shell::PageView::new(
                            i,
                            false,
                            "",
                            None,
                            None,
                            &format!("page-{i}"),
                            false,
                        )
                        .unwrap();
                        adapter::attach_page(&page, window, cx).unwrap()
                    })
                    .collect();
                cx.new(|_| Panes {
                    pages,
                    loading: false,
                })
            })
            .unwrap()
        });
        let tick = || {
            drain();
            if PENDING.replace(false) {
                unsafe { delegate.frame.unwrap()(delegate.context) };
                drain();
            }
        };
        for _ in 0..5 {
            tick();
        }
        assert!(!PENDING.get());
        let loading = |cx: &mut gpui::AsyncApp, value| {
            window
                .update(cx, |view, _, cx| {
                    view.loading = value;
                    cx.notify();
                })
                .unwrap();
        };
        FRAMES.set(0);
        BYTES.set(0);
        loading(cx, true);
        for _ in 0..ticks {
            tick();
        }
        assert_eq!(FRAMES.get(), if legacy { ticks } else { 1 });
        assert_eq!(
            PILLS.with_borrow(HashMap::len),
            if reduced || legacy { 0 } else { pages as usize }
        );
        loading(cx, false);
        tick();
        let frames = if legacy { ticks + 1 } else { 2 };
        assert_eq!(FRAMES.get(), frames);
        assert_eq!(
            BYTES.get(),
            frames * 1920 * 1080 * 4 * (scale as u64).pow(2)
        );
        assert!(PILLS.with_borrow(HashMap::is_empty));
        tick();
        assert!(!PENDING.get());
        assert_eq!(FRAMES.get(), frames);
        if scale == 2. {
            loading(cx, true);
            tick();
            let original = PILLS.with_borrow(|all| all[&1].0);
            window
                .update(cx, |view, _, cx| {
                    view.pages.remove(0);
                    cx.notify();
                })
                .unwrap();
            tick();
            PILLS.with_borrow(|all| {
                assert_eq!(all.len(), 1);
                assert_eq!(all[&1].0, original);
            });
            // Moving to a 1x display changes the frame and preserves DIP sizes.
            let mut state = chrome.state();
            state.scale_factor = 1.;
            state.content_width = 1280.;
            unsafe { delegate.state.unwrap()(delegate.context, ffi::WINDOW_EVENT_STATE, &state) };
            tick();
            assert_eq!(PILLS.with_borrow(|all| all[&1].0), original);
            cx.update(|cx| cx.set_interface_scale(1.25));
            tick();
            PILLS.with_borrow(|all| {
                let (lease, style) = &all[&1];
                assert_ne!(*lease, original);
                assert_eq!(style.height, 3.75);
                assert_eq!(style.duration_ms, 560);
                assert_eq!(style.widths[18], 80.);
                assert_eq!(style.widths[54], 37.5);
                assert_eq!(
                    style.rgba,
                    [0x33, 0x44, 0x55, 0x99].map(|c| c as f32 / 255.)
                );
            });
            cx.update(|cx| cx.set_reduce_motion(true));
            tick();
            assert!(PILLS.with_borrow(HashMap::is_empty));
            cx.update(|cx| cx.set_reduce_motion(false));
            tick();
            assert_eq!(PILLS.with_borrow(HashMap::len), 1);
        }
        if pages == 2 && scale == 1. {
            loading(cx, true);
            tick();
            assert_eq!(PILLS.with_borrow(HashMap::len), 2);
            FAIL_RENDER.set(true);
            window.update(cx, |_, window, _| window.refresh()).unwrap();
            tick();
            assert!(!chrome.is_live());
            assert!(PILLS.with_borrow(HashMap::is_empty));
            continue;
        }
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        drain();
        assert!(PILLS.with_borrow(HashMap::is_empty));
    }
    engine::uninstall();
}

//! C11 host ABI. Keep layout assertions in sync with host_abi_compile_test.c.
use std::ffi::{c_char, c_void};
#[repr(C)]
pub struct Window {
    _private: [u8; 0],
}
pub type HitTestFn = unsafe extern "C" fn(*mut c_void, f32, f32, *mut u64) -> i32;
pub type FocusedFn = unsafe extern "C" fn(*mut c_void, u64);
pub type TaskFn = unsafe extern "C" fn(*mut c_void, i32);
pub type ReplyFn = unsafe extern "C" fn(*mut c_void, Str);
pub type EngineReplyFn = unsafe extern "C" fn(*mut c_void, Str);
pub type MountFn = unsafe extern "C" fn(*mut c_void, u64, i32, Str);
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Placement {
    pub id: u64,
    pub order: u64,
    pub bounds: Rect,
    pub content_mask: Rect,
    pub layout_width: f32,
    pub layout_height: f32,
    pub scale: f32,
    pub axis_scale_x: f32,
    pub axis_scale_y: f32,
    pub opacity: f32,
    pub corner_radii: [f32; 4],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Frame {
    pub abi_version: u32,
    pub generation: u64,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub stride_bytes: usize,
    pub scale_factor: f32,
    pub rgba: *const u8,
    pub rgba_bytes: usize,
    pub placements: *const Placement,
    pub placement_count: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Str {
    pub data: *const c_char,
    pub length: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub has_origin: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowState {
    pub struct_size: u32,
    pub flags: u32,
    pub frame: WindowFrame,
    pub content_width: f32,
    pub content_height: f32,
    pub scale_factor: f32,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub modifiers: u32,
    pub content_origin_x: f32,
    pub content_origin_y: f32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointerEvent {
    pub struct_size: u32,
    pub kind: u32,
    pub button: u32,
    pub click_count: u32,
    pub modifiers: u32,
    pub x: f32,
    pub y: f32,
    pub first_mouse: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WheelEvent {
    pub struct_size: u32,
    pub modifiers: u32,
    pub x: f32,
    pub y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub unit: u32,
    pub phase: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct KeyEvent {
    pub struct_size: u32,
    pub kind: u32,
    pub modifiers: u32,
    pub is_repeat: i32,
    pub key: Str,
    pub key_char: Str,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TextInput {
    pub struct_size: u32,
    pub r#type: u32,
    pub caret: Rect,
    pub focus_token: u64,
    pub surrounding_text: Str,
    pub text_start: u32,
    pub has_text: i32,
    pub selection_start: i32,
    pub selection_end: i32,
    pub composition_start: i32,
    pub composition_end: i32,
    pub edit_serial: u64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ImeEdit {
    pub struct_size: u32,
    pub kind: u32,
    pub focus_token: u64,
    pub range_start: i32,
    pub range_end: i32,
    pub selection_start: i32,
    pub selection_end: i32,
    pub text: Str,
    pub serial: u64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppEvent {
    pub struct_size: u32,
    pub kind: u32,
    pub value: i32,
    pub text: Str,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FileDropEvent {
    pub struct_size: u32,
    pub kind: u32,
    pub x: f32,
    pub y: f32,
    pub paths: *const Str,
    pub path_count: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowDelegate {
    pub abi_version: u32,
    pub struct_size: u32,
    pub context: *mut c_void,
    pub state: Option<unsafe extern "C" fn(*mut c_void, u32, *const WindowState)>,
    pub frame: Option<unsafe extern "C" fn(*mut c_void)>,
    pub frame_ready: Option<unsafe extern "C" fn(*mut c_void)>,
    pub hit_test: HitTestFn,
    pub page_focused: FocusedFn,
    pub pointer: Option<unsafe extern "C" fn(*mut c_void, *const PointerEvent)>,
    pub wheel: Option<unsafe extern "C" fn(*mut c_void, *const WheelEvent)>,
    pub key: Option<unsafe extern "C" fn(*mut c_void, *const KeyEvent)>,
    pub key_before_page: Option<unsafe extern "C" fn(*mut c_void, *const KeyEvent, u64)>,
    pub ime_composition: Option<unsafe extern "C" fn(*mut c_void, Str, i32, i32)>,
    pub ime_commit: Option<unsafe extern "C" fn(*mut c_void, Str)>,
    pub detached: Option<unsafe extern "C" fn(*mut c_void)>,
    pub ime_edit: Option<unsafe extern "C" fn(*mut c_void, *const ImeEdit)>,
    pub key_dispatch: Option<unsafe extern "C" fn(*mut c_void, *const KeyEvent, u64)>,
    pub page_pointer: Option<unsafe extern "C" fn(*mut c_void, *const PointerEvent, u64)>,
    pub file_drop: Option<unsafe extern "C" fn(*mut c_void, *const FileDropEvent)>,
    pub a11y_action: Option<unsafe extern "C" fn(*mut c_void, u64, Str)>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WindowParams {
    pub struct_size: u32,
    pub id: Str,
    pub profile: Str,
    pub incognito: i32,
    pub small: i32,
    pub has_frame: i32,
    pub frame: WindowFrame,
    pub title: Str,
    pub handoff_key: Str,
    pub adopt_id: Str,
    pub kind: u32,
    pub min_width: f64,
    pub min_height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FrameParams {
    pub generation: u64,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub scale_factor: f32,
}
#[repr(C)]
pub struct LoadingPill {
    pub rgba: [f32; 4],
    pub height: f32,
    pub duration_ms: u32,
    pub widths: [f64; 73],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostApi {
    pub abi_version: u32,
    pub struct_size: u32,
    pub host: *mut c_void,
    pub post_task: Option<unsafe extern "C" fn(*mut c_void, TaskFn, *mut c_void)>,
    pub reply_quit: Option<unsafe extern "C" fn(*mut c_void, i32)>,
    pub request_quit: Option<unsafe extern "C" fn(*mut c_void)>,
    pub set_dispatch_watch: Option<unsafe extern "C" fn(*mut c_void, i32, i64)>,
    pub engine_abi_version: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
    pub engine_call:
        Option<unsafe extern "C" fn(*mut c_void, Str, Str, Str, EngineReplyFn, *mut c_void)>,
    pub service_invoke:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, Str, Str, Str, ReplyFn, *mut c_void)>,
    pub window_create: Option<
        unsafe extern "C" fn(
            *mut c_void,
            *const WindowParams,
            *const WindowDelegate,
        ) -> *mut Window,
    >,
    pub window_retain: Option<unsafe extern "C" fn(*mut c_void, *mut Window)>,
    pub window_release: Option<unsafe extern "C" fn(*mut c_void, *mut Window)>,
    pub window_close: Option<unsafe extern "C" fn(*mut c_void, *mut Window)>,
    pub window_show: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u32)>,
    pub window_place:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, *const WindowFrame, f64, f64)>,
    pub window_get_state:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, *mut WindowState) -> i32>,
    pub window_command: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u32) -> i32>,
    pub window_set_title: Option<unsafe extern "C" fn(*mut c_void, *mut Window, Str)>,
    pub window_set_opacity: Option<unsafe extern "C" fn(*mut c_void, *mut Window, f32)>,
    pub window_set_text_input:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, *const TextInput)>,
    pub window_request_frame: Option<unsafe extern "C" fn(*mut c_void, *mut Window)>,
    pub reply_key: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64, i32) -> i32>,
    pub frame_reserve:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, *const FrameParams, *mut u64) -> i32>,
    pub frame_submit:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64, *const Frame) -> i32>,
    pub frame_cancel: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64) -> i32>,
    pub page_mount:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, Str, MountFn, *mut c_void)>,
    pub page_attach: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64, u64) -> i32>,
    pub page_detach: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64) -> i32>,
    pub page_activate: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64) -> i32>,
    pub page_focus: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64) -> i32>,
    pub page_unmount: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64) -> i32>,
    pub page_command:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64, Str, Str, ReplyFn, *mut c_void)>,
    pub window_detach: Option<unsafe extern "C" fn(*mut c_void, *mut Window)>,
    pub page_release_offer: Option<unsafe extern "C" fn(*mut c_void, Str)>,
    pub window_set_a11y_tree: Option<unsafe extern "C" fn(*mut c_void, *mut Window, Str)>,
    pub window_set_cursor: Option<unsafe extern "C" fn(*mut c_void, *mut Window, u32)>,
    pub page_loading_pill:
        Option<unsafe extern "C" fn(*mut c_void, *mut Window, u64, u64, *const LoadingPill) -> u64>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppApi {
    pub abi_version: u32,
    pub struct_size: u32,
    pub context: *mut c_void,
    pub app_event: Option<unsafe extern "C" fn(*mut c_void, *const AppEvent)>,
    pub service_event: Option<unsafe extern "C" fn(*mut c_void, Str, Str, Str)>,
    pub page_event: Option<unsafe extern "C" fn(*mut c_void, Str, Str, Str)>,
    pub dispatch: Option<unsafe extern "C" fn(*mut c_void)>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StartParams {
    pub struct_size: u32,
    pub document_root: Str,
    pub args: *const Str,
    pub arg_count: usize,
    pub user_data_root: Str,
}
pub const MOD_SHIFT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_ALT: u32 = 4;
pub const MOD_PLATFORM: u32 = 8;
pub const MOD_FUNCTION: u32 = 16;
pub const MOD_CAPS_LOCK: u32 = 32;
pub const WINDOW_ACTIVE: u32 = 1;
pub const WINDOW_VISIBLE: u32 = 2;
pub const WINDOW_HOVERED: u32 = 4;
pub const WINDOW_MAXIMIZED: u32 = 8;
pub const WINDOW_MINIMIZED: u32 = 16;
pub const WINDOW_FULLSCREEN: u32 = 32;
pub const WINDOW_DARK: u32 = 64;
pub const WINDOW_ON_TOP: u32 = 128;
pub const WINDOW_A11Y_ACTIVE: u32 = 256;
pub const WINDOW_EVENT_STATE: u32 = 1;
pub const WINDOW_EVENT_FOCUS: u32 = 2;
pub const WINDOW_EVENT_FRAME: u32 = 4;
pub const WINDOW_EVENT_CLOSE_REQUEST: u32 = 8;
pub const WINDOW_EVENT_FULLSCREEN_ENTERED: u32 = 16;
pub const WINDOW_EVENT_FULLSCREEN_EXITED: u32 = 32;
pub const WINDOW_EVENT_CLOSED: u32 = 64;
pub const POINTER_DOWN: u32 = 1;
pub const POINTER_UP: u32 = 2;
pub const POINTER_MOVE: u32 = 3;
pub const POINTER_EXIT: u32 = 4;
pub const BUTTON_NONE: u32 = 0;
pub const BUTTON_LEFT: u32 = 1;
pub const BUTTON_RIGHT: u32 = 2;
pub const BUTTON_MIDDLE: u32 = 3;
pub const BUTTON_BACK: u32 = 4;
pub const BUTTON_FORWARD: u32 = 5;
pub const CURSOR_ARROW: u32 = 0;
pub const CURSOR_TEXT: u32 = 1;
pub const CURSOR_CROSSHAIR: u32 = 2;
pub const CURSOR_GRABBING: u32 = 3;
pub const CURSOR_GRAB: u32 = 4;
pub const CURSOR_POINTER: u32 = 5;
pub const CURSOR_W_RESIZE: u32 = 6;
pub const CURSOR_E_RESIZE: u32 = 7;
pub const CURSOR_EW_RESIZE: u32 = 8;
pub const CURSOR_N_RESIZE: u32 = 9;
pub const CURSOR_S_RESIZE: u32 = 10;
pub const CURSOR_NS_RESIZE: u32 = 11;
pub const CURSOR_NWSE_RESIZE: u32 = 12;
pub const CURSOR_NESW_RESIZE: u32 = 13;
pub const CURSOR_COL_RESIZE: u32 = 14;
pub const CURSOR_ROW_RESIZE: u32 = 15;
pub const CURSOR_VERTICAL_TEXT: u32 = 16;
pub const CURSOR_NOT_ALLOWED: u32 = 17;
pub const CURSOR_ALIAS: u32 = 18;
pub const CURSOR_COPY: u32 = 19;
pub const CURSOR_CONTEXT_MENU: u32 = 20;
pub const WHEEL_LINES: u32 = 0;
pub const WHEEL_PIXELS: u32 = 1;
pub const PHASE_NONE: u32 = 0;
pub const PHASE_STARTED: u32 = 1;
pub const PHASE_MOVED: u32 = 2;
pub const PHASE_ENDED: u32 = 3;
pub const KEY_DOWN: u32 = 1;
pub const KEY_UP: u32 = 2;
pub const KEY_MODIFIERS: u32 = 3;
pub const TEXT_INPUT_NONE: u32 = 0;
pub const TEXT_INPUT_TEXT: u32 = 1;
pub const TEXT_INPUT_PASSWORD: u32 = 2;
pub const TEXT_INPUT_URL: u32 = 3;
pub const TEXT_INPUT_SEARCH: u32 = 4;
pub const IME_SELECT: u32 = 1;
pub const IME_REPLACE: u32 = 2;
pub const IME_MARK: u32 = 3;
pub const IME_UNMARK: u32 = 4;
pub const IME_COMMAND: u32 = 5;
pub const FILE_DROP_ENTERED: u32 = 1;
pub const FILE_DROP_PENDING: u32 = 2;
pub const FILE_DROP_SUBMIT: u32 = 3;
pub const FILE_DROP_EXITED: u32 = 4;
pub const APP_QUIT: u32 = 1;
pub const APP_REOPEN: u32 = 2;
pub const APP_ACTIVE: u32 = 3;
pub const APP_INACTIVE: u32 = 4;
pub const APP_MEMORY_PRESSURE: u32 = 5;
pub const APP_OPEN_URLS: u32 = 6;
pub const APP_QUIT_CANCELLED: u32 = 7;
pub const APP_ADOPT_PAGE: u32 = 8;
pub const SHOW_FOCUS: u32 = 1;
pub const SHOW_AFTER_FIRST_FRAME: u32 = 2;
pub const COMMAND_ACTIVATE: u32 = 1;
pub const COMMAND_MINIMIZE: u32 = 2;
pub const COMMAND_TOGGLE_MAXIMIZE: u32 = 3;
pub const COMMAND_TOGGLE_FULLSCREEN: u32 = 4;
pub const COMMAND_RESTORE: u32 = 5;
pub const COMMAND_TOGGLE_ON_TOP: u32 = 6;
pub const COMMAND_FOCUS_CONTENT: u32 = 7;
pub const COMMAND_START_MOVE: u32 = 8;
pub const RESERVE_READY: u32 = 0;
pub const RESERVE_DEFERRED: u32 = 1;
pub const RESERVE_UNAVAILABLE: u32 = 2;
pub const SUBMIT_ACCEPTED: u32 = 0;
pub const SUBMIT_TERMINAL: u32 = 1;
pub const ABI_VERSION: u32 = 1;
impl Str {
    pub fn new(text: &str) -> Self {
        Self {
            data: text.as_ptr().cast(),
            length: text.len(),
        }
    }
    /// # Safety
    /// The host must supply readable UTF-8 bytes for the duration of this call.
    pub unsafe fn to_string(self) -> String {
        if self.length == 0 || self.data.is_null() {
            String::new()
        } else {
            String::from_utf8_lossy(unsafe {
                std::slice::from_raw_parts(self.data.cast(), self.length)
            })
            .into_owned()
        }
    }
}
const _: () = {
    assert!(size_of::<WindowState>() == 80);
    assert!(size_of::<FrameParams>() == 24);
    assert!(size_of::<KeyEvent>() == 48);
    assert!(size_of::<WindowParams>() == 168);
    assert!(std::mem::offset_of!(WindowParams, handoff_key) == 112);
    assert!(std::mem::offset_of!(WindowParams, kind) == 144);
    assert!(std::mem::offset_of!(WindowParams, min_width) == 152);
    assert!(std::mem::offset_of!(WindowParams, min_height) == 160);
    assert!(size_of::<FileDropEvent>() == 32);
    assert!(size_of::<WindowDelegate>() == 152);
    assert!(std::mem::offset_of!(WindowDelegate, page_pointer) == 128);
    assert!(std::mem::offset_of!(WindowDelegate, file_drop) == 136);
    assert!(std::mem::offset_of!(WindowDelegate, a11y_action) == 144);
    assert!(size_of::<TextInput>() == 80);
    assert!(size_of::<ImeEdit>() == 56);
    assert!(size_of::<LoadingPill>() == 608);
    assert!(std::mem::offset_of!(LoadingPill, widths) == 24);
    assert!(size_of::<HostApi>() == 296);
    assert!(std::mem::offset_of!(HostApi, page_loading_pill) == 288);
    assert!(std::mem::offset_of!(HostApi, page_release_offer) == 264);
    assert!(std::mem::offset_of!(HostApi, window_set_a11y_tree) == 272);
    assert!(std::mem::offset_of!(HostApi, window_set_cursor) == 280);
    assert!(std::mem::offset_of!(HostApi, page_command) == 248);
    assert!(size_of::<AppApi>() == 48);
    assert!(size_of::<StartParams>() == 56);
};
impl Default for TextInput {
    fn default() -> Self {
        Self {
            struct_size: size_of::<Self>() as u32,
            r#type: TEXT_INPUT_NONE,
            caret: Rect {
                x: 0.,
                y: 0.,
                width: 0.,
                height: 0.,
            },
            focus_token: 0,
            surrounding_text: Str::new(""),
            text_start: 0,
            has_text: 0,
            selection_start: 0,
            selection_end: 0,
            composition_start: -1,
            composition_end: -1,
            edit_serial: 0,
        }
    }
}

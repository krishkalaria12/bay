// Copyright 2026 Bay. Apache-2.0.
// Strict C11: the GPUI host contract compiles without C++ and keeps the layout
// the Rust bindings (bay-engine/src/chromium/ffi.rs) assert too.
#include "bay/core/public/nncore_gpui_host.h"

_Static_assert(NNCORE_GPUI_HOST_ABI_VERSION == 1u, "host ABI version");
_Static_assert(NNCORE_GPUI_HOST_ENGINE_ABI_VERSION == 1, "engine ABI 1");
_Static_assert(NNCORE_GPUI_RESERVE_READY == 0 &&
                   NNCORE_GPUI_RESERVE_DEFERRED == 1 &&
                   NNCORE_GPUI_RESERVE_UNAVAILABLE == 2,
               "reserve statuses");
_Static_assert(NNCORE_GPUI_SUBMIT_ACCEPTED == 0 &&
                   NNCORE_GPUI_SUBMIT_TERMINAL == 1,
               "submit results");
_Static_assert(NNCORE_GPUI_MOD_CAPS_LOCK == 32u, "modifier bits");
_Static_assert(NNCORE_GPUI_WINDOW_EVENT_CLOSED == 64u, "window event bits");
_Static_assert(NNCORE_GPUI_WINDOW_A11Y_ACTIVE == 256u, "window a11y flag");
_Static_assert(NNCORE_GPUI_APP_OPEN_URLS == 6 &&
                   NNCORE_GPUI_APP_ADOPT_PAGE == 8,
               "app event kinds");
_Static_assert(NNCORE_GPUI_COMMAND_FOCUS_CONTENT == 7, "window commands");
_Static_assert(NNCORE_GPUI_WINDOW_KIND_BROWSER == 0 &&
                   NNCORE_GPUI_WINDOW_KIND_SETTINGS == 1 &&
                   NNCORE_GPUI_WINDOW_KIND_IMPORT == 2,
               "window classifications");
_Static_assert(sizeof(nncore_gpui_pointer_event) == 32, "pointer ABI");
_Static_assert(sizeof(nncore_gpui_wheel_event) == 32, "wheel ABI");
_Static_assert(NNCORE_GPUI_FILE_DROP_ENTERED == 1 &&
                   NNCORE_GPUI_FILE_DROP_PENDING == 2 &&
                   NNCORE_GPUI_FILE_DROP_SUBMIT == 3 &&
                   NNCORE_GPUI_FILE_DROP_EXITED == 4,
               "file drop kinds");
_Static_assert(offsetof(nncore_gpui_text_input, caret) == 8, "caret rect");

// Shipped targets are 64-bit (x86_64/arm64 Windows and Linux); 32-bit SysV
// aligns doubles and uint64_t to 4 and is not a supported host.
#if UINTPTR_MAX == UINT64_MAX
_Static_assert(sizeof(nncore_gpui_window_frame) == 40, "frame doubles");
_Static_assert(offsetof(nncore_gpui_window_state, frame) == 8, "state frame");
_Static_assert(offsetof(nncore_gpui_window_state, content_width) == 48,
               "state content");
_Static_assert(sizeof(nncore_gpui_window_state) == 80, "state ABI");
_Static_assert(sizeof(nncore_gpui_frame_params) == 24, "frame params ABI");
_Static_assert(sizeof(nncore_gpui_str) == 16, "64-bit text");
_Static_assert(sizeof(nncore_gpui_key_event) == 48, "64-bit key ABI");
_Static_assert(offsetof(nncore_gpui_key_event, key_char) == 32, "key text");
_Static_assert(sizeof(nncore_gpui_app_event) == 32, "64-bit app event");
_Static_assert(sizeof(nncore_gpui_window_params) == 168, "64-bit params");
_Static_assert(offsetof(nncore_gpui_window_params, title) == 96,
               "params title");
_Static_assert(offsetof(nncore_gpui_window_params, handoff_key) == 112,
               "params compatible prefix");
_Static_assert(offsetof(nncore_gpui_window_params, kind) == 144,
               "params adoption prefix");
_Static_assert(offsetof(nncore_gpui_window_params, min_width) == 152,
               "params native minimum width");
_Static_assert(offsetof(nncore_gpui_window_params, min_height) == 160,
               "params native minimum height");
_Static_assert(sizeof(nncore_gpui_text_input) == 80, "text input snapshot ABI");
_Static_assert(sizeof(nncore_gpui_ime_edit) == 56, "text edit ABI");
_Static_assert(sizeof(nncore_gpui_file_drop_event) == 32, "file drop ABI");
_Static_assert(sizeof(nncore_gpui_window_delegate) == 152, "64-bit delegate");
_Static_assert(offsetof(nncore_gpui_window_delegate, detached) == 104,
               "delegate tail");
_Static_assert(offsetof(nncore_gpui_window_delegate, page_pointer) == 128,
               "passive input tail");
_Static_assert(offsetof(nncore_gpui_window_delegate, file_drop) == 136,
               "file drop tail");
_Static_assert(offsetof(nncore_gpui_window_delegate, a11y_action) == 144,
               "a11y action tail");
_Static_assert(sizeof(nncore_gpui_host_api) == 296, "64-bit host table");
_Static_assert(offsetof(nncore_gpui_host_api, page_command) == 248,
               "host table tail");
_Static_assert(offsetof(nncore_gpui_host_api, page_release_offer) == 264,
               "offer release tail");
_Static_assert(offsetof(nncore_gpui_host_api, window_set_a11y_tree) == 272,
               "a11y tree tail");
_Static_assert(offsetof(nncore_gpui_host_api, window_set_cursor) == 280,
               "cursor tail");
_Static_assert(offsetof(nncore_gpui_host_api, page_loading_pill) == 288,
               "loading pill tail");
_Static_assert(sizeof(nncore_gpui_loading_pill) == 608, "loading pill ABI");
_Static_assert(offsetof(nncore_gpui_loading_pill, widths) == 24, "pill widths");
_Static_assert(sizeof(nncore_gpui_app_api) == 48, "64-bit app table");
_Static_assert(sizeof(nncore_gpui_start_params) == 56, "64-bit start params");
#endif

// Both directions' function shapes, checked against plain C definitions.
static void Task(void* context, int32_t run) {
  (void)context;
  (void)run;
}
static void Reply(void* context, nncore_gpui_str json) {
  (void)context;
  (void)json;
}
static void Mounted(void* context,
                    uint64_t lease,
                    int32_t reused,
                    nncore_gpui_str error) {
  (void)context;
  (void)lease;
  (void)reused;
  (void)error;
}

int nncore_gpui_host_abi_compile_test(void);
int nncore_gpui_host_abi_compile_test(void) {
  nncore_gpui_task_fn task = Task;
  nncore_gpui_reply_fn reply = Reply;
  nncore_gpui_engine_reply_fn engine_reply = Reply;
  nncore_gpui_mount_fn mounted = Mounted;
  nncore_gpui_host_api host = {
      .abi_version = NNCORE_GPUI_HOST_ABI_VERSION,
      .struct_size = (uint32_t)sizeof(nncore_gpui_host_api)};
  nncore_gpui_str text = {.data = "id", .length = 2};
  nncore_gpui_window_params params = {.struct_size = (uint32_t)sizeof(params),
                                      .id = text};
  return task != 0 && reply != 0 && engine_reply != 0 && mounted != 0 &&
         host.abi_version == 1u && params.id.length == 2;
}

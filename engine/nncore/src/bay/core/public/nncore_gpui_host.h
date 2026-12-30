// Copyright 2026 Bay. Apache-2.0.
// The Windows/Linux contract between the Chromium browser host
// (chrome/browser/bay/gpui) and the Rust GPUI app library (bay-app). Plain C11.
//
// Threading: every function in both directions runs on the browser UI thread,
// inside Chromium's run loop. Neither side blocks it or runs a nested loop. A
// callback may arrive while the other side is on the stack (for example a
// frame-ready or focus notification during a host call), so the app queues
// incoming events before touching GPUI entities, as the macOS adapter does.
//
// Versioning: both tables start with abi_version and struct_size. A side reads
// a field only when struct_size covers it, and refuses a different
// abi_version. Version 1 fields are never reordered; later fields only append.
//
// Text: nncore_gpui_str is borrowed UTF-8 that is NOT necessarily
// NUL-terminated and is valid only for the duration of the call that passes
// it. Copy what you keep. Inputs are copied by the callee before it returns.
//
// Replies: every function taking a reply function calls it exactly once,
// possibly before returning. When the window, page, profile or session behind
// a request closes first, the reply still runs once with an error (services:
// {"error":{"code":"cancelled",...}}). A reply token answered late, twice, or
// for a closed window is ignored and reported as 0 by the reply function.
#ifndef BAY_CORE_PUBLIC_NNCORE_GPUI_HOST_H_
#define BAY_CORE_PUBLIC_NNCORE_GPUI_HOST_H_

#include <stddef.h>
#include <stdint.h>

#include "bay/core/public/nncore_gpui_composition.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NNCORE_GPUI_HOST_ABI_VERSION 1u
// The engine service ABI (nncore_engine.h) this host speaks.
#define NNCORE_GPUI_HOST_ENGINE_ABI_VERSION 1

typedef struct nncore_gpui_str {
  const char* data;
  size_t length;
} nncore_gpui_str;

// A host window. Reference counted: window_create returns one reference that
// the app releases with window_release. A reference keeps only the handle
// valid; the native window may already be closed (calls then fail or no-op).
typedef struct nncore_gpui_window nncore_gpui_window;

// ---------------------------------------------------------------------------
// Shared values
// ---------------------------------------------------------------------------

enum {
  NNCORE_GPUI_MOD_SHIFT = 1u << 0,
  NNCORE_GPUI_MOD_CONTROL = 1u << 1,
  NNCORE_GPUI_MOD_ALT = 1u << 2,
  // The Windows key, Super or Meta.
  NNCORE_GPUI_MOD_PLATFORM = 1u << 3,
  NNCORE_GPUI_MOD_FUNCTION = 1u << 4,
  NNCORE_GPUI_MOD_CAPS_LOCK = 1u << 5,
};

// A window's screen rectangle in logical points (DIP), origin at the primary
// display's BOTTOM-left as bay_engine::host::WindowFrame persists it. The host
// converts to and from its top-left screen coordinates. Without global
// coordinates (Wayland) x and y are 0 and has_origin is 0.
typedef struct nncore_gpui_window_frame {
  double x;
  double y;
  double width;
  double height;
  int32_t has_origin;
} nncore_gpui_window_frame;

enum {
  NNCORE_GPUI_WINDOW_ACTIVE = 1u << 0,
  NNCORE_GPUI_WINDOW_VISIBLE = 1u << 1,
  NNCORE_GPUI_WINDOW_HOVERED = 1u << 2,
  NNCORE_GPUI_WINDOW_MAXIMIZED = 1u << 3,
  NNCORE_GPUI_WINDOW_MINIMIZED = 1u << 4,
  NNCORE_GPUI_WINDOW_FULLSCREEN = 1u << 5,
  NNCORE_GPUI_WINDOW_DARK = 1u << 6,
  NNCORE_GPUI_WINDOW_ON_TOP = 1u << 7,
  NNCORE_GPUI_WINDOW_A11Y_ACTIVE = 1u << 8,
};

// Authoritative geometry and focus, captured by the host on the UI thread.
typedef struct nncore_gpui_window_state {
  uint32_t struct_size;
  uint32_t flags;  // NNCORE_GPUI_WINDOW_*
  nncore_gpui_window_frame frame;
  // The GPUI content area in DIP and its device scale. Both nonzero once the
  // native widget exists; the app must not reserve frames before that.
  float content_width;
  float content_height;
  float scale_factor;
  float mouse_x;  // DIP, content top-left
  float mouse_y;
  uint32_t modifiers;  // NNCORE_GPUI_MOD_*
  // GPUI content screen origin uses top-left DIP, independently of the persisted
  // bottom-left frame above. Zero when the platform has no global coordinates.
  float content_origin_x;
  float content_origin_y;
} nncore_gpui_window_state;

// Why a window reports its state. Several bits may be set at once.
enum {
  NNCORE_GPUI_WINDOW_EVENT_STATE = 1u << 0,  // geometry, scale, visibility
  NNCORE_GPUI_WINDOW_EVENT_FOCUS = 1u << 1,  // gained keyboard focus
  NNCORE_GPUI_WINDOW_EVENT_FRAME = 1u << 2,  // user moved or resized it
  // Its close button or system close was used; the app decides and later
  // calls window_close (or does nothing to keep it).
  NNCORE_GPUI_WINDOW_EVENT_CLOSE_REQUEST = 1u << 3,
  NNCORE_GPUI_WINDOW_EVENT_FULLSCREEN_ENTERED = 1u << 4,
  NNCORE_GPUI_WINDOW_EVENT_FULLSCREEN_EXITED = 1u << 5,
  // The native window closed without the app asking (OS session end, a
  // renderer-initiated close). Detach follows.
  NNCORE_GPUI_WINDOW_EVENT_CLOSED = 1u << 6,
};

// ---------------------------------------------------------------------------
// Input (host -> app). Coordinates are DIP in the GPUI content area.
// ---------------------------------------------------------------------------

enum {
  NNCORE_GPUI_POINTER_DOWN = 1,
  NNCORE_GPUI_POINTER_UP = 2,
  NNCORE_GPUI_POINTER_MOVE = 3,
  NNCORE_GPUI_POINTER_EXIT = 4,
};
enum {
  NNCORE_GPUI_BUTTON_NONE = 0,
  NNCORE_GPUI_BUTTON_LEFT = 1,
  NNCORE_GPUI_BUTTON_RIGHT = 2,
  NNCORE_GPUI_BUTTON_MIDDLE = 3,
  NNCORE_GPUI_BUTTON_BACK = 4,
  NNCORE_GPUI_BUTTON_FORWARD = 5,
};

typedef struct nncore_gpui_pointer_event {
  uint32_t struct_size;
  uint32_t kind;     // NNCORE_GPUI_POINTER_*
  uint32_t button;   // the changed button for DOWN/UP; the held one for MOVE
  uint32_t click_count;
  uint32_t modifiers;
  float x;
  float y;
  // 1 when this press also activated an inactive window.
  int32_t first_mouse;
} nncore_gpui_pointer_event;

// The pointer's shape over GPUI content. A page under the pointer sets its own.
enum {
  NNCORE_GPUI_CURSOR_ARROW = 0,
  NNCORE_GPUI_CURSOR_TEXT = 1,
  NNCORE_GPUI_CURSOR_CROSSHAIR = 2,
  NNCORE_GPUI_CURSOR_GRABBING = 3,
  NNCORE_GPUI_CURSOR_GRAB = 4,
  NNCORE_GPUI_CURSOR_POINTER = 5,
  NNCORE_GPUI_CURSOR_W_RESIZE = 6,
  NNCORE_GPUI_CURSOR_E_RESIZE = 7,
  NNCORE_GPUI_CURSOR_EW_RESIZE = 8,
  NNCORE_GPUI_CURSOR_N_RESIZE = 9,
  NNCORE_GPUI_CURSOR_S_RESIZE = 10,
  NNCORE_GPUI_CURSOR_NS_RESIZE = 11,
  NNCORE_GPUI_CURSOR_NWSE_RESIZE = 12,
  NNCORE_GPUI_CURSOR_NESW_RESIZE = 13,
  NNCORE_GPUI_CURSOR_COL_RESIZE = 14,
  NNCORE_GPUI_CURSOR_ROW_RESIZE = 15,
  NNCORE_GPUI_CURSOR_VERTICAL_TEXT = 16,
  NNCORE_GPUI_CURSOR_NOT_ALLOWED = 17,
  NNCORE_GPUI_CURSOR_ALIAS = 18,
  NNCORE_GPUI_CURSOR_COPY = 19,
  NNCORE_GPUI_CURSOR_CONTEXT_MENU = 20,
};

enum {
  NNCORE_GPUI_WHEEL_LINES = 0,
  NNCORE_GPUI_WHEEL_PIXELS = 1,
};
enum {
  NNCORE_GPUI_PHASE_NONE = 0,
  NNCORE_GPUI_PHASE_STARTED = 1,
  NNCORE_GPUI_PHASE_MOVED = 2,
  NNCORE_GPUI_PHASE_ENDED = 3,
};

typedef struct nncore_gpui_wheel_event {
  uint32_t struct_size;
  uint32_t modifiers;
  float x;
  float y;
  // Positive y scrolls content toward the top (wheel away from the user).
  float delta_x;
  float delta_y;
  uint32_t unit;   // NNCORE_GPUI_WHEEL_*
  uint32_t phase;  // NNCORE_GPUI_PHASE_*
} nncore_gpui_wheel_event;

enum {
  NNCORE_GPUI_KEY_DOWN = 1,
  NNCORE_GPUI_KEY_UP = 2,
  NNCORE_GPUI_KEY_MODIFIERS = 3,  // only the held modifiers changed
};

typedef struct nncore_gpui_key_event {
  uint32_t struct_size;
  uint32_t kind;  // NNCORE_GPUI_KEY_*
  uint32_t modifiers;
  int32_t is_repeat;
  // GPUI keystroke key name: "a", "1", "enter", "escape", "backspace", "tab",
  // "space", "left", "pageup", "f5", or the unshifted punctuation character.
  nncore_gpui_str key;
  // Text the key types with its modifiers ("A" with shift), else empty.
  nncore_gpui_str key_char;
} nncore_gpui_key_event;

// What the app's focused GPUI text field accepts, and where its caret is.
enum {
  NNCORE_GPUI_TEXT_INPUT_NONE = 0,
  NNCORE_GPUI_TEXT_INPUT_TEXT = 1,
  NNCORE_GPUI_TEXT_INPUT_PASSWORD = 2,
  NNCORE_GPUI_TEXT_INPUT_URL = 3,
  NNCORE_GPUI_TEXT_INPUT_SEARCH = 4,
};

typedef struct nncore_gpui_text_input {
  uint32_t struct_size;
  uint32_t type;  // NNCORE_GPUI_TEXT_INPUT_*
  // Caret or marked-text rectangle in content DIP, for the candidate window.
  nncore_gpui_rect caret;
  // Cached GPUI input state. Text is a bounded UTF-8 window; all indices are
  // absolute UTF-16 offsets. No surrounding text is exposed for secure fields.
  uint64_t focus_token;
  nncore_gpui_str surrounding_text;
  uint32_t text_start;
  int32_t has_text;
  int32_t selection_start;
  int32_t selection_end;
  int32_t composition_start;  // -1 when not composing
  int32_t composition_end;
  // Last applied native edit, so an older queued snapshot cannot undo newer edits.
  uint64_t edit_serial;
} nncore_gpui_text_input;

enum {
  NNCORE_GPUI_IME_SELECT = 1,
  NNCORE_GPUI_IME_REPLACE = 2,
  NNCORE_GPUI_IME_MARK = 3,
  NNCORE_GPUI_IME_UNMARK = 4,
  // Standard editing command ("cut:", "copy:", "paste:", "delete:",
  // "selectAll:", "undo:", "redo:") in `text`, validated by focus_token.
  NNCORE_GPUI_IME_COMMAND = 5,
};
typedef struct nncore_gpui_ime_edit {
  uint32_t struct_size;
  uint32_t kind;
  uint64_t focus_token;
  // Absolute UTF-16 replacement/selection range. -1 selects the current range.
  int32_t range_start;
  int32_t range_end;
  // Selection inside new marked text, relative UTF-16 offsets; -1 if absent.
  int32_t selection_start;
  int32_t selection_end;
  nncore_gpui_str text;
  uint64_t serial;
} nncore_gpui_ime_edit;

enum {
  NNCORE_GPUI_FILE_DROP_ENTERED = 1,
  NNCORE_GPUI_FILE_DROP_PENDING = 2,
  NNCORE_GPUI_FILE_DROP_SUBMIT = 3,
  NNCORE_GPUI_FILE_DROP_EXITED = 4,
};

typedef struct nncore_gpui_file_drop_event {
  uint32_t struct_size;
  uint32_t kind;  // NNCORE_GPUI_FILE_DROP_*
  float x;
  float y;
  // Borrowed UTF-8 paths valid for the duration of the callback (ENTERED/SUBMIT).
  const nncore_gpui_str* paths;
  size_t path_count;
} nncore_gpui_file_drop_event;

// ---------------------------------------------------------------------------
// App events (host -> app)
// ---------------------------------------------------------------------------

enum {
  // Save, then answer with host->reply_quit. Nothing quits until then.
  NNCORE_GPUI_APP_QUIT = 1,
  // A second launch or a taskbar activation with no window open.
  NNCORE_GPUI_APP_REOPEN = 2,
  NNCORE_GPUI_APP_ACTIVE = 3,
  NNCORE_GPUI_APP_INACTIVE = 4,
  // value: 0 normal, 1 warning (moderate), 2 critical.
  NNCORE_GPUI_APP_MEMORY_PRESSURE = 5,
  // text: {"urls":[...],"sourceApp":string|null}, the macOS bridge's batch.
  NNCORE_GPUI_APP_OPEN_URLS = 6,
  // A denied preflight or beforeunload cancelled quit. Resume app work.
  NNCORE_GPUI_APP_QUIT_CANCELLED = 7,
  // text: {adoptId,url,profile,incognito,disposition,sourceTab?,sourceOffer?,
  // sourceWindow?,frame?:[x,y,w,h],size?:[w,h]}.
  // The broker retains the original page until mounted or explicitly rejected.
  NNCORE_GPUI_APP_ADOPT_PAGE = 8,
};

typedef struct nncore_gpui_app_event {
  uint32_t struct_size;
  uint32_t kind;  // NNCORE_GPUI_APP_*
  int32_t value;
  nncore_gpui_str text;
} nncore_gpui_app_event;

// ---------------------------------------------------------------------------
// Callback shapes
// ---------------------------------------------------------------------------

// Runs posted work. run is 1 normally and 0 when the host drops the task at
// shutdown; either way it is called exactly once so the context can be freed.
typedef void (*nncore_gpui_task_fn)(void* context, int32_t run);
// A service envelope: {"value":...} or {"error":{"code","message"}}.
typedef void (*nncore_gpui_reply_fn)(void* context, nncore_gpui_str json);
// An engine (nn_*) answer: the engine's own JSON, {"error":"..."} on failure.
typedef void (*nncore_gpui_engine_reply_fn)(void* context, nncore_gpui_str json);
// A mount answer: lease != 0 on success; error is empty then.
typedef void (*nncore_gpui_mount_fn)(void* context,
                                     uint64_t lease,
                                     int32_t reused,
                                     nncore_gpui_str error);

// ---------------------------------------------------------------------------
// Per-window app callbacks (host -> app)
// ---------------------------------------------------------------------------

// Passed to window_create; the host copies the table and keeps `context` until
// it calls detached. Every function is required unless marked optional.
typedef struct nncore_gpui_window_delegate {
  uint32_t abi_version;  // NNCORE_GPUI_HOST_ABI_VERSION
  uint32_t struct_size;
  void* context;
  // New authoritative state with the NNCORE_GPUI_WINDOW_EVENT_* reasons.
  void (*state)(void* context,
                uint32_t events,
                const nncore_gpui_window_state* state);
  // Coalesced frame callback, vsync paced while visible; hidden initialization
  // is posted because hidden widgets receive no compositor begin frames.
  void (*frame)(void* context);
  // Capacity after a DEFERRED reservation became available (coalesced).
  void (*frame_ready)(void* context);
  // Synchronous: which attached page (GPUI NativeViewId) takes a pointer at
  // this content DIP point under the last ACCEPTED frame. Must not call into
  // the host or GPUI entities. Returns 1 and writes out_view_id, or 0 for GPUI.
  nncore_gpui_hit_test_fn hit_test;
  // A page the host focused (click, accessibility) after it took focus.
  nncore_gpui_focused_fn page_focused;
  void (*pointer)(void* context, const nncore_gpui_pointer_event* event);
  void (*wheel)(void* context, const nncore_gpui_wheel_event* event);
  // Legacy injected-key notification. Physical keys use key_dispatch below.
  void (*key)(void* context, const nncore_gpui_key_event* event);
  // A key headed for a focused page, offered to GPUI first. The host holds it
  // until reply_key(token, handled); handled 0 delivers it to the page once.
  // It is never delivered and replayed, and a late answer is ignored.
  void (*key_before_page)(void* context,
                          const nncore_gpui_key_event* event,
                          uint64_t token);
  // IME composition in GPUI's text field. selection_* are UTF-16 offsets
  // into text; text empty with both -1 clears the composition.
  void (*ime_composition)(void* context,
                          nncore_gpui_str text,
                          int32_t selection_start,
                          int32_t selection_end);
  void (*ime_commit)(void* context, nncore_gpui_str text);
  // Last call for this delegate: the window closed or was released. No
  // callback follows; pending replies for it are cancelled.
  void (*detached)(void* context);
  // Queued native edits against the last cached text-input focus token.
  void (*ime_edit)(void* context, const nncore_gpui_ime_edit* edit);
  // Physical key headed to GPUI, before native IME. Reply as for key_before_page.
  // GPUI dispatches bindings only; declined keys continue once through IME,
  // which delivers text using ime_edit. No raw-key text insertion occurs here.
  void (*key_dispatch)(void* context, const nncore_gpui_key_event* event, uint64_t token);
  // Passive page input. Validate generation again inside GPUI's queued input
  // execution. It must never run against an overlay accepted after this event.
  void (*page_pointer)(void* context,
                       const nncore_gpui_pointer_event* event,
                       uint64_t generation);
  // Optional tail. Native OS file drag/drop in content DIP coordinates. On
  // SUBMIT the host has already recorded the trusted OS paths in HostSession.
  void (*file_drop)(void* context, const nncore_gpui_file_drop_event* event);
  // Optional tail. Accessibility action requested by assistive tech on a GPUI
  // AccessKit node. action_json is a compact JSON object (click/focus/blur/
  // setValue).
  void (*a11y_action)(void* context,
                      uint64_t node_id,
                      nncore_gpui_str action_json);
} nncore_gpui_window_delegate;

// Classification only. The host still supplies the creation authority.
enum {
  NNCORE_GPUI_WINDOW_KIND_BROWSER = 0,  // legacy browser/small behavior
  NNCORE_GPUI_WINDOW_KIND_SETTINGS = 1,
  NNCORE_GPUI_WINDOW_KIND_IMPORT = 2,
};

typedef struct nncore_gpui_window_params {
  uint32_t struct_size;
  nncore_gpui_str id;       // the app's window id
  nncore_gpui_str profile;  // "" is Default; private windows use incognito
  int32_t incognito;
  int32_t small;   // Little Bay sizing
  int32_t has_frame;
  nncore_gpui_window_frame frame;
  nncore_gpui_str title;
  // Optional tail. For a private handoff, reuse the exact broker-owned OTR
  // profile. Empty strings create a fresh isolated private context.
  nncore_gpui_str handoff_key;
  nncore_gpui_str adopt_id;
  // Optional utility tail after the supported 112- and 144-byte prefixes.
  uint32_t kind;
  double min_width;   // native minimum content size in DIPs; zero is unspecified
  double min_height;
} nncore_gpui_window_params;

enum {
  NNCORE_GPUI_SHOW_FOCUS = 1u << 0,
  // Keep the window off screen until its first frame is accepted.
  NNCORE_GPUI_SHOW_AFTER_FIRST_FRAME = 1u << 1,
};

enum {
  NNCORE_GPUI_COMMAND_ACTIVATE = 1,
  NNCORE_GPUI_COMMAND_MINIMIZE = 2,
  NNCORE_GPUI_COMMAND_TOGGLE_MAXIMIZE = 3,
  NNCORE_GPUI_COMMAND_TOGGLE_FULLSCREEN = 4,
  NNCORE_GPUI_COMMAND_RESTORE = 5,
  NNCORE_GPUI_COMMAND_TOGGLE_ON_TOP = 6,
  // Keyboard focus to GPUI's content, away from any page.
  NNCORE_GPUI_COMMAND_FOCUS_CONTENT = 7,
  // Interactive OS window drag-move loop (Aero Snap / X11 / Wayland).
  NNCORE_GPUI_COMMAND_START_MOVE = 8,
};

enum {
  NNCORE_GPUI_RESERVE_READY = 0,
  NNCORE_GPUI_RESERVE_DEFERRED = 1,
  NNCORE_GPUI_RESERVE_UNAVAILABLE = 2,
};
enum {
  NNCORE_GPUI_SUBMIT_ACCEPTED = 0,
  // The host detached composition; the app must detach the window.
  NNCORE_GPUI_SUBMIT_TERMINAL = 1,
};

typedef struct nncore_gpui_frame_params {
  uint64_t generation;
  uint32_t pixel_width;
  uint32_t pixel_height;
  float scale_factor;
} nncore_gpui_frame_params;

// ---------------------------------------------------------------------------
// Host API (app -> host)
// ---------------------------------------------------------------------------

typedef struct nncore_gpui_host_api {
  uint32_t abi_version;  // NNCORE_GPUI_HOST_ABI_VERSION
  uint32_t struct_size;
  void* host;  // passed back as the first argument of every function below

  // Scheduling. Never runs inline.
  void (*post_task)(void* host, nncore_gpui_task_fn task, void* context);
  // Quit: the app's answer to NNCORE_GPUI_APP_QUIT (1 continues, 0 cancels),
  // or with no quit pending, a request that starts one.
  void (*reply_quit)(void* host, int32_t quit);
  void (*request_quit)(void* host);
  // Linux only (gpui_linux::LinuxHostDriver): watch readiness_fd for
  // level-triggered readability and fire once after delay_us (-1: no timer),
  // calling app->dispatch for either; each call replaces the previous watch.
  // readiness_fd -1 removes both. The host never reads or closes the FD.
  // Windows GPUI dispatches through the shared Win32 pump and never calls it.
  void (*set_dispatch_watch)(void* host, int32_t readiness_fd, int64_t delay_us);

  // Engine services (nncore_engine.h), for bay_engine_api::Engine. profile is
  // the app's profile id ("" is Default); the host resolves the directory.
  int32_t (*engine_abi_version)(void* host);
  void (*engine_call)(void* host,
                      nncore_gpui_str name,
                      nncore_gpui_str profile,
                      nncore_gpui_str args_json,
                      nncore_gpui_engine_reply_fn reply,
                      void* context);

  // Browser services through the coordinator HostSession (window NULL) or the
  // window's own session: the same modules, methods and envelopes as WebUI.
  // args_json is a JSON array.
  void (*service_invoke)(void* host,
                         nncore_gpui_window* window,
                         nncore_gpui_str module,
                         nncore_gpui_str method,
                         nncore_gpui_str args_json,
                         nncore_gpui_reply_fn reply,
                         void* context);

  // Windows. window_create returns a referenced handle at once; the native
  // widget follows (state reports nonzero content once it exists) or the
  // delegate hears CLOSED then detached if it can't be made.
  nncore_gpui_window* (*window_create)(
      void* host,
      const nncore_gpui_window_params* params,
      const nncore_gpui_window_delegate* delegate);
  // Retain/release remain callable for detached handles until all references
  // are released, including cleanup of cancelled tasks after app_stop.
  void (*window_retain)(void* host, nncore_gpui_window* window);
  void (*window_release)(void* host, nncore_gpui_window* window);
  // Closes without a CLOSE_REQUEST; pages should already be handed off.
  void (*window_close)(void* host, nncore_gpui_window* window);
  void (*window_show)(void* host, nncore_gpui_window* window, uint32_t flags);
  // frame NULL places it cascaded; small_width/height > 0 centres Little Bay.
  void (*window_place)(void* host,
                       nncore_gpui_window* window,
                       const nncore_gpui_window_frame* frame,
                       double small_width,
                       double small_height);
  // Caller sets out_state->struct_size to its capacity. Returns 0 when the
  // current state does not fit; never writes past that capacity.
  int32_t (*window_get_state)(void* host,
                              nncore_gpui_window* window,
                              nncore_gpui_window_state* out_state);
  int32_t (*window_command)(void* host,
                            nncore_gpui_window* window,
                            uint32_t command);
  void (*window_set_title)(void* host,
                           nncore_gpui_window* window,
                           nncore_gpui_str title);
  void (*window_set_opacity)(void* host,
                             nncore_gpui_window* window,
                             float opacity);
  void (*window_set_text_input)(void* host,
                                nncore_gpui_window* window,
                                const nncore_gpui_text_input* input);
  // One coalesced delegate->frame on the next compositor frame.
  void (*window_request_frame)(void* host, nncore_gpui_window* window);
  // Answers key_before_page. Returns 0 for an unknown or stale token.
  int32_t (*reply_key)(void* host,
                       nncore_gpui_window* window,
                       uint64_t token,
                       int32_t handled);

  // Composition: CompositionHost's reserved-frame protocol. Reserve before
  // painting; READY grants exactly one submit or cancel of that token.
  int32_t (*frame_reserve)(void* host,
                           nncore_gpui_window* window,
                           const nncore_gpui_frame_params* params,
                           uint64_t* out_token);
  int32_t (*frame_submit)(void* host,
                          nncore_gpui_window* window,
                          uint64_t token,
                          const nncore_gpui_frame* frame);
  int32_t (*frame_cancel)(void* host,
                          nncore_gpui_window* window,
                          uint64_t token);

  // Pages, through the window's HostSession and TabBroker leases. props_json is
  // the BayWebView mount object: {url?, profile?, transferKey?, adoptId?,
  // visible?, muted?, peekLinks?}. Loads a named profile first if needed.
  void (*page_mount)(void* host,
                     nncore_gpui_window* window,
                     nncore_gpui_str props_json,
                     nncore_gpui_mount_fn reply,
                     void* context);
  // Binds GPUI's window-local NativeViewId to a mounted lease, so composition
  // placements resolve to that page. One lease per view id.
  int32_t (*page_attach)(void* host,
                         nncore_gpui_window* window,
                         uint64_t view_id,
                         uint64_t lease);
  int32_t (*page_detach)(void* host,
                         nncore_gpui_window* window,
                         uint64_t view_id);
  int32_t (*page_activate)(void* host, nncore_gpui_window* window, uint64_t lease);
  int32_t (*page_focus)(void* host, nncore_gpui_window* window, uint64_t lease);
  int32_t (*page_unmount)(void* host, nncore_gpui_window* window, uint64_t lease);
  // A page command (BayWebView.call's names: loadURL, goBack, goForward,
  // goToOffset, reload, stop, zoomStep, setMuted, setFrozen, showDevTools,
  // focus, navigationEntries) with a JSON array of arguments.
  void (*page_command)(void* host,
                       nncore_gpui_window* window,
                       uint64_t lease,
                       nncore_gpui_str command,
                       nncore_gpui_str args_json,
                       nncore_gpui_reply_fn reply,
                       void* context);
  // Stop composition/input and detach the delegate, retaining the host-owned
  // native widget. Used when GPUI drops a backend or a submission fails.
  void (*window_detach)(void* host, nncore_gpui_window* window);
  // Reject an unconsumed Chrome page offer. Consumed tokens are harmless.
  void (*page_release_offer)(void* host, nncore_gpui_str adopt_id);
  // Optional tail. Publishes a compact JSON snapshot of GPUI's AccessKit tree
  // to the window's Chromium Views AXVirtualView subtree.
  void (*window_set_a11y_tree)(void* host,
                               nncore_gpui_window* window,
                               nncore_gpui_str tree_json);
  // Optional tail. The pointer's shape while it is over GPUI content
  // (NNCORE_GPUI_CURSOR_*). It stays until the next call; unknown values are
  // the arrow.
  void (*window_set_cursor)(void* host,
                            nncore_gpui_window* window,
                            uint32_t cursor);
  // Optional. Set with lease zero and a borrowed style. Returns a nonzero
  // lease, or zero to draw in GPUI. Clear with that lease and a null style.
  uint64_t (*page_loading_pill)(void* host,
                                nncore_gpui_window* window,
                                uint64_t view_id,
                                uint64_t lease,
                                const nncore_gpui_loading_pill* style);
} nncore_gpui_host_api;

// ---------------------------------------------------------------------------
// App API (host -> app), returned by bay_gpui_app_start
// ---------------------------------------------------------------------------

typedef struct nncore_gpui_app_api {
  uint32_t abi_version;  // NNCORE_GPUI_HOST_ABI_VERSION
  uint32_t struct_size;
  void* context;
  void (*app_event)(void* context, const nncore_gpui_app_event* event);
  // A service event for the coordinator session (module, event, JSON payload).
  void (*service_event)(void* context,
                        nncore_gpui_str module,
                        nncore_gpui_str event,
                        nncore_gpui_str payload_json);
  // A page fact for the page mounted under transfer key (the app's tab id).
  void (*page_event)(void* context,
                     nncore_gpui_str key,
                     nncore_gpui_str event,
                     nncore_gpui_str payload_json);
  // Linux: the watch set with set_dispatch_watch fired. Optional elsewhere.
  void (*dispatch)(void* context);
} nncore_gpui_app_api;

typedef struct nncore_gpui_start_params {
  uint32_t struct_size;
  // bay::DocumentStore::DefaultDirectory(): Chromium's user-data root (after
  // BAY_DATA_DIR) plus BayDocuments. The app uses it as is.
  nncore_gpui_str document_root;
  // The process arguments, UTF-8, for the app's own switches.
  const nncore_gpui_str* args;
  size_t arg_count;
  // Chromium DIR_USER_DATA, used only for host-specific credential namespaces.
  // It is distinct from document_root and never selects the Rust document store.
  nncore_gpui_str user_data_root;
} nncore_gpui_start_params;

// Exported by the Rust app library. Start once on the UI thread after browser
// startup. Returns the app's table (valid until bay_gpui_app_stop returns), or
// NULL when the app refuses the host (version, missing required functions).
// The host table must stay valid until bay_gpui_app_stop returns.
const nncore_gpui_app_api* bay_gpui_app_start(
    const nncore_gpui_host_api* host,
    const nncore_gpui_start_params* params);
// Drops GPUI on the UI thread before the host's loop and windows go. Every
// window delegate has been detached when it returns.
void bay_gpui_app_stop(void);
uint32_t bay_gpui_app_abi_version(void);

#ifdef __cplusplus
}  // extern "C"
#endif

#endif  // BAY_CORE_PUBLIC_NNCORE_GPUI_HOST_H_

// The macOS engine bridge (src/macos/bridge.mm): NNCore started through the app's host glue, its windows and tabs as
// opaque retained pointers, and the hooks that route a window's events to GPUI before the page. Main thread only.
#ifndef BAY_ENGINE_MAC_H_
#define BAY_ENGINE_MAC_H_

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*BayEngineLaunched)(void *context);

// Runs Chromium on the calling thread (the process's main thread) and returns its exit code when the app quits.
// `launched` runs once, inside Chromium's loop, when the engine is up and the app can make windows.
int bay_engine_run(int argc, char **argv, BayEngineLaunched launched, void *context);

// The app's own events: "quit" (a quit was asked for: save, then answer with bay_engine_reply_terminate) and "reopen"
// (the Dock icon clicked with no window open).
typedef void (*BayAppEvent)(const char *type);
void bay_engine_set_app_handler(BayAppEvent handler);
void bay_engine_reply_terminate(bool quit);
// Quits (the app's own ⌘Q, after its warning): applicationShouldTerminate: follows.
void bay_engine_terminate(void);
// The app's events also report "active", "inactive" (resigned or the screen locked) and "pressure:normal|warning|critical".
void bay_engine_system_state(uint64_t *memory, bool *low_power, bool *on_battery);
// Links from other apps arrive as "open:" and JSON ({"urls": […], "sourceApp": bundle id}), held until a handler is
// set; Little Bay's shortcut and menu bar button report "littleBay".
// Little Bay from any app (little_bay.mm): the menu bar button shown or not, and the global shortcut registered (a
// key code, or -1 for none; modifiers 1 command, 2 option, 4 control, 8 shift): 0 off, 1 registered, 2 taken.
void bay_engine_little_bay_menu_bar(bool on);
int bay_engine_little_bay_hot_key(int key_code, unsigned modifiers);

// An NNCoreWindow: its AppKit window and the host's root view in it. Release with bay_engine_release.
void *bay_engine_window_open(double x, double y, double width, double height);
void *bay_engine_window_ns_window(void *window);
void *bay_engine_window_host_view(void *window);
void bay_engine_window_show(void *window);

// A tab of the default profile in `window`; its page view is bay_engine_tab_view's. Release with bay_engine_release.
void *bay_engine_window_open_tab(void *window, const char *url, bool foreground);
void *bay_engine_tab_view(void *tab);
void bay_engine_tab_navigate(void *tab, const char *url);

void bay_engine_release(void *object);

// Input routing for windows GPUI hosts. Each hook gets the window and the event (or responder), and a call_super that
// runs the window's own handling once; a hook that never calls it consumes the event.
typedef void (*BayVoidSuper)(void *thunk);
typedef bool (*BayBoolSuper)(void *thunk);
typedef struct BayHostedHooks {
  void (*send_event)(void *window, void *event, BayVoidSuper call_super, void *thunk);
  void (*key_down)(void *window, void *event, BayVoidSuper call_super, void *thunk);
  bool (*make_first_responder)(void *window, void *responder, BayBoolSuper call_super, void *thunk);
  bool (*perform_key_equivalent)(void *window, void *event, BayBoolSuper call_super, void *thunk);
  // Tab left the page that has the keyboard (Shift-Tab: `backwards`). True when the window took the keyboard.
  bool (*tab_out)(void *window, bool backwards);
} BayHostedHooks;

// Installs the hooks on `ns_window`'s class (once per class) and routes this window through them.
bool bay_engine_route_window(void *ns_window, const BayHostedHooks *hooks);

// Engine services (NNCore's nn_* exports, through the host glue's NNCoreEngineBridge).
typedef void (*BayEngineReply)(void *context, const char *json);
typedef void (*BayEngineEvent)(void *context, const char *topic, const char *json);

// NNCore's engine interface version (nncore_engine.h), or 0 when the framework has none.
int bay_engine_abi_version(void);
// Calls the service for the profile (the app's name for it, "" the default one); `reply` gets its JSON answer.
void bay_engine_service_call(const char *name, const char *profile, const char *args, BayEngineReply reply, void *context);
// Sends every engine event to `handler` from now on (NULL stops them).
void bay_engine_set_event_handler(BayEngineEvent handler, void *context);
// As bay_engine_service_call, for arguments that hold secrets: `args` is `length` bytes ending in a NUL, copied once
// into a buffer the bridge wipes when the call has parsed it.
void bay_engine_secret_call(const char *name, const char *profile, const char *args, size_t length, BayEngineReply reply,
                            void *context);
// Bay's own engine data folder (malloc'd; free it), "" before the engine starts.
char *bay_engine_data_directory(void);
// Whether the engine seals its secrets with the stand-in Keychain item ("mock_password"), as a test instance does.
bool bay_engine_uses_mock_keychain(void);

// MARK: Shell (src/macos/shell.mm): the app's windows and page views.

// A window event: "focus", "frame", "close" (the user closed it), "fullscreenEntered", "fullscreenExited". The frame
// is AppKit's, in screen points from the bottom-left.
typedef void (*BayWindowEvent)(const char *window_id, const char *type, double x, double y, double width, double height);
void bay_shell_set_window_handler(BayWindowEvent handler);

// "closeRequest" also comes: the window's close button was clicked, and the app decides (bay_shell_window_close).
// The files Open File… chose, as JSON; free with bay_engine_free_string (malloc'd).
char *bay_shell_choose_files(void);
bool bay_shell_confirm(const char *title, const char *message, const char *confirm, const char *suppression, bool *suppressed);
// A Chrome-hosted window for `profile`, with a root view GPUI draws in (bay_shell_window_root). Retained.
void *bay_shell_window_make(const char *window_id, const char *profile, bool incognito, bool small);
void *bay_shell_window_root(void *window);
// The saved frame, else cascaded from the frontmost main window, else the last placement; Little Bay centred at its size.
void bay_shell_window_place(void *window, bool has_frame, double x, double y, double width, double height, bool small,
                            double small_width, double small_height);
void bay_shell_window_show(void *window, bool focus);
// Grows a transient picture over a fully laid out window; `from`: bottom-left screen points, bytes copied before return.
bool bay_shell_window_grow_picture(void *window, const double *from, const uint8_t *bytes, size_t length);
void bay_shell_window_focus(void *window);
void bay_shell_window_set_title(void *window, const char *title);
void bay_shell_window_set_profile(void *window, const char *profile, const char *const *neighbours, int count);
void bay_shell_window_set_lights_center(void *window, bool has_center, double x, double y);
bool bay_shell_window_is_fullscreen(void *window);
void bay_shell_window_toggle_fullscreen(void *window);
bool bay_shell_window_toggle_on_top(void *window);
bool bay_shell_window_on_top(void *window);
void bay_shell_set_appearance(const char *mode);
// The app closes it: no "close" event follows.
void bay_shell_window_close(void *window);

// A page view (include/bay_page.h) event: its name and JSON payload, for the page made with `token`.
typedef void (*BayPageEvent)(uint64_t token, const char *name, const char *json);
void bay_shell_set_page_handler(BayPageEvent handler);

// A page view, retained: Chromium's, or WebKit's with `webkit`. It makes its tab once it's in a window. NULL or empty
// strings are none.
void *bay_shell_page_new(uint64_t token, bool webkit, const char *profile, const char *url, const char *adopt_id,
                         const char *transfer_key, bool peek_links);
void bay_shell_page_set_visible(void *page, bool visible);
void bay_shell_page_set_warm(void *page, bool warm);
void bay_shell_page_set_peek_links(void *page, bool peek_links);
void bay_shell_page_set_muted(void *page, bool muted);
void bay_shell_page_load(void *page, const char *url, bool user_initiated);
void bay_shell_page_command(void *page, const char *command);
void bay_shell_page_zoom(void *page, int direction);
void bay_shell_page_find(void *page, const char *text, bool forward, bool find_next);
void bay_shell_page_stop_finding(void *page, bool clear_selection);
void bay_shell_page_clear_site_cache(void *page, void *context, void (*done)(void *, const char *));
void bay_shell_page_go_to_offset(void *page, int offset);
void bay_shell_page_run_command(void *page, const char *name);
void bay_shell_page_dev_tools(void *page, const char *panel);
void bay_shell_page_set_zoom(void *page, double factor);
void bay_shell_page_resolve_unresponsive(void *page, bool terminate);
void bay_shell_page_set_frozen(void *page, bool frozen);
void bay_shell_page_discard(void *page, bool unload);
bool bay_shell_page_is_discarded(void *page);
// `done(context, json)` once, on the main thread; json is NULL when the call failed.
void bay_shell_page_evaluate(void *page, const char *code, void *context, void (*done)(void *, const char *));
void bay_shell_page_clear_site_data(void *page, void *context, void (*done)(void *, const char *));
void bay_shell_page_history(void *page, void *context, void (*done)(void *, const char *));
void bay_shell_fetch(const char *url, void *context, void (*done)(void *, const char *));
void bay_shell_allow_blocked_page(const char *host, bool allowed, bool remember, void *context, void (*done)(void *, const char *));
// Settings' content blocker: a command with JSON arguments, answered as JSON ({"error"} when the change failed).
void bay_shell_content_blocker(const char *command, const char *args, void *context, void (*done)(void *, const char *));
// Export Passwords: a save panel, Touch ID, then the CSV; answered {status, path?}.
void bay_shell_export_passwords(const char *profile, void *context, void (*done)(void *, const char *));
// The tab of `transfer_key` keeps its page when its view goes, parked for its next view; released, the page closes.
void bay_shell_page_prepare_transfer(const char *transfer_key);
void bay_shell_page_release_transfer(const char *transfer_key);
void bay_shell_release(void *object);

#ifdef __cplusplus
}
#endif

#endif  // BAY_ENGINE_MAC_H_

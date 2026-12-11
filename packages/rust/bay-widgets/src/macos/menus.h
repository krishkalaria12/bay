#pragma once
#include <stdbool.h>

// Main thread. Capture owns a request with a weak exact parent, its close observer and pointer position.
void *bay_menu_popup_capture(void *view);
void *bay_menu_popup_capture_window(void *window);
void bay_menu_popup_release(void *parent);
// Consumes parent; copies strings; posts presentation; invokes done exactly once after tracking ends.
void bay_menu_popup_show(void *parent, const char *json, bool harness, const char *choice,
                         void *context, void (*done)(void *, const char *, const char *));

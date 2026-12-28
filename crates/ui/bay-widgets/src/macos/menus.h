#pragma once
#include <stdbool.h>

// Main thread. Capture owns a request with a weak exact parent, its close observer and pointer position.
void *bay_menu_popup_capture(void *view);
void *bay_menu_popup_capture_window(void *window);
// Moves the menu from the pointer to a point in the window, in points from its top left.
void bay_menu_popup_place(void *parent, double x, double y);
void bay_menu_popup_scale(void *parent, double scale);
// Where the menu opens, in the same points: the pointer when it was captured, or where it was placed. False once the
// window is gone.
bool bay_menu_popup_point(void *parent, double *x, double *y);
void bay_menu_popup_release(void *parent);
// Consumes parent; copies strings; posts presentation; invokes done exactly once after tracking ends.
void bay_menu_popup_show(void *parent, const char *json, bool harness, const char *choice,
                         void *context, void (*done)(void *, const char *, const char *));

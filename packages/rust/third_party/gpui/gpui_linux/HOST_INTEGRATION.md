# Linux attached host loop

`LinuxHostDriver` creates an explicitly headless platform for a host such as Chromium.
Create it on Chromium's UI thread, pass `driver.platform()` to
`gpui::Application::with_platform`, and retain the handle returned by `run_embedded`.
Launch invokes the application callback once and returns immediately. Keep the driver,
platform, application, windows and all calls to them on that same thread. The driver and
platform use `Rc` and cannot be sent to another Rust thread.

```rust,ignore
let driver = gpui_linux::LinuxHostDriver::new()?;
let application = gpui::Application::with_platform(driver.platform())
    .run_embedded(|cx| {
        // Register application state here. External native windows are not supported yet.
    });
// Retain both driver and application in the host's UI-thread session.
```

## Readiness and deadlines

After launch, and after every dispatch, call `driver.registration()`:

- Watch its borrowed `readiness` FD for level-triggered readability. It duplicates the
  calloop poll FD. Never read it, close it or dispatch it outside the driver. A one-shot
  watcher must rearm after every turn even when the FD remains readable. Edge-only
  notification is insufficient because a bounded turn may leave ready work behind.
- Replace the host's one-shot timer with the returned `deadline`. `None` cancels that
  timer. A deadline at or before now requires an immediate posted UI task. Convert with
  `deadline.saturating_duration_since(std::time::Instant::now())` at the Rust boundary;
  do not reinterpret Rust `Instant` as Chromium `base::TimeTicks` or a wall-clock time.
- On either notification, call `driver.dispatch()` outside any application borrow.
  Coalesce notifications onto a UI task rather than entering the driver recursively.
  Then refresh both watches before the host yields. Do not consume the FD separately
  to clear its readiness. Dispatch does that through calloop.
- On `Stopped`, unregister the FD watcher and cancel its timer. A stale dispatch
  callback is harmless and returns `Stopped`. On dispatch failure, propagate the error
  to the session and arrange shutdown rather than leaving a readable FD spinning.

The locked dependency is calloop 0.14.5. `EventLoop::as_fd` exposes its poll FD, while
`dispatch(Some(Duration::ZERO), ...)` dispatches events and foreground idle callbacks
without waiting. `Poll::poll` keeps its timer wheel and next deadline private. An FD
watch alone therefore cannot drive arbitrary calloop timers. This attached driver
registers only the foreground queue, power-event channel and its own timer channel;
it deliberately exposes no raw `LoopHandle` for adding untracked timers or idles.

Attached `dispatch_after` requests carry an absolute monotonic deadline captured when
scheduled, so time spent waiting in the channel counts toward the delay. Sending a
timer request pings the poll FD. The UI turn transfers it into the driver's deadline
heap and exposes the earliest deadline to the host. Inserting an earlier timer after
the host sampled a registration still wakes FD readiness, so the host can replace its
timer promptly. Scheduling foreground work also pings the FD through the existing
priority queue. There is no periodic polling timer or dedicated attached timer thread.
Existing background worker threads remain in use.

Each attached turn executes at most 1024 foreground runnables and a snapshot of at
most 1024 due timers. Remaining foreground work repings readiness; remaining due timers
leave an expired deadline for the next host task. Timer runnables execute on the UI
thread and wake any further scheduled executor work through the normal queue.
Individual callbacks must still return promptly; the driver cannot preempt user code.

## Shutdown and standalone mode

`Platform::quit` requests shutdown and wakes readiness without stopping Chromium's
process loop. The next dispatch invokes the quit callback outside event dispatch.
A callback that returns false is retained and retried on the next host turn, allowing
the application borrow to be released. Once it accepts, the state becomes `Stopped`
and the callback is not invoked again. Repeated launch and reentrant dispatch are
rejected. The dispatch guard also resets if a callback unwinds.

Accepted shutdown removes this session's calloop sources and drops scheduled timers.
The foreground queue closes atomically against producers and drains pending runnables
on the UI thread, since their futures may be `!Send` and may retain the platform.
Late foreground sends use the dispatcher's existing shutdown handling. Loop sources
hold a weak loop handle, so they cannot keep their own loop alive after teardown.

The host can call `driver.shutdown()` outside application borrows, keep driving if it
returns `StopRequested`, and remove its watches once it returns `Stopped`. Keep the
application handle alive until then. Drop the application, driver and remaining
platform references on the creating UI thread only after unregistering the watches.

`linux_platform` and `current_platform` still construct standalone platforms. Their
blocking `run`, display-mode switching and dedicated timer thread remain available.
Attached creation skips display detection and startup environment adoption, including
activation-token and `WAYLAND_SOCKET` handling, even with both display backends enabled.
It rejects windowed initial modes and requests, and never connects to Wayland or X11.

## Remaining native integration

No changes to `gpui/src/platform.rs` or `gpui_platform` are needed to use this driver:
the host can depend on `gpui_linux` directly and supply `driver.platform()` to the
existing `Application::with_platform`/`run_embedded` path. A later platform-facade
convenience constructor can return the driver rather than only `Rc<dyn Platform>`;
the session must retain it and wire its registration into Chromium's UI scheduler.
The FD/deadline types here are Rust types, so the session's C ABI adapter must convert
them to a borrowed integer FD, relative delay and lifecycle status.

The renderer/window portion is separate. The composition contract is one transparent
GPUI offscreen texture with zero-RGBA `NativeView` erase batches over ordered,
Chromium-owned Aura page layers. It needs a real `PlatformWindow`, offscreen renderer,
GPU texture transfer/synchronization, frame/resize/scale handling and host-forwarded
input. Ozone retains its connection, surface roles and input queue. A `WebContents`
Aura pointer is neither an XID nor a `wl_surface`. This driver does not adopt any of
them or invent an external-window handle. Existing headless windows discard scenes;
`WindowParams::host_window` returns an error until real renderer/window attachment exists.

## Portable checks

The bookkeeping tests need only the pinned compiler and run on macOS without a Linux
display server or Linux runtime:

```sh
rustc +1.100.0 --edition=2024 --test src/linux/host_schedule.rs -o /tmp/gpui-linux-host-tests
/tmp/gpui-linux-host-tests
```

The dispatcher also contains a native calloop regression test for bounded foreground
delivery and persistent wakeups. The driver tests cover launch returning, reentry,
headless state, deferred quit and stale callbacks after stopping. Run these, plus
frame/input integration tests, later on Linux. A macOS-only empty `gpui_linux` build
does not check Linux code.

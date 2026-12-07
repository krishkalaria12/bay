//! Adding an extension (state.ts loadUnpacked, showInstallPrompt, confirmInstall): a folder read and offered, the engine's
//! own questions, and their answers.

use super::*;

/// The install dialog's window when Settings asks (SETTINGS_WINDOW_ID).
pub const SETTINGS_WINDOW: &str = "settings";

/// Add from a link: the extension's store page in a tab of a window with that profile, or the dialog saying why not
/// (addFromWebStore). The page's own Add button installs it.
pub fn add_from_web_store(window_id: &str, link: &str, profile: &str, cx: &mut App) {
    let Some(shell) = state(cx).map(|s| s.shell.clone()) else {
        return;
    };
    let Some(id) = model::web_store_extension_id(link) else {
        let request = InstallRequest {
            window_id: window_id.to_owned(),
            profile: profile.to_owned(),
            unpacked: false,
            status: InstallStatus::Error,
            name: "Extension".to_owned(),
            icon: None,
            path: String::new(),
            warnings: Vec::new(),
            error: Some("That isn't a link to an extension in the Chrome Web Store.".to_owned()),
            prompt: None,
        };
        with(cx, |s| s.install = Some(request));
        return cx.refresh_windows();
    };
    let request = model::tabs::TabsRequest {
        url: format!("https://chromewebstore.google.com/detail/{id}"),
        profile: profile.to_owned(),
        window: Some(window_id.to_owned()),
        ..Default::default()
    };
    update_store(&shell, cx, |b| open_in_profile(b, &request));
}

/// Load Unpacked: a folder chosen (or given, by a check), read, and the install dialog shown in the window.
pub fn load_unpacked(window_id: &str, profile: &str, path: Option<String>, cx: &mut App) {
    let Some(path) = path else {
        let parent = crate::platform::services::ServiceParent::capture(cx, Some(window_id));
        let (window_id, profile) = (window_id.to_owned(), profile.to_owned());
        crate::platform::answer(
            cx,
            |done| crate::platform::extensions::choose_folder(parent, done),
            move |path, cx| {
                if let Some(path) = path {
                    load_unpacked(&window_id, &profile, Some(path), cx);
                }
            },
        );
        return;
    };
    let (window_id, profile) = (window_id.to_owned(), profile.to_owned());
    let inspect_path = path.clone();
    crate::platform::answer(
        cx,
        |done| engine::inspect(&inspect_path, done),
        move |answer, cx| {
            let pkg: Value = answer
                .and_then(|j| serde_json::from_str(&j).ok())
                .unwrap_or_default();
            offer_unpacked(&window_id, &profile, path, pkg, cx);
        },
    );
}

fn offer_unpacked(window_id: &str, profile: &str, path: String, pkg: Value, cx: &mut App) {
    let texts = |key: &str| -> Vec<String> {
        pkg.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let error = pkg
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            pkg.is_null()
                .then(|| "The folder couldn't be read.".to_owned())
        });
    let request = InstallRequest {
        window_id: window_id.to_owned(),
        profile: profile.to_owned(),
        unpacked: true,
        status: if error.is_some() {
            InstallStatus::Error
        } else {
            InstallStatus::Ready
        },
        name: pkg
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Extension")
            .to_owned(),
        icon: pkg.get("icon").and_then(Value::as_str).map(str::to_owned),
        path: pkg
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or(&path)
            .to_owned(),
        warnings: model::permission_warnings(&texts("permissions"), &texts("hostPermissions")),
        error,
        prompt: None,
    };
    with(cx, |s| s.install = Some(request));
    cx.refresh_windows();
}

/// The engine's question about an extension (showInstallPrompt): the dialog in the window its tab is in.
pub(super) fn install_prompt(payload: &Value, cx: &mut App) {
    let text = |key: &str| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let request_id = text("requestId");
    if state(cx)
        .and_then(|s| s.install.as_ref())
        .and_then(|r| r.prompt.as_ref())
        .is_some_and(|(id, _)| *id == request_id)
    {
        return;
    }
    let browser_id = payload
        .get("browserId")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let window_id = window_of_browser(browser_id, cx).or_else(|| {
        let b = &state(cx)?.shell.read(cx).store;
        b.ui.focused_window_id
            .clone()
            .or_else(|| b.window_order.first().cloned())
    });
    let Some(window_id) = window_id else {
        // No window can show it: the engine is told no.
        answer(&request_id, false, cx);
        return;
    };
    cancel_install(cx);
    let permissions = payload
        .get("permissions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let request = InstallRequest {
        window_id,
        profile: text("profile"),
        unpacked: false,
        status: InstallStatus::Ready,
        name: text("name"),
        icon: Some(text("icon")).filter(|i| !i.is_empty()),
        path: String::new(),
        warnings: permissions,
        error: None,
        prompt: Some((request_id, text("type"))),
    };
    with(cx, |s| s.install = Some(request));
    cx.refresh_windows();
}

/// Answers the engine's question once.
fn answer(request_id: &str, accepted: bool, cx: &mut App) {
    if with(cx, |s| s.service.answer(request_id)) == Some(true) {
        engine::resolve_prompt(request_id, accepted);
    }
}

pub fn confirm_install(cx: &mut App) {
    let Some(request) = state(cx).and_then(|s| s.install.clone()) else {
        return;
    };
    if request.status != InstallStatus::Ready {
        return;
    }
    if let Some((id, _)) = &request.prompt {
        with(cx, |s| s.install = None);
        answer(id, true, cx);
        let now = now(cx);
        with(cx, |s| s.service.after_install(&request.profile, now));
        wake(cx);
        cx.refresh_windows();
        return;
    }
    let Some(sender) = with(cx, |s| {
        if let Some(r) = &mut s.install {
            r.status = InstallStatus::Installing;
        }
        s.sender.clone()
    }) else {
        return;
    };
    engine::call(
        "install",
        &request.profile,
        &json!({ "path": request.path }),
        move |answer| {
            let _ = sender.unbounded_send(Msg::Installed { answer });
        },
    );
    cx.refresh_windows();
}

pub(super) fn installed(answer: Option<String>, cx: &mut App) {
    let error = match answer.as_deref() {
        None => Some("The extension couldn't be installed.".to_owned()),
        some => error_of(some),
    };
    let profile = with(cx, |s| {
        let profile = s.install.as_ref().map(|r| r.profile.clone());
        match &error {
            Some(error) => {
                if let Some(r) = &mut s.install {
                    r.status = InstallStatus::Error;
                    r.error = Some(error.clone());
                }
            }
            None => s.install = None,
        }
        profile
    })
    .flatten();
    if let (None, Some(profile)) = (&error, profile) {
        refresh(&profile, true, cx);
    }
    cx.refresh_windows();
}

pub fn cancel_install(cx: &mut App) {
    let prompt = state(cx)
        .and_then(|s| s.install.as_ref())
        .and_then(|r| r.prompt.clone());
    if let Some((id, _)) = prompt {
        answer(&id, false, cx);
    }
    with(cx, |s| s.install = None);
    cx.refresh_windows();
}

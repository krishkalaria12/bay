//! Read the OS's last assessment on a worker, never ask it to check connectivity.
//! The sign-in action accepts no page-controlled arguments.

#[cfg(target_os = "macos")]
pub fn captive() -> bool {
    // No public captive flag. The browser can still report a main-document 511.
    false
}

#[cfg(target_os = "macos")]
pub fn open_settings() {
    crate::desktop::open_url(
        "x-apple.systempreferences:com.apple.wifi-settings-extension",
        |_| {},
    );
}

#[cfg(target_os = "linux")]
pub fn captive() -> bool {
    // NetworkManager.Connectivity is cached. CheckConnectivity would initiate traffic.
    use zbus::blocking::{Proxy, connection::Builder};
    let status = || -> zbus::Result<u32> {
        let bus = Builder::system()?
            .method_timeout(std::time::Duration::from_secs(2))
            .build()?;
        Proxy::new(
            &bus,
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
        )?
        .get_property("Connectivity")
    };
    matches!(status(), Ok(2)) // NM_CONNECTIVITY_PORTAL, never LIMITED or NONE
}

#[cfg(target_os = "linux")]
pub fn open_settings() {
    // Hosts without a settings application retain the on-screen instructions.
    let _ = std::thread::Builder::new().spawn(|| {
        for (program, args) in [
            ("/usr/bin/gnome-control-center", &["wifi"][..]),
            ("/usr/bin/systemsettings", &["kcm_networkmanagement"][..]),
            ("/usr/bin/nm-connection-editor", &[][..]),
        ] {
            if std::process::Command::new(program)
                .args(args)
                .status()
                .is_ok_and(|s| s.success())
            {
                break;
            }
        }
    });
}

#[cfg(target_os = "windows")]
pub fn open_settings() {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    use windows::core::w;
    // SAFETY: fixed NUL-terminated strings, no arguments or external input.
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:network-wifi"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(target_os = "windows")]
pub fn captive() -> bool {
    use windows::Win32::{
        Networking::NetworkListManager::*,
        System::{Com::StructuredStorage::IPropertyBag, Com::*, Variant::VARIANT},
    };
    use windows::core::{Interface, Result};

    // Constrained connectivity alone also covers proxies. Require the explicit NLM
    // web-hijack bit and avoid guessing the relevant route on multihomed machines.
    let status = || -> Result<bool> {
        // SAFETY: all interfaces stay in this apartment and drop before CoUninitialize.
        // The property bag initializes an owned VARIANT, converted using the API.
        unsafe {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            if manager.IsConnectedToInternet()?.as_bool() {
                return Ok(false);
            }
            let networks = manager.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
            let mut connected = [None, None];
            let mut count = 0;
            networks.Next(&mut connected, Some(&mut count))?;
            let [Some(network), None] = connected else {
                return Ok(false);
            };
            let properties: IPropertyBag = network.cast()?;
            for key in [NA_InternetConnectivityV4, NA_InternetConnectivityV6] {
                let mut value = VARIANT::default();
                if properties.Read(key, &mut value, None).is_ok()
                    && i32::try_from(&value)
                        .is_ok_and(|flags| flags & NLM_INTERNET_CONNECTIVITY_WEBHIJACK.0 != 0)
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    };
    // SAFETY: a successful initialization (including S_FALSE) is balanced on the same worker.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return false;
        }
        let result = status().unwrap_or(false);
        CoUninitialize();
        result
    }
}

use gpui::App;
use std::{rc::Rc, time::Duration};

/// A toast's own button: its title and what it runs.
#[derive(Clone)]
pub struct ToastAction {
    pub title: String,
    pub run: Rc<dyn Fn(&mut App)>,
}

impl std::fmt::Debug for ToastAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.title)
    }
}

impl PartialEq for ToastAction {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title && Rc::ptr_eq(&self.run, &other.run)
    }
}

/// A toast to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub icon: &'static str,
    pub title: String,
    pub message: Option<String>,
    pub sticky: bool,
    /// A file its action shows in Finder.
    pub reveal: Option<String>,
    /// The tab whose selection its Copy Quote Link copies a link to.
    pub quote_link: Option<String>,
    pub action: Option<ToastAction>,
    pub secondary: Option<ToastAction>,
    /// A toast that changes in place: one with the same key keeps its entrance, and can be taken away by it.
    pub key: Option<String>,
    /// How long it stays, when not the usual time.
    pub stays: Option<Duration>,
}

impl Toast {
    pub fn new(icon: &'static str, title: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            message: None,
            sticky: false,
            reveal: None,
            quote_link: None,
            action: None,
            secondary: None,
            key: None,
            stays: None,
        }
    }

    /// A toast with the icon React's shows when it names none (SplitToast).
    pub fn plain(title: impl Into<String>) -> Self {
        Self::new("rectangle.split.3x1", title)
    }

    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn sticky(mut self) -> Self {
        self.sticky = true;
        self
    }

    pub fn reveal(mut self, path: String) -> Self {
        self.reveal = Some(path);
        self
    }

    pub fn quote_link(mut self, tab_id: &str) -> Self {
        self.quote_link = Some(tab_id.to_owned());
        self
    }

    /// A button that runs `run` and takes the toast away.
    pub fn action(mut self, title: impl Into<String>, run: impl Fn(&mut App) + 'static) -> Self {
        self.action = Some(ToastAction {
            title: title.into(),
            run: Rc::new(run),
        });
        self
    }

    pub fn secondary(mut self, title: impl Into<String>, run: impl Fn(&mut App) + 'static) -> Self {
        self.secondary = Some(ToastAction {
            title: title.into(),
            run: Rc::new(run),
        });
        self
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn stays_ms(mut self, ms: u64) -> Self {
        self.stays = Some(Duration::from_millis(ms));
        self
    }

    pub fn duration(&self) -> Duration {
        if let Some(stays) = self.stays {
            return stays;
        }
        let acts = self.reveal.is_some() || self.quote_link.is_some() || self.action.is_some();
        Duration::from_millis(if acts { 4000 } else { 2600 })
    }
}

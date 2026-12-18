//! Page contents share Find's lifetime. A native menu handles scrolling and keyboard navigation.
use bay_widgets::MenuItem;
use gpui::{App, Context, Window};
use serde_json::Value;

use super::BrowserWindow;

pub(super) struct Outline {
    stamp: (u64, u64),
    token: String,
    labels: Vec<String>,
}

fn script(request: Value) -> String {
    format!(
        "(() => {{ {}\npost('result', JSON.stringify(bayOutline({request}))); }})()",
        bay_core::reading::PAGE_OUTLINE
    )
}

impl Outline {
    fn parse(stamp: (u64, u64), answer: &str) -> Option<Self> {
        if answer.len() > 180_000 {
            return None;
        }
        let value: Value = serde_json::from_str(answer).ok()?;
        let token = value["token"].as_str()?;
        let rows = value["rows"].as_array()?;
        if !(2..=160).contains(&rows.len()) || token.is_empty() || token.len() > 32 {
            return None;
        }
        let labels = rows
            .iter()
            .map(|row| {
                let label = row["label"].as_str()?.trim();
                let depth = row["depth"].as_u64()?.min(5) as usize;
                if label.is_empty() || label.contains('\0') || label.chars().count() > 170 {
                    return None;
                }
                Some(format!("{}{label}", "　".repeat(depth)))
            })
            .collect::<Option<_>>()?;
        Some(Self {
            stamp,
            token: token.to_owned(),
            labels,
        })
    }
}

impl BrowserWindow {
    pub(super) fn load_outline(&mut self, tab: &str, cx: &mut Context<Self>) {
        self.outline = None;
        let Some(live) = self.shell.read(cx).live(tab) else {
            return;
        };
        let stamp = live.document_stamp();
        let view = cx.entity().downgrade();
        let request = self.find_request.clone();
        let mut app = cx.to_async();
        live.page().evaluate(&script(Value::Null), move |answer| {
            let Some(outline) = answer.and_then(|text| Outline::parse(stamp, &text)) else {
                return;
            };
            let _ = view.update(&mut app, |view, cx| {
                if view.find_request == request {
                    view.outline = Some(outline);
                    cx.notify();
                }
            });
        });
    }

    pub(crate) fn has_outline(&self, tab: &str, cx: &App) -> bool {
        self.outline.as_ref().is_some_and(|outline| {
            self.shell
                .read(cx)
                .live(tab)
                .is_some_and(|live| live.document_stamp() == outline.stamp)
        })
    }

    pub(crate) fn show_outline(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(handle) = window.window_handle().downcast::<Self>() else {
            return;
        };
        let Some(tab) = self.shown_find_tab(cx).filter(|t| self.has_outline(t, cx)) else {
            return;
        };
        let Some(outline) = &self.outline else { return };
        let items = outline
            .labels
            .iter()
            .enumerate()
            .map(|(i, label)| MenuItem::action(i.to_string(), label.clone()))
            .collect();
        let token = outline.token.clone();
        crate::platform::menus::show(window, items, cx, move |answer, cx| {
            let Ok(Some(choice)) = answer else { return };
            let Ok(index) = choice.parse::<usize>() else {
                return;
            };
            let _ = handle.update(cx, |view, window, cx| {
                if view.shown_find_tab(cx).as_ref() != Some(&tab)
                    || !view.has_outline(&tab, cx)
                    || !view
                        .outline
                        .as_ref()
                        .is_some_and(|o| o.token == token && index < o.labels.len())
                {
                    return;
                }
                view.close_find(&tab, window, cx);
                let shell = view.shell.downgrade();
                let mut app = cx.to_async();
                let code = script(serde_json::json!({"token":token, "index":index}));
                view.shell
                    .read(cx)
                    .evaluate_in(&tab.clone(), &code, move |result| {
                        if result.as_deref() == Some("true") {
                            let _ = shell.update(&mut app, |shell, _| {
                                shell.tab_metric(&tab, "outline_jump")
                            });
                        }
                    });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rejects_incomplete_replies_and_bounds_indentation() {
        let parse = |rows: Value| {
            Outline::parse(
                (4, 9),
                &serde_json::json!({"token":"4-1","rows":rows}).to_string(),
            )
        };
        assert!(parse(serde_json::json!([{"label":"Title","depth":0}])).is_none());
        assert!(parse(serde_json::json!([{"label":"Title","depth":0},{}])).is_none());
        let menu =
            parse(serde_json::json!([{"label":"Title","depth":0},{"label":"Topic","depth":999}]))
                .unwrap();
        assert_eq!(menu.labels, ["Title", "　　　　　Topic"]);
    }
}

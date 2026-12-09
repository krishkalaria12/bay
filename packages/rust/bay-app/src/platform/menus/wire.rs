#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
use bay_widgets::MenuItem;
type MenuResult = Result<Option<String>, String>;

/// Recheck the captured GPUI origin after the native selection was queued.
pub(super) fn result_for_origin(live: bool, answer: MenuResult) -> MenuResult {
    if live { answer } else { Ok(None) }
}

/// A host task discarded during shutdown still releases its callback with one error reply.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
pub(super) struct PendingReply(Option<Box<dyn FnOnce(MenuResult)>>);

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
impl PendingReply {
    pub(super) fn new(done: Box<dyn FnOnce(MenuResult)>) -> Self {
        Self(Some(done))
    }
    pub(super) fn finish(mut self, answer: MenuResult) {
        if let Some(done) = self.0.take() {
            done(answer);
        }
    }
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
impl Drop for PendingReply {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(Err("popup host task cancelled".into()));
        }
    }
}

/// The app's Command shortcuts mean Control on these hosts. A chord with no single Control/Alt equivalent (Command with
/// Control, or Function) keeps its item and only loses the shortcut hint; popup hints never register accelerators.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
pub(super) fn portable_items(mut items: Vec<MenuItem>) -> Vec<MenuItem> {
    for item in &mut items {
        let has = |name: &str| item.modifiers.iter().any(|m| m == name);
        if (has("command") && has("control")) || has("function") {
            item.key.clear();
            item.modifiers.clear();
        }
        for modifier in &mut item.modifiers {
            match modifier.as_str() {
                "command" => *modifier = "control".into(),
                "option" => *modifier = "alt".into(),
                _ => {}
            }
        }
        if let Some(children) = item.children.take() {
            item.children = Some(portable_items(children));
        }
    }
    items
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
pub(super) fn decode(value: serde_json::Value) -> MenuResult {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(id) => Ok(Some(id)),
        _ => Err("invalid popup menu reply".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_host_replies_complete_once_and_stale_origins_discard_every_result() {
        use std::{cell::RefCell, rc::Rc};
        const SEED: u64 = 0x9e91_2026;
        let mut state = SEED;
        for case in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let answer = match state % 3 {
                0 => Ok(None),
                1 => Ok(Some(format!("action-{state:x}"))),
                _ => Err(format!("error-{state:x}")),
            };
            assert_eq!(
                result_for_origin(false, answer.clone()),
                Ok(None),
                "seed={SEED:#x} case={case}"
            );
            assert_eq!(
                result_for_origin(true, answer.clone()),
                answer,
                "seed={SEED:#x} case={case}"
            );
            let answers = Rc::new(RefCell::new(Vec::new()));
            let output = Rc::clone(&answers);
            let pending =
                PendingReply::new(Box::new(move |answer| output.borrow_mut().push(answer)));
            let expected = if state & 4 == 0 {
                pending.finish(answer.clone());
                answer
            } else {
                drop(pending);
                Err("popup host task cancelled".to_owned())
            };
            assert_eq!(*answers.borrow(), [expected], "seed={SEED:#x} case={case}");
        }
    }

    #[test]
    fn every_modifier_subset_preserves_nested_menu_actions() {
        let modifiers = ["command", "control", "option", "function", "shift", "alt"];
        for mask in 0..1 << modifiers.len() {
            let selected: Vec<_> = modifiers
                .iter()
                .enumerate()
                .filter_map(|(i, name)| (mask & (1 << i) != 0).then_some(*name))
                .collect();
            let action = MenuItem::action(format!("action-{mask}"), format!("Action {mask}"))
                .shortcut("k", &selected);
            let transformed = portable_items(vec![MenuItem::submenu(
                "Outer",
                vec![MenuItem::submenu("Inner", vec![action.clone()])],
            )]);
            assert_eq!(transformed[0].title, "Outer", "mask={mask}");
            let inner = &transformed[0].children.as_ref().unwrap()[0];
            assert_eq!(inner.title, "Inner", "mask={mask}");
            let children = inner.children.as_ref().unwrap();
            assert_eq!(children.len(), 1, "mask={mask}");
            let output = &children[0];
            assert_eq!(
                (&output.id, &output.title),
                (&action.id, &action.title),
                "mask={mask}"
            );
            if selected.contains(&"function")
                || selected.contains(&"command") && selected.contains(&"control")
            {
                assert!(
                    output.key.is_empty() && output.modifiers.is_empty(),
                    "mask={mask}"
                );
            } else {
                assert_eq!(output.key, "k", "mask={mask}");
                assert!(
                    !output
                        .modifiers
                        .iter()
                        .any(|m| m == "command" || m == "option"),
                    "mask={mask}"
                );
                assert_eq!(output.modifiers.len(), selected.len(), "mask={mask}");
            }
        }
    }

    #[test]
    fn discarded_host_task_replies_once_and_success_does_not_reply_again() {
        use std::{cell::RefCell, rc::Rc};
        let answers = Rc::new(RefCell::new(Vec::new()));
        let out = answers.clone();
        let task = PendingReply::new(Box::new(move |answer| out.borrow_mut().push(answer)));
        assert!(answers.borrow().is_empty());
        drop(task);
        assert_eq!(*answers.borrow(), [Err("popup host task cancelled".into())]);
        answers.borrow_mut().clear();
        let out = answers.clone();
        PendingReply::new(Box::new(move |answer| out.borrow_mut().push(answer)))
            .finish(Ok(Some("open".into())));
        assert_eq!(*answers.borrow(), [Ok(Some("open".into()))]);
    }

    #[test]
    fn portable_shortcuts_are_explicit_and_recursive() {
        let items = portable_items(vec![MenuItem::submenu(
            "More",
            vec![MenuItem::action("open", "Open").shortcut("o", &["command", "option"])],
        )]);
        assert_eq!(
            items[0].children.as_ref().unwrap()[0].modifiers,
            ["control", "alt"]
        );
    }

    #[test]
    fn an_inexpressible_shortcut_drops_only_its_hint() {
        let items = portable_items(vec![
            MenuItem::action("full", "Full Screen").shortcut("f", &["command", "control"]),
            MenuItem::submenu(
                "More",
                vec![MenuItem::action("emoji", "Emoji").shortcut("e", &["function"])],
            ),
            MenuItem::action("close", "Close").shortcut("w", &["command"]),
        ]);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].id.as_deref(), Some("full"));
        assert!(items[0].key.is_empty() && items[0].modifiers.is_empty());
        let emoji = &items[1].children.as_ref().unwrap()[0];
        assert!(emoji.key.is_empty() && emoji.modifiers.is_empty());
        assert_eq!(
            (items[2].key.as_str(), items[2].modifiers.as_slice()),
            ("w", &["control".to_owned()][..])
        );
    }

    #[test]
    fn a_queued_selection_cannot_outlive_its_origin() {
        assert_eq!(
            result_for_origin(false, Ok(Some("closeTab".into()))),
            Ok(None)
        );
        assert_eq!(
            result_for_origin(true, Ok(Some("closeTab".into()))),
            Ok(Some("closeTab".into()))
        );
        assert_eq!(
            result_for_origin(true, Err("menu_busy".into())),
            Err("menu_busy".into())
        );
    }

    #[test]
    fn replies_keep_dismissal_separate_from_invalid_protocol() {
        assert_eq!(decode(serde_json::Value::Null), Ok(None));
        assert_eq!(decode(serde_json::json!("open")), Ok(Some("open".into())));
        assert!(decode(serde_json::json!({"id":"open"})).is_err());
    }
}

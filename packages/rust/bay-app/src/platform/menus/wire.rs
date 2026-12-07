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

/// The app's Command shortcuts mean Control on these hosts. Reject ambiguous chords.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    feature = "chromium-host-tests",
    test
))]
pub(super) fn portable_items(mut items: Vec<MenuItem>) -> Result<Vec<MenuItem>, String> {
    for item in &mut items {
        if item.modifiers.iter().any(|m| m == "command")
            && item.modifiers.iter().any(|m| m == "control")
        {
            return Err("menu shortcut combines Command and Control".into());
        }
        for modifier in &mut item.modifiers {
            match modifier.as_str() {
                "command" => *modifier = "control".into(),
                "option" => *modifier = "alt".into(),
                "function" => return Err("Function menu shortcuts are unsupported".into()),
                _ => {}
            }
        }
        if let Some(children) = item.children.take() {
            item.children = Some(portable_items(children)?);
        }
    }
    Ok(items)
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
        )])
        .unwrap();
        assert_eq!(
            items[0].children.as_ref().unwrap()[0].modifiers,
            ["control", "alt"]
        );
        assert!(
            portable_items(vec![
                MenuItem::action("open", "Open").shortcut("o", &["command", "control"])
            ])
            .is_err()
        );
        assert!(
            portable_items(vec![
                MenuItem::action("open", "Open").shortcut("o", &["function"])
            ])
            .is_err()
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

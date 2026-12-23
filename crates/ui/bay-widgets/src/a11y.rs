//! What screen readers are told, and a check of the in-process AccessKit dump that needs no macOS accessibility access.

use std::collections::HashSet;

use gpui::accesskit::Live;
use gpui::{Role, StatefulInteractiveElement};
use serde_json::{Value, json};

fn name(id: &str, nodes: &serde_json::Map<String, Value>, seen: &mut HashSet<String>) -> String {
    if !seen.insert(id.to_owned()) {
        return String::new();
    }
    let Some(node) = nodes.get(id) else {
        return String::new();
    };
    if let Some(label) = node["aria"]["label"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        return label.to_owned();
    }
    if node["aria"]["role"] == "Label" {
        return node["aria"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
    }
    node["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|child| name(child, nodes, seen))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Has a screen reader say `words` when they first show and each time they change, without moving to them.
pub fn spoken<E: StatefulInteractiveElement>(element: E, words: impl Into<String>) -> E {
    let words = words.into();
    element
        .role(Role::Status)
        .a11y_synthetic_children(move |tree| {
            let node = tree.parent_node();
            node.set_value(words);
            node.set_live(Live::Polite);
        })
}

/// Reports unnamed controls and controls absent from keyboard focus traversal.
pub fn audit(tree: &Value) -> Value {
    let Some(nodes) = tree["nodes"].as_object() else {
        return json!({"ready":false,"unnamed":[],"notFocusable":[]});
    };
    let mut unnamed = Vec::new();
    let mut not_focusable = Vec::new();
    let mut not_tab_stops = Vec::new();
    let mut controls = 0;
    for (id, node) in nodes {
        let aria = &node["aria"];
        let role = aria["role"].as_str().unwrap_or_default();
        let actionable = matches!(
            role,
            "Button"
                | "Switch"
                | "CheckBox"
                | "RadioButton"
                | "Tab"
                | "TextInput"
                | "MultilineTextInput"
                | "PasswordInput"
                | "SearchInput"
                | "Slider"
                | "ComboBox"
                | "MenuItem"
                | "MenuItemCheckBox"
                | "MenuItemRadio"
        );
        if !actionable || aria["disabled"] == true {
            continue;
        }
        controls += 1;
        let label = name(id, nodes, &mut HashSet::new());
        let detail = json!({"node":id,"element":node["element_id"],"role":role,"name":label,"bounds":node["bounds"]});
        if label.trim().is_empty() {
            unnamed.push(detail.clone());
        }
        let focusable = aria["on_action"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "Focus"));
        if node["tab_stop"] == false {
            not_tab_stops.push(detail.clone());
        }
        if !focusable {
            not_focusable.push(detail);
        }
    }
    json!({"ready":true,"controls":controls,"unnamed":unnamed,"notFocusable":not_focusable,"notTabStops":not_tab_stops,"unexposed":tree["unexposed_controls"]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_switch_that_loses_its_name() {
        let tree = json!({"nodes":{"s":{"aria":{"role":"Switch","on_action":["Click","Focus"]}}}});
        assert_eq!(audit(&tree)["unnamed"][0]["role"], "Switch");
    }

    #[test]
    fn visible_child_text_names_a_button_but_its_value_does_not_name_a_field() {
        let tree = json!({"nodes":{
            "b":{"aria":{"role":"Button","on_action":["Click","Focus"]},"children":["t"]},
            "t":{"aria":{"role":"Label","value":"Save"}},
            "f":{"aria":{"role":"TextInput","value":"secret","on_action":["Focus"]}}
        }});
        let result = audit(&tree);
        assert_eq!(result["unnamed"].as_array().unwrap().len(), 1);
        assert_eq!(result["unnamed"][0]["node"], "f");
    }

    #[test]
    fn reports_missing_keyboard_focus_and_handles_cycles() {
        let tree = json!({"nodes":{"b":{"aria":{"role":"Button"},"children":["b"]}}});
        assert_eq!(audit(&tree)["notFocusable"].as_array().unwrap().len(), 1);
    }
}

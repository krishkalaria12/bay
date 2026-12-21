//! Version 1 of the native plugin view tree. Validate the entire tree before
//! replacing a mounted view. Slot, origin and tab ownership belong to the host.
use std::collections::BTreeSet;
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::Value;

pub const VERSION: u64 = 1;
pub const MAX_NODES: usize = 1024;
pub const MAX_DEPTH: usize = 16;
pub const MAX_CHILDREN: usize = 512;
pub const MAX_INPUT: usize = 4096;
const MAX_IMAGES: usize = 16;
const MAX_IMAGE_BYTES: usize = 128 * 1024;
const MAX_IMAGE_PIXELS: usize = 512 * 512;
const MAX_SHAPES: usize = 256;
const MAX_TEXT: usize = 96 * 1024;

#[derive(Default)]
struct Budget {
    actions: BTreeSet<String>,
    keys: BTreeSet<String>,
    tabs: BTreeSet<String>,
    surfaces: usize,
    nodes: usize,
    text: usize,
    images: usize,
    image_bytes: usize,
    image_pixels: usize,
    shapes: usize,
    animations: usize,
}

type Check = Result<(), &'static str>;

/// Returns exactly the actions the host can dispatch for this revision.
pub fn validate(node: &Value) -> Result<BTreeSet<String>, String> {
    let mut budget = Budget::default();
    budget.visit(node, 1)?;
    Ok(budget.actions)
}

fn identifier(value: &Value) -> Result<&str, &'static str> {
    value
        .as_str()
        .filter(|id| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
        })
        .ok_or("Invalid view identifier")
}

fn valid_input(text: &str) -> bool {
    text.len() <= MAX_INPUT && !text.chars().any(char::is_control)
}

/// Check against the currently mounted tree, including the payload type.
/// The host must also match its generation and revision before dispatch.
pub fn validate_event(node: &Value, action: &str, payload: &Value) -> bool {
    let mut pending = vec![node];
    let mut remaining = MAX_NODES - 1;
    while let Some(current) = pending.pop() {
        if current["action"].as_str() == Some(action) {
            return match current["type"].as_str() {
                Some("input") => payload.as_str().is_some_and(valid_input),
                Some("toggle") => payload.is_boolean(),
                Some("button" | "tab" | "tile" | "folder" | "group" | "hover") => payload.is_null(),
                _ => false,
            };
        }
        if let Some(children) = current["children"].as_array() {
            if children.len() > remaining {
                return false;
            }
            remaining -= children.len();
            pending.extend(children);
        }
    }
    false
}

fn color_str(s: &str) -> bool {
    matches!(
        s,
        "text" | "muted" | "accent" | "success" | "warning" | "danger"
    )
}

// Only layout and paint values. The host retains positioning, focus order,
// pointer routing, and the recovery controls outside the mounted tree.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[allow(dead_code)]
struct Style {
    background: Option<String>,
    foreground: Option<String>,
    padding: Option<u64>,
    gap: Option<u64>,
    radius: Option<u64>,
    font_size: Option<u64>,
    width: Option<u64>,
    height: Option<u64>,
    bold: Option<bool>,
    grow: Option<bool>,
    align: Option<String>,
    justify: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shape {
    #[serde(rename = "type")]
    kind: String,
    color: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

fn style(value: &Value) -> Check {
    let s: Style =
        serde_json::from_value(value.clone()).map_err(|_| "Invalid native view style")?;
    let hex = |c: &str| {
        c.strip_prefix('#')
            .is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let ok = [s.background.as_deref(), s.foreground.as_deref()]
        .into_iter()
        .flatten()
        .all(hex)
        && [s.padding, s.gap, s.radius]
            .into_iter()
            .flatten()
            .all(|n| n <= 32)
        && s.font_size.is_none_or(|n| (10..=48).contains(&n))
        && [s.width, s.height]
            .into_iter()
            .flatten()
            .all(|n| (1..=1000).contains(&n))
        && s.align
            .as_deref()
            .is_none_or(|a| matches!(a, "start" | "center"))
        && s.justify
            .as_deref()
            .is_none_or(|j| matches!(j, "between" | "center"));
    ok.then_some(()).ok_or("Invalid native view style value")
}

fn dimensions(v: &Value, max: u64) -> Check {
    for field in ["width", "height"] {
        v[field]
            .as_u64()
            .filter(|n| (1..=max).contains(n))
            .ok_or("Invalid view dimensions")?;
    }
    Ok(())
}

fn shape(v: &Value) -> Check {
    let s: Shape = serde_json::from_value(v.clone()).map_err(|_| "Invalid canvas shape")?;
    if !matches!(s.kind.as_str(), "rect" | "circle") || !color_str(&s.color) {
        return Err("Invalid canvas shape");
    }
    if !(s.x >= 0.
        && s.width > 0.
        && s.x + s.width <= 1.0
        && s.y >= 0.
        && s.height > 0.
        && s.y + s.height <= 1.0)
    {
        return Err("Canvas shape exceeds its bounds");
    }
    Ok(())
}

impl Budget {
    fn text(&mut self, v: &Value, limit: usize, multiline: bool) -> Check {
        let text = v.as_str().ok_or("Expected view text")?;
        if text.len() > limit
            || text
                .chars()
                .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\t' | '\r')))
        {
            return Err("Invalid or oversized view text");
        }
        self.text += text.len();
        if self.text > MAX_TEXT {
            return Err("View text budget exceeded");
        }
        Ok(())
    }

    fn image(&mut self, node: &Value) -> Check {
        dimensions(node, 512)?;
        self.images += 1;
        let data = node["data"].as_str().ok_or("Expected base64 PNG data")?;
        if self.images > MAX_IMAGES
            || data.len() > (MAX_IMAGE_BYTES - self.image_bytes).div_ceil(3) * 4
        {
            return Err("View image budget exceeded");
        }
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| "Invalid image encoding")?;
        self.image_bytes += bytes.len();
        if self.image_bytes > MAX_IMAGE_BYTES {
            return Err("View image budget exceeded");
        }
        // Display dimensions are unrelated to the dimensions of the source.
        // Bound the header before allocating a scanline or expanding any pixels.
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_limits(png::Limits {
            bytes: 2 * 1024 * 1024,
        });
        let info = decoder
            .read_header_info()
            .map_err(|_| "Invalid PNG header")?;
        if info.width > 512 || info.height > 512 {
            return Err("PNG dimensions exceed 512 pixels");
        }
        self.image_pixels += (info.width * info.height) as usize;
        if self.image_pixels > MAX_IMAGE_PIXELS {
            return Err("View image pixel budget exceeded");
        }
        let mut reader = decoder.read_info().map_err(|_| "Invalid PNG metadata")?;
        if reader.info().animation_control.is_some() || reader.info().frame_control.is_some() {
            return Err("Only static PNG images are supported");
        }
        let len = reader
            .output_buffer_size()
            .filter(|len| *len <= MAX_IMAGE_PIXELS * 8)
            .ok_or("Invalid PNG dimensions")?;
        reader
            .next_frame(&mut vec![0; len])
            .map_err(|_| "Invalid PNG pixels")?;
        reader.finish().map_err(|_| "Incomplete PNG")
    }

    fn visit(&mut self, node: &Value, depth: usize) -> Check {
        self.nodes += 1;
        if self.nodes > MAX_NODES || depth > MAX_DEPTH {
            return Err("View node or depth budget exceeded");
        }
        let obj = node.as_object().ok_or("Expected a view node")?;
        let kind = node["type"].as_str().ok_or("A view node requires a type")?;
        let fields: &[&str] = match kind {
            "column" | "row" => &["children", "style"],
            "list" => &["children"],
            "text" | "markdown" => &["text", "style"],
            "button" | "tab" | "tile" | "folder" | "group" | "hover" => {
                &["label", "detail", "active", "action", "style"]
            }
            "input" => &["label", "action", "value", "placeholder", "clearOnSubmit"],
            "toggle" => &["label", "action", "checked"],
            "image" => &["label", "width", "height", "data"],
            "canvas" => &["width", "height", "shapes"],
            "viewport" => &["tabId"],
            "web" => &["url"],
            _ => return Err("Unknown view node"),
        };
        if obj.keys().any(|k| {
            !matches!(k.as_str(), "type" | "key" | "color" | "animate")
                && !fields.contains(&k.as_str())
        }) {
            return Err("Unknown field for view node");
        }
        if let Some(key) = node.get("key")
            && !self.keys.insert(identifier(key)?.into())
        {
            return Err("Duplicate view key");
        }
        if let Some(value) = node.get("style") {
            style(value)?;
        }
        if let Some(token) = node.get("color")
            && !token.as_str().is_some_and(color_str)
        {
            return Err("Unknown view color");
        }
        if let Some(effect) = node.get("animate") {
            self.animations += 1;
            if self.animations > 32 || !matches!(effect.as_str(), Some("fade" | "pulse")) {
                return Err("Invalid animation or animation budget exceeded");
            }
        }
        if let Some(action) = node.get("action") {
            if !self.actions.insert(identifier(action)?.into()) {
                return Err("Duplicate view action");
            }
        } else if matches!(kind, "button" | "input" | "toggle") {
            return Err("Missing view action");
        }
        if fields.contains(&"label") {
            self.text(&node["label"], 512, false)?;
            if node["label"].as_str().is_none_or(|l| l.trim().is_empty()) {
                return Err("Missing accessible label");
            }
        }
        for field in ["active", "checked", "clearOnSubmit"] {
            if node.get(field).is_some_and(|v| !v.is_boolean()) {
                return Err("Expected a boolean");
            }
        }
        for field in ["detail", "placeholder", "value"] {
            if let Some(v) = node.get(field) {
                self.text(v, MAX_INPUT, false)?;
            }
        }
        match kind {
            "column" | "row" | "list" => {
                let children = node["children"]
                    .as_array()
                    .filter(|c| c.len() <= MAX_CHILDREN)
                    .ok_or("Expected a bounded list of children")?;
                for child in children {
                    self.visit(child, depth + 1)?;
                }
            }
            "text" | "markdown" => self.text(&node["text"], 16 * 1024, true)?,
            "canvas" => {
                dimensions(node, 1024)?;
                let shapes = node["shapes"].as_array().ok_or("Missing canvas shapes")?;
                self.shapes += shapes.len();
                if self.shapes > MAX_SHAPES {
                    return Err("Canvas shape budget exceeded");
                }
                for value in shapes {
                    shape(value)?;
                }
            }
            "image" => self.image(node)?,
            "viewport" | "web" => {
                self.surfaces += 1;
                if self.surfaces > 3 {
                    return Err("View surface budget exceeded");
                }
                if kind == "viewport" {
                    let id = identifier(&node["tabId"])?;
                    if !self.tabs.insert(id.into()) {
                        return Err("Duplicate viewport");
                    }
                } else if !node["url"]
                    .as_str()
                    .is_some_and(crate::protocol::web_address)
                {
                    return Err("Invalid embedded web address");
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn styles_are_bounded_and_cannot_reposition_surfaces() {
        let tree = json!({"type":"column","style":{
            "background":"#aB1234","foreground":"#FFFFFF","padding":32,"gap":0,
            "radius":8,"align":"start","justify":"between","grow":true,
            "width":1000,"height":1
        },"children":[
            {"type":"text","text":"Heading","style":{"fontSize":48,"bold":true}},
            {"type":"tab","label":"Reading","style":{"foreground":"#FFFFFF"}},
            {"type":"button","label":"Save","action":"save","style":{"radius":12}}
        ]});
        assert_eq!(
            validate(&tree).unwrap(),
            BTreeSet::from(["save".to_owned()])
        );
        for value in [
            json!(null),
            json!("color"),
            json!({"background":"#00000000"}),
            json!({"foreground":"#FF00ZZ"}),
            json!({"fontSize":9}),
            json!({"fontSize":49}),
            json!({"gap":-1}),
            json!({"padding":33}),
            json!({"radius":2.5}),
            json!({"width":0}),
            json!({"height":1001}),
            json!({"bold":1}),
            json!({"grow":"false"}),
            json!({"align":"stretch"}),
            json!({"justify":"end"}),
            json!({"position":"absolute"}),
        ] {
            assert!(
                validate(&json!({"type":"row","children":[],"style":value})).is_err(),
                "{value}"
            );
        }
        assert!(validate(&json!({"type":"viewport","tabId":"one","style":{"width":10}})).is_err());
    }

    #[test]
    fn dashboard_actions_and_payloads_belong_to_the_current_tree() {
        let tree = json!({"type":"column","children":[
            {"type":"text","text":"Workspace","color":"accent","animate":"fade"},
            {"type":"row","children":[
                {"type":"input","label":"Find","placeholder":"Tab name","action":"find","clearOnSubmit":true},
                {"type":"button","label":"Add","action":"add"},
                {"type":"toggle","label":"Include pins","checked":false,"action":"pins"}
            ]},
            {"type":"list","children":[
                {"type":"tab","key":"t1","label":"Mail","active":true,"action":"tab:1"},
                {"type":"group","label":"Home"},
                {"type":"tile","label":"Calendar"},
                {"type":"folder","label":"Work"},
                {"type":"hover","label":"Notes","detail":"Pinned"}
            ]},
            {"type":"markdown","text":"**Ready**\n\nSelect a tab."}
        ]});
        assert_eq!(
            validate(&tree).unwrap(),
            ["add", "find", "pins", "tab:1"].map(String::from).into()
        );
        assert!(validate_event(&tree, "find", &json!("文書")));
        assert!(validate_event(&tree, "find", &json!("")));
        assert!(validate_event(&tree, "pins", &json!(true)));
        assert!(validate_event(&tree, "add", &Value::Null));
        assert!(validate_event(&tree, "tab:1", &Value::Null));
        for (action, value) in [
            ("pins", json!("true")),
            ("add", json!({"args":true})),
            ("find", json!("a\nb")),
            ("find", json!("a".repeat(MAX_INPUT + 1))),
            ("absent", Value::Null),
        ] {
            assert!(!validate_event(&tree, action, &value));
        }
    }

    #[test]
    fn ambiguous_and_unknown_controls_are_rejected_before_mount() {
        let button = json!({"type":"button","label":"OK","action":"ok"});
        let text = json!({"type":"text","text":"OK","key":"dup"});
        for node in [
            json!({"type":"column","children":[button,button]}),
            json!({"type":"row","children":[text,text]}),
            json!({"type":"input","label":"Token"}),
            json!({"type":"button","action":"a","label":" "}),
            json!({"type":"button","action":"bad/name","label":"A"}),
            json!({"type":"toggle","action":"a","label":"A","checked":"true"}),
            json!({"type":"text","text":"plain","action":"unexpected"}),
            json!({"type":"text","text":"plain","color":"#f00"}),
            json!({"type":"input","label":"Find","action":"find","clearOnSubmit":1}),
            json!({"type":"text","text":"plain","animate":"script()"}),
            json!({"type":"html","text":"<p>Hello</p>"}),
            json!({"type":"text","text":"plain","children":[]}),
            json!({"type":"web","url":"javascript:void(0)"}),
            json!({"type":"web","url":"https://name@example.com"}),
            json!({"type":"viewport","tabId":""}),
            json!({"type":"list","children":"malformed"}),
        ] {
            assert!(validate(&node).is_err(), "{node}");
        }
    }

    #[test]
    fn depth_fanout_and_aggregate_budgets_are_independent() {
        let leaf = json!({"type":"text","text":"line"});
        let mut tree = leaf.clone();
        for _ in 1..MAX_DEPTH {
            tree = json!({"type":"row","children":[tree]});
        }
        assert!(validate(&tree).is_ok());
        assert!(validate(&json!({"type":"column","children":[tree]})).is_err());
        let list = json!({"type":"list","children":vec![leaf.clone();MAX_CHILDREN]});
        assert!(validate(&list).is_ok());
        assert!(validate(&json!({"type":"list","children":vec![leaf;MAX_CHILDREN+1]})).is_err());
        assert!(validate(&json!({"type":"row","children":[list,list]})).is_err());
        let big = json!({"type":"markdown","text":"x".repeat(16384)});
        assert!(validate(&json!({"type":"column","children":vec![big;7]})).is_err());
        let anim = json!({"type":"text","text":"hi","animate":"pulse"});
        assert!(validate(&json!({"type":"row","children":vec![anim;33]})).is_err());
    }

    #[test]
    fn canvas_coordinates_and_aggregate_shape_cost_are_bounded() {
        let rect = json!({"type":"rect","x":0.5,"y":0,"width":0.5,"height":1,"color":"success"});
        let canvas =
            json!({"type":"canvas","width":200,"height":80,"shapes":vec![rect;MAX_SHAPES]});
        assert!(validate(&canvas).is_ok());
        assert!(validate(&json!({"type":"row","children":[canvas,canvas]})).is_err());
        for (field, value) in [
            ("width", json!(0)),
            ("x", json!(0.9)),
            ("type", json!("script")),
            ("color", json!("unknown")),
        ] {
            let mut bad = canvas.clone();
            bad["shapes"][0][field] = value;
            assert!(validate(&bad).is_err());
        }
    }

    #[test]
    fn tab_and_web_surfaces_share_a_budget_and_tab_ownership_is_unique() {
        let tab = json!({"type":"viewport","tabId":"tab-1"});
        let web = json!({"type":"web","url":"https://example.org/docs"});
        assert!(validate(&json!({"type":"row","children":[tab,web]})).is_ok());
        assert!(validate(&json!({"type":"row","children":[tab,tab]})).is_err());
        assert!(validate(&json!({"type":"row","children":[tab,web,web,web]})).is_err());
    }

    fn image(width: u32, height: u32, animated: bool) -> Value {
        let mut bytes = vec![];
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        if animated {
            encoder.set_animated(1, 0).unwrap();
        }
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![0; (width * height) as usize])
            .unwrap();
        writer.finish().unwrap();
        json!({"type":"image","data":STANDARD.encode(bytes),"width":16,"height":16,"label":"Badge"})
    }

    #[test]
    fn image_limits_apply_to_actual_pixels_even_with_small_display_sizes() {
        let full = image(512, 512, false);
        let small = image(1, 1, false);
        assert!(validate(&full).is_ok());
        assert!(validate(&json!({"type":"column","children":[full,small]})).is_err());
        assert!(
            validate(&json!({"type":"column","children":vec![small.clone();MAX_IMAGES+1]}))
                .is_err()
        );
        assert!(validate(&image(513, 1, false)).is_err());
        assert!(validate(&image(1, 1, true)).is_err());
        let mut bad = small;
        for data in [
            "invalid png".to_owned(),
            STANDARD.encode([0; 24]),
            STANDARD.encode(vec![0; MAX_IMAGE_BYTES + 1]),
        ] {
            bad["data"] = json!(data);
            assert!(validate(&bad).is_err());
        }
    }
}

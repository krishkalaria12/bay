//! easelEditor.test.mjs, case for case.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::json;

use super::editor::{EaselEditor, EditKey, EditorEvent, Modifiers, Press, RetainedImage, Tool};
use super::geometry::{Point, Rect, content_bounds, item_points, safe_url, set_line_width};
use crate::library::doc::{Easel, EaselItem};

const NONE: Modifiers = Modifiers {
    shift: false,
    option: false,
    command: false,
};

fn press(modifiers: Modifiers) -> Press {
    Press {
        modifiers,
        button: 0,
        click_count: 1,
    }
}

fn doc(items: Vec<EaselItem>, native_edit_id: Option<&str>) -> Easel {
    Easel {
        id: "easel".into(),
        title: "T".into(),
        background: "#FFFFFF".into(),
        items,
        created_at: 1.0.into(),
        updated_at: 1.0.into(),
        space_id: "s".into(),
        native_edit_id: native_edit_id.map(str::to_owned),
    }
}

fn item(value: serde_json::Value) -> EaselItem {
    serde_json::from_value(value).unwrap()
}

fn rect(id: &str, x: f64, y: f64, width: f64, height: f64) -> EaselItem {
    item(json!({ "id": id, "kind": "rect", "x": x, "y": y, "width": width, "height": height }))
}

fn square(id: &str, x: f64, y: f64) -> EaselItem {
    rect(id, x, y, 100., 100.)
}

fn editor(items: Vec<EaselItem>) -> EaselEditor {
    let ids = Rc::new(Cell::new(0));
    let mut easel = EaselEditor::new(
        Box::new(move || {
            ids.set(ids.get() + 1);
            format!("id-{}", ids.get())
        }),
        Box::new(|| 1000.),
    );
    easel.size = (800., 600.);
    easel.load(doc(items, None));
    easel
}

fn drag(easel: &mut EaselEditor, from: Point, to: Point, modifiers: Modifiers) {
    easel.pointer_down(from, press(modifiers));
    easel.pointer_move(to, modifiers.shift);
    easel.pointer_up();
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn x_of(easel: &EaselEditor, index: usize) -> f64 {
    easel.items()[index].x.0
}

fn ids(easel: &EaselEditor) -> Vec<&str> {
    easel.items().iter().map(|i| i.id.as_str()).collect()
}

#[test]
fn a_dragged_shape_moves_and_the_document_is_reported_once_when_it_lands() {
    let mut easel = editor(vec![square("a", 10., 10.)]);
    easel.pointer_down(p(20., 20.), press(NONE));
    let before = easel.emitted.clone();
    easel.pointer_move(p(60., 90.), false);
    easel.pointer_move(p(70., 100.), false);
    assert_eq!(easel.emitted, before, "no save while it's dragged");
    easel.pointer_up();
    let moved = &easel.emitted.items[0];
    assert_eq!((moved.x.0, moved.y.0), (60., 90.));
}

#[test]
fn undo_and_redo_step_through_edits_and_a_new_edit_drops_the_redo() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    drag(&mut easel, p(10., 10.), p(110., 10.), NONE);
    assert_eq!(x_of(&easel, 0), 100.);
    easel.undo();
    assert_eq!(x_of(&easel, 0), 0.);
    assert!(easel.can_redo());
    easel.redo();
    assert_eq!(x_of(&easel, 0), 100.);
    easel.undo();
    easel.add_text("hi", None);
    assert!(!easel.can_redo());
}

#[test]
fn an_echo_of_the_canvass_own_edit_keeps_its_selection_and_undo() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    drag(&mut easel, p(10., 10.), p(110., 10.), NONE);
    let mut echoed = easel.emitted.clone();
    echoed.title = "Renamed".into();
    echoed.updated_at = 99.0.into();
    easel.load(echoed);
    assert_eq!(easel.document.title, "Renamed");
    assert!(easel.can_undo());
    assert_eq!(easel.selection.iter().collect::<Vec<_>>(), ["a"]);
}

#[test]
fn an_older_echo_of_its_own_edit_doesnt_undo_a_newer_one() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    drag(&mut easel, p(10., 10.), p(110., 10.), NONE);
    let older = easel.emitted.clone();
    drag(&mut easel, p(110., 10.), p(210., 10.), NONE);
    easel.load(older);
    assert_eq!(x_of(&easel, 0), 200.);
}

#[test]
fn another_windows_edit_replaces_the_canvas_and_its_undo() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    drag(&mut easel, p(10., 10.), p(110., 10.), NONE);
    easel.load(doc(vec![square("b", 5., 5.)], Some("elsewhere")));
    assert_eq!(ids(&easel), ["b"]);
    assert!(!easel.can_undo());
    assert!(easel.selection.is_empty());
}

#[test]
fn a_marquee_selects_what_it_touches_and_shift_adds_to_the_selection() {
    let mut easel = editor(vec![
        rect("a", 0., 0., 50., 50.),
        rect("b", 200., 0., 50., 50.),
        rect("c", 400., 0., 50., 50.),
    ]);
    drag(&mut easel, p(300., 300.), p(240., 10.), NONE);
    assert_eq!(easel.selection.iter().collect::<Vec<_>>(), ["b"]);
    let shift = Modifiers {
        shift: true,
        ..NONE
    };
    drag(&mut easel, p(500., 300.), p(440., 10.), shift);
    assert_eq!(easel.selection_sorted(), ["b", "c"]);
}

#[test]
fn quitting_mid_stroke_persists_the_pen_and_the_other_windows_title() {
    use crate::library::doc::LibraryData;
    use crate::library::kept::{DRAWN_WAIT, Kept};
    use std::time::Instant;

    let scratch = tempfile::tempdir().unwrap();
    let dir = bay_state::DataDir::new(scratch.path());
    let mut canvas = editor(vec![]);
    let mut data = LibraryData::default();
    data.easels
        .insert("easel".into(), canvas.document.clone().into());
    let mut kept = Kept::new(data);
    let now = Instant::now();
    canvas.set_tool(Tool::Pen);
    canvas.pointer_down(p(5., 5.), Press::default());
    canvas.pointer_move(p(20., 25.), false);
    assert!(canvas.dragging());
    kept.keep(now, DRAWN_WAIT, |d| d.title_easel("easel", "Plans", 2.));
    canvas.finish_edit(&kept.easels["easel"]);
    assert!(!canvas.dragging());
    assert!(kept.keep(now, DRAWN_WAIT, |d| d.apply_easel_document(
        "easel",
        &canvas.emitted,
        3.,
        || unreachable!()
    )));
    kept.write(Some(&dir), now).unwrap();
    let saved = LibraryData::load(&dir).unwrap();
    assert_eq!(saved.easels["easel"].title, "Plans");
    assert_eq!(saved.easels["easel"].items.len(), 1);
    assert_eq!(saved.easels["easel"].items[0].kind, "pen");
    canvas.load(Easel::clone(&saved.easels["easel"]));
    canvas.undo();
    assert!(canvas.items().is_empty());
    assert_eq!(canvas.document.title, "Plans");
}

#[test]
fn the_pen_keeps_its_points_and_stays_ready_for_the_next_mark() {
    let mut easel = editor(vec![]);
    easel.set_tool(Tool::Pen);
    easel.pointer_down(p(10., 10.), press(NONE));
    easel.pointer_move(p(20., 30.), false);
    easel.pointer_move(p(40., 20.), false);
    easel.pointer_up();
    let stroke = &easel.items()[0];
    assert_eq!(stroke.kind, "pen");
    assert_eq!(stroke.extra["points"], json!([[0, 0], [10, 20], [30, 10]]));
    assert!(easel.selection.is_empty());
    assert_eq!(easel.tool, Tool::Pen);
}

#[test]
fn a_tiny_shape_is_dropped_and_shift_draws_a_square() {
    let mut easel = editor(vec![]);
    easel.set_tool(Tool::Rect);
    drag(&mut easel, p(10., 10.), p(11., 11.), NONE);
    assert!(easel.items().is_empty());
    let shift = Modifiers {
        shift: true,
        ..NONE
    };
    drag(&mut easel, p(10., 10.), p(110., 40.), shift);
    let r = &easel.items()[0];
    assert_eq!((r.width.0, r.height.0), (100., 100.));
}

#[test]
fn dragging_a_corner_scales_a_shape_from_the_opposite_corner_and_its_stroke_points() {
    let mut pen = square("a", 0., 0.);
    pen.kind = "pen".into();
    pen.extra
        .insert("points".into(), json!([[0, 0], [100, 100]]));
    let mut easel = editor(vec![pen]);
    easel.select_all();
    drag(&mut easel, p(100., 100.), p(200., 50.), NONE);
    let i = &easel.items()[0];
    assert_eq!((i.x.0, i.y.0, i.width.0, i.height.0), (0., 0., 200., 50.));
    assert_eq!(item_points(i)[1], p(200., 50.));
}

#[test]
fn alt_drag_duplicates_in_one_undo_step() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    let option = Modifiers {
        option: true,
        ..NONE
    };
    drag(&mut easel, p(10., 10.), p(210., 10.), option);
    assert_eq!(easel.items().len(), 2);
    assert_eq!(x_of(&easel, 1), 200.);
    easel.undo();
    assert_eq!(easel.items().len(), 1);
}

#[test]
fn zooming_keeps_the_point_under_the_pointer_still() {
    let mut easel = editor(vec![]);
    let anchor = p(200., 150.);
    let before = easel.world(anchor);
    easel.zoom_by(2., Some(anchor));
    let after = easel.world(anchor);
    assert!((before.x - after.x).abs() < 1e-9 && (before.y - after.y).abs() < 1e-9);
    assert_eq!(easel.zoom, 2.);
}

#[test]
fn keys_pick_tools_nudge_the_selection_and_delete_it_and_command_z_undoes() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    assert!(easel.key_down("p", NONE));
    assert_eq!(easel.tool, Tool::Pen);
    easel.key_down("v", NONE);
    easel.select_all();
    easel.key_down(
        "ArrowRight",
        Modifiers {
            shift: true,
            ..NONE
        },
    );
    assert_eq!(x_of(&easel, 0), 10.);
    easel.key_down("Delete", NONE);
    assert!(easel.items().is_empty());
    easel.key_down(
        "z",
        Modifiers {
            command: true,
            ..NONE
        },
    );
    assert_eq!(easel.items().len(), 1);
    assert!(!easel.key_down("q", NONE));
}

#[test]
fn escape_puts_a_drag_back_without_an_undo_step() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    easel.pointer_down(p(10., 10.), press(NONE));
    easel.pointer_move(p(90., 10.), false);
    easel.key_down("Escape", NONE);
    easel.pointer_up();
    assert_eq!(x_of(&easel, 0), 0.);
    assert!(!easel.can_undo());
}

#[test]
fn the_text_tool_opens_a_field_and_committing_keeps_the_text() {
    let mut easel = editor(vec![]);
    easel.set_tool(Tool::Text);
    easel.pointer_down(p(30., 30.), press(NONE));
    let opened: Vec<_> = easel
        .take_events()
        .into_iter()
        .filter(|e| matches!(e, EditorEvent::OpenEditor { .. }))
        .collect();
    assert_eq!(opened.len(), 1);
    easel.editor_text = Some("hello".into());
    easel.commit_text();
    assert_eq!(easel.items()[0].text.as_deref(), Some("hello"));
    assert_eq!(easel.editor_text, None);
}

#[test]
fn an_external_edit_to_another_item_preserves_the_active_text_draft() {
    let mut easel = editor(vec![square("a", 0., 0.), square("b", 50., 50.)]);
    easel.begin_editing("a", EditKey::Text);
    easel.editor_text = Some("still typing".into());
    let mut other = easel.document.clone();
    other.items[1].x = 100.0.into();
    easel.load(other);
    assert_eq!(easel.editing(), Some(("a", EditKey::Text)));
    assert_eq!(easel.editor_text.as_deref(), Some("still typing"));
    easel.commit_text();
    assert_eq!(easel.items()[0].text.as_deref(), Some("still typing"));
    assert_eq!(easel.items()[1].x.0, 100.);
}

#[test]
fn a_links_url_only_takes_a_web_address() {
    let link = item(json!({
        "id": "a", "kind": "link", "x": 0, "y": 0, "width": 100, "height": 100,
        "url": "https://a.example/", "text": "A",
    }));
    let mut easel = editor(vec![link]);
    easel.select_all();
    easel.run_menu("editLink");
    assert_eq!(easel.editing(), Some(("a", EditKey::Url)));
    easel.editor_text = Some("javascript:alert(1)".into());
    easel.commit_text();
    assert_eq!(easel.items()[0].url.as_deref(), Some("https://a.example/"));
}

#[test]
fn an_open_canvas_accepts_a_dropped_link_after_a_local_edit() {
    let mut easel = editor(vec![]);
    easel.add_text("Keep me", Some(p(0., 0.)));
    let mut data = crate::library::doc::LibraryData::default();
    data.easels
        .insert("easel".into(), easel.emitted.clone().into());
    let url = "https://example.org/research";
    assert!(data.add_link_to_easel("easel", url, "Notes", "drop".into(), 1100.));
    easel.load(Easel::clone(&data.easels["easel"]));
    assert_eq!(easel.items().len(), 2);
    let link = &easel.items()[1];
    easel.pointer_down(
        p(link.x.0 + 10., link.y.0 + 10.),
        press(Modifiers {
            command: true,
            ..NONE
        }),
    );
    assert_eq!(easel.take_events(), [EditorEvent::OpenLink(url.into())]);
}

#[test]
fn command_click_opens_a_link_and_only_a_web_one() {
    let link = item(json!({
        "id": "a", "kind": "link", "x": 0, "y": 0, "width": 100, "height": 100, "url": "https://a.example/",
    }));
    let mut easel = editor(vec![link]);
    easel.pointer_down(
        p(10., 10.),
        press(Modifiers {
            command: true,
            ..NONE
        }),
    );
    assert_eq!(
        easel.take_events(),
        [EditorEvent::OpenLink("https://a.example/".into())]
    );
}

#[test]
fn copied_items_paste_at_the_point_with_new_ids_and_pasted_text_becomes_a_link_or_text() {
    let mut easel = editor(vec![square("a", 0., 0.)]);
    easel.select_all();
    let (copied, _) = easel.copy_selection().unwrap();
    assert!(easel.paste_items(&copied, Some(p(300., 300.))));
    assert_eq!(easel.items().len(), 2);
    assert_ne!(easel.items()[1].id, "a");
    easel.paste_text("https://b.example/page", None);
    assert_eq!(easel.items()[2].kind, "link");
    easel.paste_text("plain words", None);
    assert_eq!(easel.items()[3].kind, "text");
    assert!(!easel.paste_text("   ", None));
    assert!(!easel.paste_items("not json", None));
}

#[test]
fn images_land_at_their_size_at_most_640_across_and_offset_from_each_other() {
    let mut easel = editor(vec![]);
    let image = |path: &str, width, height| RetainedImage {
        path: path.into(),
        width,
        height,
    };
    easel.insert_images(
        &[image("/m/a.png", 1280., 640.), image("/m/b.png", 100., 50.)],
        Some(p(0., 0.)),
    );
    let i = easel.items();
    assert_eq!((i[0].width.0, i[0].height.0), (640., 320.));
    assert_eq!((i[1].x.0, i[1].width.0), (24., 100.));
    assert_eq!(easel.selection.len(), 2);
}

#[test]
fn bring_to_front_and_send_to_back_reorder_the_selection() {
    let mut easel = editor(vec![
        square("a", 0., 0.),
        square("b", 0., 0.),
        square("c", 0., 0.),
    ]);
    easel.selection = ["a".to_owned()].into_iter().collect();
    easel.reorder(true);
    assert_eq!(ids(&easel), ["b", "c", "a"]);
    easel.reorder(false);
    assert_eq!(ids(&easel), ["a", "b", "c"]);
}

#[test]
fn fit_shows_every_item() {
    let mut easel = editor(vec![rect("a", 0., 0., 1000., 1000.)]);
    easel.fit();
    assert!(easel.zoom < 1.);
    let middle = easel.world(p(400., 300.));
    assert!((middle.x - 500.).abs() < 1e-9 && (middle.y - 500.).abs() < 1e-9);
}

#[test]
fn safe_url_only_allows_http_with_a_host_and_bounds_include_strokes() {
    assert_eq!(
        safe_url("https://a.example").as_deref(),
        Some("https://a.example/")
    );
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
        "nope",
    ] {
        assert_eq!(safe_url(bad), None, "{bad}");
    }
    let mut stroked = rect("a", 10., 10., 20., 20.);
    set_line_width(&mut stroked, 4.);
    assert_eq!(
        content_bounds(&[stroked]),
        Some(Rect::new(2., 2., 36., 36.))
    );
    assert_eq!(content_bounds(&[]), None);
}

#[test]
fn background_and_shapes_undo_separately_without_reverting_a_rename() {
    let mut e = editor(vec![square("a", 0., 0.)]);
    drag(&mut e, p(10., 10.), p(110., 10.), NONE);
    let mut changed = e.document.clone();
    changed.title = "New".into();
    changed.background = "#000000".into();
    e.load(changed);
    e.undo();
    assert_eq!(x_of(&e, 0), 100.);
    assert_eq!(e.document.background, "#FFFFFF");
    e.undo();
    assert_eq!(x_of(&e, 0), 0.);
    assert_eq!(e.document.title, "New");
    e.redo();
    e.redo();
    assert_eq!(e.document.background, "#000000");
}

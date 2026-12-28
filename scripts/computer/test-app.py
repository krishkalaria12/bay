"""A window for check.py that writes every click, key, scroll and text change to a JSON file."""
import json
import os
import sys

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk  # noqa: E402

out = sys.argv[1]
title = sys.argv[2] if len(sys.argv) > 2 else "Trial App"
state = {"clicks": 0, "right": 0, "text": "", "scroll": 0}


def save(**changes):
    state.update(changes)
    with open(out + ".new", "w", encoding="utf-8") as file:
        json.dump(state, file)
    os.replace(out + ".new", out)


window = Gtk.Window(title=title)
window.set_default_size(500, 400)
window.connect("destroy", Gtk.main_quit)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
window.add(box)

button = Gtk.Button(label="Count me")
button.connect("clicked", lambda _: save(clicks=state["clicks"] + 1))
button.connect("button-press-event", lambda _, event: event.button == 3 and save(right=state["right"] + 1))
box.pack_start(button, False, False, 0)

notes = Gtk.Entry()
notes.get_accessible().set_name("Notes")
notes.connect("changed", lambda entry: save(text=entry.get_text()))
box.pack_start(notes, False, False, 0)

scroller = Gtk.ScrolledWindow()
rows = Gtk.ListBox()
for number in range(80):
    rows.add(Gtk.Label(label=f"Row {number}"))
scroller.add(rows)
scroller.get_vadjustment().connect("value-changed", lambda at: save(scroll=round(at.get_value())))
box.pack_start(scroller, True, True, 0)

window.show_all()
notes.grab_focus()
save()
Gtk.main()

from pathlib import Path
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gtk


def drag_text(path):
    payload = path.read_bytes()
    targets = [
        Gtk.TargetEntry.new(name, 0, index)
        for index, name in enumerate(("text/plain;charset=utf-8", "UTF8_STRING", "text/plain"))
    ]
    window = Gtk.Window(title="Paste drag source")
    window.set_default_size(200, 120)
    window.connect("destroy", Gtk.main_quit)
    source = Gtk.EventBox()
    source.add(Gtk.Label(label="Drag fixture text"))
    window.add(source)

    def provide_text(_source, _context, selection, _info, _timestamp):
        print(f"Text requested as {selection.get_target().name()}.", flush=True)
        selection.set(selection.get_target(), 8, payload)

    def report_failure(_source, _context, result):
        print(f"Text drag failed: {result.value_nick}.", flush=True)
        return False

    source.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, targets, Gdk.DragAction.COPY)
    source.connect("drag-data-get", provide_text)
    source.connect("drag-begin", lambda *_: print("Text drag started.", flush=True))
    source.connect("drag-end", lambda *_: print("Text drag ended.", flush=True))
    source.connect("drag-failed", report_failure)
    window.show_all()
    Gtk.main()


if __name__ == "__main__":
    drag_text(Path(sys.argv[1]))

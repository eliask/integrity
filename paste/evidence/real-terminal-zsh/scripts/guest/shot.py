# Save a PNG of the terminal window area of the X11 root window.
import sys
import gi
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk

root = Gdk.get_default_root_window()
Gdk.pixbuf_get_from_window(root, 350, 100, 560, 420).savev(sys.argv[1], "png", [], [])

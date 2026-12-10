from pathlib import Path
import sys
import time

from pywayland.client import Display


def gesture(action):
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from protocols.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1

    with Display() as display:
        globals_by_name = {}
        registry = display.get_registry()
        registry.dispatcher["global"] = (
            lambda _registry, name, interface, _version: globals_by_name.update({interface: name})
        )

        def present():
            if display.roundtrip() < 0:
                raise RuntimeError("Lost the Wayland compositor connection.")

        present()
        manager = registry.bind(
            globals_by_name[ZwlrVirtualPointerManagerV1.name], ZwlrVirtualPointerManagerV1, 1
        )
        pointer = manager.create_virtual_pointer(None)
        present()

        def timestamp_ms():
            return (time.monotonic_ns() // 1_000_000) & 0xFFFFFFFF

        def move(x, y):
            pointer.motion_absolute(timestamp_ms(), x, y, 1024, 768)
            pointer.frame()
            present()
            time.sleep(0.25)

        def button(code, pressed):
            pointer.button(timestamp_ms(), code, int(pressed))
            pointer.frame()
            present()
            time.sleep(0.25)

        if action == "idle":
            while True:
                time.sleep(60)
        elif action == "primary":
            move(550, 240)
            # Deliver a motion event inside the terminal after the pointer enters it.
            move(565, 250)
            button(0x112, True)  # BTN_MIDDLE
            button(0x112, False)
        elif action == "drop":
            move(100, 210)
            button(0x110, True)  # BTN_LEFT
            move(140, 210)
            move(550, 240)
            button(0x110, False)
        else:
            raise ValueError(f"Unknown pointer action: {action}")


if __name__ == "__main__":
    gesture(sys.argv[1])

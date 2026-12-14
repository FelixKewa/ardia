"""usage: x11_click.py --display DISPLAY --at X,Y [--button N]

Moves the pointer of an X display to X,Y on its root window and presses and
releases button N (default 1) there through the XTEST extension, so the server
routes it like a person's click: to whichever window takes input at that point.
The Linux smoke test uses it to right-click Ardia's sidebar and click its page
on X11 without xdotool."""

import argparse
import ctypes
import ctypes.util
import sys

SETTLE_MS = 50


def parse_point(text):
    parts = text.split(',')
    if len(parts) != 2 or not all(part.strip().lstrip('-').isdigit() for part in parts):
        raise argparse.ArgumentTypeError(f'{text!r} is not X,Y')
    return tuple(int(part) for part in parts)


def parse_button(text):
    if not text.isdigit() or not 1 <= int(text) <= 5:
        raise argparse.ArgumentTypeError(f'{text!r} is not a pointer button from 1 to 5')
    return int(text)


def load(name):
    path = ctypes.util.find_library(name)
    if not path:
        raise RuntimeError(f'lib{name} is not installed')
    return ctypes.CDLL(path)


def click(display_name, point, button):
    xlib = load('X11')
    xtst = load('Xtst')
    xlib.XOpenDisplay.restype = ctypes.c_void_p
    xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
    xlib.XDefaultScreen.argtypes = [ctypes.c_void_p]
    xlib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
    xlib.XCloseDisplay.argtypes = [ctypes.c_void_p]
    xtst.XTestQueryExtension.argtypes = [ctypes.c_void_p] + [ctypes.POINTER(ctypes.c_int)] * 4
    xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    display = xlib.XOpenDisplay(display_name.encode())
    if not display:
        raise RuntimeError(f'can not open X display {display_name}')
    try:
        found = [ctypes.c_int() for _ in range(4)]
        if not xtst.XTestQueryExtension(display, *[ctypes.byref(value) for value in found]):
            raise RuntimeError(f'{display_name} has no XTEST extension')
        x, y = point
        xtst.XTestFakeMotionEvent(display, xlib.XDefaultScreen(display), x, y, 0)
        xtst.XTestFakeButtonEvent(display, button, 1, SETTLE_MS)
        xtst.XTestFakeButtonEvent(display, button, 0, SETTLE_MS)
        xlib.XSync(display, 0)
    finally:
        xlib.XCloseDisplay(display)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--display', required=True)
    parser.add_argument('--at', required=True, type=parse_point)
    parser.add_argument('--button', type=parse_button, default=1)
    args = parser.parse_args(argv)
    try:
        click(args.display, args.at, args.button)
    except RuntimeError as error:
        print(f'x11_click.py: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())

#!/usr/bin/env python3
"""Drive a terminal program in a pty and print the screen it drew.

usage: pty_screen.py BINARY FILES KEYS [WxH] [--px WxH] [--raw] [--env K=V ...] [--pylib DIR]

--px gives one cell's size in pixels, which is what makes emi reserve rows
for pictures; --raw lists every kitty graphics command in the stream. After
the grid come the terminal cursor's cell (not emi's caret, which is painted)
and the cells drawn in reverse or with a background, which is where the
caret and a selection are. Pause after Esc (`Esc,~5`): sent too close to
the next key it reads as an Alt chord.

FILES and KEYS are comma-separated; either may be empty. A key token is one
character typed as is, or one of: Enter Esc Tab Backspace Space Comma Up Down
Left Right Home End PgUp PgDn, C-x for control-x, or a longer word typed
literally; F1..F12; S-, A- and C- before a cursor key, a page key, Delete or
F1..F12 for Shift, Alt and Ctrl (`S-Right`, `C-PgDn`, `S-F3`), A-x for Alt-x.
A token `~N` sleeps N tenths of a second. `M:<kind>:<col>:<row>` is the
mouse, as SGR 1006 encodes it, with the cell counted from zero as emi
counts it: the kind is `press`, `drag`, `release` or `shift` (a press with
Shift held), or `up`/`down` for the wheel. The screen is
reconstructed with pyte, so what is printed is the grid, not the stream.
"""
import os, pty, select, sys, time, fcntl, termios, struct

# Needs pyte (pip install pyte, or pip install --target DIR pyte and --pylib DIR).
if "--pylib" in sys.argv:
    i = sys.argv.index("--pylib")
    sys.path.insert(0, sys.argv[i + 1])
    del sys.argv[i : i + 2]
import pyte  # noqa: E402

NAMED = {
    "Enter": "\r", "Esc": "\x1b", "Tab": "\t", "BackTab": "\x1b[Z", "Backspace": "\x7f",
    "Delete": "\x1b[3~", "Space": " ", "Comma": ",",
    "Up": "\x1b[A", "Down": "\x1b[B", "Right": "\x1b[C", "Left": "\x1b[D",
    "Home": "\x1b[H", "End": "\x1b[F", "PgUp": "\x1b[5~", "PgDn": "\x1b[6~",
    "F1": "\x1bOP", "F2": "\x1bOQ", "F3": "\x1bOR", "F4": "\x1bOS",
    "F5": "\x1b[15~", "F6": "\x1b[17~", "F7": "\x1b[18~", "F8": "\x1b[19~",
    "F9": "\x1b[20~", "F10": "\x1b[21~", "F11": "\x1b[23~", "F12": "\x1b[24~",
}
# Modified cursor keys, xterm style: S- is Shift (2), A- is Alt (3), C- is Ctrl (5).
CURSOR_FINAL = {"Up": "A", "Down": "B", "Right": "C", "Left": "D", "Home": "H", "End": "F"}
TILDE_CODE = {"PgUp": "5", "PgDn": "6", "Delete": "3", "F5": "15", "F6": "17", "F7": "18", "F8": "19",
              "F9": "20", "F10": "21", "F11": "23", "F12": "24"}
MOD_CODE = {"S": "2", "A": "3", "C": "5"}
# SGR 1006 mouse: button code, then whether the final byte is a press (M)
# or a release (m). A drag is the button with the motion bit, 32.
MOUSE = {"press": (0, "M"), "drag": (32, "M"), "release": (0, "m"), "shift": (4, "M"),
         "up": (64, "M"), "down": (65, "M")}

def modified(prefix, name):
    code = MOD_CODE[prefix]
    if name in CURSOR_FINAL:
        return "\x1b[1;" + code + CURSOR_FINAL[name]
    if name in TILDE_CODE:
        return "\x1b[" + TILDE_CODE[name] + ";" + code + "~"
    if name in ("F1", "F2", "F3", "F4"):
        return "\x1b[1;" + code + "PQRS"[int(name[1]) - 1]
    return None

def main():
    args = sys.argv[1:]
    env = dict(os.environ)
    while "--env" in args:
        i = args.index("--env"); k, v = args[i + 1].split("=", 1); env[k] = v; del args[i:i + 2]
    px = (0, 0)
    if "--px" in args:
        i = args.index("--px"); px = tuple(int(x) for x in args[i + 1].split("x")); del args[i:i + 2]
    raw = "--raw" in args
    if raw:
        args.remove("--raw")
    binary, files, keys = args[0], args[1], args[2]
    w, h = (80, 24)
    if len(args) > 3:
        w, h = (int(x) for x in args[3].split("x"))
    captured = bytearray()
    argv = [binary] + [f for f in files.split(",") if f]
    pid, fd = pty.fork()
    if pid == 0:
        os.environ.clear(); os.environ.update(env)
        os.environ["TERM"] = env.get("TERM", "xterm-256color")
        os.execvp(argv[0], argv)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", h, w, px[0] * w, px[1] * h))
    screen = pyte.Screen(w, h); stream = pyte.ByteStream(screen)

    pending = bytearray()

    def split_apc(buf):
        import re
        out = bytearray(); i = 0
        while True:
            j = buf.find(b"\x1b_", i)
            if j < 0:
                out.extend(buf[i:]); return bytes(out), b""
            out.extend(buf[i:j])
            k = buf.find(b"\x1b\\", j)
            if k < 0:
                return bytes(out), buf[j:]
            i = k + 2

    def pump(seconds):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0:
                break
            r, _, _ = select.select([fd], [], [], left)
            if not r:
                continue
            try:
                data = os.read(fd, 65536)
            except OSError:
                return False
            if not data:
                return False
            captured.extend(data)
            # pyte does not know APC, and would print a picture's base64 as
            # text; the terminal would swallow it. Strip whole sequences and
            # hold back a partial one until the rest arrives.
            pending.extend(data)
            text, pending[:] = split_apc(bytes(pending))
            stream.feed(text)
        return True

    pump(0.4)
    for token in [t for t in keys.split(",") if t]:
        if token.startswith("~"):
            pump(int(token[1:]) / 10); continue
        if token in NAMED:
            seq = NAMED[token]
        elif len(token) > 2 and token[1] == "-" and token[0] in MOD_CODE and modified(token[0], token[2:]):
            seq = modified(token[0], token[2:])
        elif token.startswith("C-") and len(token) == 3 and token[2] in "4567":
            # Ctrl-4..7 are the control bytes 0x1c..0x1f; Ctrl-/ is Ctrl-7.
            seq = chr(0x1C + int(token[2]) - 4)
        elif token.startswith("C-") and len(token) == 3:
            seq = chr(ord(token[2].lower()) - 96)
        elif token.startswith("A-") and len(token) == 3:
            seq = "\x1b" + token[2]
        elif token.startswith("M:"):
            _, kind, col, row = token.split(":")
            button, final = MOUSE[kind]
            seq = "\x1b[<%d;%d;%d%s" % (button, int(col) + 1, int(row) + 1, final)
        elif token.startswith("K:"):
            # A kitty-keyboard-protocol key: K:<codepoint>:<modifiers+1>,
            # as a terminal with the protocol on would send it.
            _, cp, mods = token.split(":")
            seq = "\x1b[" + cp + ";" + mods + "u"
        else:
            seq = token
        # The whole sequence in one write: an escape sequence sent a byte at
        # a time, with a pause between, reads as a lone Esc and then typed
        # brackets. A longer word typed literally still goes a key at a time.
        if token in NAMED or seq.startswith("\x1b") or len(seq) == 1:
            os.write(fd, seq.encode())
        else:
            for ch in seq:
                os.write(fd, ch.encode()); pump(0.03)
        pump(0.15)
    pump(0.3)
    print("+" + "-" * w + "+")
    for line in screen.display:
        print("|" + line + "|")
    print("+" + "-" * w + "+")
    print(f"cursor: column {screen.cursor.x}, row {screen.cursor.y}")
    # Cells drawn in reverse video or with a background, which is how emi
    # paints its own caret and a selection; the terminal cursor is hidden.
    for y in range(h):
        marked = [x for x, cell in screen.buffer[y].items() if cell.reverse or cell.bg != "default"]
        if marked:
            print(f"marked cells row {y}: {marked}")
    if raw:
        # Every kitty graphics command in the stream, control data only.
        import re
        for m in re.finditer(rb"\x1b_G([^;\x1b]*)(;([^\x1b]*))?\x1b\\", bytes(captured)):
            payload = m.group(3) or b""
            print("APC G " + m.group(1).decode() + (f" ;payload {len(payload)} bytes" if payload else ""))
    try:
        os.write(fd, b":q!\r"); pump(0.2); os.kill(pid, 9)
    except OSError:
        pass

main()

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
literally. A token `~N` sleeps N tenths of a second. The screen is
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
    "Enter": "\r", "Esc": "\x1b", "Tab": "\t", "Backspace": "\x7f", "Space": " ",
    "Comma": ",", "Up": "\x1b[A", "Down": "\x1b[B", "Right": "\x1b[C", "Left": "\x1b[D",
    "Home": "\x1b[H", "End": "\x1b[F", "PgUp": "\x1b[5~", "PgDn": "\x1b[6~",
}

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
        elif token.startswith("C-") and len(token) == 3:
            seq = chr(ord(token[2].lower()) - 96)
        else:
            seq = token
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

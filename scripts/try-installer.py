#!/usr/bin/env python3
"""Goes through install.sh the way a person would, in a terminal of its own. For GitHub's machines:
it really installs things. Says no to agents, and yes to what Orson itself needs.

    scripts/try-installer.py release [--wide 100]"""
import os, pty, re, select, struct, sys, time, fcntl, termios

wide = int(sys.argv[sys.argv.index("--wide") + 1]) if "--wide" in sys.argv else 100
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm-256color"; os.environ.setdefault("LANG", "C.UTF-8")
    os.execvp("bash", ["bash", "install.sh", "--from", os.path.abspath(sys.argv[1])])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, wide, 0, 0))
seen, done, start = "", set(), time.time()
plain = lambda s: re.sub(r"\x1b\[[0-9;?]*[A-Za-z]|\r", "", s)
def press(what, key):
    if what not in done: done.add(what); time.sleep(0.4); os.write(fd, key)
while time.time() - start < 600:
    if select.select([fd], [], [], 0.5)[0]:
        try: data = os.read(fd, 65536)
        except OSError: break
        if not data: break
        seen += data.decode("utf-8", "replace"); sys.stdout.write(data.decode("utf-8", "replace")); sys.stdout.flush()
    t = plain(seen)[-3000:]
    if "enter continue" in t or "continue" in t and "move" in t: press("list", b"\r")
    if "Turn it on?" in t: press("rule", b"\r")
    if "so typing orson works?" in t: press("path", b"\r")
    if "Open Orson Code now?" in t: press("open", b"n")
code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
print(f"\n== ended with {code} after {time.time() - start:.0f}s, answered: {sorted(done)}")
sys.exit(code)

"""Run from the checkout after cargo build --locked -p naive-cli."""
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
from time import monotonic, sleep
import sys

binary = Path(sys.argv[1] if len(sys.argv) > 1 else 'target/debug/naive').resolve(strict=True)
with TemporaryDirectory(dir="/tmp") as folder:
    root = Path(folder)
    for name in ("alpha", "beta", "gamma"):
        (root / "projects" / name).mkdir(parents=True)

    def tmux(*args, check=True):
        return run(["tmux", "-f", "/dev/null", "-S", root / "socket", *args],
                   text=True, capture_output=True, check=check).stdout

    def frame(*expected, width):
        deadline = monotonic() + 4
        while True:
            screen = tmux("capture-pane", "-p")
            if all(word in screen for word in expected) and max(map(len, screen.splitlines())) <= width:
                print(screen.strip("\n"))
                return screen
            if monotonic() >= deadline:
                raise RuntimeError(screen)
            sleep(0.01)

    try:
        tmux("new-session", "-d", "-x", "90", "-y", "18", "-c", root, "/usr/bin/env",
             "-i", "TERM=screen-256color", "LANG=en_US.UTF-8", "PATH=/usr/bin:/bin",
             f"HOME={root}", f"NAIVE_DATA_DIR={root}/data", f"NAIVE_PROJECTS={root}/projects",
             binary, "--standalone", "--clean")
        frame("alpha", "beta", "gamma", width=90)
        tmux("send-keys", "-l", "be")
        frame("❯ be", "beta", "/projects/beta", width=90)
        tmux("resize-window", "-x", "46", "-y", "14")
        narrow = frame("❯ be", "beta", "Esc normal", width=46)
        assert all(label not in narrow for label in ("alpha", "gamma", "/projects/beta"))
    finally:
        tmux("kill-server", check=False)

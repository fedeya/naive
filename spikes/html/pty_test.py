"""Exercise the CLI through a PTY with a minimal Kitty wire peer, without a GUI."""
import base64
import fcntl
import os
from pathlib import Path
import pty
import re
import select
import struct
import subprocess
import termios
import time


def test(graphics=True):
    master, slave = pty.openpty()
    saved = termios.tcgetattr(slave)
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 104, 0, 0))
    proc = subprocess.Popen(['node', 'demo.mjs'], cwd=Path(__file__).parent,
                            stdin=slave, stdout=slave, stderr=subprocess.PIPE)
    buf = b''

    def until(marker):
        nonlocal buf
        end = time.monotonic() + 9
        while marker not in buf:
            if not select.select([master], [], [], max(0, end - time.monotonic()))[0]:
                raise AssertionError(f'Missing {marker}, last bytes: {buf[-90:]}')
            buf += os.read(master, 65536)
        part, buf = buf.split(marker, 1)
        return part

    def frame(label):
        parts = []
        while True:
            until(b'\x1b_G')
            packet = until(b'\x1b\\')
            header, _, payload = packet.partition(b';')
            if header.startswith(b'a=d'):
                continue
            if not parts:
                assert header.startswith(b'a=T,f=100,') and b'c=88,r=33,' in header
            assert 0 < len(payload) <= 4096
            parts.append(payload)
            if b'm=0' in header:
                break
        png = base64.b64decode(b''.join(parts), validate=True)
        assert png.startswith(b'\x89PNG\r\n\x1a\n') and png.endswith(b'IEND\xaeB\x60\x82')
        if 'NAIVE_FRAMES' in os.environ:
            (Path(os.environ['NAIVE_FRAMES']) / (label + '.png')).write_bytes(png)
        return png

    try:
        query = until(b'\x1b[14t')
        if not graphics:
            until(b'\x1b[?1049l')
            assert proc.wait(timeout=5) == 1
            assert 'did not confirm' in proc.stderr.read().decode()
            assert termios.tcgetattr(slave) == saved
            print('PTY OK: no graphics -> clean exit and restore')
            return
        number = re.search(rb'a=q,i=(\d+)', query)[1]
        os.write(master, b'\x1b_Gi=' + number + b';OK\x1b\\\x1b[4;640;832t')
        first = frame('chat')
        os.write(master, b'\x1b[<0;43;6M\x1b[<0;43;6m')
        changes = frame('changes')
        assert changes != first
        os.write(master, b'ga')
        approval = frame('approval')
        assert approval not in (first, changes)
        os.write(master, b'  ')
        assert frame('previous') == changes, 'switching back must restore the diff'
        os.write(master, b'\x1dq')
        until(b'\x1b[?1049l')
        assert proc.wait(timeout=5) == 0, proc.stderr.read()
        assert termios.tcgetattr(slave) == saved
        print('PTY OK: Kitty frames, click, ga, alternate session, exit and restore')
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=6)
        os.close(master)
        os.close(slave)


if __name__ == '__main__':
    test()
    test(graphics=False)

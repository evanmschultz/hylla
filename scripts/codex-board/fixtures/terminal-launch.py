"""Give the launcher a private foreground terminal; keep its diagnostic pipes."""
import fcntl
import os
import subprocess
import sys
import termios


def claim_terminal():
    os.setsid()
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)
    os.tcsetpgrp(0, os.getpgrp())


master, slave = os.openpty()
try:
    launcher = subprocess.Popen(sys.argv[1:], stdin=slave, preexec_fn=claim_terminal)
    os.close(slave)
    try:
        with open('launcher.pid', 'w') as marker:
            marker.write(str(launcher.pid))
        # This pipe belongs to the test. Its EOF requests normal shutdown.
        for command in sys.stdin.buffer:
            if command != b'interrupt\n':
                raise ValueError('unknown terminal fixture command')
            os.write(master, b'\x03')
    finally:
        launcher.terminate()
        try:
            launcher.wait(timeout=12)
        except subprocess.TimeoutExpired:
            launcher.kill()
            launcher.wait()
            raise
finally:
    os.close(master)

"""A run's session leader, owned through a private socket until cleanup ends."""

import json
import socket
import subprocess
import sys


HANDSHAKE_S = 120


def main():
    channel = socket.socket(fileno=int(sys.argv[1]))
    lease = int(sys.argv[2])
    with channel:
        channel.settimeout(HANDSHAKE_S)
        try:
            import os
            channel.sendall((json.dumps({'ready': os.getpid()}) + '\n').encode())
            request = b''
            while b'\n' not in request and len(request) < 32:
                part = channel.recv(32)
                if not part:
                    return 2
                request += part
            if request != b'launch\n':
                return 2
        except (OSError, TimeoutError):
            return 2
        channel.settimeout(None)
        try:
            child = subprocess.Popen(sys.argv[3:], pass_fds=(lease,))
        except OSError as error:
            try:
                channel.sendall((json.dumps({'error': str(error)}) + '\n').encode())
            except OSError:
                pass  # Owner loss cannot leave a command: spawn failed.
            return 2
        try:
            channel.sendall((json.dumps({'pid': child.pid}) + '\n').encode())
        except OSError:
            # The lease and witness stay with a live command even after owner loss.
            child.wait()
            return 0
        status = child.wait()
        try:
            channel.sendall((json.dumps({'exit': status}) + '\n').encode())
            # Only private owner EOF releases this witness. No process is signalled here.
            while channel.recv(32):
                pass
        except OSError:
            pass  # The command ended; owner loss releases only the witness.
    return 0


if __name__ == '__main__':
    sys.exit(main())

"""Run a command with no console window at IDLE priority (for background builds).

Usage: python packaging/windows/idle.py [--log FILE] cargo build --release ...
Output is piped through this process (a windowless child does not write to the
caller's console), or written to FILE with --log.
"""
import subprocess
import sys

CREATE_NO_WINDOW = 0x08000000
IDLE_PRIORITY_CLASS = 0x00000040

args = sys.argv[1:]
log = None
if len(args) >= 2 and args[0] == "--log":
    log, args = args[1], args[2:]
if not args:
    sys.exit("usage: idle.py [--log FILE] <command> [args...]")
flags = CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS
if log:
    with open(log, "wb") as out:
        sys.exit(subprocess.call(args, stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, creationflags=flags))
p = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, creationflags=flags)
for line in p.stdout:
    sys.stdout.buffer.write(line)
    sys.stdout.flush()
sys.exit(p.wait())

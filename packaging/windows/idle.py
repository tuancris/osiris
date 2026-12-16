"""Run a command with no console window at IDLE priority (for background builds).

Usage: python packaging/windows/idle.py cargo build --release ...
"""
import subprocess
import sys

CREATE_NO_WINDOW = 0x08000000
IDLE_PRIORITY_CLASS = 0x00000040

if len(sys.argv) < 2:
    sys.exit("usage: idle.py <command> [args...]")
sys.exit(
    subprocess.call(
        sys.argv[1:], creationflags=CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS
    )
)

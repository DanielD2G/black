"""How the tools reach a device: Steamroid's scripts, its reservations and a folder that Black and adb share. docs/steamroid.md"""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
LOCK_ROOT = Path("/tmp")
RENEW = 60  # seconds between two checks of the reservation


def home():
    """The checkout of Steamroid: $STEAMROID, or the one beside the main checkout of Black."""
    if chosen := os.environ.get("STEAMROID"):
        return Path(chosen).expanduser()
    main = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=ROOT,
                          capture_output=True, text=True).stdout.strip()
    return (Path(main).parent if main else ROOT).parent / "Steamroid"


def package():
    name = os.environ.get("DROIDDECK_PACKAGE", "com.danielg.steamroid.dev")
    if not re.fullmatch(r"[A-Za-z][\w.]*", name):
        raise ValueError("DROIDDECK_PACKAGE is not a package name")
    return name


def environment(serial):
    return dict(os.environ, ADB_SERIAL=serial, DROIDDECK_PACKAGE=package())


def controller(serial, *args, timeout=125):
    """Runs Steamroid's droiddeckctl, which refuses a device this session has not reserved."""
    tool = home() / "tools/droiddeckctl"
    if not tool.is_file():
        raise RuntimeError(f"no Steamroid at {home()}, set STEAMROID")
    result = subprocess.run([str(tool), "--serial", serial, *map(str, args)], env=environment(serial),
                            stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=timeout)
    if result.returncode:
        try:
            detail = json.loads(result.stdout)["error"]["message"]
        except (json.JSONDecodeError, KeyError, TypeError):
            detail = (result.stderr or result.stdout).strip()[-300:]
        raise RuntimeError(f"droiddeckctl {args[0]} failed: {detail}")
    return result.stdout


def shell(serial, script, timeout=125):
    return controller(serial, "adb", "shell", script, timeout=timeout)


def reserved(serial):
    # An emulator belongs to whoever started it.
    if not serial.startswith("emulator-"):
        shell(serial, "true")


def require_idle(serial):
    """No Black of any application may be running, a measurement would share the device with it."""
    if shell(serial, "ps -A -o ARGS | grep -E '^[^ ]*linker64 [^ ]*black' || true").strip():
        raise RuntimeError("a game is open on the device, close it before measuring")


@contextmanager
def tablet_lock(serial):
    """Keeps two tools of this Mac apart. The reservation keeps everyone else away."""
    folder = LOCK_ROOT / f"droiddeck-{serial}.lock"
    try:
        folder.mkdir(mode=0o700)
    except FileExistsError:
        raise RuntimeError("Device already in use, leaving its lock untouched") from None
    owner = folder / "owner"
    identity = f"black-legion-cycle pid={os.getpid()} token={secrets.token_hex(16)}\n"
    with owner.open("x", encoding="ascii") as stream:
        stream.write(identity)
    renewed = None

    def mine():
        if folder.is_symlink() or owner.is_symlink() or owner.read_text(encoding="ascii") != identity:
            raise RuntimeError("Device lock owner changed, leaving its lock untouched")

    def check():
        nonlocal renewed
        mine()
        if renewed is None or time.monotonic() - renewed > RENEW:
            reserved(serial)
            renewed = time.monotonic()

    try:
        check()
        yield check
    finally:
        mine()
        owner.unlink()
        folder.rmdir()


class Lab:
    """A folder of the app on the device. Black writes its captures there and adb brings them back."""

    def __init__(self, serial, name):
        if not re.fullmatch(r"[a-z0-9][a-z0-9/-]{0,60}", name):
            raise ValueError("invalid lab folder")
        self.serial, self.name = serial, name
        self.path = f"/sdcard/Android/data/{package()}/files/black-lab/{name}"

    def create(self, *folders):
        shell(self.serial, "mkdir -p " + " ".join(f"{self.path}/{folder}" for folder in folders or ("",)))

    def push(self, source, name):
        controller(self.serial, "adb", "push", source, f"{self.path}/{name}", timeout=600)

    def pull(self, name, target, timeout=1800):
        controller(self.serial, "adb", "pull", f"{self.path}/{name}", target, timeout=timeout)

    def files(self, name="."):
        """Size and modification time of every file under a folder, by relative path."""
        found = shell(self.serial, f"cd {self.path}/{name} 2>/dev/null && find . -type f -exec stat -c '%s %Y %n' {{}} + || true")
        return {path[2:]: (int(size), int(when)) for size, when, path in
                (line.rstrip("\r").split(" ", 2) for line in found.splitlines() if " ./" in line)}

    def remove(self):
        # Only the app can delete the saves that Black wrote here. An older Steamroid does not know how to.
        left = shell(self.serial, f"rm -rf {self.path} 2>/dev/null; [ ! -e {self.path} ] || content call --uri "
                     f"content://{package()}.play --method clear --arg {self.name} >/dev/null 2>&1; "
                     f"[ ! -e {self.path} ] || echo LEFT")
        if "LEFT" in left:
            print(f"warning: {self.path} stays on the device, this Steamroid cannot delete it", file=sys.stderr, flush=True)


def play(serial, *args, timeout=None):
    """Runs play.sh with a JSON answer. Its progress goes to standard error."""
    proc = subprocess.run([str(home() / "tools/black/play.sh"), *map(str, args), "--json"], env=environment(serial),
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True, errors="replace", timeout=timeout)
    try:
        answer = json.loads(proc.stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        raise RuntimeError(f"play.sh ended with {proc.returncode} and no answer") from None
    return proc.returncode, answer


def game_log(serial):
    """The log of the open or last game."""
    result = subprocess.run([str(home() / "tools/black/play.sh"), "--log"], env=environment(serial),
                            stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=300)
    if result.returncode:
        raise RuntimeError("cannot read the log of the game")
    return result.stdout.replace("\r\n", "\n")

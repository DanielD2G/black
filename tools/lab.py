"""Host authorization for the optional Black display lab."""

import hashlib
import os
from pathlib import Path
import re
import subprocess
import time

PACKAGE = "com.danielg.droiddeck.black"
TEXTURED = os.environ.get("BLACK_TEST_TEXTURED12") == "1"
FILTERED = os.environ.get("BLACK_TEST_FILTER12") == "1"
D3D12 = TEXTURED or FILTERED or os.environ.get("BLACK_PROBE_D3D12") == "1"
LAB = "display-lab-d3d12" if D3D12 else "display-lab"
APK = Path(__file__).resolve().parents[1] / "target" / LAB / "Black.apk"


def shell(serial, *args):
    return subprocess.run(
        ["adb", "-s", serial, "shell", *args],
        check=True,
        text=True,
        capture_output=True,
        timeout=8,
    ).stdout.strip()


def verify(serial):
    if not APK.is_file():
        raise RuntimeError("Build and install android/build --lab before testing")
    path = shell(serial, "pm", "path", PACKAGE)
    match = re.fullmatch(r"package:(/data/app/[-a-zA-Z0-9_./=+~]+/base\.apk)", path)
    if not match:
        raise RuntimeError("DroidDeck Black lab APK not installed")
    digest = hashlib.sha256(APK.read_bytes()).hexdigest()
    if not shell(serial, "sha256sum", match[1]).startswith(digest + " "):
        raise RuntimeError("Installed DroidDeck Black differs from the local lab APK")
    return match[1]


def art_environment(serial):
    # Steam starts with an empty environment. Restore only the Android
    # runtime roots and boot jars that app_process needs before Java main.
    names = ("ANDROID_ROOT", "ANDROID_DATA", "ANDROID_ART_ROOT", "ANDROID_I18N_ROOT",
             "ANDROID_TZDATA_ROOT", "BOOTCLASSPATH", "DEX2OATBOOTCLASSPATH")
    output = shell(serial, "for k in " + " ".join(names) +
                   '; do echo "$k=$(printenv "$k")"; done')
    entries = {}
    for line in output.splitlines():
        name, sep, value = line.partition("=")
        if not sep or name not in names or name in entries:
            raise RuntimeError("invalid Android runtime environment")
        if not value and name == "DEX2OATBOOTCLASSPATH":
            continue
        if any(not re.fullmatch(r"/[-a-zA-Z0-9_./+@]+", path) or ".." in path.split("/")
               for path in value.split(":")):
            raise RuntimeError(f"invalid Android runtime path for {name}")
        entries[name] = value
    if not set(names[:-1]).issubset(entries):
        raise RuntimeError("missing Android runtime environment")
    return [f"{key}={value}" for key, value in entries.items()]


def local_launcher(serial):
    # Load the Binder client from the same verified APK that owns the surface.
    path = verify(serial)
    if os.environ.get("BLACK_TEST_FOREGROUND") == "1":
        shell(serial, "am", "start", "-W", "-n", f"{PACKAGE}/.BlackActivity")
    return path, ["/system/bin/env", *art_environment(serial),
                  "/system/bin/app_process", "/system/bin", f"{PACKAGE}.LocalGpu"]


def provider(serial, method, arg=None):
    extra = [] if arg is None else ["--arg", arg]
    reply = shell(
        serial,
        "content",
        "call",
        "--uri",
        f"content://{PACKAGE}.lab",
        "--method",
        method,
        *extra,
    )
    match = re.fullmatch(
        r"Result: Bundle\[\{result=(pending|ok|[0-9a-f]{64})\}\]", reply
    )
    if not match:
        raise RuntimeError("Display lab did not authorize this round")
    return match[1]


def pair(serial, offer, send, wait):
    if len(offer) != 34:
        raise RuntimeError("Invalid local display offer")
    port = int.from_bytes(offer[:2], "little")
    public = offer[2:]
    if port < 1024 or not any(public):
        raise RuntimeError("Invalid local display key or port")
    deadline = time.monotonic() + wait
    print("[Black] Esperando a DroidDeck Black en primer plano", flush=True)
    while True:
        result = provider(serial, "prepare")
        if result != "pending":
            break
        if time.monotonic() >= deadline:
            raise RuntimeError("Display lab foreground timeout")
        time.sleep(0.25)
    if not re.fullmatch("[a-f0-9]{64}", result):
        raise RuntimeError("No public key from DroidDeck Black")
    other = bytes.fromhex(result)
    if not any(other) or other == public:
        raise RuntimeError("Invalid display public key")
    send(public + other)
    if provider(serial, "connect", result + public.hex() + str(port)) != "ok":
        raise RuntimeError("Display lab connection refused")
    print("[Black] Pantalla autorizada para esta ejecución", flush=True)


def launch(serial, native, folder, round_no=None):
    done = "done" if round_no is None else f"done.{round_no}"
    offer = native(f"""import os, time
os.chdir({folder!r})
deadline = time.monotonic()+25
while not os.path.exists("offer") and not os.path.exists({done!r}):
    if time.monotonic() > deadline: break
    time.sleep(.05)
if os.path.exists("offer") and not os.path.exists({done!r}):
    with open("offer", "rb") as f: print(f.read(35).hex())""")
    if not offer:
        return

    def send(data):
        native(f"""import os
os.chdir({folder!r})
with open("peer.tmp","xb") as f: f.write(bytes.fromhex("{data.hex()}"))
os.replace("peer.tmp","peer")""")

    if os.environ.get("BLACK_TEST_FOREGROUND") == "1":
        shell(serial, "am", "start", "-W", "-n", f"{PACKAGE}/.BlackActivity")
    pair(serial, bytes.fromhex(offer), send, 14 if round_no is not None else 28)


def bootstrap(folder, probe, local=None):
    script = f'''    probe=stream.read({len(probe)})
    if hashlib.sha256(probe).hexdigest()!="{hashlib.sha256(probe).hexdigest()}": raise ValueError("probe checksum")
    with open("triangle.exe","xb") as f: f.write(probe)
    import subprocess,time
    env=dict(os.environ)
    root=env["DDNATV_ROOT"]
    env.pop("LD_PRELOAD",None)
    env.pop("LD_LIBRARY_PATH",None)
    path=root+{folder!r}
'''
    if local:
        apk, prefix = local
        return script + f'''    env.update(BLACK_LOCAL_GPU="1", CLASSPATH={apk!r}, BLACK_LOAD_STATS="1")
    with open("run.log","xb") as log:
        code=subprocess.run(["/system/bin/toybox","timeout","-k","1","82",*{prefix!r},"/system/bin/linker64",path+"/black",path+"/triangle.exe"],env=env,stdout=log,stderr=log,timeout=86).returncode
    with open("done","x") as f: print("exit="+str(code),file=f)
'''
    return script + '''    env.update(BLACK_LOCAL_GPU="0", BLACK_LAB_DIR=path)
    with open("run.log","xb") as log:
        proc=subprocess.Popen(["/system/bin/toybox","timeout","-k","1","82","/system/bin/linker64",path+"/black",path+"/triangle.exe"],env=env,stdout=log,stderr=log)
        try:
            deadline=time.monotonic()+15
            while not os.path.exists("offer"):
                if proc.poll() is not None or time.monotonic()>deadline:
                    raise RuntimeError("probe did not request display")
                time.sleep(.01)
            with open("offer","rb") as f: offer=f.read(35)
            if len(offer)!=34: raise RuntimeError("display offer")
            s.sendall(offer)
            s.settimeout(35)
            pins=stream.read(64)
            if len(pins)!=64 or pins[:32]!=offer[2:]: raise RuntimeError("display authorization")
            with open("peer.tmp","xb") as f: f.write(pins)
            os.replace("peer.tmp","peer")
            s.sendall(b"ok")
            code=proc.wait(timeout=82)
            with open("done","x") as f: print("exit="+str(code),file=f)
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=4)
'''


def attach_probe(serial, conn, stream):
    conn.settimeout(25)
    offer = stream.read(34)

    def send(pins):
        conn.sendall(pins)
        if stream.read(2) != b"ok":
            raise RuntimeError("Probe registration failed")

    pair(serial, offer, send, 27)


def validate(output, local=False):
    result = re.search(r"^returned (0x[0-9a-f]+)$", output, re.MULTILINE)
    if (
        not result
        or not output.endswith("exit=0")
        or ("display local frames=1800 " if local else "display frames=1800 ") not in output
    ):
        raise RuntimeError("Black display probe did not complete")
    value = int(result[1], 16)
    prefix = 0xD1200000 if D3D12 else 0
    if FILTERED or TEXTURED:
        prefix, uploads, size = (0xD1400000, 2, 32) if FILTERED else (0xD1300000, 3, 199680)
        pattern = rf"^display frames=1800 .* texture_uploads={uploads} texture_bytes={size}$"
        if not local and not re.search(pattern, output, re.MULTILINE):
            raise RuntimeError("Unexpected texture traffic in display probe")
    if (value & ~0x70000) != (prefix | 1800):
        raise RuntimeError("Invalid frame count or control flags")
    print(
        f"XInput connected={int(bool(value & 0x10000))} A={int(bool(value & 0x20000))} axis={int(bool(value & 0x40000))}"
    )

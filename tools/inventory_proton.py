"""Inventory of the pinned Proton tree. The presence of a file does not prove it is used."""

import configparser
import os
from pathlib import Path, PurePosixPath
import re
import subprocess


REV = "b1ffec60acdbc2e6654eb150a3594c28a79acd57"

REVIEW = ("state", "behavior", "evidence", "test", "pending")
STATES = {"out_of_scope", "missing", "unverified", "partial", "verified"}


def _test_exists(root, files, test):
    suite, _, name = test.partition(":")
    if suite == "probe" and re.fullmatch(r"[a-z0-9-]+", name):
        return any(f"probes/{name}.{suffix}" in files for suffix in ("c", "S"))
    if suite == "native" and re.fullmatch(r"[a-z0-9_-]+", name):
        return (f"probes/{name}.cpp" in files
                and name in (root / "probes/native.txt").read_text().splitlines())
    if suite == "rust" and re.fullmatch(r"[a-z0-9_]+", name):
        case = re.compile(r"#\[test\]\s+fn\s+" + name + r"\s*\(")
        return any(f.endswith(".rs") and case.search((root / f).read_text()) for f in files)
    return False


def attach_reviews(patches, reviews, root):
    """Require a review for each patch at its exact pinned blob."""
    expected = {r["source"]: r["object"] for r in patches if r["kind"] == "patch"}
    seen = {}
    root = root.resolve()
    for row in reviews:
        key = row.get("source")
        if (tuple(row) != ("source", "object", *REVIEW) or key not in expected or key in seen
                or not all(isinstance(v, str) for v in row.values())):
            raise ValueError(f"unknown, malformed or duplicate review: {key}")
        if expected[key] != row["object"] or row["state"] not in STATES:
            raise ValueError(f"stale or invalid review: {key}")
        if not row["behavior"].strip() or not row["pending"].strip():
            raise ValueError(f"missing rationale: {key}")
        files = row["evidence"].split(",") if row["evidence"] else []
        if not files and row["state"] != "out_of_scope":
            raise ValueError(f"missing evidence: {key}")
        for path in files:
            src = root / path
            if (not path.startswith(("src/", "probes/", "native/", "android/", "tools/tests/"))
                    or ".." in PurePosixPath(path).parts or not src.resolve().is_relative_to(root)
                    or not src.is_file()):
                raise ValueError(f"invalid evidence for {key}: {path}")
        if row["state"] == "verified" and not _test_exists(root, files, row["test"]):
            raise ValueError(f"verified without named test: {key}")
        if row["state"] != "verified" and row["test"]:
            raise ValueError(f"unexpected verification: {key}")
        seen[key] = {k: row[k] for k in REVIEW}
    if missing := expected.keys() - seen.keys():
        raise ValueError(f"missing reviews: {sorted(missing)[:4]}")
    blank = dict.fromkeys(REVIEW, "")
    for row in patches:
        row.update(seen.get(row["source"], blank))


COMPONENTS = [
    ("FEX", "CPU", "review", "Compare x86 decoding, memory and exceptions with our own translator."),
    ("FEX_Config.json", "CPU", "data", "Check x87 precision, memory ordering and block boundaries."),
    ("wine", "Win32", "review", "Check DLLs, ABI and error contracts against Black's services."),
    ("wine-staging", "Win32", "reference", "Separate the staging proposals from the pinned Wine tree."),
    ("d7vk", "DirectDraw", "review", "Review legacy surfaces and presentation of old Direct3D."),
    ("dxvk", "Direct3D 8–11", "review", "Check state, resources, synchronization and DXGI."),
    ("vkd3d vkd3d-proton", "Direct3D 12", "review", "Tell the variants apart when checking queues, descriptors and barriers."),
    ("dxvk-igdext", "Intel", "desktop", "Identify extension queries before advertising Intel capabilities."),
    ("dxvk-nvapi nvidia-libs nvidia-libs/nvcuda nvidia-libs/nvcuda32 nvidia-libs/nvenc "
     "nvidia-libs/nvenc32 nvidia-libs/wine-nvml nvidia-libs/wine-nvoptix", "NVIDIA", "desktop",
     "Separate NVAPI queries from the interfaces that depend on the NVIDIA driver and its architecture."),
    ("SPIRV-Headers Vulkan-Headers vklayers/Vulkan-Utility-Libraries", "Vulkan", "build",
     "Check the versions of the interfaces and extensions used at build time."),
    ("glslang", "Shaders", "review", "Check SPIR-V validation and generation with the test shaders."),
    ("vklayers vklayers/low_latency_layer vklayers/pyroveil vklayers/vkBasalt", "Vulkan layers", "desktop",
     "Tell external presentation and post-processing layers apart from device features."),
    ("vulkan.py", "Vulkan", "linux", "Review adapter selection without depending on the Linux loader."),
    ("OpenXR-SDK openvr vrclient_x64 wineopenxr", "Virtual reality", "desktop",
     "Separate the client's XR interfaces from those of the available runtime."),
    ("ffmpeg dav1d", "Video", "review", "Check codecs, output formats, timestamps and draining."),
    ("media", "Video", "data", "Identify media samples and their generator for playback tests."),
    ("pipewire", "Audio", "linux", "Separate the Linux audio service from the Windows interfaces."),
    ("sbc", "Audio", "review", "Determine whether the Bluetooth SBC codec belongs to the host or the guest system."),
    ("soundfonts", "MIDI", "data", "Review the instrument bank and its distribution terms."),
    ("kaldi openfst vosk-api", "Speech recognition", "review", "Verify which recognition interfaces are needed before evaluating models."),
    ("piper piper-phonemize", "Speech synthesis", "review", "Separate synthesis calls from phonemization and voice models."),
    ("libpcap libsoup", "Network", "review", "Tell packet capture and HTTP apart when evaluating the requested APIs."),
    ("libxml2", "XML", "review", "Compare reading, encoding and errors of XML documents."),
    ("graphene", "Geometry", "review", "Identify the vector and matrix operations the consumer requires."),
    ("wayland-protocols libxkbcommon", "Windows and keyboard", "desktop", "Translate focus, keyboard and window requirements to the target environment."),
    ("fonts fonts/liberation-fonts", "Text", "data", "Review glyph coverage, font substitution and licenses."),
    ("locale", "Text", "data", "Compare key composition and locales."),
    ("icu", "Text", "data", "Examine the ICU packages for x86 and x86-64 before choosing an equivalent."),
    ("lsteamclient steam_helper umu_helper discord-rpc-bridge", "External clients", "desktop",
     "Separate client contracts from desktop services, processes and sessions."),
    ("protonfixes", "Compatibility", "reference", "Extract general API cases without adding per-title rules."),
    ("proton utilities.py filelock.py default_pfx.py", "Startup", "linux",
     "Check the lifecycle, locking and creation of the Wine prefix against Black's environment."),
    ("compatibilitytool.vdf.template toolmanifest_arm64.vdf toolmanifest_x86_64.vdf "
     "proton_3.7_tracked_files user_settings.sample.py xalia-fixups.gudl", "Configuration", "data",
     "Identify manifests, configuration samples and client migration files."),
    ("xz bzip2", "Compression", "review", "Determine whether decompression is required at install time or at run time."),
    ("banner-proton VERSION", "Versioning", "reference", "Check the versions and provenance declared in banner-proton/PINS against the Git objects."),
    ("patches", "Patches", "reference", "Consult the per-file inventory and verify the recipe before attributing a change."),
    ("meson make Makefile Makefile.in configure.sh docker .github steampipe_fixups.py symstore",
     "Tools", "build", "Separate build, packaging and symbol dependencies from runtime APIs."),
    (".coderabbit.yaml .gitattributes .gitignore .gitmodules", "Repository", "reference",
     "Tell development metadata apart from distributable components."),
    ("LICENSE LICENSE.proton dist.LICENSE", "Licenses", "reference", "Consult the project's own terms and those of each dependency."),
    ("docs README.md CODECS.md PROGRESS_LOG.md WC3-CERTFIX.md proton_video_playback_checklist",
     "Documentation", "reference", "Separate background and checklists from results verified in Black."),
]

PATCH_GROUPS = {
    "discordrpc": ("Discord", "desktop", "Identify the dependency on the presence service and the client."),
    "dxvk": ("DXVK", "review", "Check focus loss, HDR, presentation and shared resource locks."),
    "game-patches": ("Compatibility", "reference", "Isolate the general API behavior without copying per-title conditions."),
    "ge-video-rework": ("Multimedia", "review", "Review negotiation, draining and synchronization of Media Foundation and DirectShow."),
    "low_latency_layer": ("Vulkan layers", "build", "Verify how the layer's paths resolve at install time."),
    "lsteamclient": ("Steam Input", "desktop", "Separate the input and focus contract from the native client."),
    "openvr": ("OpenVR", "build", "Review assumptions about the SDK's compiler."),
    "pipewire": ("PipeWire", "linux", "Check the ALSA channel map against the target audio output."),
    "proton": ("Proton integration", "review", "Identify the affected subsystem before adapting clock, loading or presentation."),
    "proton-ds5-haptic": ("Controllers", "review", "Check hot plugging, XInput, HID and haptic audio."),
    "steam_helper": ("Launchers", "desktop", "Tell the shutdown of helper processes apart from the game's lifecycle."),
    "vkd3d-proton": ("Direct3D 12", "review", "Check present waits, batch execution and draw areas."),
    "vrclient": ("OpenVR", "build", "Review the Clang and libc++ dependencies."),
    "wine-mono": (".NET", "review", "Check metadata, delegates and reflection with tests of the managed runtime."),
    "wineopenxr": ("OpenXR", "desktop", "Verify XR runtime detection and the dependency on SteamVR."),
    "bluetooth-le": ("Bluetooth LE", "review", "Compare device enumeration, events and removal."),
    "em-fixups": ("Wine integration", "review", "Separate Win32 calls from the desktop and server adaptations."),
    "llvm-libc": ("Linux loader", "linux", "Identify libc assumptions about threads and process loading."),
    "mta-certificate": ("Certificates", "review", "Check the certificate properties exposed by crypt32."),
    "pending": ("Wine proposals", "review", "Pin down the DLL and the proposed behavior before checking it against Black."),
    "qcap-dshow-fixes": ("DirectShow capture", "review", "Compare media negotiation and WOW64 structure transfer."),
    "wine-staging": ("Wine Staging", "review", "Identify the affected interface and compare it with the pinned Wine version."),
    "wine-wayland": ("Wayland", "desktop", "Separate focus, input events and presentation from the Wayland protocol."),
    "wineland-child-rendering": ("Child windows", "desktop", "Check composition and clipping of child windows outside the Wayland compositor."),
    "winepipewire": ("PipeWire", "linux", "Tell audio enumeration apart from the integration with the Linux service."),
}


def _fex_patch(path):
    number = int(path.name.split("-", 1)[0])
    if "rpmalloc" in path.parts or number in (2, 7):
        return "FEX and tools", "build", "Check the compiler, allocator and installation requirements."
    if number in (5, 15, 19):
        return "FEX and desktop", "desktop", "Separate the OpenGL, EGL or Wayland thunks from CPU translation."
    if number == 30:
        return "FEX and Vulkan", "review", "Tell the 32-bit ABI thunk apart from the host's Vulkan calls."
    if number in (3, 6, 20, 27, 33, 34, 35, 37, 40, 43, 44, 45, 46):
        return "FEX and memory", "review", "Check limits, page permissions and invalidation of translated code."
    if number in (8, 9, 10, 11, 12, 36, 38, 41):
        return "FEX and context", "review", "Verify the restoration of registers, stack and exceptions across the ABI."
    if number in (39, 47):
        return "FEX and cache", "review", "Pin down the decoded regions that are read when saving blocks."
    if number == 42:
        return "FEX and CPU", "review", "Test 32-bit address size in string operations."
    return "FEX and Linux", "linux", "Separate process interfaces and Linux calls from the Windows APIs."


def _patch(path):
    scope = path.parent.relative_to("patches")
    if path.suffix != ".patch":
        if "tests" in scope.parts:
            return "test", (".NET", "reference", "Evaluate the test and its input data without running external code.")
        if path.suffix == ".sh":
            return "script", ("Preparation", "build", "Read the selection conditions and order of the patches.")
        if path.suffix == ".md":
            return "docs", ("Documentation", "reference", "Consult the restrictions documented for this series.")
        return "config", ("Metadata", "data", "Verify the configuration or version reference of the series.")
    group = scope.parts[0]
    if group == "fex":
        return "patch", _fex_patch(path)
    if group == "wine-hotfixes":
        group = scope.parts[1]
        if path.name.startswith(("winewayland-", "winex11-")) or scope.name.startswith("winex11-"):
            return "patch", ("Linux windows", "desktop", "Separate the Win32 behavior from X11 and Wayland.")
    return "patch", PATCH_GROUPS[group]


def _git(path, *args):
    return subprocess.check_output(["git", "-C", path, *args], encoding="utf-8",
                                   env={**os.environ, "GIT_NO_LAZY_FETCH": "1", "GIT_NO_REPLACE_OBJECTS": "1"})


def _row(source, scope, kind, info, oid, upstream="", marker=""):
    family, status, detail = info
    return dict(source=source, scope=scope, kind=kind, family=family, status=status,
                detail=detail, revision=REV, object=oid, upstream=upstream, marker=marker)


def collect(path: Path) -> dict[str, list[dict[str, str]]]:
    modules = configparser.ConfigParser(interpolation=None)
    modules.read_string(_git(path, "show", f"{REV}:.gitmodules"))
    urls = {modules[s]["path"]: modules[s]["url"] for s in modules.sections()}
    groups = {item: (family, status, detail)
              for names, family, status, detail in COMPONENTS for item in names.split()}
    components, patches = [], []
    tree = _git(path, "ls-tree", "-r", "-t", "-z", REV)
    for record in tree.rstrip("\0").split("\0"):
        metadata, source = record.split("\t", 1)
        mode, kind, oid = metadata.split()
        if mode == "160000" or "/" not in source:
            scope = "nested" if "/" in source else "root"
            if mode == "160000":
                kind = "gitlink"
            upstream = urls[source] if kind == "gitlink" else ""
            components.append(_row(source, scope, kind, groups[source], oid, upstream))
        elif source.startswith("patches/") and kind == "blob":
            file = PurePosixPath(source)
            scope = file.parent.relative_to("patches")
            marker = next((s for s in scope.parts if s in ("disabled", "pending")), "")
            kind, info = _patch(file)
            patches.append(_row(source, str(scope), kind, info, oid, marker=marker))
    return {"proton_components": components, "proton_patches": patches}

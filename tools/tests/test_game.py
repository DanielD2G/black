"""tools/game reads programs, logs and shaders, and its gates open only when the work is recorded."""
import contextlib
import fcntl
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parents[1]
game = runpy.run_path(str(TOOLS / "game"), run_name="game")


def program(wide, imports, library=False, managed=False):
    """A Windows program with nothing but an import table."""
    step, rva, raw = (8 if wide else 4), 0x1000, 0x200
    table, rest = bytearray(20 * (len(imports) + 1)), bytearray()
    for index, (dll, symbols) in enumerate(imports.items()):
        thunks = len(table) + len(rest)
        rest += bytes(step * (len(symbols) + 1))
        for slot, symbol in enumerate(symbols):
            struct.pack_into("<Q" if wide else "<I", rest, thunks - len(table) + slot * step, rva + len(table) + len(rest))
            rest += b"\0\0" + symbol.encode() + b"\0"
        struct.pack_into("<IIIII", table, 20 * index, rva + thunks, 0, 0, rva + len(table) + len(rest), rva + thunks)
        rest += dll.encode() + b"\0"
    section = bytes(table + rest)
    optional = bytearray(0xf0 if wide else 0xe0)
    struct.pack_into("<H", optional, 0, 0x20b if wide else 0x10b)
    folders = 112 if wide else 96
    struct.pack_into("<I", optional, folders - 4, 16)
    struct.pack_into("<II", optional, folders + 8, rva, len(section))
    if managed:
        struct.pack_into("<II", optional, folders + 8 * 14, rva, 8)
    header = struct.pack("<HHIIIHH", 0x8664 if wide else 0x14c, 1, 0, 0, 0, len(optional), 0x2022 if library else 0x22)
    place = struct.pack("<8sIIIIIIHHI", b".idata", len(section), rva, len(section), raw, 0, 0, 0, 0, 0x40000040)
    start = b"MZ" + bytes(58) + struct.pack("<I", 0x40) + b"PE\0\0" + header + bytes(optional) + place
    return start.ljust(raw, b"\0") + section


def shader(part):
    body = part + struct.pack("<I", 4) + b"\0\0\0\0"
    return b"DXBC" + bytes(16) + struct.pack("<IIII", 1, 36 + len(body), 1, 36) + body


def call(verb, **options):
    with contextlib.redirect_stdout(io.StringIO()) as out:
        code = game[verb](SimpleNamespace(**options))
    return code, out.getvalue()


def answers(stdout="", stderr="", code=0):
    """Stands in for the tools that tools/game starts."""
    return SimpleNamespace(run=lambda *a, **k: SimpleNamespace(returncode=code, stdout=stdout, stderr=stderr))


LOG = """\
steamroid patches: none
/data/games/Some Game/Some Game.exe
entry=0x140001000 tls=0 imports=3
compat missing import Some Game.exe!Optional tid=1 ip=0x10 error=127 source=GetProcAddress
compat missing import user32.dll!GetScrollInfo tid=1 ip=0x20 error=127 source=IAT
compat missing DLL Some Helper.dll flags=0x8
Steam gap: unsupported STEAMUGC_INTERFACE_VERSION014.GetQueryUGCResult
compat D3D11 skipped CreateTexture2D: unsupported format 77: [3, 4]
compat D3D11 skipped Draw: no pipeline
compat survey skipped d3d12.dll!Device.CreateHeap: unsupported heap flags 0x44
compat CreateGraphicsPipelineState rejected: unsupported blend of 5 targets
compat D3D12 heap rejected status=0x8007000e desc=[1, 2, 3]
compat D3D12 CreateCommittedResource status=0x887a0004
compat D3D12 QueryInterface iid_le=00000000000000000000000000000001 status=0x80004002
compat D3D12 placed rejected format=0x28 size=0x100000
compat D3D12 placed rejected format=0x2 size=0x100000
compat shader11 batch rejected stage=0 unique=1 attempts=1 bytes=900 reason=bad loop at 4321
compat saves files=0 folders=8 shared=1
compat missing import user32.dll!GetScrollInfo tid=1 ip=0x20 error=127 source=IAT
stopped: unhandled exception 0xc0000005 at 0x2074666f  [8, 2074666f]
"""
QUIET = "/games/Some Game.exe\nentry=0x1 tls=0 imports=2\nthreads=1 switches=0 active_tid=1\nreturned 0x35\n"
AUDIT = """\
BLACK_NATIVE_CRT=default traces=0
dll=user32.dll rows=1
  static missing user32.dll!GetScrollInfo host=user32.dll file=Some Game.exe call_rva=- wine=- c=-
  high-ascii missing mscoree.dll!CreateInterface host=mscoree.dll file=steam_api64.dll call_rva=0x10 wine=- c=-
  library missing api=LoadLibraryExW request="SYMSRV.DLL" file=steam_api64.dll call_rva=0x20
  possible-ascii missing acledit.dll!DllMain host=acledit.dll file=Some Game.exe call_rva=- wine=- c=-
total library calls=3 missing=1 unique_missing=1
total static imports=3 missing=1 unique_missing=1
total delay imports=0 missing=0 unique_missing=0
total iat imports=0 missing=0 unique_missing=0
total required imports=0 missing=0 unique_missing=0
total lookup imports=0 missing=0 unique_missing=0
total high imports=2 missing=1 unique_missing=1
total possible imports=9 missing=1 unique_missing=1
resolved fast=2 sdk_fallback=0 session_required=0
BLACK_NATIVE_CRT=0 traces=0
  static missing user32.dll!GetScrollInfo host=user32.dll file=Some Game.exe call_rva=- wine=- c=-
  static missing ucrtbase.dll!malloc host=ucrtbase.dll file=Some Game.exe call_rva=- wine=- c=-
total static imports=3 missing=2 unique_missing=2
"""


class Files(unittest.TestCase):
    def test_reads_both_widths_whatever_the_file_is_called(self):
        with tempfile.TemporaryDirectory() as folder:
            for wide, name in ((True, "wide.bin"), (False, "narrow.hdll")):
                path = Path(folder) / name
                path.write_bytes(program(wide, {"KERNEL32.dll": ["CreateFileW", "Sleep"], "d3d11.dll": ["D3D11CreateDevice"]}))
                found = game["pe"](path)
                self.assertEqual(found["machine"], "x86-64" if wide else "x86")
                self.assertEqual(found["imports"], {"kernel32.dll": ["CreateFileW", "Sleep"], "d3d11.dll": ["D3D11CreateDevice"]})
                self.assertEqual(found["strings"], ["d3d11.dll"])
            text = Path(folder) / "notes.exe"
            text.write_bytes(b"MZ but not a program" * 40)
            self.assertIsNone(game["pe"](text))

    def test_takes_whole_shaders_and_ignores_the_word_alone(self):
        data = b"junk DXBC junk" + shader(b"SHEX") + shader(b"DXIL") + shader(b"RDEF")
        kinds = []
        at = data.find(b"DXBC")
        while at >= 0:
            if blob := game["container"](data, at):
                kinds.append(sorted(blob[1]))
            at = data.find(b"DXBC", at + 4)
        self.assertEqual(kinds, [[b"SHEX"], [b"DXIL"]])

    def test_a_survey_line_says_whether_the_program_was_told_of_the_failure(self):
        lines = {
            "skipped d3d12.dll!QueueWait code=0x80070057: a future signal": "error",
            "refused dxgi.dll!CreateSwapChain code=0x887a0005: Vulkan returned -4": "error",
            "skipped d3d12.dll!GetDesc value=0: inactive list": "zero",
            "skipped d3d12.dll!Unmap: unbalanced Unmap": "zero",
        }
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "run.log"
            log.write_text("".join(f"compat survey {line}\n" for line in lines))
            found = game["read"](log)[0]
            self.assertEqual({key: entry[3] for key, entry in found.items()}, lines)
            # And the same for an import: one that is a status fails.
            log.write_text("compat missing import ntdll.dll!NtAbsent tid=1 ip=0x10 error=127 answer=0xc0000002 source=IAT\n"
                           "compat missing import user32.dll!Beep tid=1 ip=0x10 error=127 source=IAT\n")
            self.assertEqual([entry[3] for entry in game["read"](log)[0].values()], ["error", "zero"])

    def test_a_log_gives_what_it_lacked_once_in_order_with_what_black_answered(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "run.log"
            log.write_text(LOG)
            found, end, tail, entered = game["read"](log)
        self.assertEqual([(key, entry[3]) for key, entry in found.items()], [
            ("import Some Game.exe!Optional", "asked"), ("import user32.dll!GetScrollInfo", "zero"),
            ("library Some Helper.dll", "asked"), ("steam STEAMUGC_INTERFACE_VERSION014.GetQueryUGCResult", "zero"),
            ("d3d11 CreateTexture2D: unsupported format 77: #", "error"), ("d3d11 Draw: no pipeline", "zero"),
            ("skipped d3d12.dll!Device.CreateHeap: unsupported heap flags #", "zero"),
            ("refused CreateGraphicsPipelineState rejected: unsupported blend of 5 targets", "error"),
            ("refused D3D12 heap rejected status=0x8007000e desc", "error"),
            ("refused CreateCommittedResource status=0x887a0004", "error"),
            ("refused D3D12 placed rejected format=# size", "error"),
            ("shader shader11 PS bad loop at #", "error"),
            ("stopped unhandled exception 0xc0000005 at # #", "end")])
        self.assertTrue(end.startswith("stopped: unhandled exception"))
        self.assertTrue(entered)
        # Calls that differ in a number are one entry, and each different line is kept.
        self.assertEqual(list(found["refused D3D12 placed rejected format=# size"][4].values()), [15, 16])
        self.assertEqual(len(tail), 12)

    def test_what_a_program_says_as_it_dies_is_not_a_refusal_of_black(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "run.log"
            log.write_text("compat uncaught site=engine.dll+0x1260 function=0x1200 tid=1 depth=0 code=0xe06d7363\n"
                           "compat C++ exception type=.?AVnull@failed@@\n"
                           'compat C++ exception what="open failed: missing file"\n'
                           "compat uncaught site=exe+0x10 tid=1 depth=0 code=0xc0000602 fail_fast of=unsupported.dll+0x4\n")
            self.assertEqual([(key, entry[0], entry[3]) for key, entry in game["read"](log)[0].items()], [
                ("stopped uncaught site=engine.dll+# function=# tid=1 depth=0 code=#", "stopped", "note"),
                ("stopped C++ exception type=.?AVnull@failed@@", "stopped", "note"),
                ('stopped C++ exception what="open failed: missing file"', "stopped", "note"),
                ("stopped uncaught site=exe+# tid=1 depth=0 code=0xc0000602 fail_fast of=unsupported.dll+#", "stopped", "note")])

    def test_the_mac_build_ends_a_run_with_the_program_and_the_error(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "run.log"
            log.write_text("/games/Some Game.exe\nentry=0x1 tls=0 imports=2\n"
                           "compat missing import user32.dll!Beep tid=1 ip=0x10 error=127 source=IAT\n"
                           "compat D3D11 null descriptor number=3 type=(1, 2)\n"
                           "/games/Some Game.exe: import user32.dll!Beep from 0x10\n")
            found, end, _, entered = game["read"](log)
            # A strict run stops at the import: the program was told nothing. And a diagnostic is not a refusal.
            self.assertEqual(([(key.split(" ")[0], entry[3]) for key, entry in found.items()], entered),
                             ([("import", "end"), ("refused", "note"), ("stopped", "end")], True))
            self.assertIn("import user32.dll!Beep", end)
            log.write_text("/games/Some Game.exe\nentry=0x1 tls=0 imports=2\n"
                           "compat missing import ntdll.dll!NtAbsent tid=1 ip=0x10 error=127 answer=0xc0000002 source=IAT\n"
                           "/games/Some Game.exe: import ntdll.dll!NtAbsent from 0x10\n")
            self.assertEqual([entry[3] for entry in game["read"](log)[0].values()], ["end", "end"])
            # Black prints the entry before it checks its own switches: nothing ran.
            log.write_text("/games/Some Game.exe\nentry=0x1 tls=0 imports=2\n/games/Some Game.exe: invalid BLACK_MAX_BLOCKS\n")
            self.assertFalse(game["read"](log)[3])
            # Nor did it because the tool that launched it printed its summary afterwards.
            log.write_text(log.read_text() + "steamroid black=abc fast fps=0.000 frames=0 first_frame_ms=None closed=0 code=2\nexit=1\n")
            self.assertFalse(game["read"](log)[3])
            # A program Black cannot load ends the same way, before it enters it.
            log.write_text("/games/Old.exe\n/games/Old.exe: expected an AMD64 PE\n")
            found, end, _, entered = game["read"](log)
            self.assertEqual((list(found), end, entered), (["stopped expected an AMD64 PE"], "/games/Old.exe: expected an AMD64 PE", False))


    def test_a_tool_that_panics_is_quoted_by_the_panic(self):
        text = ("running 1 test\nthread 'arm::coverage::measure' panicked at src/arm/coverage.rs:53:52:\n"
                "entry outside executable section\nTraceback (most recent call last):\n"
                "subprocess.CalledProcessError: Command '['tools/mac-build', '--test']' returned non-zero exit status 101.\n")
        self.assertEqual(game["trouble"](text), "entry outside executable section")
        self.assertEqual(game["trouble"]("error: linker failed\n"), "error: linker failed")
        self.assertEqual(game["trouble"](""), "no output")


class Road(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        root = Path(self.folder.name)
        self.files, self.log = root / "Some Game", root / "20261224-101500-1.log"
        self.files.mkdir()
        (self.files / "Some Game.exe").write_bytes(program(True, {"kernel32.dll": ["CreateFileW", "NoSuchCallAnywhere_Zz"],
                                                                 "d3d11.dll": ["D3D11CreateDevice"]}))
        (self.files / "steam_api64.dll").write_bytes(program(True, {"kernel32.dll": ["Sleep"]}, library=True))
        (self.files / "CrashReporter.exe").write_bytes(program(True, {"d3d9.dll": ["Direct3DCreate9"]}) + bytes(4096))
        self.log.write_text(LOG)
        environment = patch.dict(os.environ, {"GAME_HOME": str(root / "games")})
        environment.start()
        self.addCleanup(environment.stop)
        self.state = root / "games/some-game"

    def card(self, **options):
        return call("card", **{"dir": self.files, "name": None, "app": "1", "exe": None, "names": False, **options})

    def gate(self, step="device"):
        return call("gate", name="some-game", step=step)

    def audit(self, text=AUDIT, wine=Path("wine")):
        with patch.dict(game["audit"].__globals__, {"subprocess": answers(text, code=1)}):
            return call("audit", name="some-game", wine=wine, binary=Path("built"), runtime=None)

    def gaps(self, *logs, where="mac", none=None, black="1f2e3d fast"):
        return call("gaps", name="some-game", logs=list(logs), where=where, label=None, none=none, black=black)

    def decide(self, action, key, why="a reason someone can check"):
        return call("gap", name="some-game", action=action, key=key, why=why, kind=None, where=None)

    def held(self, what):
        """Waits until a command started apart holds the game."""
        lock = self.state.parent / ".locks/some-game.visit"
        for _ in range(200):
            if game["busy"]("some-game") == what:
                return
            time.sleep(0.05)
        self.fail(f"{what} never held the game: {lock.read_text() if lock.is_file() else 'no lock'}")

    def visit(self, *command, label=None, black="1f2e3d fast"):
        """The command line as the skill gives it: the tool's options after the name, the launch after --."""
        line = ["visit", "some-game", *(["--label", label] if label else []), *(["--black", black] if black else []), "--", *command]
        with contextlib.redirect_stdout(io.StringIO()) as out:
            code = game["main"](line)
        return code, out.getvalue()

    def test_the_card_finds_the_program_and_what_black_never_names(self):
        code, out = self.card()
        self.assertEqual(code, 0)
        self.assertIn("Program: `Some Game.exe`, x86-64, 1 KB", out)
        self.assertIn("Other programs in the folder: `CrashReporter.exe`", out)
        self.assertIn("kernel32.dll: 1 (NoSuchCallAnywhere_Zz)", out)
        self.assertNotIn("CreateFileW", out)
        # What a crash reporter draws with says nothing about the game.
        self.assertNotIn("d3d9", out)
        with self.assertRaises(SystemExit):
            self.card(app="2")
        # The program players start is a program, and another choice of it is another card.
        with self.assertRaises(SystemExit):
            self.card(exe="steam_api64.dll")
        self.assertIn("not the ones of the last card", self.card(exe="CrashReporter.exe")[1])
        # Named once is enough: whoever makes the card again without knowing reads the same game, until another is named.
        self.assertNotIn("not the ones of the last card", self.card()[1])
        self.assertEqual(json.loads((self.state / "card.json").read_text())["main"], "CrashReporter.exe")
        self.assertIn("not the ones of the last card", self.card(exe="Some Game.exe")[1])
        self.assertEqual(json.loads((self.state / "card.json").read_text())["main"], "Some Game.exe")

    def test_a_library_that_names_another_graphics_api_does_not_speak_for_the_program(self):
        (self.files / "Some Game.exe").write_bytes(program(True, {"vulkan-1.dll": ["vkCreateInstance"]}))
        (self.files / "video.dll").write_bytes(program(True, {"d3d11.dll": ["D3D11CreateDevice"]}, library=True))
        code, out = self.card()
        self.assertEqual(code, 3)
        self.assertIn("Black lacks graphics through vulkan", out)

    def test_a_folder_without_a_program_has_no_card(self):
        (self.files / "Some Game.exe").unlink()
        (self.files / "CrashReporter.exe").unlink()
        with self.assertRaises(SystemExit):
            self.card()

    def test_a_32_bit_program_is_ready_only_where_black_runs_them(self):
        (self.files / "Some Game.exe").write_bytes(program(False, {"kernel32.dll": ["NoSuchCallAnywhere_Zz"]}))
        code, out = self.card()
        self.assertEqual(code == 0, (TOOLS.parent / "src/wow.rs").is_file())
        self.assertIn("entries by file: 1 Some Game.exe", out)
        # A function imported by number can be looked up too: Black's code names it as "#N".
        self.assertIn("#115", game["mentioned"]())
        self.assertNotIn("#99115", game["mentioned"]())
        self.assertIn("import Some Game.exe > kernel32.dll!NoSuchCallAnywhere_Zz", call("show", name="some-game", all=False)[1])

    def test_the_audit_keeps_what_a_weaker_one_cannot_read_and_refuses_a_cut_answer(self):
        (self.files / "Tool.exe").write_bytes(program(True, {"mscoree.dll": ["_CorExeMain"]}, managed=True))
        self.card()
        code, out = self.audit()
        self.assertEqual(code, 0)
        self.assertIn("left out, .NET code that the loader does not read: Tool.exe", out)
        self.assertIn("1  Some Game.exe   <- the program itself", out)
        self.assertIn("2  steam_api64.dll   (1 of them names found as text, library guessed)", out)
        listed = call("show", name="some-game", all=False)[1]
        self.assertIn("import steam_api64.dll > symsrv.dll", listed)
        self.assertNotIn("acledit", listed)
        self.assertNotIn("malloc", listed)
        # Without Wine's lists only the import tables are read again: the rest stays.
        self.audit(AUDIT.replace("  high-ascii", "  skipped-high").replace("  library missing", "  skipped-library")
                   .replace("high imports=2 missing=1", "high imports=2 missing=0").replace("calls=3 missing=1", "calls=3 missing=0"),
                   wine=None)
        self.assertIn("mscoree.dll!CreateInterface", call("show", name="some-game", all=False)[1])
        for cut in ("total library", "total delay"):
            with self.assertRaises(SystemExit):
                self.audit(AUDIT.split(cut)[0])
        # A stub is missing too, and what someone found out about an entry outlives a new reading.
        self.decide("note", "import Some Game.exe > user32.dll!GetScrollInfo", "only the settings window asks for it")
        row = "  static stub user32.dll!Beep host=user32.dll file=Some Game.exe call_rva=- wine=- c=-\n"
        self.assertEqual(self.audit(AUDIT.replace("  high-ascii", row + "  high-ascii").replace("imports=3 missing=1", "imports=3 missing=2"))[0], 0)
        listed = call("show", name="some-game", all=False)[1]
        self.assertIn("import Some Game.exe > user32.dll!Beep", listed)
        self.assertIn("[note: only the settings window asks for it]", listed)

    def test_shaders_come_out_of_bytes_and_of_text_and_a_checker_that_stops_records_nothing(self):
        import base64
        self.card()
        self.assertIn("nobody looked for the shaders", self.gate()[1])
        self.assertIn("none", call("shaders", name="some-game", source=None, check=False)[1])
        self.assertNotIn("shaders", self.gate()[1])
        data = Path(self.folder.name) / "data"
        data.mkdir()
        (data / "cache.pak").write_bytes(b"x" * 40 + shader(b"SHEX") + b'"' + base64.b64encode(shader(b"SHEX" + b"\1")) + b'"'
                                         + base64.b64encode(shader(b"DXIL")) + b"\n")
        out = call("shaders", name="some-game", source=data, check=False)[1]
        self.assertIn("2 DXBC and 1 DXIL shaders taken", out)
        self.assertIn("3 more were there already", call("shaders", name="some-game", source=data, check=False)[1])
        self.assertIn("2 of them written as base64 text", out)
        # What is packed in the game's own folder stays in sight after the reading.
        (self.files / "data.unity3d").write_bytes(b"UnityFS\0" + bytes(64))
        call("shaders", name="some-game", source=None, check=False)
        self.assertIn("Packed in the game's folder, where this tool finds no shader: 1 Unity bundle", call("show", name="some-game", all=False)[1])
        self.assertIn("3 shaders were taken out and not checked", self.gate()[1])
        with self.assertRaises(SystemExit):
            call("shaders", name="some-game", source=Path(self.folder.name) / "nowhere", check=False)
        names = sorted(path.name for path in (self.state / "shaders/dxbc").iterdir())
        stopped = answers("shader 1\nshader 2\n", f'shader 1 rejected: PS 0x50 bad loop at 1234 "{names[0]}"\n', code=1)
        with patch.dict(game["shaders"].__globals__, {"subprocess": stopped}), self.assertRaises(SystemExit):
            call("shaders", name="some-game", source=None, check=True)
        self.assertNotIn("shader", call("show", name="some-game", all=True)[1].split("folder:")[0].split("## Next")[1].split("\n\n")[1])

        def checker(command, **_):
            files = command[2:]
            bad = [(n, Path(f).name) for n, f in enumerate(files, 1) if Path(f).name == names[0]]
            return SimpleNamespace(returncode=bool(bad), stdout=f"D3D11 shaders validated={len(files) - len(bad)}/{len(files)}\n",
                                   stderr="".join(f'shader {n} rejected: PS 0x50 bad loop at 1234 "{name}"\n' for n, name in bad))

        with patch.dict(game["shaders"].__globals__, {"subprocess": SimpleNamespace(run=checker)}):
            out = call("shaders", name="some-game", source=None, check=True)[1]
        self.assertIn("shader11, DXBC: 1/2 pass", out)
        self.assertIn("shader12, DXIL: 1/1 pass", out)
        self.assertIn("open          shader shader11 PS bad loop at #", call("show", name="some-game", all=False)[1])
        self.assertIn(f"dxbc/{names[0]}", (self.state / "runs/003-shaders/rejected.txt").read_text())
        self.assertNotIn("taken out", self.gate()[1])
        # The device names the same rejection without the stage and the version in front: it is the same cause, and a
        # question sent there on purpose is answered, not something that escaped.
        self.decide("device", "shader shader11 PS bad loop*", "does the menu reach these?")
        self.assertIn("error  back   shader shader11 PS bad loop at #", self.gaps(self.log, where="device")[1])
        self.assertIn("[was device: does the menu reach these?]", call("show", name="some-game", all=False)[1])
        self.assertNotIn("shader shader11 PS bad loop at #", json.loads((self.state / "runs.json").read_text())[-1]["slipped"])

    def test_patch_shader_rejections_match_the_device(self):
        for stage, label in (("1", "VS"), ("3", "HS"), ("4", "DS")):
            error = "invalid patch signature"
            from_file = game["cause"]("shader11", f"{label} 0x{stage}0050 {error}")
            self.assertEqual(from_file, game["cause"]("shader11", error, stage))
            self.assertEqual(from_file, f"shader11 {label} {error}")

    def test_both_formats_of_a_direct3d_12_game_keep_their_causes(self):
        (self.files / "Some Game.exe").write_bytes(program(True, {"d3d12.dll": ["D3D12CreateDevice"]}))
        self.card()
        data = Path(self.folder.name) / "data"
        data.mkdir()
        (data / "cache.pak").write_bytes(shader(b"SHEX") + shader(b"DXIL"))
        call("shaders", name="some-game", source=data, check=False)

        def checker(command, **_):
            kind = Path(command[2]).suffix[1:]
            return SimpleNamespace(returncode=1, stdout="D3D12 shaders validated=0/1\n",
                                   stderr=f'shader 1 rejected: {kind} is odd "{Path(command[2]).name}"\n')

        with patch.dict(game["shaders"].__globals__, {"subprocess": SimpleNamespace(run=checker)}):
            call("shaders", name="some-game", source=None, check=True)
        listed = call("show", name="some-game", all=False)[1]
        self.assertIn("shader shader12 dxbc is odd", listed)
        self.assertIn("shader shader12 dxil is odd", listed)

    def ready(self):
        """The work that comes before the device, done."""
        self.card()
        self.audit()
        call("coverage", name="some-game", none="the test has no compiler")
        call("shaders", name="some-game", source=None, check=False)
        self.decide("waive", "import Some Game.exe > *", "only the settings window")
        self.decide("waive", "import steam_api64.dll > *")
        quiet = Path(self.folder.name) / "quiet.log"
        quiet.write_text(QUIET)
        out = self.gaps(quiet)[1]
        (self.state / "plan.md").write_text("binary\nquestions\nbring back\n")
        return out

    def test_the_device_waits_for_the_files_the_decisions_a_real_run_and_a_plan_of_its_own(self):
        self.card()
        code, out = self.gate()
        self.assertEqual(code, 1)
        for reason in ("the loader was not asked", "the instructions were not counted", "nobody looked for the shaders",
                       "without the device yet", "no plan for the visit"):
            self.assertIn(reason, out)
        self.audit()
        call("coverage", name="some-game", none="the test has no compiler")
        call("shaders", name="some-game", source=None, check=False)
        (self.state / "plan.md").write_text("binary\nquestions\nbring back\n")
        self.assertIn("3 entries are still open", self.gate()[1])
        # The same words over every file are not a decision, for a fix either.
        for action in ("waive", "close", "device"):
            with self.assertRaises(SystemExit):
                self.decide(action, "*", "not needed")
        self.decide("waive", "import Some Game.exe > *", "only the settings window")
        self.decide("note", "import steam_api64.dll > mscoree*", "the name is Steam's own, not .NET's")
        self.assertIn("2 entries are still open (2 import; 1 of them carry a note, which", self.gate()[1])
        self.decide("device", "import steam_api64.dll > *", "does the menu load the symbol server?")
        self.assertIn("2 for the device (2 of them found in the files)", call("show", name="some-game", all=False)[1])

        # A log in which Black never entered the program is not a run.
        missing = Path(self.folder.name) / "missing.log"
        missing.write_text("/games/Gone.exe\n/games/Gone.exe: No such file or directory (os error 2)\n")
        self.assertIn("does not count", self.gaps(missing)[1])
        self.decide("waive", "stopped *")
        self.assertIn("without the device yet", self.gate()[1])
        quiet = Path(self.folder.name) / "quiet.log"
        quiet.write_text(QUIET)
        self.assertIn("| returned 0x35", self.gaps(quiet)[1])
        before = {path: path.read_bytes() for path in self.state.glob("*.json")}
        self.assertEqual(self.gate()[0], 0)
        self.assertEqual(before, {path: path.read_bytes() for path in self.state.glob("*.json")})

        # The Mac finding something new asks for one more run there.
        again = self.log.with_name("again.log")
        again.write_text("/g/Some Game.exe\nentry=0x1 tls=0 imports=2\nSteam gap: unsupported SteamUser023.GetAuthTicket\n")
        self.gaps(again)
        self.decide("device", "steam *", "does the real session answer it?")
        self.assertIn("still found 1 new entries", self.gate()[1])
        # The same log once more is not the run that finds nothing new, nor is the copy that the record keeps of it.
        with self.assertRaises(SystemExit):
            self.gaps(again)
        with self.assertRaises(SystemExit):
            self.gaps(next(self.state.glob("runs/*-mac/again.log")))
        again.write_text(again.read_text() + "returned 0x35\n")
        self.gaps(again)
        self.assertEqual(self.gate()[0], 0)

        # Other files of the game: a library of the same size with other bytes, or one more library.
        library = self.files / "steam_api64.dll"
        same = library.read_bytes()
        library.write_bytes(same.replace(b"Sleep", b"Bogus"))
        os.utime(library, (time.time() + 5, time.time() + 5))
        self.assertIn("the game's files changed since the card was made", self.gate()[1])
        library.write_bytes(same)
        os.utime(library, (time.time() + 9, time.time() + 9))
        self.assertEqual(self.gate()[0], 0)
        (self.files / "new.dll").write_bytes(program(True, {"kernel32.dll": ["Sleep"]}, library=True))
        self.assertIn("the game's files changed since the card was made", self.gate()[1])
        # What was read or run of the old ones does not count.
        self.card()
        out = self.gate()[1]
        for reason in ("the loader was not asked about these files", "the instructions were not counted", "nobody looked for the shaders",
                       "no run of these files without the device yet"):
            self.assertIn(reason, out)
        # Only a card is a card, whatever a run elsewhere is called.
        call("gaps", name="some-game", logs=[], where="mac", label="card", none="no Mac today", black=None)
        self.assertIn("the loader was not asked about these files", self.gate()[1])

    def test_a_visit_is_three_launches_of_one_plan_and_what_escaped_is_counted_once(self):
        self.ready()
        launch = ["cat", str(self.log)]
        # Without the gate there is no launch.
        (self.state / "plan.md").write_text("one line\n")
        self.assertEqual(self.visit(*launch, label="first contact")[0], 1)
        (self.state / "plan.md").write_text("binary\nquestions\nbring back\n")
        code, out = self.visit(*launch, label="first contact")
        self.assertEqual(code, 0)
        self.assertIn("Launch 1 of 3 of this plan", out)
        self.assertIn("zero   back   import Some Game.exe > user32.dll!GetScrollInfo", out)
        self.assertIn("asked  new    import Some Game.exe!Optional", out)
        self.assertIn("error  new    d3d11 CreateTexture2D", out)
        self.assertIn("refused D3D12 placed rejected format=# size   (", out)
        self.assertIn("2 different lines, see gaps.txt", out)
        self.assertIn(":16 compat D3D12 placed rejected format=0x2 size", (self.state / "runs/006-device/gaps.txt").read_text())
        kept = list((self.state / "runs/006-device").glob("*-visit.log"))
        self.assertEqual(kept[0].read_text(), LOG)
        # The log has one home, and the record names it and the label.
        self.assertEqual(list((self.state / "runs").glob("*-visit.log")), [])
        last = json.loads((self.state / "runs.json").read_text())[-1]
        self.assertEqual((last["logs"], last["label"], last["tree"]), ([str(kept[0])], "first contact", "1f2e3d fast"))
        waiting = call("show", name="some-game", all=False)[1]
        self.assertIn("[was waived: only the settings window]", waiting)
        self.assertIn("1 on it with 1 launches", waiting)
        # The waived import that came back is the one of twelve that the files could have shown. The shader is not: the
        # files had none to check. And how the run ended is not something Black lacked.
        self.assertIn("Met on the device: 12 things Black lacked, 1 of which", waiting)
        self.assertIn(":5 compat missing import user32.dll!GetScrollInfo tid=1", (self.state / "runs/006-device/gaps.txt").read_text())
        # The same plan allows the launches of one visit with entries still open, and no more.
        code, out = self.gate()
        self.assertEqual((code, "the visit under way, which has 2 of its 3 launches left" in out), (1, True))
        self.assertEqual(self.visit(*launch)[0], 0)
        # Not when the files are no longer the ones the card read.
        library = self.files / "steam_api64.dll"
        same = library.read_bytes()
        library.write_bytes(same.replace(b"Sleep", b"Bogus"))
        os.utime(library, (time.time() + 5, time.time() + 5))
        code, out = self.visit(*launch)
        self.assertEqual((code, "the game's files changed" in out), (1, True))
        library.write_bytes(same)
        os.utime(library, (time.time() + 9, time.time() + 9))
        self.assertEqual(self.visit(*launch)[0], 0)
        code, out = self.visit(*launch)
        self.assertEqual((code, "this plan had its 3 launches" in out), (1, True))
        # Three launches that met the same things met them once.
        self.assertIn("Met on the device: 12 things Black lacked, 1 of which", call("show", name="some-game", all=False)[1])
        # A command that never reaches the program is not a launch.
        (self.state / "plan.md").write_text("binary\nother questions\nbring back\n")
        for key in ("import Some Game.exe!Optional", "library *", "steam *", "d3d11 Create*", "d3d11 Draw*", "skipped *",
                    "refused CreateG*", "refused CreateC*", "refused D3D12 heap*", "refused D3D12 placed*", "shader *",
                    "stopped *", "import Some Game.exe > *"):
            self.decide("waive", key)
        self.assertEqual(self.gate()[0], 0)
        code, out = self.visit("echo", "no device", black=None)
        self.assertEqual((code, "not counted as a launch" in out), (1, True))
        # Its log stays where the tool wrote it, on no run. The tool says so to whoever brings it in from there.
        loose = next((self.state / "runs").glob("*-visit.log"))
        with self.assertRaises(SystemExit) as refused:
            self.gaps(loose, where="device")
        self.assertIn("on no run", str(refused.exception))
        self.assertEqual(self.gate()[0], 0)
        # Those waivers were made knowing what the run asks for: the same launch does not undo them. The one made
        # from the files alone was undone by the first launch, and stays as decided since.
        (self.state / "plan.md").write_text("binary\nthe questions of the third visit\nbring back\n")
        code, out = self.visit("cat", str(self.log), black=None)       # nobody names the Black: it is this checkout's
        self.assertEqual((code, "0 that had been closed, waived" in out), (0, True))
        self.assertIn("Met on the device: 12 things Black lacked, 1 of which", call("show", name="some-game", all=False)[1])
        # A waiver that knew Black said "no such function" is undone when Black answers zero in its place.
        worse = Path(self.folder.name) / "worse.log"
        worse.write_text(LOG.replace("Optional tid=1 ip=0x10 error=127 source=GetProcAddress", "Optional tid=1 ip=0x10 error=127 source=IAT"))
        self.assertIn("zero   back   import Some Game.exe!Optional", self.visit("cat", str(worse))[1])
        # The launch is everything after --, and without it there is none. Nor with a command that is not there.
        with self.assertRaises(SystemExit):
            game["main"](["visit", "some-game", "cat", str(self.log)])
        with self.assertRaises(SystemExit):
            self.visit("no-such-command-zz")
        # A strict launch ends at the import that the waiver knew Black answers with zero. It met the same thing.
        strict = Path(self.folder.name) / "strict.log"
        strict.write_text(LOG.replace("stopped: unhandled exception 0xc0000005 at 0x2074666f  [8, 2074666f]",
                                      "/data/games/Some Game/Some Game.exe: import user32.dll!GetScrollInfo from 0x20"))
        self.assertIn("0 that had been closed, waived", self.visit("cat", str(strict))[1])
        entry = next(gap for gap in json.loads((self.state / "gaps.json").read_text()) if gap["key"].endswith("> user32.dll!GetScrollInfo"))
        self.assertEqual((entry["state"], entry["answer"]), ("waived", "end"))
        self.assertEqual(list((self.state / "runs").glob("*-visit.log")), [])

    def test_a_plan_that_had_a_visit_opens_no_other_whatever_came_between(self):
        for launches, between in ((3, "a launch of another plan"), (3, "a log brought in under another plan"),
                                  (1, "a log brought in under it, then a launch of another plan")):
            with self.subTest(between):
                shutil.rmtree(self.state, ignore_errors=True)
                self.ready()
                plan, launch = self.state / "plan.md", ["cat", str(self.log)]
                first = plan.read_bytes()
                for _ in range(launches):
                    self.assertEqual(self.visit(*launch)[0], 0)
                other = Path(self.folder.name) / "other.log"
                other.write_text(LOG + "exit=0\n")
                if launches == 1:
                    self.gaps(other, where="device")
                for key in ("import Some Game.exe!Optional", "library *", "steam *", "d3d11 Create*", "d3d11 Draw*", "skipped *",
                            "refused CreateG*", "refused CreateC*", "refused D3D12 heap*", "refused D3D12 placed*", "shader *",
                            "stopped *", "import Some Game.exe > *"):
                    self.decide("waive", key)
                plan.write_text("binary\nthe questions of another plan\nbring back\n")
                if between == "a log brought in under another plan":
                    self.gaps(other, where="device")
                else:
                    self.assertEqual(self.visit(*launch)[0], 0)
                # The first plan, put back byte for byte, is not a new one: for the launch, the gate and the status alike.
                plan.write_bytes(first)
                before = (self.state / "runs.json").read_text()
                code, out = self.visit(*launch)
                self.assertEqual((code, "Launch" in out), (1, False))
                self.assertIn("this plan had its 3 launches" if launches == 3 else "is the plan of an earlier visit", out)
                self.assertEqual((self.state / "runs.json").read_text(), before)
                code, out = self.gate()
                self.assertEqual((code, "is the plan of an earlier visit" in out), (1, True))
                self.assertIn("## Next: before device", call("show", name="some-game", all=False)[1])
                # A plan nobody used yet opens the next visit.
                plan.write_text("binary\nthe questions of a third plan\nbring back\n")
                self.assertEqual(self.gate()[0], 0)
                self.assertIn("Launch 1 of 3 of this plan", self.visit(*launch)[1])

    def test_a_log_brought_in_spends_the_plan_and_opens_no_launch(self):
        self.ready()
        empty = Path(self.folder.name) / "empty.log"
        empty.write_text("")
        self.gaps(empty, where="device")
        code, out = self.visit("cat", str(self.log))
        self.assertEqual((code, "is the plan of the last visit" in out), (1, True))

    def test_a_visit_ends_with_a_log_brought_in_or_a_card_of_other_files(self):
        self.ready()
        self.assertEqual(self.visit("cat", str(self.log))[0], 0)
        other = Path(self.folder.name) / "other.log"
        other.write_text(LOG + "exit=0\n")
        self.gaps(other, where="device")
        code, out = self.visit("cat", str(self.log))
        self.assertEqual((code, "is the plan of the last visit" in out), (1, True))
        # A new card of other files: the launches that the plan had left were for the files the gate saw.
        (self.state / "plan.md").write_text("binary\nthe next questions\nbring back\n")
        for key in ("import Some Game.exe!Optional", "library *", "steam *", "d3d11 Create*", "d3d11 Draw*", "skipped *",
                    "refused CreateG*", "refused CreateC*", "refused D3D12 heap*", "refused D3D12 placed*", "shader *",
                    "stopped *", "import Some Game.exe > *"):
            self.decide("waive", key)
        self.assertEqual(self.visit("cat", str(self.log))[0], 0)
        (self.files / "steam_api64.dll").write_bytes(program(True, {"kernel32.dll": ["Sleep", "CreateFileW"]}, library=True))
        self.card()
        code, out = self.visit("cat", str(self.log))
        self.assertEqual((code, "the loader was not asked about these files" in out), (1, True))
        # No run is not a run on the device.
        with self.assertRaises(SystemExit):
            self.gaps(where="device", none="no device today")

    def test_a_launch_whose_output_is_cut_short_is_kept_whole(self):
        self.ready()
        slow = f"head -3 '{self.log}'; sleep 1; tail -n +4 '{self.log}'"
        line = f"'{sys.executable}' '{TOOLS / 'game'}' visit some-game --black '1f2e3d fast' -- sh -c \"{slow}\" | head -1"
        subprocess.run(["sh", "-c", line], capture_output=True, text=True, check=True)
        last = json.loads((self.state / "runs.json").read_text())[-1]
        self.assertEqual((last["where"], last["gate"]), ("device", True))
        self.assertEqual(Path(last["logs"][0]).read_text(), LOG)

    def test_two_launches_of_a_game_do_not_run_together(self):
        self.ready()
        line = [sys.executable, str(TOOLS / "game"), "visit", "some-game", "--black", "1f2e3d fast", "--"]
        first = subprocess.Popen([*line, "sh", "-c", f"sleep 2; cat '{self.log}'"], stdout=subprocess.PIPE, text=True)
        self.held("a launch")
        second = subprocess.run([*line, "cat", str(self.log)], capture_output=True, text=True)
        self.assertEqual((second.returncode, "a launch of some-game is running" in second.stderr), (1, True))
        self.assertIn("Launch 1 of 3 of this plan", first.communicate()[0])
        self.assertEqual(first.returncode, 0)

    def test_an_answer_is_asked_again_when_a_launch_came_and_went_meanwhile(self):
        self.ready()
        self.assertNotIn("is running", (self.state / "STATUS.md").read_text())      # the card held the game, and let go
        line = [sys.executable, str(TOOLS / "game"), "visit", "some-game", "--black", "1f2e3d fast", "--", "cat", str(self.log)]
        real, came = game["reasons"], []

        def slow(*given):
            why = real(*given)
            came.append(subprocess.run(line, capture_output=True, text=True).returncode if not came else None)
            return why
        for verb, options in (("gate", {"step": "device"}), ("show", {"all": False})):
            with self.subTest(verb), patch.dict(game[verb].__globals__, {"reasons": slow}):
                shutil.rmtree(self.state, ignore_errors=True)
                self.ready()
                came.clear()
                code, out = call(verb, name="some-game", **options)
                # The first look saw nothing against the device. The launch that came meanwhile used the plan.
                self.assertEqual((came[0], len(came)), (0, 2))
                self.assertIn("the visit under way, which has 2 of its 3 launches left", out)
                self.assertNotIn("nothing stops device", out)
                self.assertNotIn("may go ahead", out)

    def test_what_changes_while_a_launch_runs_does_not_change_what_it_was(self):
        self.ready()
        plan, go = self.state / "plan.md", Path(self.folder.name) / "go"
        first = plan.read_bytes()
        line = [sys.executable, str(TOOLS / "game"), "visit", "some-game", "--black", "1f2e3d fast", "--"]
        waits = f"cat '{self.log}'; while [ ! -e '{go}' ]; do sleep 0.05; done"
        running = subprocess.Popen([*line, "sh", "-c", waits], stdout=subprocess.PIPE, text=True)
        self.addCleanup(running.kill)
        self.held("a launch")
        # The gate and the status say that it runs, where they would have let the device go.
        code, out = self.gate()
        self.assertEqual((code, "a launch of some-game is running" in out), (1, True))
        self.assertIn("## Next: before device", call("show", name="some-game", all=False)[1])
        # No card is made meanwhile: the launch would pass for one of the files that card read.
        with self.assertRaises(SystemExit):
            self.card()
        # The plan written meanwhile is the next one. The launch is of the plan it was let in with.
        plan.write_text("binary\nthe questions of the next visit\nbring back\n")
        # An answer that began while the launch ran and ends after it is of the record after it, as one asked then.
        real, ended = game["reasons"], []

        def slow(*given):
            why = real(*given)
            if not ended:
                go.write_text("")
                ended.append(running.communicate()[0])
            return why
        with patch.dict(game["gate"].__globals__, {"reasons": slow}):
            code, out = self.gate()
        self.assertIn("Launch 1 of 3 of this plan", ended[0])
        self.assertEqual((code, "is running" in out, "entries are still open" in out), (1, False, True))
        # The plan that was written early does not lose the visit its launches: the gate says where its plan is kept.
        self.assertIn("the visit under way is of another plan, which has 2 of its 3 launches left", out)
        self.assertNotIn("is running", (self.state / "STATUS.md").read_text())
        last = json.loads((self.state / "runs.json").read_text())[-1]
        self.assertEqual(last["plan"], hashlib.sha256(first).hexdigest()[:16])
        self.assertEqual((self.state / f"runs/{last['run']:03}-device/plan.md").read_bytes(), first)
        plan.write_bytes(first)
        self.assertIn("the visit under way, which has 2 of its 3 launches left", self.gate()[1])
        self.assertIn("Launch 2 of 3 of this plan", self.visit("cat", str(self.log))[1])

    def test_done_needs_a_visit_and_proof_that_is_there(self):
        self.ready()
        folder = Path(self.folder.name)
        (folder / "a").mkdir()
        (folder / "a/menu.png").write_bytes(b"picture")
        (folder / "menu.png").write_bytes(b"another")
        (folder / "empty.png").write_bytes(b"")
        # Nothing is proven before the device ran the game, and a run there says which Black it was.
        with self.assertRaises(SystemExit):
            call("level", name="some-game", level=1, proof=[folder / "menu.png"], note=None, black=None)
        self.assertIn("no launch on the device that entered the program", self.gate("done")[1])
        with self.assertRaises(SystemExit):
            self.gaps(self.log, where="device", black=None)
        # Nor after a log in which Black never entered the program.
        empty = folder / "empty.log"
        empty.write_text("steamroid black=abc fps=0.000 frames=0 first_frame_ms=None closed=0 code=None\nexit=1\n")
        self.gaps(empty, where="device", black=None)
        with self.assertRaises(SystemExit):
            call("level", name="some-game", level=1, proof=[folder / "menu.png"], note=None, black=None)
        told = folder / "told.log"
        told.write_text(LOG + "steamroid black=Black-game · abc123+ fast fps=0.000 frames=0 first_frame_ms=None closed=0 code=None\n"
                        "exit=0\n")
        self.gaps(told, where="device", black=None)
        self.assertEqual(json.loads((self.state / "runs.json").read_text())[-1]["tree"], "Black-game · abc123+ fast")
        call("level", name="some-game", level=2, proof=[folder / "menu.png", folder / "a/menu.png"], note="menu", black=None)
        self.assertEqual(sorted(path.name for path in (self.state / "proof/2").iterdir()), ["01-menu.png", "02-menu.png"])
        out = self.gate("done")[1]
        self.assertIn("level 1 (starts) has no proof", out)
        self.assertNotIn("level 2", out)
        self.assertIn("level 0", call("show", name="some-game", all=False)[1].splitlines()[0])
        self.assertIn("no record that the other games still work", out)
        for proof in (Path("missing.png"), folder / "empty.png"):
            with self.assertRaises(SystemExit):
                call("level", name="some-game", level=3, proof=[proof], note=None, black=None)
        (self.state / "proof/2/01-menu.png").write_bytes(b"")
        self.assertIn("the proof of level 2 (picture) is gone or empty", self.gate("done")[1])
        (self.state / "proof/2/01-menu.png").write_bytes(b"another")
        # Another build of the game: what was proven was proven of the old one.
        (self.files / "Some Game.exe").write_bytes(program(True, {"kernel32.dll": ["Sleep"], "d3d11.dll": ["D3D11CreateDevice"]}))
        self.assertIn("the game's files changed since the card was made", self.gate("done")[1])
        self.assertIn("not the ones of the last card", self.card()[1])
        # The launches of the old build prove nothing of this one, its log is not a launch of this one, and one file
        # does not prove every level.
        report = call("show", name="some-game", all=False)[1]
        self.assertIn("level 0", report.splitlines()[0])
        self.assertNotIn("- Proven:", report)
        self.assertIn("levels were proven with other files of the game than the card's", report)
        with self.assertRaises(SystemExit):
            call("level", name="some-game", level=1, proof=[told], note=None, black="abc")
        with self.assertRaises(SystemExit):
            self.gaps(told, where="device", black=None)
        told.write_text(told.read_text() + "closed by the tool\n")
        self.gaps(told, where="device", black=None)
        with self.assertRaises(SystemExit):
            call("level", name="some-game", level=1, proof=[folder / "menu.png"], note=None, black="abc")
        # Nor does a launch that drew nothing prove that the game starts.
        with self.assertRaises(SystemExit):
            call("level", name="some-game", level=1, proof=[told], note=None, black="abc")
        drew = folder / "drew.log"
        drew.write_text(told.read_text().replace("frames=0", "frames=240"))
        call("level", name="some-game", level=1, proof=[drew], note=None, black="abc")
        self.assertIn("level 1 (starts)", call("show", name="some-game", all=False)[1].splitlines()[0])
        out = self.gate("done")[1]
        self.assertIn("level 2 (picture) was proven with other files", out)
        self.assertNotIn("level 1", out)
        self.assertIn("no run of these files without the device yet", out)

    def test_commands_at_the_same_time_lose_nothing(self):
        self.card()
        started = [subprocess.Popen([sys.executable, str(TOOLS / "game"), "gap", "some-game", "add", f"sound {n}", "--kind", "sound",
                                     "--why", "crackles"], stdout=subprocess.DEVNULL) for n in range(8)]
        self.assertEqual([child.wait() for child in started], [0] * 8)
        self.assertEqual(sum(gap["kind"] == "sound" for gap in json.loads((self.state / "gaps.json").read_text())), 8)

    def test_a_notice_that_nobody_reads_does_not_end_the_command(self):
        self.ready()
        with open(self.state.parent / ".locks/some-game", "a") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            line = [sys.executable, str(TOOLS / "game"), "gap", "some-game", "note", "import Some Game.exe > *", "--why", "seen"]
            waits = subprocess.Popen(line, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            waits.stderr.close()                    # the reader left, as with `2>&1 | head -1`
            time.sleep(1)
        self.assertEqual(waits.wait(), 0)
        self.assertIn("[note: seen]", call("show", name="some-game", all=True)[1])

    def test_status_gives_a_file_with_many_imports_left_as_one_line(self):
        self.card()
        for n in range(13):
            call("gap", name="some-game", action="add", key=f"import Big.dll > kernel32.dll!Call{n}", why="read", kind="import", where="files")
        short, whole = (call("show", name="some-game", all=all_)[1] for all_ in (False, True))
        self.assertIn("import Big.dll > *   (13 entries; --all lists each)", short)
        self.assertNotIn("Call7", short)
        self.assertIn("import Big.dll > kernel32.dll!Call7", whole)

    def test_the_command_line_takes_the_logs_before_or_after_the_place(self):
        self.card()
        for order in (["gaps", "some-game", str(self.log), "--where", "mac"], ["gaps", "some-game", "--where", "mac", str(self.log)]):
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(game["main"](order), 0)
            self.log.write_text(LOG + "exit=0\n")                    # another run
            self.assertIn("end of 20261224-101500-1.log: stopped: unhandled exception", out.getvalue())
        self.assertEqual(json.loads((self.state / "runs.json").read_text())[-1]["time"], "2026-12-24 10:15")
        with patch("sys.argv", ["game", "folder", "Other Game"]), contextlib.redirect_stdout(io.StringIO()) as out:
            game["main"]()
        self.assertEqual(out.getvalue().strip(), str(self.state.parent / "other-game"))


if __name__ == "__main__":
    unittest.main()

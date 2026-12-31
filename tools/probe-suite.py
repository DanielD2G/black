"""Run the same local PE inputs and exact return/error checks on both ARM64 platforms."""
import argparse
import concurrent.futures
import contextlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]

PROBES = {
    "normal": {
        "fast-registry": "0x2a",
        "fast-strstr": "0x2a",
        "fast-setjmp": "0x2a",
        "fast-sync": "0x2a",
        "fast-sync-time": "0x2a",
        "fast-sync-atomic": "0x2a",
        "fast-crt": "0x43525431",
        "fast-crt-strings": "0x5354524e",
        "fast-crt-fields": "0x464c4453",
        "fast-idle-poll": "0x49504f4c",
        "fast-crt-load": "0x43525431",
        "fast-crt-scale": "0x4d415448",
        "fast-crt-aligned": "0x414c474e",
        "fast-crt-heap": "0x43525438",
        "imports": "0x494d5054",
        "narrow-cpu": "0x33320001",
        "narrow-api": "0x33320002",
        "narrow-runtime": "0x33320003",
        "narrow-x87": "0x33320004",
        "narrow-calls": "0x33320005",
        "narrow-windows": "0x33320006",
        "narrow-start": "0x33320007",
        "narrow-start-old": "0x33320007",
        "narrow-universal": "0x33320008",
        "narrow-names": "0x33320010",
        "narrow-lists": "0x33320011",
        "narrow-memory": "0x33320012",
        "narrow-fibers": "0x33320013",
        "narrow-io": "0x33320014",
        "narrow-sockets": "0x33320015",
        "narrow-absent": "0x33320016",
        "narrow-slots": "0x464c5331",
        "narrow-apc": "0x41504346",
        "narrow-clock": "0x4e54434c",
        "narrow-absent-status": "0x41425354",
        "narrow-pool": "0x54570004",
        "narrow-wakes": "0x57414b45",
        "narrow-images": "0x4c494d31",
        "narrow-cpu-sets": "0x43505531",
        "narrow-thread-info": "0x54484931",
        "narrow-token": "0x544f4b31",
        "narrow-blob": "0x42494e31",
        "narrow-variant": "0x4f4c4541",
        "narrow-layouts": "0x484b4c31",
        "narrow-calendar": "0x5543414c",
        "narrow-trace": "0x41444d31",
        "narrow-status": "0x4d535431",
        "narrow-status-large": "0x4d535431",
        "narrow-blocks": "0x4c424c4b",
        "narrow-stacks": "0x5354434b",
        "narrow-objects": "0x4f424a53",
        "narrow-ddraw": "0xdd220708",
        "narrow-dshow": "0x44534857",
        "narrow-dsound": "0xdc",
        "narrow-wave": "0x617703",
        "narrow-xaudio": "0x58413252",
        "narrow-xaudio7": "0x58413237",
        "narrow-dynamic11": "0xd1a11c11",
        "narrow-churn11": "0xe0001000",
        "frame": "0x6302f898",
        "gdi": "0x47444931",
        "registry": "0x2a",
        "byte-sets": "0x42595445",
        "byte-length": "0x99bbf8",
        "segments": "0x534547",
        "crt-exit": "0xc7e01234",
        "crt-control": "0xc7215001",
        "crt-terminate": "0xc7215002",
        "crt-abort": "0x3",
        "crt-noreturn": "0xc0000417",
        "crt-ignored": "0xc0000409",
        "winhttp": "0x48545450",
        "winsock": "0x57534132",
        "winsock-host": "0x57534148",
        "wininet": "0x494e4554",
        "ldap": "0x4c444150",
        "cng": "0x434e4731",
        "crypt-binary": "0x42494e31",
        "crypt-aes": "0x41455331",
        "tokenize": "0x544f4b4e",
        "wsprintf": "0x57535052",
        "language": "0x4c414e47",
        "crt-values": "0x43525456",
        "optional-sdk": "0x53444b31",
        "file-metadata": "0x4d455431",
        "reg-values": "0x52454756",
        "administration": "0x41444d31",
        "diagnostics": "0x44424731",
        "power-info": "0x50575231",
        "power-numa": "0x617705",
        "automation": "0x4f4c4541",
        "com-context": "0x434f4d31",
        "desktop-api": "0x44534b31",
        "desktop-gdi": "0x47444935",
        "shell-files": "0x53484c31",
        "ime-context": "0x617706",
        "console-guest": "0x617707",
        "shift-logic": "0x2e29249a",
        "thread-read": "0x268000016345678",
        "mmx-packed": "0xcd22b90af90f7a4e",
        "mmx-convert": "0xfffc2f700007be81",
        "carry-stack": "0x43525931",
        "double-shift": "0x53484654",
        "x87-math": "0x2a",
        "vector-convert": "0x56454354",
        "xsave": "0x58534156",
        "stack-loop": "0x746a5a2920",
        "rep-large": "0x5245504c",
        "nls": "0x4e4c5331",
        "nls-number": "0x4e554d31",
        "cpu-sets": "0x43505531",
        "thread-info": "0x54484931",
        "calendar": "0x5543414c",
        "kernel-startup": "0x4b535441",
        "files-extended": "0x46455854",
        "baselib-loader": "0x424c4452",
        "crt-startup": "0x43525453",
        "ro-errors": "0x524f4552",
        "crt-streams": "0x63737472",
        "crt-position": "0x63706f73",
        "enter-frame": "0xf216c8c9",
        "leave-word": "0xf216c8c9",
        "thread-work-1": "0xbd3fcc14",
        "thread-work-2": "0xbd3fcc14",
        "thread-work-4": "0xbd3fcc14",
        "thread-work-8": "0xbd3fcc14",
        "thread-mixer": "0xbd3fcc14",
        "thread-exit": "0x0",
        "thread-atomic": "0x9c40",
        "thread-channel": "0x200400",
        "thread-code": "0x20100",
        "thread-deque": "0x51deca",
        "thread-jobs": "0x4a4f4253",
        "thread-conditions": "0x434f4e44",
        "thread-wakes": "0x57414b45",
        "thread-yield": "0x5949454c",
        "thread-scaling-1": "0x2e29249a",
        "thread-scaling-2": "0x2e29249a",
        "thread-scaling-4": "0x2e29249a",
        "gdistretch": "0x47444933",
        "gdiregion": "0x47444934",
        "crt-files": "0x63726673",
        "exception-filter": "0x53454846",
        "unwind": "0x554e5744",
        "unwind-ntdll": "0x554e5744",
        "import-reload": "0x2a",
        "import-tail": "0x2a",
        "unwind-callback": "0x2a",
        "seh-search": "0x2a",
        "gnu-throw": "0x2a",
        "seh-module": "0x2a",
        "unwind-ex-handler": "0x55455831",
        "unwind-ex-badrecord": "0x55455831",
        "unwind-ex-history": "0x55455831",
        "unwind-ex-badtarget": "0x55455831",
        "unwind-ex": "0x55455831",
        "unwind-ex-record": "0x55455831",
        "unwind-ex-ntdll": "0x55455831",
        "unwind-ex-jump": "0x5545584a",
        "media-startup": "0x4d465331",
        "audio-codecs": "0x41434d31",
        "gaming-input": "0x57474931",
        "device-config": "0x43464731",
        "audio-tasks": "0x41565254",
        "audio-endpoint": "0x4d4d4431",
        "hid-detail": "0x617704",
        "wave-play": "0x617702",
        "wave-render": "0x617703",
        "wave-input": "0x617701",
        "tempfiles": "0x66696c65",
        "crypt-hash": "0x48415348",
        "flags-math": "0x464d3634",
        "popcnt": "0x1ffa6",
        "scan": "0x5343414e",
        "printf-text": "0x54585434",
        "printf": "0x43525447",
        "collate": "0x434f4c4c",
        "decimal": "0x44454331",
        "strftime": "0x53544654",
        "global": "0x2a",
        "private-heap": "0x48454150",
        "heap-stress": "0x48535452",
        "commit": "0x434f4d54",
        "memory-status": "0x4d535431",
        "large-blocks": "0x4c424c4b",
        "stacks": "0x5354434b",
        "many-objects": "0x4f424a53",
        "iocp-race": "0x494f4352",
        "iocp-apc": "0x494f4150",
        "rotate": "0x53574150",
        "waiters": "0x5142000e",
        "exception4-load": "0x2a",
        "exception4-vector": "0x46483401",
        "exception4": "0x46483401",
        "exception4-terminate": "0x3",
        "backtrace": "0x42545243",
        "job-objects": "0x4a4f4231",
        "child-refused": "0x43484c44",
        "fiber-slots": "0x464c5331",
        "pool-timers": "0x54504d52",
        "legacy-pool": "0x4c504f4c",
        "thread-group": "0x47525031",
        "extended-memory": "0x4d454d32",
        "file-apc": "0x41504346",
        "poolwait": "0x54570004",
        "pool-exit": "0x54580002",
        "semaphores": "0x9000",
        "semaphores-sparse": "0x9000",
        "lock-views": "0x2bf20",
        "pop-return": "0x3b5b3060",
        "pop-return-repeat": "0x2cef901b",
        "pop-return-sparse": "0x7af1f79b",
        "ring-update": "0x5ad69f0",
        "ring-update-main": "0x5ad69f0",
        "ring-update-split": "0x5ad69f0",
        "ring-interleaved-main": "0x4f20c700",
        "ring-interleaved": "0x4f20c700",
        "ring-interleaved-split": "0x4f20c700",
        "ring-preload-main": "0x4fd19afe",
        "ring-preload": "0x4fd19afe",
        "ring-preload-split": "0x4fd19afe",
        "ring-stream-main": "0x4604c6cf",
        "ring-stream": "0x4604c6cf",
        "scalar-chain": "0x4a087c0e",
        "scalar-chain-indexed": "0x491cd9de",
        "scalar-chain-staggered": "0x4a0e524c",
        "scalar-feedback": "0xc921854d",
        "scalar-feedback-indexed": "0xc874f53e",
        "scalar-compare": "0x4891c0e8",
        "scalar-compare-double": "0x1cfde",
        "scalar-compare-memory": "0x4891c0e8",
        "scalar-compare-vex": "0x4891c0e8",
        "ring-counters-main": "0xe8c397af",
        "ring-counters-scalar-main": "0xbf365afb",
        "ring-counters-stream-main": "0xea1671cf",
        "ring-counters": "0xe8c397af",
        "ring-counters-scalar": "0xbf365afb",
        "ring-counters-stream": "0xea1671cf",
        "ring-counters-split": "0xe8c397af",
        "ring-counters-scalar-split": "0xbf365afb",
        "ring-counters-stream-split": "0xea1671cf",
        "ring-stream-split": "0x4604c6cf",
        "vector-fill-main": "0x7b4d3500",
        "vector-fill": "0x7b4d3500",
        "vector-pitch-main": "0x7b4d3500",
        "vector-pitch": "0x7b4d3500",
        "vector-pitch-wide": "0x7b4d3500",
        "predictor": "0xd1451b8c",
        "predictor-bits": "0x798aea02",
        "predictor-conditions": "0x9ed3e4ca",
        "stereo-write": "0x4803f632",
        "stereo-write-sparse": "0x4803f632",
        "import-static": "0x494d5054",
        "import-section": "0x43524954",
        "import-dynamic": "0x494d5054",
        "import-flush": "0x464c5553",
        "timers": "0x54494d45",
        "alertable": "0x415043d2",
        "timer-apc": "0x54415043",
        "threadpool": "0x54500022",
        "winrt": "0x2a",
        "api-contracts": "0x41504943",
        "vectored": "0x56454834",
        "breakpoints": "0x494e5433",
        "sync-killed": "0x57414b45",
        "user32-bounds": "0x55334244",
        "cursor-warp": "0x43575250",
        "raw-mouse": "0x524d5345",
        "audio-loopback": "0x617719",
        "d3d9": "0xd3090708",
        "dshow": "0x44534857",
        "wgl": "0x474c2201",
        "ddraw": "0xdd220708",
        "mf": "0x4d4601",
        "mf-stream": "0x4d465301",
        "mf-two": "0x4d465302",
        "xaudio": "0x58413239",
        "xaudio-render": "0x58413252",
        "xaudio7": "0x58413237",
        "dinput-com": "0x4449434f",
        "dsound": "0xdc",
        "vkguest": "0x564b0220",
        "ole-guid": "0x617501",
        "clipboard": "0x617502",
        "pathenv": "0x617701",
        "reg-enum": "0x617601",
        "gdibits": "0x47444932",
        "baselib": "0x42410200",
        "x87": "0xf3bcb34f7129e6a8",
        "fxsave": "0x46585356",
        "jitset": "0x12000",
        "jitset-pressure": "0x30060",
        "lanes": "0x449addc0",
        "cmp-bytes": "0x18aada",
        "cmp-bytes-sparse": "0x18aada",
        "cmp-bytes-span": "0x186813",
        "walk-bytes": "0xada0ee0",
        "decode-bytes": "0xc7680000",
        "decode-bytes-sparse": "0xc7680000",
        "gpr-tables": "0x95cf8f0f",
        "rmw-stack": "0xc6c3104235cd3c00",
        "rmw-sparse": "0xc6c3104235cd3c00",
        "bits": "0x9c9018ce",
        "import-ctype": "0xc001400",
        "ctype-masks": "0x20200",
        "crt-private": "0x1cc",
        "import-aligned": "0x7f397800",
        "pcm-filter": "0xaaa0cf3a",
        "pcm-filter-sparse": "0xaaa0cf3a",
        "pcm-filter-split": "0xaaa0cf3a",
        "scalar-pointer": "0x48dbba00",
        "scalar-pointer-long": "0x48dbba00",
        "scalar-pointer-filter": "0x49dd16de",
        "scalar-pointer-triple": "0x47f42400",
        "scalar-pointer-inverse": "0x47f42400",
        "scalar-pair": "0x48371b00",
        "scalar-level": "0x48fd9c0a",
        "scalar-bank": "0x479c9c94",
        "scalar-bank-weights": "0x479c9c94",
        "relative-alternate": "0x3000000",
        "relative-mixed": "0x3000000",
        "relative-signed": "0x3000000",
        "relative-sparse": "0x3000000",
        "relative-fixed": "0x4c00000",
        "relative-control": "0x3000000",
        "branch-pairs-back": "0xa2e00028",
        "branch-pairs-fixed": "0x28",
        "branch-pairs-short": "0xa2e00028",
        "branch-pairs-rare": "0xe0800028",
        "branch-pairs-random": "0x608982ca",
        "branch-pairs-quarter": "0x8ca262f0",
        "branch-pairs-wide": "0x608982ca",
        "branch-pairs-signed": "0x9de1232b",
        "branch-pairs-alternate": "0xa2e00028",
        "branch-pairs-conflict": "0xa2e00028",
        "scalar-zeros-main": "0x49700000",
        "scalar-zeros-copies": "0x48f00000",
        "scalar-zeros-double": "0x411e0000",
        "scalar-zeros-pair": "0x49c30000",
        "scalar-zeros-memory": "0x4995ffff",
        "scalar-zeros-packed": "0x48f00000",
        "step-chain-index": "0xc95ec36",
        "step-chain-carry": "0xf71211ea",
        "step-chain-repeat": "0xf395ec36",
        "step-chain-control": "0xc95ec36",
        "step-compare-index": "0x7f7f1531",
        "step-compare-direct": "0x7f7f1531",
        "step-compare-wide": "0x7f7f1531",
        "step-compare-dec": "0x7f7f1531",
        "step-compare-dec64": "0x7f7f1531",
        "step-compare-sparse": "0x7f7f1531",
        "step-compare-body": "0x7f5f1531",
        "step-compare-split": "0x7f7f1531",
        "step-compare-control": "0x7f7f1531",
        "signed-index-main": "0x1800000",
        "signed-index-fixed": "0x3000000",
        "signed-index-random": "0x17ffae8",
        "signed-index-negative": "0x1800000",
        "signed-index-extend": "0x1800000",
        "signed-index-small": "0x1800000",
        "signed-index-control": "0x1800000",
        "packed-load": "0x473728ae",
        "packed-load-sparse": "0x473728ae",
        "gated-sse": "0x48cef284",
        "filter-sse": "0xcbc30914",
        "mix-sse": "0x69c61c10",
        "scalar-cascade": "0x5e3ec4e9",
        "longjump": "0x4a554d50",
        "longjump-repeat": "0x4a554d50",
        "imported": "0x92174819",
        "maskmov": "0x4d41534b",
        "threads": "0x2a",
        "library-images": "0x4c494d31",
        "modules": "0x4d4f4431",
        "nt-memory": "0x4e544d45",
        "nt-clock": "0x4e54434c",
        "absent-status": "0x41425354",
        "fail-fast": "0xc0000602",
        "late-missing": "0x126",
        "narrow-late-missing": "0x126",
        "cpp-sync": "0x51cc14",
        "statics": "0x57a71c5",
        "statics-refused": "0xc0000142",
        "narrow-fail-fast": "0xe0001234",
        "fail-fast-record": "0xe0001234",
        "user-input": "0x55494e50",
        "token-info": "0x544f4b31",
        "map-name": "0x4d415031",
        "map-pages": "0x50414745",
        "fixed-high": "0x48494748",
        "space": "0x53504143",
        "guest-map": "0x4d415036",
        "dxgi-debug": "0x44424731",
        "kbd-reg": "0x4b5201",
        "kbd-layout": "0x484b4c31",
        "keyboard-event": "0x4b455645",
        "dead-keys": "0x4b455944",
        "clear": "0x407e",
        "bgra": "0x407e",
        "state11": "0x44313153",
        "rasterstate11": "0x52533131",
        "shaderbuffer11": "0xb0110003",
        "depth11": "0xd1102000",
        "depth11-state": "0xd1103000",
        "depth11-sample": "0xd1106000",
        "depth11-d16": "0xd1106000",
        "depth11-d24": "0xd1106000",
        "depth11-d32": "0xd1106000",
        "depth11-cube": "0xcd111000",
        "depth11-msaa": "0x1000",
        "stencil11": "0xd1109000",
        "stencil11-d24": "0xd1109000",
        "attachment11": "0xa1108000",
        "hdr11": "0xf16b1200",
        "mrt11": "0xd1144000",
        "skin11": "0x5c105110",
        "colors11": "0xc0105110",
        "patch11": "0x5110ca11",
        "indirect11": "0xd311a260",
        "late11": "0x1a7e1100",
        "reclear11": "0xff00ff00",
        "faded11": "0xfaded110",
        "pixelstore11": "0x1000",
        "bufferread11": "0x1000",
        "atomic11": "0x1000",
        "attachment11-reuse": "0xa1110000",
        "blend11": "0x424c4431",
        "query11": "0x51313154",
        "vertexid11": "0xd1111000",
        "dynamic11": "0xd1a11c11",
        "dynamic11-overwrite": "0xd1a11c11",
        "instance11": "0x1000",
        "instance11-step3": "0x1000",
        "compute11": "0x4d00",
        "storage11": "0x570a8000",
        "topology11": "0x70901000",
        "heapbudget12": "0x12000800",
        "heapreuse12": "0x12030600",
        "heapmaps12": "0x12040008",
        "heapspans12": "0x12100800",
        "kernel11": "0xcc110300",
        "resourceviews12": "0x1204a11a",
        "half12": "0x1616f16",
        "aliasbytes12": "0x1204a11b",
        "residentimages12": "0x4e512a1b",
        "largepages12": "0x1204a11c",
        "volumewindows12": "0x1204a11d",
        "layeredviews12": "0x1204a11e",
        "visibility12": "0xcc12480",
        "overlap12": "0xcc12480",
        "gpu-indirect12": "0xcc12480",
        "bundle12": "0xcc12480",
        "compound12": "0xcc12480",
        "dispatch-indirect12": "0xc0121000",
        "regions12": "0xc0f12030",
        "commands12": "0xc0120007",
        "device-api12": "0xc0001000",
        "compute12": "0xc0001000",
        "compute12-queue": "0xc0001000",
        "compute12-clear": "0xc0002000",
        "compute12-partial": "0xc0002000",
        "array11": "0xc000",
        "array11implicit": "0xc000",
        "churn11": "0xe0001000",
        "switch11": "0xe0001000",
        "sample12-empty": "0xe0001000",
        "position11": "0x6000",
        "unused11": "0x6000",
        "omitted11": "0x6000",
        "rasterdraw11": "0x6000",
        "scissor11": "0x6000",
        "constant11": "0x6000",
        "uniform-extent11": "0xd3110037",
        "triangle": "0x6000",
        "dot_ps": "0x6000",
        "float_ps": "0x6000",
        "mask_ps": "0x6000",
        "indexed_ps": "0x6000",
        "indexed_branch_ps": "0x6000",
        "scan_weight_ps": "0x6000",
        "scan_model5_ps": "0x6000",
        "table_ps": "0x6000",
        "flow_ps": "0x6000",
        "endless_ps": "0x6000",
        "nested_sample_ps": "0x6000",
        "slots_ps": "0x6000",
        "derivative11": "0x1000",
        "face11": "0x2000",
        "search11": "0x1000",
        "edge-walk11": "0x3000",
        "fetch_ps": "0x1000",
        "fetch_views_ps": "0x5000",
        "material": "0x3000",
        "varying11": "0x3000",
        "layout11-half": "0x4d495053",
        "layout11-normalized": "0x4d495053",
        "layout11-extra": "0x4d495053",
        "resinfo11": "0x52531109",
        "mips11": "0x4d495053",
        "samplemodes11": "0x534d1106",
        "volume11": "0x564f4c31",
        "volume11-r8": "0x564f4c31",
        "volume11-srgb": "0x564f4c31",
        "stage11": "0x53544731",
        "formats11": "0x464d5431",
        "blankmips11-bc1": "0xd11c01b5",
        "blankmips11": "0xd11c01b5",
        "large-mips11": "0xd110000e",
        "copy11": "0x407e",
        "copy11-bgra": "0x407e",
        "copycube": "0x43554245",
        "cube11": "0x43554245",
        "samplecube": "0x6000",
        "recycle11": "0x52454359",
        "geometry11": "0x4000",
        "structured11": "0x1000",
        "indexed": "0x4800",
        "clear12": "0x3c3f",
        "ones12": "0x12000111",
        "passclears12": "0x9a55c1ea",
        "passread12": "0x2000",
        "longpasses12": "0x12001000",
        "longpasses12-256": "0x12001000",
        "longpasses12-128": "0x12001000",
        "passuav12": "0x12001800",
        "shortlists12": "0x510a7030",
        "lists12": "0x3c3f",
        "frames12": "0xf120003c",
        "names12": "0x12004e41",
        "passqueue12": "0x12000004",
        "queue12": "0xf1200e12",
        "queue12-exit": "0x7e12",
        "creations12": "0xc7ea00a0",
        "loader12": "0x10ad0100",
        "copies12": "0xc0b1e5f0",
        "copies12-small": "0xc0b1e5f0",
        "storedraw12": "0x5d0a1200",
        "writable12": "0x3817ab3c",
        "indirect12-indexed": "0x9000",
        "indirect12-draw": "0x9000",
        "indirect12": "0x1d120003",
        "query12": "0x51313254",
        "query12-begin": "0x6",
        "query12-resolve": "0x6",
        "query12-ticks": "0x51313243",
        "query12-async": "0x51313243",
        "descriptor-copy12": "0xb5120003",
        "tableheaps12": "0x12340004",
        "buffersrv12": "0xb5120003",
        "memory12-high": "0x4d454d31",
        "memory12": "0x4d454d31",
        "tokens12": "0x51120010",
        "states12": "0x51201000",
        "waits12": "0x51201001",
        "queries12": "0x51201004",
        "attach12": "0x51201002",
        "copyregions12": "0x51201003",
        "passaccess12": "0x51201005",
        "dual12": "0x51201006",
        "streams12": "0x51201007",
        "streams12-grow": "0x51201007",
        "heaps12": "0x51201008",
        "offsets12": "0x51201009",
        "groups12": "0x5120100a",
        "groups12-embedded": "0x5120100a",
        "fills12": "0x5120100b",
        "placedfills12": "0x5120000f",
        "custom12": "0x5120100c",
        "placedsamples12": "0x5120100d",
        "arguments12": "0x5120100e",
        "depthlayers12": "0x5120100f",
        "skipped12": "0x51201010",
        "unequal12": "0x51201011",
        "castviews12": "0x51201012",
        "windows12": "0x51201013",
        "resolve12": "0x51201014",
        "eight12": "0x812",
        "nullviews12": "0xabc",
        "logic12": "0x1061c",
        "layers12": "0x51201015",
        "position12": "0x51201016",
        "manybuffers12": "0x51201016",
        "blocks12": "0x51201017",
        "finite12": "0x51201018",
        "limits12": "0x51201019",
        "kept12": "0x5120101a",
        "formats12": "0x5120101b",
        "poolends12": "0x5120101c",
        "badresolve12": "0x5120101d",
        "gsr12": "0x51201021",
        "gsr12-moving": "0x51201021",
        "gsr12-fsr": "0x51201021",
        "late12": "0x51201020",
        "late12-logging": "0x51201020",
        "late12-bundle": "0x51201020",
        "late12-vertices": "0x51201020",
        "late12-query": "0x51201020",
        "late12-count": "0x51201020",
        "late12-indirect": "0x51201020",
        "lineclears12": "0x5120101e",
        "rg16_mips12": "0x12001555",
        "mips12": "0x12015540",
        "volume_r8_12-uav": "0x12010000",
        "volume_r8_12": "0x12010000",
        "samplevolume_r8_12": "0x3d131000",
        "volume12": "0x12008000",
        "line12": "0x1d120600",
        "samplevolume12": "0x3d121000",
        "sampleline12": "0x1d131000",
        "sampleline12-grad": "0x1d131000",
        "miparray12-rgba32f": "0x132095a0",
        "miparray12-rgba32u": "0x133095a0",
        "miparray12-rgba32i": "0x134095a0",
        "mip12-rgba16": "0x120aa800",
        "miparray12-rgba16": "0x1204aad0",
        "miparray12": "0x120095a0",
        "miparray12-copy": "0x120095a0",
        "mip12-rg32": "0x12167fa6",
        "mip12-rg32-copy": "0x12167fa6",
        "mip12-r32": "0x120b3fd3",
        "mip12-rg32-clear": "0x12167fa6",
        "mip12-r32-clear": "0x120b3fd3",
        "samplemip32_12": "0x3d161000",
        "mip12-typeless-clear": "0x1202a26f",
        "mip12-typeless-copy": "0x1202a26f",
        "samplemip39_12": "0x3d271000",
        "array12": "0xa12c2000",
        "resources12": "0xd3120100",
        "placed12": "0x12002000",
        "placed12-simultaneous": "0x12002000",
        "sample12-static": "0xe0001000",
        "r8_12": "0x8a101000",
        "rg8_12": "0x8a201000",
        "rg16_12": "0x16221000",
        "rg16_12-typed": "0x16211000",
        "r8_12-simultaneous": "0x8a101000",
        "rg8_12-simultaneous": "0x8a201000",
        "bc1_12-empty": "0xbc101000",
        "bc1_12": "0xbc101000",
        "bc4_12": "0xbc401000",
        "bc7_12": "0xbc701000",
        "bc7_12-mip": "0xbc701000",
        "sample12-heap": "0xe0001000",
        "sample12-cbv": "0xe0001000",
        "cbv66": "0xe0001000",
        "sample66": "0xe0001000",
        "indexed66": "0xe0001000",
        "sample12-mixed": "0xe0001000",
        "sample12-passes": "0xe0008000",
        "effect12": "0xef00c000",
        "effect12-strides": "0xef00c000",
        "sample12-filter": "0xe0008000",
        "sample12-root-cbv": "0xe0001000",
        "sample12-root-values": "0xe0001000",
        "surfaces12": "0x53555246",
        "roots": "0x52545330",
        # The table reaches past its heap, but no shader reads it.
        "roots-oob": "0x52545330",
        "instance12": "0x9000",
        # Direct3D 12 reads zero past the end of a vertex view and still draws.
        "instance12-oob": "0x9000",
        "instance12-step2-oob": "0x9000",
        "triangle12-oob": "0x9000",
        "ia12-oob": "0x9000",
        "instance12-step2": "0x9000",
        "instance12-step0": "0x9000",
        "linelist12": "0xd12c1000",
        "triangle12": "0x9000",
        "blend12": "0x9000",
        "mrt12": "0xd1244000",
        "mrt12-cache": "0xd1244000",
        "mrt12-blend": "0xd1244000",
        "mrt12-wide": "0xd1244000",
        "mrt12-mixed": "0xd1244000",
        "depth12": "0xd1201000",
        "deptharray12-place": "0xda120800",
        "colorarray12-place": "0xca12010d",
        "colorarray12": "0xca124000",
        "colorarray12-copy": "0xca124000",
        "colorarray12-uav": "0xca124000",
        "colorarray12-zero": "0xca124000",
        "colorarray12-columns": "0xca124000",
        "colorarray12-solid": "0xca124000",
        "colorarray12-mixed": "0xca124000",
        "colorarray12-uav-copy": "0xca124000",
        "volume-hdr12-partial": "0x3d140005",
        "volume-hdr12-place": "0x3d140040",
        "volume-hdr12": "0x3d140005",
        "samplevolume-hdr12": "0x3d151000",
        "volume-rg16-12": "0x3d140005",
        "volume-rg16-12-place": "0x3d140040",
        "samplevolume-rg16-12": "0x3d151000",
        "volume-r16-12": "0x3d140005",
        "volume-rgba16-12": "0x3d140005",
        "volume-r32-12": "0x3d140005",
        "volume-rg32-12": "0x3d140005",
        "volume-rgba32-12": "0x3d140005",
        "deptharray12": "0xda128000",
        "deptharray12-transfer": "0xda148000",
        "deptharray12-rewrite": "0xda148000",
        "planes12": "0x504c3132",
        "stencil12": "0x57e2c112",
        "vertex12-10": "0xd12b1000",
        "vertex12-16": "0xd12a1000",
        "depth12-only": "0xd1291000",
        "depth12-clamp": "0xd1291000",
        "tiles12-read": "0xe0008000",
        "depth12-msaa4": "0xd1201000",
        "depth12-stencil": "0xd1281000",
        "depth12-stencil-split": "0xd1281000",
        "depth12-variant": "0xd1201000",
        "depth12-s8": "0xd1241000",
        "depth12-s8-split": "0xd1241000",
        "depth12-s8-read": "0xd1251000",
        "depth12-window": "0xd1251000",
        "depth12-s8-clear": "0xd1241000",
        "renderpass12": "0x52501000",
        "immediate12": "0x57424931",
        "device5": "0xd1250005",
        "hdr12": "0xf1600c00",
        "hdr12-msaa4": "0xf1600c00",
        "samples12": "0x5a3d1e50",
        "samples12-tiles": "0x5a3d1e50",
        "hdr12-packed": "0xf1600c00",
        "hdr12-unorm16": "0xf1600c00",
        "hdr12-rgba16-uav": "0xf1600c00",
        "hdr12-r32-uav": "0xf1600c00",
        "hdr12-rg32-uav": "0xf160fd20",
        "hdr12-rgba32-uav": "0xf160fd20",
        "hdr12-rgba16-unorm": "0xf1600c00",
        "hdr12-r16": "0xf1600c00",
        "hdr12-rg8": "0xf1600c00",
        "hdr12-rg16": "0xf1600c00",
        "hdr12-rgb10": "0xf1600c00",
        "depth12-sample": "0xd1231000",
        "depth12-read": "0xd1211000",
        "depth12-output": "0xd1221000",
        "views12": "0xcb140040",
        "views12-skew": "0xcb140040",
        "views12-root": "0xcb140040",
        "views12-upload": "0xcb140040",
        "views12-short": "0xcb140040",
        "views12-short-local": "0xcb140040",
        "csheap12": "0xc5662800",
        "csheap12-linear-half": "0xc5412800",
        "fullheaps12": "0xc5662800",
        "csheap12-sample": "0xc5662800",
        "csheap12-sample-lod": "0xc5662800",
        "csheap12-pair": "0xc5412800",
        "csheap12-extent": "0xc5662800",
        "csheap12-static": "0xc5662800",
        "csheap12-static60": "0xc5662800",
        "csheap12-space": "0xc5412800",
        "csheap12-group": "0xc5662800",
        "csheap12-branch": "0xc5662800",
        "csheap12-sample-flag": "0x4",
        "csheap12-scalar": "0xc5412800",
        "replay12": "0x52179966",
        "packets12": "0x9ac7e712",
        "packets12-threads": "0x9ac7e712",
        "ended12": "0xe2ded012",
        "mix12": "0x1230abf5",
        "mix12-threads": "0x121fb3c9",
        # The general form takes a view whose format is not the one of the shader.
        "csheap12-scalar-mismatch": "0xc5662800",
        "csheap12-pair-mismatch": "0xc5412800",
        "raw12-million": "0xd1121000",
        "raw12-heap": "0xd1121000",
        "samples12-heap": "0x5a3d1e50",
        "images12": "0x494d4731",
        "images12-null": "0x494d4731",
        "raw12-fold": "0xd1121000",
        "raw12-uint": "0xd1121000",
        "raw12-vertex": "0xd1121000",
        "raw12-distinct": "0xd1121000",
        "raw12-lod": "0xd1121000",
        "raw12": "0xd1121000",
        "raw12-void": "0xd1121000",
        "raw12-struct": "0xd1121000",
        "raw12-indirect": "0xd1121000",
        "raw12-root": "0xd1121000",
        "raw12-default": "0xd1121000",
        "raw12-default-root": "0xd1121000",
        "raw12-default-struct": "0xd1121000",
        "registers12": "0x9000",
        "sparse12": "0x9000",
        "registers66": "0x9000",
        "triangle66": "0x9000",
        "uploadpages12": "0x5ca70041",
        "alpha66": "0xa8121000",
        "alpha12": "0xa8121000",
        "screen66": "0x9000",
        "gradients66": "0x9000",
        "cutout66": "0x9000",
        "cast66": "0x9000",
        "cast66-oob": "0x9000",
        "select66": "0x9000",
        "math66": "0x9000",
        "angles66": "0x9000",
        "half66": "0x9000",
        "loops66": "0x9000",
        "table66": "0x9000",
        # Programs with an error that only the debug layer reports: resource states that no
        # barrier set, descriptors of another kind or outside the heap. Windows runs them, so
        # they must finish and leave everything that Direct3D does define as it says.
        "compute12-state": "0xc0001000",
        "sample12-state": "0xe0001000",
        "memory12-state": "0x4d454d31",
        "rg16_mips12-state": "0x12001555",
        "ia12-state": "0x9000",
        "ia12-partial": "0x9000",
        "csheap12-alignment": "0xc5662800",
        "csheap12-offset": "0xc5662800",
        "csheap12-index": "0xc5662800",
        "csheap12-sample-index": "0xc5662800",
        "csheap12-view": "0xc5662800",
        "samplevolume12-dim": "0x3d121000",
        "sampleline12-shader": "0x1d131000",
        "sampleline12-view": "0x1d131000",
        "ia12-r16": "0x9000",
        "ia12-r32": "0x9000",
        "fence-wait": "0x464e4345",
        "fence-event": "0xfe12e7",
        "heap-early": "0x4ea76000",
        "features12": "0x2a",
        "layout12": "0x2a",
        "adapter": "0x44584749",
        "adapter-info": "0x504349",
        "modes": "0x30de5",
        "device-poll": "0x4000",
        "pad": "0x58490000",
        "iocp": "0x494f4350",
        "sync": "0x2a",
    },
    # As launchers run games: what Black lacks is refused or skipped, and the program goes on.
    "survey": {
        "depthviews12": "0xd5120017",
        "refuse11": "0x4ef05e00",
        "refuse12": "0x4ef05e12",
        "lost12": "0x4ef10512",
        "lost12-peer": "0x4ef10512",
        "topology11-points": "0x70901000",
    },
    "offscreen-survey": {
        "lost12-chain": "0x4ef10512",
        "lost12-chain-peer": "0x4ef10512",
    },
    "offscreen": {
        "draws11-image": "0xc7ab957c",
        "dxgi-api12": "0x2a",
        "present11": "0x708",
        "presentquery11": "0x708",
        "presentshort11": "0x4",
        "queryburst11": "0x4",
        "present11modern": "0x708",
        "wait11": "0x8",
        "sampleback11": "0x8",
        "depth11-only": "0xd1124000",
        "depth11-sv": "0xd1124000",
        "attachment11-swap": "0xa1101000",
        "inflight11": "0x1f111f11",
        "inflight11-burst": "0x1f111f11",
        "loan11": "0x10a11011",
        "narrow-loan11": "0x10a11011",
        "recreate11": "0x4ec4ea7e",
        "resize11": "0x7e512e11",
        "untouched11": "0xb1a4c11",
        "chain11": "0xc4a1b011",
        "order12": "0xde12",
        "again12": "0xa9a10004",
        "blank12": "0xb1a00004",
        "blank12-open": "0xb1a00004",
        "latency12": "0x12000080",
        "resize12": "0x7e512e12",
        "resize12-queue": "0x7e512e12",
        "prime11": "0x5052494d",
        "passes11": "0x50415353",
        "passes11-sprites": "0x50415353",
        "timers11": "0x54494d45",
        "ways11": "0x57415953",
        "surfaces12swap": "0x53555246",
        "render12-draw": "0x11c00",
        "render12-repeat": "0x11c00",
        "render12-state": "0x11c00",
        "textured12": "0xd1300008",
        "textured12-grid": "0xd1300008",
        "textured12-large": "0xd1300008",
        "geometry12-blank": "0x9000",
        "geometry12-large": "0x9000",
        "tiles12-scope": "0xd1201000",
        "tiles12-input": "0xd1201000",
        "tiles12-copy": "0xd1201000",
        "tiles12-stencil": "0xd1281000",
        "tiles12-resolve": "0xd1201000",
        "tiles12-read-lab": "0xd1400008",
        "flight12-lab": "0xd1400040",
        "thread12-lab": "0xd14000f8",
        "passes12-lab": "0xd1400008",
        "filter12-lab": "0xd1400008",
        "filter12-split": "0xd1400008",
        "filter12-regions": "0xd1400008",
        "readback12": "0xd1500001",
        "readback12-mapped": "0xd1500001",
        "readback12-back": "0xd1500001",
        "readback12-cpu": "0xd1500001",
        "present12": "0xd1200708",
        "apis12": "0xa9150b07",
        "tables12": "0x123407d0",
        "tables12-ranges": "0x123407d0",
        "tables12-array": "0x123407d0",
        "tables12-threads": "0x123407d0",
        "tables12-many": "0x123407d0",
        "tables12-raw": "0x123407d0",
        "tables12-time": "0x123407d0",
        "threads12": "0x1234005a",
        "threads12-looks": "0x1234005a",
        "passes12": "0x50415312",
        "present4": "0xd1200708",
        "presentbgra": "0xd1200708",
        "swapbgra12": "0xb6121000",
        "swapbgra12-d24": "0xb6121000",
        "swapbgra12-d16": "0xb6121000",
        "swapbgra12-early": "0xb6121000",
    },
    # The same scenes with every draw that qualifies laying down its depth first.
    "offscreen-prime": {
        "draws11-image": "0xc7ab957c",
        "prime11": "0x5052494d",
    },
    # And with every D3D11 pass recorded by the second thread.
    "offscreen-record": {
        "depth11-only": "0xd1124000",
        "draws11-image": "0xc7ab957c",
        "mrt11": "0xd1144000",
        "passes11": "0x50415353",
        "prime11": "0x5052494d",
        "skin11": "0x5c105110",
        "timers11": "0x54494d45",
    },
    # And on what passes for an Adreno, see tools/vulkan-shim/adreno.c. Only there a pass
    # can do without tiles. The times are random, so that every way is the best for a while.
    # Those of passes12 tell how the pass was drawn.
    "offscreen-adreno": {
        "smallpool12": "0x2a",
        "passes11": "0x50415353",
        "passes11-sprites": "0x50415353",
        "passes12": "0x50415312",
        "timers11": "0x54494d45",
        "ways11": "0x57415953",
    },
    # There too, with every pass left to the driver and with every pass without tiles.
    "offscreen-tiles": {
        "passes11": "0x50415353",
        "passes11-sprites": "0x50415353",
        "passes12": "0x50415312",
    },
    "offscreen-untiled": {
        "passes11": "0x50415353",
        "passes11-sprites": "0x50415353",
        "passes12": "0x50415312",
    },
    # Frames whose render passes are counted.
    "offscreen-passes": {
        "lateclears11": "0xba55e511",
        "deeptests12": "0x5120101f",
    },
    "offscreen-negative": {
        "render12-format": "D3D12 pipeline and render target formats differ",
        "render12-stale": "expired D3D12 color surface",
    },
    "negative": {
        "narrow-stop": "no 32-bit signature for kernel32.dll!RtlLookupFunctionEntry",
        "refuse11": "unsupported D3D11 call CreateTexture1D or invalid arguments",
        "topology11-points": "unsupported D3D11 primitive topology 1",
        "break-unhandled": "unhandled guest exception 0x80000003: int3",
        "seh-uncaught": "guest exception 0xe06d7363",
        "seh-callback": "guest exception 0xe0424c4b",
        "seh-stack": "no stack for the exception (0xc00000fd)",
        "seh-null": "non-executable guest address 0x0",
        "narrow-uncaught": "unhandled exception 0xe06d7363",
        "enter-fault": "memory access 0xfffffffffffffff9",
        "narrow-missing": "no 32-bit vcruntime140.dll, which the program needs",
        "crt-bad-handler": "non-executable guest address 0x7b",
        "crt-no-handler": "guest exception 0xc0000417 (invalid CRT parameter)",
        "unwind-ex-badjump": "invalid RtlUnwindEx longjmp target",
        "unwind-ex-badframe": "unreachable RtlUnwindEx target frame",
        "layout11-missing": "D3D input semantic mismatch: missing TEXCOORD0",
        "instance11-oob": "D3D11 vertex stream out of range",
        "instance11-overflow": "D3D11 draw exceeds execution limits",
        "exception4-bad": "invalid C++ continuation",
        "volume11-short": "D3D11 volume slice pitch",
        "copy11-oob": "D3D11 texture copy bounds or alignment",
        "indexed-oob": "D3D11 vertex stream out of range",
        "sample12-expired-heap": "Unknown D3D12 shader descriptor heap",
        "compute12-invalid": "invalid D3D12 UAV clear rectangle",
        "compute12-stale": "expired D3D12 UAV",
        "sample12-stale": "expired DXIL image",
        "indirect12-oob": "D3D12 indirect argument range",
        "indirect12-stale": "stale D3D12 indirect argument buffer",
        "rasterstate11-type": "invalid D3D11 state binding",
        "rasterstate11-rects": "invalid D3D11 scissor rectangle array",
        "query12-end": "D3D12 EndQuery without matching BeginQuery",
        "query12-index": "invalid D3D12 EndQuery timestamp range",
        "query12-range": "invalid D3D12 ResolveQueryData timestamp range",
        "query12-align": "invalid D3D12 ResolveQueryData destination",
        "query12-released": "released D3D12 query heap",
        "buffersrv12-cbv-invalid": "Invalid D3D12 constant buffer view size=100 null=true aligned=true",
        "buffersrv12-oob": "D3D12 buffer SRV out of range format=39 dimension=1 first=4 count=16384 bytes=65536",
        "memory12-oob": "D3D12 buffer copy out of range or invalid access",
        "memory12-stale": "released D3D12 copy buffer",
        "depth12-mismatch": "D3D12 pipeline and render target sample counts differ",
        "deptharray12-bad-view": "invalid D3D12 depth slice range",
        "colorarray12-bad-view": "unsupported layered D3D12 RTV first=3 count=2",
        "colorarray12-bad-mip": "invalid D3D12 array RTV",
        "colorarray12-bad-uav": "unsupported D3D12 surface descriptor [2, 5, 0, 4, 1, 0, 0, 0, 0, 0]",
        "volume-hdr12-bad-depth": "invalid D3D12 copy region CopyRegion { dst: [0, 0, 0], bounds: None } source=[17, 9, 5] target=[17, 9, 4]",
        "mip12-rg32-bad-level": "unsupported D3D12 surface descriptor [10, 4, 7, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-level": "unsupported D3D12 surface descriptor [29, 4, 9, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-format": "unsupported D3D12 surface descriptor [22, 4, 8, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-plane": "unsupported D3D12 surface descriptor [29, 4, 8, 1, 0, 0, 0, 0, 0, 0]",
        "mip12-rg32-bad-format": "unsupported D3D12 surface descriptor [22, 4, 6, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-rg32-bad-plane": "unsupported D3D12 surface descriptor [10, 4, 6, 1, 0, 0, 0, 0, 0, 0]",
        "volume-hdr12-bad-format": "incompatible D3D12 surface format 26 and view 61",
        "volume-hdr12-bad-mip": "unsupported D3D12 surface descriptor [1a, 8, 1, 0, 5, 0, 0, 0, 0, 0]",
        "volume-hdr12-bad-view": "unsupported D3D12 surface descriptor [1a, 8, 0, 1, 5, 0, 0, 0, 0, 0]",
        "deptharray12-bad-mip": "unsupported D3D12 depth view [28, 4, 0, 1]",
        "deptharray12-bad-copy": "D3D12 texture array slice out of bounds",
        "deptharray12-bad-format": "invalid D3D12 placed footprint format 28 for [3, 0, 0, 0, 64, 0, 64, 65537, 40, 1, 0, 0, 2]:0",
        "depth12-s8-view": "D3D12 surface lacks depth support",
        "depth12-s8-pipeline": "D3D12 pipeline and depth view formats differ",
        "mips12-invalid": "invalid D3D12 image subresource",
        "line12-rtv": "unsupported D3D12 surface RTV [57, 4, 0, 0, 0, 0]",
        "line12-srv": "unsupported D3D12 surface descriptor [5b, 4, 1688, 0, 0, 1, 0, 0, 0, 0]",
        "ia12-negative": "D3D12 unsupported or negative vertex index",
        "ia12-stale": "released D3D12 input buffer",
    },
}

# What Black has to say of a program that died, line by line, besides how it ended.
DEATHS = {
    "seh-uncaught": (
        r"compat uncaught site=exe\+0x1260 function=0x1200 tid=1 depth=0 code=0xe06d7363",
        r"compat C\+\+ exception type=\.\?AVProbeError@@",
        r'compat C\+\+ exception what="no device\\n"',
        r"compat unwind frame=0 site=exe\+0x1260 function=0x1200",
        r"compat unwind frame=1 site=exe\+0x1140 function=0x1100",
        r"compat unwind frame=2 site=exe\+0x1020 function=0x1000",
        r"stopped: .* at 0x140001260 \(exe\+0x1260 function=0x1200, \.\?AVProbeError@@\)",
    ),
    "seh-callback": (
        r"compat uncaught site=exe\+0x1260 function=0x1200 tid=1 depth=0 code=0xe0424c4b words=\[11, 22\]",
        r"compat unwind frame=0 site=exe\+0x1260 function=0x1200",
        r"compat unwind frame=1 inside a callback of Black",
        r"stopped: .* at 0x140001260 \(exe\+0x1260 function=0x1200\)",
    ),
    "seh-null": (
        r"compat uncaught site=0x0 tid=1 depth=0 code=0xc0000005 execute=0x0",
        r"compat unwind frame=0 site=0x0",
        r"compat unwind frame=1 site=exe\+0x1260 function=0x1200",
        r"compat unwind frame=2 site=exe\+0x1140 function=0x1100",
        r"compat unwind frame=3 site=exe\+0x1020 function=0x1000",
        r"stopped: .* at 0x0 \(0xc0000005\)",
    ),
    "exception4-runtime-stop": (
        r"compat uncaught site=exe\+0x\w+ function=0x\w+ tid=1 depth=0 terminate",
        r"compat C\+\+ exception type=\.\?AVProbeError@@",
        r"compat unwind frame=0 site=exe\+0x\w+ function=0x\w+",
        r"compat unwind frame=1 site=vcruntime140_1\.dll\+0x\w+ function=0x\w+",
        r"compat unwind frame=2 site=vcruntime140_1\.dll\+0x\w+ function=0x\w+ handler=0x\w+",
        r"compat unwind frame=3 site=black-seh\+0x1082 function=0x1080",
        r"compat unwind frame=4 site=exe\+0x\w+ function=0x\w+ handler=0x\w+",
        r"returned .*",
    ),
    "exception4-terminate": (
        r"compat uncaught site=exe\+0x\w+ function=0x\w+ tid=1 depth=1 terminate",
        r"compat C\+\+ exception type=\.\?AVProbeError@@",
        r"compat unwind frame=0 site=exe\+0x\w+ function=0x\w+",
        r"compat unwind frame=1 inside a callback of Black",
        r"returned .*",
    ),
    "fail-fast": (
        r"compat uncaught site=exe\+0x\w+ function=0x1010 tid=1 depth=0 code=0xc0000602 fail_fast",
        r"compat unwind frame=0 site=exe\+0x\w+ function=0x1010",
        r"returned .*",
    ),
    "fail-fast-record": (
        r"compat uncaught site=exe\+0x\w+ function=0x1010 tid=1 depth=0 code=0xe0001234 fail_fast of=exe\+0x1000 function=0x1000",
        r"compat unwind frame=0 site=exe\+0x\w+ function=0x1010",
        r"returned .*",
    ),
    "narrow-fail-fast": (
        r"compat uncaught site=exe\+0x10\w\w tid=1 depth=0 code=0xe0001234 fail_fast of=exe\+0x1000",
        r"compat unwind candidates=exe\+0x10\w\w.*",
        r"returned .*",
    ),
    "narrow-uncaught": (
        r"compat uncaught site=msvcrt\.dll\+0x\w+ tid=1 depth=0 code=0xe06d7363 words=\[19930520, \w+, \w+\]",
        r"compat C\+\+ exception type=\.\?AUFailure@@",
        r'compat C\+\+ exception what="no window"',
        r"compat unwind candidates=.*exe\+0x.*",
        r"stopped: .* msvcrt\.dll\+0x\w+, \.\?AUFailure@@ \[19930520, \w+, \w+\]",
    ),
}

# The Microsoft runtime is a local test input, never distributed with the probes.
REAL_CRT = {
    "cxx-destructor", "cxx-frames", "cxx-mixed", "cxx-noexcept", "cxx-thread", "cxx-top",
    "exception4-runtime-stop", "exception4-value", "seh-fault", "seh-jump", "seh-longjmp",
    "seh-registers", "seh-throw",
} if os.environ.get("BLACK_CRT_DIR") else set()
if REAL_CRT:
    PROBES["normal"].update(dict.fromkeys(sorted(REAL_CRT), "0x2a"))
    PROBES["normal"]["exception4-runtime-stop"] = "0x3"
    PROBES["normal"]["exception4-value"] = "0x46483401"

# Adreno reads zero through the descriptor of a released image and the program goes on.
# MoltenVK has no null descriptors, so there Black stops and names the cause.
# The digests of replay12 and mix12 depend on how the GPU rounds.
MAC_ONLY = REAL_CRT | {"import-reload", "exception4-load", "winsock-host", "narrow-sockets", "modes", "language", "compute12-stale", "sample12-stale", "replay12",
            "mix12", "mix12-threads", "child-refused", "late-missing", "narrow-late-missing", "cpp-sync", "statics", "statics-refused", "lost12", "lost12-peer", "lost12-chain", "lost12-chain-peer"}

# The modes that load tools/vulkan-shim/adreno.c, and what BLACK_TRIAL12 turns off there.
ADRENO = {"offscreen-adreno": 0, "offscreen-tiles": 32, "offscreen-untiled": 64}

# The probes that lose their device, see tools/vulkan-shim/lost.c.
LOST = {"lost12", "lost12-peer", "lost12-chain", "lost12-chain-peer"}

# What the threads of loader12 answer by themselves.
ALONE12 = {"GetDesc", "GetHeapProperties", "GetDevice", "QueryInterface", "AddRef", "Release", "Map", "Unmap",
           "FenceSignal"}

TEXTURE_FORMATS = {
    "r8_12": (60, "R8", False),
    "rg8_12": (48, "R8G8", False),
    "r8_12-simultaneous": (60, "R8", False),
    "rg8_12-simultaneous": (48, "R8G8", False),
    "bc1_12-empty": (70, "BC1", True),
    "bc1_12": (70, "BC1", True),
    "bc4_12": (79, "BC4", False),
    "bc7_12": (97, "BC7", True),
    "bc7_12-mip": (97, "BC7", True),
}


def report_unsupported_textures(batch, stdout):
    lines = set(stdout.splitlines())
    for name in batch:
        if name not in TEXTURE_FORMATS:
            continue
        base, label, srgb = TEXTURE_FORMATS[name]
        tag = int(PROBES["normal"][name], 16) & 0xffff0000
        suffixes = ("TYPELESS", "UNORM", "UNORM_SRGB") if srgb else ("TYPELESS", "UNORM")
        for fmt, suffix in enumerate(suffixes, base):
            if f"returned {tag | fmt:#x}" in lines:
                usage = "2D textures" if fmt == base else "sampled 2D textures"
                print(f"FAIL {name}: D3D12 on the Vulkan adapter does not report "
                      f"{usage} for {label}_{suffix} (DXGI {fmt})", file=sys.stderr)


def matches(name, mode, line):
    """An error may name the values that caused it after the expected text."""
    expected = PROBES[mode][name]
    if not mode.endswith("negative"):
        return line == "returned " + expected
    return line == "stopped: " + expected or line.startswith(
        tuple("stopped: " + expected + mark for mark in (":", ";", " uav=", " desc=", " (", " [", " at ")))


def tried11(log, off):
    """Whether the passes had tiles as BLACK_TRIAL12 says, and both ways without it."""
    # The first image is drawn before BLACK_TRIAL12 has a say.
    ways = re.findall(r"compat gpu_prime frame=(?!1 ).* way=(\d+)", log)
    untiled = {int(way) & 2 for way in ways}
    return untiled == {0: {0, 2}, 32: {0}, 64: {2}}[off] and not (off and "compat tuned11" in log)


def settled11(log):
    """How passes11-sprites goes on when it is known. The sprites leave the depth alone, and
    those that have faded away are not drawn. The scene starts from the depth of the first pass.
    A menu is as large as its sprites, not as the picture that uses its depth.
    BLACK_TRIAL12 only goes on if every frame counts, whoever shows it."""
    sprites = re.findall(r"compat gpu_pass .* depth_load=(\w+) draws=150 .* faded=(\d+)", log)
    scenes = re.findall(r" eligible=192 .* asked=(\d+) way=(\d+)", log)
    sizes = set(re.findall(r"compat gpu_time .* drawn=(\S+)", log))
    return (set(sprites[100:]) == {("keep", "50")} and set(scenes[100:]) == {("4", "4")}
            and sizes == {"384x384"} and "compat trial12 off=32" in log)


def tried12(log, off):
    """The same for passes12, which has ADRENO_TIMES=ways. Each time has to count for the way
    in which its pass was drawn, and then the faster one wins."""
    untiled = int(re.search(r"adreno: (\d+) passes without tiles", log)[1])
    tried = re.findall(r"compat tuned12 .* draws=(\d+) driver_us=(\S+) direct_us=(\S+) direct=(\d)", log)
    if off:
        return not tried and (untiled < 10 if off == 32 else untiled > 3000)
    for draws, driver, direct, best in tried:
        odd = int(draws) % 2
        quick, slow = map(float, (direct, driver) if odd else (driver, direct))
        if not (1 <= quick <= 2 and 3 <= slow <= 4 and int(best) == odd):
            return False
    # The depth alone, the scene, what comes in turns, and what goes on in the next list.
    return {"20", "21", "7", "24", "41", "17"} <= {draws for draws, *_ in tried}


def check(batch, mode, result):
    negative = mode.endswith("negative")
    actual = [line for line in result.stdout.splitlines() if line.startswith(("returned ", "stopped: "))]
    if batch == ["late12-logging"]:
        if (result.stdout.count("skipped after Close: Invalid D3D12 vertex buffer view") != 512
                or result.stdout.count("skipped after Close: invalid D3D12 resolve destination") != 1):
            return False
    if batch == ["tables12-ranges"] and "compat gpu " in result.stdout:
        # Per stage 6,000 constant tables, 1,640 + 740 optional ones,
        # 1,060 long texture tables and five other ranges set once.
        if "copies=18890 descriptors=123054 max_ranges=39 over16=2128 " not in result.stdout:
            return False
    if batch == ["smallpool12"] and "binding tier=1 INDEXED=true FULL_HEAP_LIMITS=false" not in result.stdout:
        return False
    if batch == ["features12"]:
        question = "D3D12 feature=2 size=24 input=[3, c100, c000, b000] hr=0x0 answer=[b000]"
        if result.stdout.count(question) != 1:
            return False
    if batch == ["breakpoints"]:
        # In an isolated CLI run, handled exceptions should not add output per instruction.
        if len(result.stdout.splitlines()) > 12:
            return False
        if any(not line.startswith("black-inventory\t") for line in (result.stderr or "").splitlines()):
            return False
    if len(batch) == 1 and batch[0] in DEATHS:
        said = [line for line in result.stdout.splitlines() if line.startswith(("compat ", "stopped: ", "returned "))]
        wanted = DEATHS[batch[0]]
        if len(said) != len(wanted) or not all(map(re.fullmatch, wanted, said)):
            return False
    if batch == ["child-refused"]:
        said = [line for line in result.stdout.splitlines() if line.startswith("compat ")]
        wanted = (r"compat child failed .*child-refused\.exe code=193: BLACK_CHILDREN is 0",
                  r"compat child failed no-such-program\.exe code=2")
        if len(said) != len(wanted) or not all(map(re.fullmatch, wanted, said)):
            return False
    if batch == ["loader12"]:
        # The program makes hundreds of each. One can always come at a bad moment.
        turns = re.findall(r"^compat world_import .* acquisitions=(\d+) name=d3d12\.dll!(\w+)$", result.stdout, re.M)
        if any(int(n) > 16 for n, name in turns if name in ALONE12):
            return False
    if batch == ["refuse12"]:
        # Only what returns a status can say that it failed.
        said = [line for line in result.stdout.splitlines() if line.startswith("compat survey ")]
        if said != ["compat survey skipped d3d12.dll!QueueWait code=0x80070057: D3D12 queue waits on a future signal",
                    "compat survey skipped d3d12.dll!Unmap: D3D12 unbalanced Unmap"]:
            return False
    if batch[0] in LOST:
        # The log says why, even without BLACK_LOG.
        if not re.search(r"^compat survey skipped .*: D3D12 Vulkan (submit|fence) .*-4$", result.stdout, re.M):
            return False
    if batch == ["import-tail"]:
        # After binding the thunk, most of the 4096 calls should stay in translated code.
        exits = re.search(r"\bhost_dispatches=(\d+)\b", result.stdout)
        if exits and int(exits[1]) >= 4096:
            return False
    if batch == ["jitset-pressure"]:
        # Three traversals should compile each site once plus a bounded warm-up.
        counts = re.findall(r"\bcompiled_blocks=(\d+)\b", result.stdout)
        if not counts or not all(0 < int(n) <= 70_000 for n in counts):
            return False
    if mode == "offscreen-prime" and "compat gpu_prime" in result.stdout:
        # Equal pixels prove nothing if no draw took the other path.
        if not any(int(n) for n in re.findall(r" primed=(\d+)", result.stdout)):
            return False
    if batch == ["passes11"] and mode == "offscreen" and "compat gpu_prime" in result.stdout:
        # The scene comes out as it was asked to, whatever the passes on the same images
        # do. It starts from the depth of the first pass, and tries to do without any.
        ways = re.findall(r" eligible=192 .* asked=(\d+) way=(\d+)", result.stdout)
        if any(want != got for want, got in ways) or not {("4", "4"), ("0", "0")} <= set(ways):
            return False
    if batch == ["passes11-sprites"] and mode == "offscreen" and "compat gpu_prime" in result.stdout:
        if not settled11(result.stdout):
            return False
    if batch == ["deeptests12"] and "compat gpu_time" in result.stdout:
        # One pass has the clears, all the draws and the resolve.
        if set(re.findall(r"gpu_time frame=\d+ .*?passes=(\d+) ", result.stdout)) != {"1"}:
            return False
    elif mode == "offscreen-passes" and "compat gpu_time" in result.stdout:
        frames = re.findall(r"gpu_time frame=\d+ .*?passes=(\d+) .*?loads=(\d+) clears=(\d+) .*?stores=(\d+)", result.stdout)
        if set(frames) != {("2", "0", "3", "3")}:
            return False
    if mode == "offscreen-record" and "compat gpu_record" in result.stdout:
        if not any(int(n) for n in re.findall(r"gpu_record frame=\d+ passes=(\d+)", result.stdout)):
            return False
    if mode in ADRENO and batch != ["smallpool12"] and "adreno: " in result.stdout:
        if "adreno: a pipeline without tiles is not kept" in result.stdout:
            return False
        if not (tried12 if batch == ["passes12"] else tried11)(result.stdout, ADRENO[mode]):
            return False
    return (result.returncode == int(negative) and len(actual) == len(batch)
            and all(matches(name, mode, line) for name, line in zip(batch, actual)))


def sources(name):
    """What the compiler read to build a probe, or its direct source before that was recorded."""
    listing = ROOT / "target" / f"{name}.d"
    if listing.is_file():
        files = listing.read_text().replace("\\\n", " ").split(":", 1)[-1].split()
        return [ROOT / file for file in files]
    return [ROOT / "probes" / (name + suffix) for suffix in (".c", ".S")]


def outdated(names):
    # A branch switch can replace a probe while leaving the previous PE in
    # target/. Check its sources and headers even when reusing a complete set of PEs.
    for name in names:
        built = (ROOT / "target" / f"{name}.exe").stat().st_mtime_ns
        if any(p.is_file() and p.stat().st_mtime_ns > built for p in sources(name)):
            yield name


def android_failures(batch, mode, result):
    """Count mismatches only if the runner reported every PE in order."""
    if result.returncode not in (0, 1):
        return None
    parts = re.split(r"^Testing target/([^/\n]+)\.exe$", result.stdout, flags=re.M)
    if parts[1::2] != batch:
        return None
    prefix = "stopped: " if mode.endswith("negative") else "returned "
    failed = 0
    for name, output in zip(batch, parts[2::2]):
        expected = prefix + PROBES[mode][name]
        actual = [s for s in output.splitlines() if s.startswith(("returned ", "stopped: "))]
        if len(actual) != 1 or not matches(name, mode, actual[0]):
            print(f"FAIL {name} expected {expected}, got {actual!r}", file=sys.stderr)
            failed += 1
    # Preserve aggregate errors (exit status, unexpected output, extra checks).
    return failed or None


def main(platform, argv):
    mac = platform == "mac"
    parser = argparse.ArgumentParser(prog=f"tools/{platform}-probes")
    if mac:
        parser.add_argument("-j", "--jobs", type=int, default=4, help="probes to run at once (default 4)")
        parser.add_argument("--adreno", action="store_true",
                            help="cap host Vulkan support at the measured Adreno 840 capabilities")
    else:
        parser.add_argument("serial")
        parser.add_argument("--cli", type=Path, help="use a prebuilt Android Black executable")
        parser.add_argument("--driver", help="Vulkan driver for the device, see tools/vulkan-shim/push")
    parser.add_argument("--reuse-pe", action="store_true", help="reuse PEs whose sources have not changed")
    parser.add_argument("-v", "--verbose", action="store_true", help="show complete runner output")
    parser.add_argument("--list", action="store_true", help="list inputs and expected outcomes")
    parser.add_argument("probes", nargs="*", metavar="NAME", help="specific tests, with or without .exe")
    args = parser.parse_intermixed_args(argv)
    groups = PROBES if mac else {
        mode: {name: result for name, result in group.items() if name not in MAC_ONLY}
        for mode, group in PROBES.items() if mode not in ADRENO
    }
    names = [name for group in groups.values() for name in group]
    if args.list:
        for mode, group in groups.items():
            for name, expected in group.items():
                print(f"{name:22} {mode:10} {expected}")
        return 0
    selected = [n.removesuffix(".exe") for n in args.probes]
    unknown = sorted(set(selected) - set(names))
    if unknown:
        parser.error("unknown probes " + ", ".join(unknown) + " (see --list)")
    rebuild = selected
    if not mac and args.cli and not args.cli.is_file():
        parser.error(f"missing Android CLI {args.cli}")
    if args.reuse_pe:
        missing = [n for n in selected or names if not (ROOT / "target" / f"{n}.exe").is_file()]
        if missing and not mac:
            parser.error("missing PE inputs " + ", ".join(missing) + " (omit --reuse-pe to build)")
        rebuild = missing + list(outdated([n for n in selected or names if n not in missing]))
    if mac:
        subprocess.run(["tools/mac-build"], cwd=ROOT, check=True)
    if not args.reuse_pe or rebuild:
        subprocess.run(["tools/build-probe", "--parallel", *rebuild], cwd=ROOT, check=True)

    runs = []
    for mode, group in groups.items():
        active = [name for name in group if not selected or name in selected]
        if active:
            runs.extend((mode, [name]) for name in active) if mac else runs.append((mode, active))
    if any(mode in ADRENO for mode, _ in runs):
        subprocess.run(["tools/mac-build", "--adreno"], cwd=ROOT, check=True)
    if any(batch[0] in LOST for _, batch in runs):
        subprocess.run(["tools/mac-build", "--lost"], cwd=ROOT, check=True)
    passed = 0
    total = sum(len(batch) for _, batch in runs)
    alone, retried = [], []
    with concurrent.futures.ThreadPoolExecutor(args.jobs if mac else 1) as pool:
        for (mode, batch), (ok, log) in zip(runs, pool.map(lambda job: execute(platform, args, *job), runs)):
            if ok is None:
                return 1
            if mac and not ok and args.jobs > 1:
                alone.append((mode, batch))
                continue
            passed += show(platform, args, mode, batch, ok, log)
    for mode, batch in alone:
        # A probe that measures time can lose against its neighbors, a real failure repeats.
        ok, log = execute(platform, args, mode, batch)
        passed += show(platform, args, mode, batch, ok, log, " (alone)")
        retried += [batch[0]] if ok else []
    print(f"{platform} {passed}/{total} probes passed")
    if retried:
        print("failed next to others and passed alone: " + " ".join(retried), file=sys.stderr)
    return int(not total or passed != total)


def show(platform, args, mode, batch, ok, log, note=""):
    """Print one run and return how many of its probes passed."""
    mac = platform == "mac"
    if not mac:
        return len(batch) if ok is True else ok
    if args.verbose or not ok:
        print(log, end="", flush=True)
    expected = ", ".join(f"{n}={PROBES[mode][n]}" for n in batch)
    if ok:
        print(f"PASS {batch[0]:22} {mode:10} {PROBES[mode][batch[0]]}{note}", flush=True)
        return 1
    report_unsupported_textures(batch, log)
    print(f"FAIL {mode} expected {expected}", file=sys.stderr)
    return 0


def execute(platform, args, mode, batch):
    """Run one batch. Return whether it passed (or how many did on Android) and its output."""
    mac = platform == "mac"
    env = os.environ.copy()
    if mac:
        env = {key: value for key, value in env.items() if not key.startswith("BLACK_") or key in ("BLACK_TIER2", "BLACK_RELAY", "BLACK_PARALLEL", "BLACK_QUEUE12", "BLACK_GPU_STATS")}
    else:
        env["BLACK_TEST_BATCH"] = "1"
        # The device may be in any language.
        env["BLACK_TEST_SWITCHES"] = "BLACK_LANGUAGE=en_US " + env.get("BLACK_TEST_SWITCHES", "")
    # Any other switch, such as BLACK_TEST_SWITCHES="BLACK_FLAT_MAP12=0 BLACK_KEEP_SETS12=0".
    env.update(switch.split("=", 1) for switch in os.environ.get("BLACK_TEST_SWITCHES", "").split())
    env["BLACK_LOCAL_GPU"] = "0"
    if mac and batch == ["thread-wakes"]:
        # A wake may allocate inside a fast import from translated code.
        env["BLACK_MEMORY_STATS"] = "1"
    if mac and batch == ["loader12"] and env.get("BLACK_DIRECTORY12") != "0":
        env["BLACK_LOAD_STATS"] = "1"
    if mac and batch in (["passqueue12"], ["resize12-queue"]):
        env.update(BLACK_PARALLEL="2", BLACK_QUEUE12="1", BLACK_GPU_STATS="1")
    if mode.startswith("offscreen"):
        env["BLACK_OFFSCREEN"] = "1"
    if mode in ("survey", "offscreen-survey"):
        env["BLACK_SURVEY"] = "1"
    if batch == ["child-refused"]:
        # A program starts others from the folder of its game.
        env.update(BLACK_CHILDREN="0", BLACK_GAME_ROOT=str(ROOT / "target"), BLACK_GAME_EXE="child-refused.exe")
    if batch[0] in REAL_CRT:
        env.update(BLACK_GAME_ROOT=str(ROOT / "target"), BLACK_GAME_EXE=f"{batch[0]}.exe",
                   BLACK_CRT_DIR=os.environ["BLACK_CRT_DIR"], BLACK_AOT="0")
    if batch == ["cpp-sync"] and "BLACK_CRT_DIR" in os.environ:
        env["BLACK_CRT_DIR"] = os.environ["BLACK_CRT_DIR"]
    if batch[0] in ("import-reload", "exception4-load", "late-missing", "narrow-late-missing", "cpp-sync", "statics", "statics-refused"):
        # Its libraries are next to it.
        env.update(BLACK_GAME_ROOT=str(ROOT / "target"), BLACK_GAME_EXE=f"{batch[0]}.exe")
    if batch[0] in LOST:
        env.update(DYLD_INSERT_LIBRARIES=str(ROOT / "target/lost.dylib"), LOST_AFTER="6")
    if batch == ["refuse12"]:
        # A queue that cannot wait for a signal that nobody has ordered yet.
        env["BLACK_FUTURE12"] = "0"
        env["BLACK_TEST_SWITCHES"] = env.get("BLACK_TEST_SWITCHES", "") + " BLACK_FUTURE12=0"
    if batch[0].startswith("gsr12"):
        env["BLACK_GSR2"] = "1"
        env["BLACK_TEST_SWITCHES"] = env.get("BLACK_TEST_SWITCHES", "") + " BLACK_GSR2=1"
    if mode in ("offscreen-prime", "offscreen-record", "offscreen-passes"):
        env["BLACK_GPU_STATS"] = "1"
    if mode in ("offscreen-prime", "offscreen-record"):
        env["BLACK_DEPTH_PRIME11"] = "2"
    if mode in ADRENO:
        env.update(DYLD_INSERT_LIBRARIES=str(ROOT / "target/adreno.dylib"), ADRENO_TIMES="1",
                   BLACK_GPU_STATS="1", BLACK_TRIAL12=f"1000:{ADRENO[mode]}")
        if batch == ["smallpool12"]:
            env.update(ADRENO_SMALL_POOL="1", BLACK_ONE_HEAP_SET12="0", BLACK_HELD12="6")
        if batch == ["passes12"]:
            env.update(ADRENO_TIMES="ways", BLACK_LOAD_STATS="1")
    if mac and batch[0] in ("passes11", "passes11-sprites", "tables12-ranges"):
        env["BLACK_GPU_STATS"] = "1"
    if mac and batch == ["passes11-sprites"] and mode == "offscreen":
        # Nothing is measured, so each pass always comes out in the same way.
        env["BLACK_TRIAL12"] = "1:32"
    if mode == "offscreen-record":
        env["BLACK_RECORD_THREAD11"] = "2"
    capture = mac and batch[0] in ("again12", "blank12", "blank12-open", "swapbgra12", "swapbgra12-d24", "swapbgra12-d16", "swapbgra12-early")
    if mac:
        env["BLACK_LANGUAGE"] = "es-MX" if batch == ["language"] else "en-US"
        env["BLACK_NET"] = "1" if batch[0] in ("winsock-host", "narrow-sockets") else "0"
        if args.adreno or capture:
            env["BLACK_VULKAN_PROFILE"] = "adreno840"
        if batch == ["heapreuse12"]:
            env["BLACK_HEAP_TRACE"] = "1"
        if batch == ["heapmaps12"]:
            env.setdefault("BLACK_PLACED_UPLOADS", "try")
        if batch == ["modes"]:
            env["BLACK_MODE_LIST"] = "1"
        if batch[0] in ("memory-status", "narrow-status", "narrow-status-large"):
            # Less than any Mac has, so what the program uses is counted.
            env["BLACK_SYSTEM_MEMORY"] = "4096"
        if batch == ["thread-deque"] and env.get("BLACK_TIER2") == "0":
            env["BLACK_MAX_BLOCKS"] = "50000000000"
    files = [f"target/{name}.exe" for name in batch]
    run = ["target/mac/release/black"] if mac else ["tools/android-test", args.serial]
    if not mac and args.cli:
        run.extend(["--cli", str(args.cli.resolve())])
    if not mac and args.driver:
        run.extend(["--driver", args.driver])
    try:
        with tempfile.TemporaryDirectory() if capture else contextlib.nullcontext() as frames:
            if frames:
                env["BLACK_LAB_CAPTURE"] = frames
            result = subprocess.run(
                run + files, cwd=ROOT, env=env, text=True, errors="replace",
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60 if mac else None,
            )
            ok = check(batch, mode, result)
            if mac and batch == ["heapmaps12"] and env.get("BLACK_PLACED_UPLOADS") == "try":
                sizes = re.findall(r"compat placed upload attempt size=(\d+)", result.stdout)
                reads = re.findall(r"compat placed readback attempt size=(\d+)", result.stdout)
                # Only the eager heap owns a complete mapping. Growing spans
                # share a stable guest reservation even with a direct driver.
                ok = ok and list(map(int, sizes)) == list(map(int, reads)) == [64 << 20]
            if mac and batch == ["heapreuse12"]:
                sizes = re.findall(r"compat heap12 backing size=(\d+)", result.stdout)
                # 512 reuses in each heap must allocate only on growth.
                # A driver with placed mapping covers the first upload in
                # one allocation. DEFAULT and READBACK still grow lazily.
                direct = re.findall(r"compat heap12 direct upload size=(\d+)", result.stdout)
                ok = ok and list(map(int, direct)) in ([], [128 << 20])
                upload = [2048] if direct else [1, 6, 8]
                pages = upload + [1, 6, 8] * 2 + [12, 12, 1, 1, 6]
                ok = ok and list(map(int, sizes)) == [n * 65536 for n in pages]
            if mac and batch == ["resize12-queue"]:
                ok &= "D3D12 queue lists=78 " in result.stdout
            if mac and batch == ["passqueue12"]:
                ok &= "D3D12 queue lists=4 " in result.stdout
                ok &= not re.search(r"queue drain method=(FenceSignal|EnqueueMakeResident|MakeResident|QueueWait) ", result.stdout)
            if (mac and batch == ["latency12"] and env.get("BLACK_PARALLEL") == "2"
                    and env.get("BLACK_QUEUE12") != "0" and env.get("BLACK_GPU_STATS") == "1"):
                # A present can run directly if the queue already finished its list.
                queued = re.search(r"D3D12 queue lists=128 frames=(\d+) ", result.stdout)
                ok &= bool(queued and 0 < int(queued[1]) <= 128)
            if ok and frames and batch[0] in ("blank12", "blank12-open"):
                for n in range(1, 5):
                    image = Path(frames) / f"frame-{n}.rgba"
                    pixel = bytes((0, 255 if n == 4 else 0, 0, 255))
                    if not image.is_file() or image.read_bytes() != pixel * 64 * 64:
                        return False, result.stdout + f"wrong or missing frame {n}\n"
            elif ok and frames and batch == ["again12"]:
                row = bytes((255, 0, 0, 255)) * 32 + bytes((0, 255, 0, 255)) * 32
                for n in range(1, 5):
                    image = Path(frames) / f"frame-{n}.rgba"
                    if not image.is_file() or image.read_bytes() != row * 64:
                        return False, result.stdout + f"wrong or missing frame {n}\n"
            elif ok and frames:
                image = Path(frames) / "frame-1.rgba"
                row = bytes((255, 0, 0, 255)) * 32 + bytes((0, 0, 255, 255)) * 32
                if not image.is_file() or image.read_bytes() != row * 64:
                    return False, result.stdout + "expected red and blue halves after depth testing\n"
    except subprocess.TimeoutExpired:
        return False, f"FAIL {batch[0]} timed out\n"
    if mac:
        return ok, result.stdout + ("" if ok else f"exit={result.returncode}\n")
    print(result.stdout, end="", flush=True)
    if ok:
        return True, result.stdout
    report_unsupported_textures(batch, result.stdout)
    failed = android_failures(batch, mode, result)
    if failed is None:
        print(f"FAIL {mode} batch exit={result.returncode}", file=sys.stderr)
        return None, result.stdout
    return len(batch) - failed, result.stdout


if __name__ == "__main__":
    if sys.argv[1:2] not in (["mac"], ["android"]):
        sys.exit("use tools/mac-probes or tools/android-probes")
    try:
        sys.exit(main(sys.argv[1], sys.argv[2:]))
    except (subprocess.CalledProcessError, OSError) as error:
        sys.exit(str(error))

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
        "fast-crt-load": "0x43525431",
        "fast-crt-scale": "0x4d415448",
        "fast-crt-aligned": "0x414c474e",
        "fast-crt-heap": "0x43525438",
        "imports": "0x494d5054",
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
        "nls": "0x4e4c5331",
        "nls-number": "0x4e554d31",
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
        "thread-scaling-1": "0x2e29249a",
        "thread-scaling-2": "0x2e29249a",
        "thread-scaling-4": "0x2e29249a",
        "gdistretch": "0x47444933",
        "gdiregion": "0x47444934",
        "crt-files": "0x63726673",
        "exception-filter": "0x53454846",
        "unwind": "0x554e5744",
        "unwind-ntdll": "0x554e5744",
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
        "iocp-race": "0x494f4352",
        "iocp-apc": "0x494f4150",
        "rotate": "0x53574150",
        "waiters": "0x5142000e",
        "exception4": "0x46483401",
        "backtrace": "0x42545243",
        "job-objects": "0x4a4f4231",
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
        "modules": "0x4d4f4431",
        "nt-memory": "0x4e544d45",
        "user-input": "0x55494e50",
        "token-info": "0x544f4b31",
        "map-name": "0x4d415031",
        "map-pages": "0x50414745",
        "fixed-high": "0x48494748",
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
        "heapbudget12": "0x12000800",
        "heapspans12": "0x12100800",
        "resourceviews12": "0x1204a11a",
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
        "derivative11": "0x1000",
        "face11": "0x2000",
        "search11": "0x1000",
        "edge-walk11": "0x3000",
        "fetch_ps": "0x1000",
        "material": "0x3000",
        "varying11": "0x3000",
        "layout11-half": "0x4d495053",
        "layout11-normalized": "0x4d495053",
        "layout11-extra": "0x4d495053",
        "resinfo11": "0x52531109",
        "mips11": "0x4d495053",
        "samplemodes11": "0x534d1106",
        "volume11": "0x564f4c31",
        "volume11-srgb": "0x564f4c31",
        "stage11": "0x53544731",
        "formats11": "0x464d5431",
        "blankmips11-bc1": "0xd11c0165",
        "blankmips11": "0xd11c0165",
        "copy11": "0x407e",
        "copy11-bgra": "0x407e",
        "copycube": "0x43554245",
        "cube11": "0x43554245",
        "samplecube": "0x6000",
        "recycle11": "0x52454359",
        "geometry11": "0x2000",
        "structured11": "0x1000",
        "indexed": "0x4800",
        "clear12": "0x3c3f",
        "lists12": "0x3c3f",
        "frames12": "0xf120003c",
        "queue12": "0xf1200e12",
        "queue12-exit": "0x7e12",
        "creations12": "0xc7ea00a0",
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
        "buffersrv12": "0xb5120003",
        "memory12": "0x4d454d31",
        "tokens12": "0x51120010",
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
        "renderpass12": "0x52501000",
        "immediate12": "0x57424931",
        "device5": "0xd1250005",
        "hdr12": "0xf1600c00",
        "hdr12-msaa4": "0xf1600c00",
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
        "csheap12": "0xc5662800",
        "csheap12-linear-half": "0xc5412800",
        "csheap12-sample": "0xc5662800",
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
        # The general form takes a view whose format is not the one of the shader.
        "csheap12-scalar-mismatch": "0xc5662800",
        "csheap12-pair-mismatch": "0xc5412800",
        "raw12-million": "0xd1121000",
        "raw12-heap": "0xd1121000",
        "images12": "0x494d4731",
        "images12-null": "0x494d4731",
        "raw12-fold": "0xd1121000",
        "raw12-uint": "0xd1121000",
        "raw12-vertex": "0xd1121000",
        "raw12-lod": "0xd1121000",
        "raw12": "0xd1121000",
        "raw12-void": "0xd1121000",
        "raw12-struct": "0xd1121000",
        "raw12-indirect": "0xd1121000",
        "raw12-root": "0xd1121000",
        "raw12-default": "0xd1121000",
        "raw12-default-root": "0xd1121000",
        "raw12-default-struct": "0xd1121000",
        "triangle66": "0x9000",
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
        "device-poll": "0x4000",
        "pad": "0x58490000",
        "iocp": "0x494f4350",
        "sync": "0x2a",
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
        "resize11": "0x7e512e11",
        "prime11": "0x5052494d",
        "surfaces12swap": "0x53555246",
        "render12-draw": "0x11c00",
        "render12-repeat": "0x11c00",
        "render12-state": "0x11c00",
        "textured12": "0xd1300008",
        "textured12-grid": "0xd1300008",
        "textured12-large": "0xd1300008",
        "geometry12-large": "0x9000",
        "tiles12-scope": "0xd1201000",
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
        "threads12": "0x1234005a",
        "present4": "0xd1200708",
        "presentbgra": "0xd1200708",
        "swapbgra12": "0xb6121000",
        "swapbgra12-d24": "0xb6121000",
        "swapbgra12-d16": "0xb6121000",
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
        "prime11": "0x5052494d",
        "skin11": "0x5c105110",
    },
    "offscreen-negative": {
        "render12-format": "D3D12 pipeline and render target formats differ",
        "render12-stale": "expired D3D12 color surface",
    },
    "negative": {
        "break-unhandled": "unhandled guest exception 0x80000003: int3",
        "enter-fault": "memory access 0xfffffffffffffff9",
        "crt-bad-handler": "non-executable guest address 0x7b",
        "crt-no-handler": "guest exception 0xc0000417 (invalid CRT parameter)",
        "unwind-ex-badjump": "invalid RtlUnwindEx longjmp target",
        "unwind-ex-handler": "unsupported RtlUnwindEx unwind handler",
        "unwind-ex-badrecord": "unsupported RtlUnwindEx exception record",
        "unwind-ex-history": "unsupported RtlUnwindEx history table",
        "unwind-ex-badframe": "unreachable RtlUnwindEx target frame",
        "unwind-ex-badtarget": "RtlUnwindEx target outside destination function",
        "layout11-missing": "D3D input semantic mismatch: missing TEXCOORD0",
        "instance11-oob": "D3D11 vertex stream out of range",
        "instance11-overflow": "D3D11 draw exceeds execution limits",
        "exception4-bad": "invalid C++ continuation",
        "volume11-short": "D3D11 volume slice pitch",
        "copy11-oob": "D3D11 texture copy bounds or alignment",
        "indexed-oob": "D3D11 vertex stream out of range",
        "sample12-expired-heap": "Unknown D3D12 shader descriptor heap",
        "compute12-mismatch": "D3D12 UAV clear descriptor mismatch",
        "compute12-invalid": "invalid D3D12 UAV clear rectangle",
        "compute12-stale": "expired D3D12 UAV",
        "sample12-stale": "expired DXIL image",
        "roots-oob": "D3D12 GPU descriptor table out of range",
        "indirect12-oob": "D3D12 indirect argument range",
        "indirect12-stale": "stale D3D12 indirect argument buffer",
        "rasterstate11-type": "invalid D3D11 state binding",
        "rasterstate11-rects": "invalid D3D11 scissor rectangle array",
        "query12-end": "D3D12 EndQuery without matching BeginQuery",
        "query12-unwritten": "D3D12 ResolveQueryData before EndQuery",
        "query12-index": "invalid D3D12 EndQuery timestamp range",
        "query12-range": "invalid D3D12 ResolveQueryData timestamp range",
        "query12-align": "invalid D3D12 ResolveQueryData destination",
        "query12-released": "released D3D12 query heap",
        "buffersrv12-cbv-invalid": "Invalid D3D12 constant buffer view size=256 null=true aligned=true",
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
        "mip12-rg32-stale": "D3D12 UAV clear descriptor mismatch",
        "mip12-typeless-bad-level": "unsupported D3D12 surface descriptor [29, 4, 9, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-format": "unsupported D3D12 surface descriptor [22, 4, 8, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-plane": "unsupported D3D12 surface descriptor [29, 4, 8, 1, 0, 0, 0, 0, 0, 0]",
        "mip12-typeless-bad-stale": "D3D12 UAV clear descriptor mismatch",
        "mip12-rg32-bad-format": "unsupported D3D12 surface descriptor [22, 4, 6, 0, 0, 0, 0, 0, 0, 0]",
        "mip12-rg32-bad-plane": "unsupported D3D12 surface descriptor [10, 4, 6, 1, 0, 0, 0, 0, 0, 0]",
        "volume-hdr12-bad-format": "incompatible D3D12 surface format 26 and view 61",
        "volume-hdr12-bad-mip": "unsupported D3D12 surface descriptor [1a, 8, 1, 0, 5, 0, 0, 0, 0, 0]",
        "volume-hdr12-bad-view": "unsupported D3D12 surface descriptor [1a, 8, 0, 1, 5, 0, 0, 0, 0, 0]",
        "deptharray12-bad-mip": "unsupported D3D12 depth view [28, 4, 0, 1]",
        "deptharray12-bad-copy": "D3D12 texture array slice out of bounds",
        "deptharray12-bad-format": "invalid D3D12 placed footprint format or depth region",
        "depth12-s8-view": "D3D12 surface lacks depth support",
        "depth12-s8-clear": "invalid D3D12 depth clear",
        "depth12-s8-pipeline": "D3D12 pipeline and depth view formats differ",
        "mips12-invalid": "invalid D3D12 image subresource",
        "line12-rtv": "unsupported D3D12 surface RTV [57, 4, 0, 0, 0, 0]",
        "line12-srv": "unsupported D3D12 surface descriptor [5b, 4, 1688, 0, 0, 1, 0, 0, 0, 0]",
        "ia12-negative": "D3D12 unsupported or negative vertex index",
        "ia12-stale": "released D3D12 input buffer",
    },
}

# Adreno reads zero through the descriptor of a released image and the program goes on.
# MoltenVK has no null descriptors, so there Black stops and names the cause.
# The digest of replay12 depends on how the GPU rounds.
MAC_ONLY = {"winsock-host", "compute12-stale", "sample12-stale", "replay12"}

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
        tuple("stopped: " + expected + mark for mark in (":", ";", " uav=", " desc=", " (", " [")))


def check(batch, mode, result):
    negative = mode.endswith("negative")
    actual = [line for line in result.stdout.splitlines() if line.startswith(("returned ", "stopped: "))]
    if batch == ["breakpoints"]:
        # In an isolated CLI run, handled exceptions should not add output per instruction.
        if len(result.stdout.splitlines()) > 12:
            return False
        if any(not line.startswith("black-inventory\t") for line in (result.stderr or "").splitlines()):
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
    if mode == "offscreen-record" and "compat gpu_record" in result.stdout:
        if not any(int(n) for n in re.findall(r"gpu_record frame=\d+ passes=(\d+)", result.stdout)):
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
        # The emulator has no null descriptors for images12-null.
        mode: {name: result for name, result in group.items()
               if name not in MAC_ONLY and (name != "images12-null" or not args.serial.startswith("emulator-"))}
        for mode, group in PROBES.items()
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
    # Any other switch, such as BLACK_TEST_SWITCHES="BLACK_FLAT_MAP12=0 BLACK_KEEP_SETS12=0".
    env.update(switch.split("=", 1) for switch in os.environ.get("BLACK_TEST_SWITCHES", "").split())
    env["BLACK_LOCAL_GPU"] = "0"
    if mode.startswith("offscreen"):
        env["BLACK_OFFSCREEN"] = "1"
    if mode in ("offscreen-prime", "offscreen-record"):
        env["BLACK_DEPTH_PRIME11"] = "2"
        env["BLACK_GPU_STATS"] = "1"
    if mode == "offscreen-record":
        env["BLACK_RECORD_THREAD11"] = "2"
    capture = mac and batch[0] in ("swapbgra12", "swapbgra12-d24", "swapbgra12-d16")
    if mac:
        env["BLACK_NET"] = "1" if batch == ["winsock-host"] else "0"
        if args.adreno or capture:
            env["BLACK_VULKAN_PROFILE"] = "adreno840"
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
            if ok and frames:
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

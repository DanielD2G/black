# What is missing in Black

The December 14, 2026 cut corresponds to the first publication of Black under the MIT license. It was validated on an M3 Pro Mac without starting Steam, games or devices. The three references are sources of behavior and tests. Black runs x64 PE files with its own ARM64 translator and its Windows services.

**[Download the inventory](black-inventory.zip)**. Unzip it and open `index.html` to explore the 16 tables without a network. In **Subsystems**, filter by priority **P0**. In **Proton patches**, select **Black coverage** to look up the behavior, the evidence files and the pending work. Open a row with a click or Enter. The download button exports all the matches of the filter.

## Results on the Mac

| Evidence | Historical reference `a09b01f` | First publication | Scope |
| --- | ---: | ---: | --- |
| x64 forms rejected in FEX's user filter | 57 | 2 | The filter leaves out EVEX and the forms with no match by name. |
| Samples accepted by the emitter or the VM | 7,181 | 7,547 | The selection may lead to the delivery of an exception. |
| FEX x64 ASM tests with exact result | 472 | 2,236 | The reference contains 2,291 x64 programs. |
| Contracts present in Wine's schema | 204 | 204 | The presence of a contract does not attest to all the functions of the module. |
| Wine x64 declarations observed in positive tests | 512 | 702 | At least one resolution is checked in a test with the expected result. |
| Resolutions by module, operation, test type and program | 10,837 | 11,560 | An operation may appear in several programs. |

The comparer detected no losses of encodings, contracts, passing ASM tests or resolutions. The [measurements on ARM64](../mac.md#validating-the-inventory-on-arm64) separate execution time, cache pressure and parallel work. Cross-compilation for Android was done on the Mac. The later tests on [the Legion](../legion.md) are recorded separately.

## Decisions and priorities

The [record of 66 subsystems](subsystems.tsv) separates the scope of the implementation, the tests and the limits. The five areas that previously had no implementation now have a first working path. Secondary processes, DirectSound and XAudio2, reading of uncompressed audio and video, a subset of guest OpenGL and Vulkan, and DirectDraw and Direct3D 9 were checked. No complete subsystem is considered closed in this cut.

| Reference | Partial | To be verified | Outside direct scope |
| --- | ---: | ---: | ---: |
| FEX | 11 | 1 | 2 |
| Wine | 35 | 1 | 0 |
| Proton integrations | 13 | 1 | 2 |
| **Total** | **59** | **3** | **4** |

The four out-of-scope groups cover FEX's Linux environment, other formats such as WOW64 and ARM64EC, the Proton launcher and prefixes, and desktop drivers and packaging. A patch from those environments may contain applicable Win32 behavior. That is why each patch was reviewed separately. There are 30 P0 areas, 28 P1 and 4 P2. The size of the tasks varies too much to deduce a global compatibility percentage.

| P0 priority | Next check |
| --- | --- |
| Memory and parallelism | Extend the alias tests to concurrent writers and review memory ordering. Misaligned atomic accesses keep a single writer. |
| CPU and exceptions | Distinguish reads and writes in data faults. Compare bits, rounding, exceptions and state after resuming. |
| DLL, ABI and Windows services | Verify calls, errors and memory effects per contract. Check the limit of active workers per IOCP port and the delivery of pending I/O. |
| Graphics, presentation, input and audio | Check pixels and dependencies between queues, controller events and audio continuity. Measure each path separately. |

## FEX and CPU

- `cpu` enumerates the 4,690 forms that iced-x86 1.22 considers 64-bit mode instructions. The test decoded 24,138 samples and queried the selection of the VM or the real emitter. The columns ending in `_hex` store each sample separated by a space. The synthetic instructions are not executed.
- The emitter accepted all the samples of 2,081 forms. Another 39 go through the VM and 46 are conditional. 7,388 samples were accepted in the emitter and 159 in the VM. The conditional ones include XGETBV and exceptions for disabled features, illegal instructions or insufficient privileges.
- 2,197 forms were rejected, among them 1,733 EVEX and 88 without CPL3. There are 327 without a sample. The `emitted` label only confirms emission for the generated operands.
- The `review=user_candidate` filter keeps SYSCALL and SYSENTER. Guest system calls need a Windows ABI policy. Their service numbers must not be sent to the host kernel. The filter also does not detect incomplete semantics of already supported instructions.
- `fex_tables` keeps 3,688 initializer entries from 42 tables before expansion. `fex_mnemonics` records 940 names, with 818 exact matches, 28 aliases, 66 generic, 18 32-bit, 2 reserved and 8 with no match. `fex_delta` records 54 differences in five files between the two revisions, limited to X86Tables, OpcodeDispatcher and the ASM tests. 14 additional VEX names are included in the Proton revision.
- `fex_asm` contains 2,291 x64 tests and 260 32-bit ones. In eighteen series the register values of 2,236 x64 programs were reproduced. The fourteen ModRM access matrices require `RAX = 1` after going through the edge cases without an exception. Another 29 programs without `RegData` reached the exit marker and are identified as `completed`. The twelve discrepancies correspond to seven cases of 3DNow!, one of MXCSR, three of x87 and one of SLDT. Three programs need Geode instructions that the decoder discards in 64-bit mode. The remaining eleven include Linux calls or descriptors, CPU profile differences and inconsistent references. The `result` and `evidence` columns detail each case. Across all the series, the values of 147 `X87_F64` programs were checked with Black's usual configuration.
- `fex_suites` adds 275 files without duplicating those assemblers. The 108 InstructionCountCI JSON files contain 8,347 entries, 38 marked to be skipped. 8,131 x64 and 178 32-bit ones remain to be evaluated with the host features indicated in each file.

## Wine

`wine_modules` and `wine_exports` cover 750 module directories and 735 .spec files. The 135,214 declarations are classified by module, architecture, type, stub mark and origin. The `scope=x64` filter keeps 67,194 declarations, among them 11,697 forwards. It includes aliases, data and private names. It sets aside 41,996 from other architectures, 19,108 Wine stubs, 3,583 inherited, 3,224 from drivers and 109 from tests.

| x64 evidence | Declarations | What it allows concluding |
| --- | ---: | --- |
| `observed` | 702 | Black resolved that name or ordinal in a positive test that finished with the expected result. Each variant remains to be checked. |
| `qualified` | 1,310 | The module and the function appear together in the Rust code. It may be an incomplete path or an explicit rejection. |
| `name_only` | 4,433 | The symbol appears. Its association with that DLL remains to be confirmed. |
| `unmatched` | 60,749 | The textual analysis did not find the name. There may be resolution by alias, ordinal, guest DLL, code generation or another path. |

`black_calls` separates 1,268 module and operation pairs from the positive tests and 128 from the negative ones. It includes contracts and internal methods with no direct entry in Wine's tables. Each call was recorded when resolved in an instrumented build. Black's 603 PE programs met the expected result, including 91 negative cases. A positive test may check an expected error of an API.

`wine_apisets` compares Black's real `ApiSetQueryApiSetPresenceEx` query and its DLL selection with 672 contracts. Wine provides a target for 555. Black declares 204 available, with 163 identical targets, 29 alternative ones and 12 of the CRT served in the contract itself. The remaining 351 with a target are not advertised. Another 117 have no target in Wine. A different redirection can be valid if the host implements the same behavior.

`wine_tests` records 904 associations between 342 modules and 842 unique C sources. 235 vectors adapted from two sources of paths and environment were checked. 879 associations with START_TEST and 23 without that macro detected remain unexecuted. `wine_idl` enumerates 5,074 interface or class declarations and `wine_server` records 323 internal requests. To know the pending behavior, the methods, their effects and their errors must be compared. It is not necessary to reproduce wineserver's private protocol in Black.

## Proton

`proton_components` covers 82 root entries and 11 nested submodules, including 45 dependencies pinned by Git. `proton_patches` keeps the 1,090 modifications and 17 auxiliary files. The `pending` and `disabled` marks are properties of the paths. It is not inferred that all those changes are active in a Proton distribution.

The [behavior map](proton-review.tsv) covers the 1,090 patches. The `status` field keeps the source classification. The `state` field assesses what Black does. Of the 459 patches that did not belong to the first review group, 131 contain absent behaviors and 143 have partial coverage. The same behavior may appear in several changes.

| Coverage | Patches | Criterion |
| --- | ---: | --- |
| `missing` | 459 | The identified behavior is missing. |
| `partial` | 301 | A part was implemented and a concrete difference remains. |
| `unverified` | 0 | Reading the code is not enough to decide. |
| `verified` | 47 | An identified test checks the concrete applicable behavior. |
| `out_of_scope` | 283 | The reason why that mechanism plays no part in the direct path is recorded. |

The tests of this publication cover the source of a multimedia flow, the read order when combining audio and video, and the identity of Sony controllers in HID, DirectInput and XInput. The controller reports were injected on the Mac.

The generator rejects absent entries, duplicates, object identifiers that differ from the pinned tree and invalid evidence paths. A verified row needs an existing test case. The tests cited in the verified rows were run on the Mac. The other rows come from analysis of the code and the available tests. The verified cases can be reproduced with these commands from the root of Black.

```sh
cargo test --locked --offline --lib -- truncated_after_a_completed_instruction_reports_next_page_but_original_rip mouse_leave_posts_once_to_the_owner_and_preserves_the_exit_point us_scan_codes_cover_the_keyboard_and_extended_modifiers dwm_frame_bounds_follow_the_live_surface
cargo test --locked --offline --lib -- alias_tests draw_text_a_indexed_compatible_bitmap keyboard_settings_are_local
cargo test --locked --offline --lib -- thread_layout_lifetime_and_focus_changes_are_separate international_maps_preserve_dead_bit_and_character_width
tools/mac-probes mf user-input map-name gdibits token-info
tools/mac-probes kbd-layout kbd-reg dead-keys keyboard-event
cargo test --locked --offline --lib -- amd64_ child_argv_alias mapped_pe_bytes cache_reuses_only_decoded killed_ partially_live shared_release fullscreen_cursor offscreen_edges us_scan_table
tools/mac-probes fixed-high dxgi-debug map-pages registry breakpoints break-unhandled user32-bounds sync-killed
BLACK_LOG=1 target/mac/release/black target/dxgi-debug.exe
tools/check-paths --reuse-mac
cargo test --locked --offline --lib -- delegate_entry_acquires vm::dll::loader vm::threads::pool::tests address_wake_and_timeout guest_map_ignores win::windows::tests::cursor window_owns_shape
tools/mac-probes cursor-warp guest-map pool-exit mf-stream mf-two raw-mouse nt-memory
cargo test --locked --offline --lib -- win::xinput::sony win::dinput::tests::sony interface_detail
c++ -std=c++20 -Wall -Wextra -Werror -O2 probes/screen-frames.cpp -o target/test-screen-frames
target/test-screen-frames
```

## Reproduction on an ARM64 Mac

Use the build dependencies of [Black](../../README.md), MinGW x64 with GNU as and ld, Python and the indicated sources. You need a clean checkout of [FEX](https://github.com/FEX-Emu/FEX) at `490bb02f6e6b7b50f17049e5bb254bd5a6a2b779`, with the objects of `89de358992ff7d14a789010f320d067866d9697d` available, and local access to commit `b1ffec60acdbc2e6654eb150a3594c28a79acd57` of [Proton](https://github.com/Droid-Deck/DroidDeck-Proton). The `--fex` and `--proton` options allow pointing to other locations without modifying shared repositories.

```sh
tools/inventory --check-reviews
mkdir -p .local/inventory
curl -fL https://codeload.github.com/The412Banner/proton-wine/tar.gz/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8 -o .local/inventory/wine.tar.gz
tools/inventory --wine-archive .local/inventory/wine.tar.gz
BLACK_PROTON_ROOT=../DroidDeck-Proton BLACK_FEX_ROOT=../DroidDeck-Proton/FEX python3 -m unittest discover -s tools/tests
```

The reference check verifies the revision, the paths and the test names before launching builds. The standalone mode does not require the Wine archive or a copy of FEX. The full capture verifies the SHA-256 of the Wine archive before analyzing it. The published inventory was generated in a clean copy with all the PE programs rebuilt from the sources. The `--reuse-pe` option allows using your own test programs from the same revision.

The report is written to `target/inventory/`. The `manifest.json` file includes the external revisions, a fingerprint of the Rust sources, probes, maps and selected tools, and the checksums of the tables. The 16 tables match byte for byte those of the validation before publication. The SHA-256 sum of the ZIP is `1fc7c5386204c02a438194fd198352fd6e837e2cb64f3c39c653bae6a0628335`. The call instrumentation is only compiled with `black_inventory`.

### Comparing two cuts

```sh
cp docs/inventory/black-inventory.zip target/inventory/before.zip
tools/compare-inventories target/inventory/before.zip target/inventory/black-inventory.zip
```

Only compare your own packages. The revisions and the checksums of the tables read are verified. Exit code 1 asks you to review evidence that disappeared, even if another DLL receives the same call. In this cut the comparer finished with code 0. A change of reference or an invalid package produces code 2.

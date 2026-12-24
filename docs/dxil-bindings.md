# Optional validation of compute descriptors

## Two-process execution

The `lab` profile includes Black's four DXIL options in the executable that loads the PE and in the graphics receiver. It enables them both on macOS and when building the ARM64 executable and the lab APK for Android. The receiver translates the DXIL again and validates the resources and the dispatch size. Subgroup programs remain subject to the GPU's Vulkan capabilities.

`tools/check-display12` tests `csheap12-guarded-lab`, `csheap12-conditional-lab`, `csheap12-wave-lab`, `csheap12-wave-heap-lab`, `csheap12-typed-lab`, `csheap12-quad-lab`, `csheap12-masked-lab` and `csheap12-grid-lab` without installing anything. Each PE verifies five 64 × 32 images. The test also checks the number of transfers and the size of the data read. The modules come from the project's own HLSL in `probes/dxil`. To regenerate them with DXC, the same command from [the DXIL tests](../probes/dxil/README.md) is used.

The grid test checks four GatherRed reads with constant offsets. Black unrolls two loops only if it verifies the counters, the output and the accumulators. `tools/check-dxil-grid --black target/mac-lab/release/black` needs DXC and spirv-val. It validates the SPIR-V, rejects fifteen incompatible variants and checks the descriptor limit. The two-process test compares 10,240 pixels with the CPU computation, including the samples at the edges.

The [grid reduction](../probes/dxil/reduce.hlsl) groups four neighboring invocations and writes two RGBA8 images. Black verifies that all four query the mask at the same coordinate, that the sums combine the X and Y axes and that the writes share a destination within each group of four. All invocations reach the workgroup barriers, including those that select the fallback color. Only one in each group of four writes. `csheap12-reduce-lab` compares the 4,096 pixels of both outputs with the CPU reference. Variants with a single repeated axis, a per-invocation mask or a different destination are rejected.

In this reduction, up to four consecutive exchanges of floating point values on the same axis share a barrier. Each value occupies its own region of group memory. If a value depends on an earlier read or there are intermediate instructions, Black starts another group of exchanges. The test checks that two barriers are emitted, one per axis, and that the pixels still match the reference.

The [maximum filter](../probes/dxil/window.hlsl) walks one rectangle per pixel. Black verifies the two inclusive limits, the unit increments and the maximum accumulator with initial value zero. On the GPU it keeps the order of the reads and updates both coordinates without dividing by the height of the rectangle. For the maximum and the reads outside the texture, [the dxil-spirv operations](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/opcodes_dxil_builtins.cpp#L118) were consulted.

Before each dispatch, Black checks the dimensions and the steps stored in the RAW buffer. The step per axis must be positive and normal, at most 1. The extent must be between 1 and 16,384 and its product with the step must not exceed 12. The work is limited to 256 reads per pixel and 2²⁶ per dispatch. The receiver repeats the check with the data it receives. The `csheap12-window-lab` test compares 10,240 results with the CPU. `tools/check-dxil-grid` also tests the rejection of an altered limit, an increment of two, inverted coordinates and a dispatch that exceeds the limit per axis.

The mask test initializes the output before each dispatch. The receiver keeps the areas where the mask prevents writing. For a single-level 2D texture with RGBA8, R32_FLOAT or RG32_FLOAT format, the client reuses the previous copy if the contiguous upload matches byte for byte. It copies it to the output again in command order even if the GPU has written there since then. The test alternates repeated and modified content, with five uploads of 8192 bytes in total.

The build without `lab` keeps the individual options to compare coverage and detect regressions. When comparing captures with `tools/check-staged`, the `DXIL experimental` row evaluates the options enabled together. Accepting the module still requires checking the views and the execution.

`tools/check-dxil-bindings` checks whether the accesses to two SM 6.6 heaps can be replaced by Black's fixed bindings. It works without a GPU and outside the translator. It only accepts trusted local inputs and compilers. The captures, outputs and reports are private.

Prepare the tree and the library according to [Proton compiler comparison](mac.md#comparison-with-the-proton-compiler). Use the same MIT revision of dxil-spirv and its C API 2.79.0. Install Python 3.11+, Rust 1.89+, a C11 compiler and DXC with `-dumpbin`. Put `spirv-as`, `spirv-dis`, `spirv-opt` and `spirv-val` in PATH. The NDK tools in `shader-tools` for the host system can be used. The DXC variable allows specifying another executable.

```sh
tools/check-dxil-bindings "$src" "$build"
python3 -m unittest discover -s tools/tests -p 'test_dxil_bindings.py'
```

Twelve inputs are generated with DXC from [csheap.hlsl](../probes/dxil/csheap.hlsl). Nine expected bindings and three rejections are checked, plus thirteen negative mutations. Seven mutations keep a valid SPIR-V with changes in registers, access or address. The rest test format, truncation and provenance of indices. To prepare the following Vulkan test, add `--emit-fixtures "$new_directory"`. Only synthetic DXIL and SPIR-V and their JSON metadata are exported, one set per accepted input. The directory must be new.

### Sampling into a linear buffer

The [test program](../probes/dxil/linear.hlsl) uses a 2D texture, a sampler and an `RWBuffer<float>` write view in the same dispatch. With `guarded-dxil` and `ssbo-dxil` enabled, Black translates the write to a Vulkan storage buffer. The translator checks that there is only one write per invocation, inside `x < width && y < height` and at index `y * width + x`. The group and the dispatch are limited to one layer. Before executing, Black checks the area against the length of the R32_FLOAT view. The shader checks each index again against the buffer length.

`tools/check-display12` checks 10,240 values in five dispatches per variant. It runs `csheap12-linear-lab` in one process and `csheap12-linear-display` and `csheap12-linear-split` with the separate receiver. The last variant separates the upload and the compute into two lists and replaces a texture after the third dispatch. `tools/check-dxil-grid` also checks the rejection of a row that exceeds the view and of an incompatible structured view.

The game process keeps the DEFAULT buffer and runs the compute on Vulkan. When it needs a texture uploaded by the CPU, it creates the image and its local view and reuses the version until the data changes. The uploads of a list share one transfer page. Black only reuses its ranges once the previous submission completes. The first-use tracking takes [the vkd3d-proton transitions](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/command.c#L6502-L6518) as reference. Black rejects reads when only the receiver has the current version and lists that mix this compute with on-screen drawing. In the tests, the receiver presents a separate 64 × 64 control frame. Its pixels and the absence of texture traffic and image reads between processes are verified.

### Indirect write into a structured buffer

With the same two options, the [test shader](../probes/dxil/scatter.hlsl) reads tasks from an upload `StructuredBuffer`, samples a texture and updates records of an `RWStructuredBuffer`. It was checked against the [vkd3d-proton descriptors](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/resource.c#L6406) and the [dxil-spirv operations](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1641).

The translation requires a one-dimensional dispatch, the task limit, skipping `0xffffffff` and the same index for reading and writing in the UAV. Before executing, Black verifies the active records of the upload and rules out indices outside the view and duplicate destinations. It accepts up to 1,048,576 active tasks. It uses one bit per destination if the bitmap needs at most one word per task. For sparser views, it sorts the active indices. Both paths reuse the same auxiliary memory.

`tools/check-dxil-scatter --black target/mac-lab/release/black --display tools/mac-lab` compiles the HLSL, validates SPIR-V, checks four translation rejections and compares 6,368 words with the CPU computation. The probe also alters one expected result and tests repeated or out-of-range destinations, a short input and a dispatch with an additional dimension.

## Private comparison

With the variable `captures` pointing to local Black diagnostics and `reports` to a private directory, run on two successive revisions with the same compilers and tools.

```sh
tools/check-dxil-bindings "$src" "$build" --captures "$captures" --report "$reports/base.json"
tools/check-dxil-bindings "$src" "$build" --captures "$captures" --baseline "$reports/base.json" --report "$reports/new.json"
```

The probe only counts compute. It reuses Black's DXIL file validation, verifies their identity and records each individual result. It fails on a missing sample or if an accepted binding comes to be rejected or changes contract, including group size, capabilities and proposed format. Samples can be added and acceptance improved. The size in words of the reference, specialized and optimized modules is recorded without requiring equality. Reports are never overwritten. The `--minimum N` option also checks an absolute minimum of accepted ones.

## Scope

The probe's private macro `BLACK_REFERENCE_FIXED` requests SPIR-V 1.3 with GLSL450 through the LEGACY_STRUCTURIZER and VULKAN_MEMORY_MODEL options, disabling the latter. The former is already listed as obsolete in the library. This mode is incompatible with running the C probe. The usual mode remains intact.

The specialization requires a read RAW SRV at t1 of space 1 and a CBV at b14 of space 0. For each heap index, the aligned load of one word from that SRV is traced, addressed by the sum of a component of the first row of the CBV and a constant. Ambiguous provenances, additional indirections, indices marked as non-uniform and several sources for the same descriptor are rejected. DXC and the independent reading of the SPIR-V must give the same bindings. It is validated for Vulkan 1.1 before and after transforming and also after removing dead code while preserving the bindings.

All descriptors stay in set 0. Fixed bindings 1 and 144 correspond to the RAW SRV and the CBV. Each row of `links` gives the destination physical binding, the CBV word and the offset in bytes. Destination 0 is the read 2D texture, 128 the optional sampler and 160 the write 2D texture. `hypothetical_uav_dxgi` represents an offline hypothesis by number of channels. R32_FLOAT (41), R32G32_FLOAT (16) and R8G8B8A8_UNORM (28) are tried. The second requires the StorageImageExtendedFormats capability.

[SM 6.6 resource access](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html) and [SPIR-V validation for Vulkan](https://docs.vulkan.org/spec/latest/appendices/spirvenv.html) leave checks for the actual dispatch. It is necessary to verify the root signature, view stability, indices, alignment, the sums and limits of the loads, the resources of conditional branches, the effective formats and device support. This test also does not prove pixel equivalence or bounded loop duration.

## Physical compute bindings

The `--physical` option checks two binding profiles with Black's set 0. It uses the [dxil-spirv C API](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/dxil_spirv_c.h) through `BLACK_REFERENCE_PHYSICAL`. It requires the offline validation mode and excludes `--guarded` and `--emit-fixtures`. To compare with the report of the previous section, run the following.

```sh
tools/check-dxil-bindings "$src" "$build" --physical --captures "$captures" \
  --baseline "$reports/base.json" --report "$reports/physical.json"
```

The [C adapter](../probes/physical_dxil.h) checks the stage and the static registers before conversion. DXC provides the view type, dimensions and sizes that the remapping API omits. `NumThreads` is required to match `LocalSize` and the SPIR-V is validated with the Vulkan 1.1 profile.

- In the image profile, t1 of space 1 occupies binding 1 and b14 of space 0 occupies 144. Each index comes from an aligned RAW load addressed by a static word of b14 plus an immediate offset. The compiler generates temporary arrays in set 0. The specializer proves the provenance again on SPIR-V and replaces them with individual descriptors, ordered by class, word and offset. It reserves 1 when distributing SRVs from 0, samplers start at 128 and UAVs at 160. The same proposed format is required for all UAVs. For reading and writing, a single RG32_FLOAT index is accepted, even if the compiler separated the read and write views.
- In the buffer profile, only unit ranges of space 0 are accepted. Constants b0 to b13 go to 144 to 157, RAW and structured UAVs u0 to u7 go to 160 to 167 and their counters to 168 to 175. The `buffers` field records the binding, the class and the size of the constant in 16-byte vectors or the structure stride in four-byte words. RAW and counter carry zero. The block declarations are checked and `Aliased` is required when the compiler uses several access widths for the same UAV.

The trial includes [two sampling paths](../probes/dxil/physical.hlsl) and follows each one up to its write, in addition to [UAV reading](../probes/dxil/typed.hlsl) and [buffers with a counter](../probes/dxil/ssbo.hlsl). 13 positives, 9 rejections and 13 mutations are checked. Paths with quad operations keep [DerivativeGroupQuadsNV](https://github.khronos.org/SPIRV-Registry/extensions/NV/SPV_NV_compute_shader_derivatives.html) to maintain the two-dimensional geometry of the group.

The formats remain hypotheses. These results measure the descriptor correspondence. Dispatch would require checking the active root signature, the descriptors and their ranges, out-of-bounds accesses, reconvergence and GPU capabilities. The adapter does not execute or export the modules of the captures.

### Additional view diagnostics

With `--physical --views`, rejections that use a `Texture2D<uint2>` input or an `RWTexture3D<float2>` output can be studied. The report keeps `rejected` and the `fixed` count. The independent field `view_contract` records the bindings whose provenance and type could be checked. A later comparison with `--baseline` detects the loss or change of a contract.

```sh
tools/check-dxil-bindings "$src" "$build" --physical --views --captures "$captures" \
  --baseline "$reports/physical.json" --report "$reports/views.json"
```

The `images` record gives binding, dimension, numeric type, number of DXIL components, number of write instructions and channels extracted from integer reads. Writes are counted per static instruction. The probe requires agreement with SPIR-V before and after removing dead code. Constant-size word arrays in group memory are allowed and helper functions are inlined with `spirv-opt` before following the indices. The [synthetic cases](../probes/dxil/views.hlsl) test two contracts, two rejections and six mutations of dimensions, channel, sign or writes.

The SPIR-V format field is left as `Unknown` and the `StorageImageWriteWithoutFormat` capability is kept. The diagnostic does not deduce DXGI from the number of components or enable dispatch. Running these shaders would require checking the actual [formats and types of the Vulkan views](https://docs.vulkan.org/spec/latest/chapters/interfaces.html), support for writing without format and the limits of accesses to resources and shared memory. The integer input and volume output requirements are outside the image profile of the compute backend.

## Pixel test with Black's synthetic PEs

A Vulkan 1.1 device with compute and write support in RGBA8, R32_FLOAT and RG32_FLOAT is needed, including StorageImageExtendedFormats. On the host, also install `x86_64-w64-mingw32-gcc` and Black's build dependencies. Use the same host `src` and `build` for both targets. The dxil-spirv library only takes part in the preparation.

```sh
mkdir -p target
tools/build-fixed-compute mac "$src" "$build" target/fixed-mac
target/fixed-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-android
```

On Android ARM64, run the test binary with the same arguments as on the Mac. The builder only writes a new output file. The correct result shows one passing test, seven pixel cases and five rejections, each with `fixed=false` and `fixed=true`, plus two limit comparisons only with `fixed=true`. Check the count, since a wrong name filter can finish successfully without running any tests.

The builder generates from scratch the modules and the PEs of [csheap12.c](../probes/csheap12.c) and embeds them in a test executable. It does not accept captures. The optional variant is only compiled for tests with generated inputs and requires the PE's DXIL to match byte for byte. In the first round Black's translator is used. In the second, specialized SPIR-V and bindings are used. Both go through the same root signature, CPU resolution of RAW indices and constants, view validation and Vulkan dispatch in set 0.

Each positive case alternates two source textures and two destination ones in five dispatches. The PE compares each of the 64 × 32 pixels per dispatch with a pattern computed on the CPU. It requires exact equality for RGBA8 and an absolute tolerance of 0.00001 per floating point component. The test includes sampling, image limits, three-dimensional groups and branches. The negative controls require the same error for alignment, read outside the RAW view, resource index, sampler index or UAV format. The test does not vouch for the formats or dispatch conditions of other applications.

## Bounds-checked accesses

`tools/check-dxil-bindings` keeps the original inspection by default. With `--guarded` it also requires the loop-free compute profile of [guard_dxil.rs](../probes/guard_dxil.rs) and validates the SPIR-V with the inserted checks. Use different reference reports for each profile. The pixel test builder always enables the checks. The normal runtime is outside the test.

* Each [Direct3D RAW read](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/ld-raw--sm5---asm-) is checked per word with `OpArrayLength`. In a partial load the valid components are kept. The rest is redirected to the first word before forming the pointer and returns zero. This presupposes the `raw12` contract, which requires a view with a size that is positive and a multiple of four.
* For [Load of a texture](https://learn.microsoft.com/en-us/windows/desktop/direct3dhlsl/dx-graphics-hlsl-to-load) only level zero without offset is accepted. Both coordinates are checked as unsigned, each invalid coordinate is redirected to zero and, if either fails, four zeros are returned. Explicit-level sampling keeps the sampler rules.
* Each [typed write](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/store-uav-typed--sm5---asm-) is conditioned on the size of the destination view. The test does not require enabling the optional [Vulkan robustness](https://docs.vulkan.org/spec/latest/chapters/shaders.html) features.
* All loops and instructions outside the profile are ruled out before exporting a module. The reference compiler, the validation before and after, the recognition of the classes and the format control are still necessary.

The additional test [guarded.hlsl](../probes/dxil/guarded.hlsl) uses a `Load4` from a 13-word view with four, three, two and one valid words. The result determines the horizontal coordinate of the read. The first row uses a negative vertical coordinate. 72 × 40 invocations are dispatched for a 64 × 32 output and the 10,240 pixels of five passes are verified against the PE's CPU reference. By default this case runs exclusively with the guarded module. Two other HLSL files check the rejection of a dynamic loop and of access to level one. No captures are dispatched.

## Second native translation attempt

The `guarded-dxil` Cargo feature is disabled by default. With `--features guarded-dxil` Black first tries the usual translation. If it fails for SM 6.6 compute with direct access to the resource heap and optionally the sampler heap, it rebuilds the program from the DXIL with the Rust translator. If the second attempt fails, it keeps the original error. The guest and the display must use the same feature. The native path does not load external SPIR-V, metadata or translation libraries.

The second attempt requires an external root signature, a RAW SRV at t1 of space 1 and a row of constants at b14 of space 0. The addresses are derived from the first word of that row and a fixed aligned offset. It requires a RAW integer read of two to four consecutive words, a read 2D texture, a sampler when its heap is declared and a 2D texture with an effective write. Each word is read as an integer with independent limits. The controls on coordinates, uniformity and loop-free flow are kept. The signature is checked when the pipeline is created. Before each dispatch, valid views are required for all bindings, even those of branches that might be skipped. An actual UAV format different from the generated image type prevents the dispatch.

To compare both translations with the project's own PEs, the following trial can be used.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-guarded-mac --guarded-dxil
target/fixed-guarded-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-guarded-android --guarded-dxil
```

Nine pixel tests and eight negative ones per path are expected. The two new inputs also compare group, format and native bindings with the reference and require the rejection of an embedded signature. `cs_conditional` uses the UAV dimensions and RAW data to decide whether the descriptor load is reached. It checks explicit-level sampling, the use of a scalar read as data and channel selection. Its negative controls cover an invalid sampler index, an incompatible output format and a signature without permission for direct access to the sampler heap. In this last case the PE returns 4 when pipeline creation fails.

## Subgroup operations in compute

The optional `wave-dxil` Cargo feature accepts the SFI0 WaveOps bit for DXIL compute 6.0 to 6.6. It is only combined with direct heap access in 6.6. The translator also verifies bit 19 of the entry metadata, the signature of each operation, the operation code and its effective use. It rejects embedded root signatures, explicit wave size, quad operations, wave operations after a branch and masks with other pending features. It does not modify the capabilities advertised to the application.

Black emits SPIR-V 1.3 for these programs. When the pipeline is created, Vulkan 1.1, subgroups of 4 to 128 invocations for compute and the [subgroup capabilities](https://docs.vulkan.org/refpages/latest/refpages/source/VkPhysicalDeviceSubgroupProperties.html) used are required. Accepted are the index and width, the first active invocation, voting and mask, bit count and prefix, reading from another invocation as 32-bit integer or float, sum, product, minimum and maximum reductions and sum and product prefixes, both 32-bit integer and float. A [read from an inactive invocation](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/wavereadlaneat) or one outside the subgroup is redirected to the invocation itself before the exchange.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-wave-mac --guarded-dxil --wave-dxil
target/fixed-wave-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-wave-android --guarded-dxil --wave-dxil
```

The [subgroup cases](../probes/dxil/wave.hlsl) add three native results to the 34 of the guarded test. Two PEs verify pixels with static bindings and direct heaps. The third requires the rejection of an invalid descriptor index. Rejections for inconsistent mask, fixed size, divergence and quad are also verified. The trial needs BASIC, VOTE, ARITHMETIC, BALLOT and SHUFFLE support. The subgroup modules are generated exclusively with Black's translator.

The [DXC DXIL constants](https://github.com/microsoft/DirectXShaderCompiler/blob/v1.8.2505/include/dxc/DXIL/DxilConstants.h), [the dxil-spirv operations](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_waveops.cpp) and [the vkd3d-proton adapter check](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/device.c#L9801-L9822) were consulted.

## Reading an RG32_FLOAT UAV

The optional `typed-dxil` Cargo feature accepts in compute 6.6 the combination of direct resource access and [TypedUAVLoadAdditionalFormats](https://learn.microsoft.com/en-us/windows/win32/direct3d12/typed-unordered-access-view-loads) (`0x02000800`). Bit 11 of SFI0 requires the corresponding bit 13 of the entry metadata. This profile requires one read and one write of a single 2D UAV of two float components, in addition to the RAW SRV, b14 and a read 2D texture of one or four components. It checks the external signature and requires an effective R32G32_FLOAT view before dispatch. It does not enable other formats or advertise general support for typed loads.

The read runs inside a branch that requires both coordinates to be inside the image. Out of range it returns zero without reading another pixel. Loads and writes that use the same descriptor address share a binding only if class and properties match. The backend includes the reads in the [memory dependencies](https://docs.vulkan.org/refpages/latest/refpages/source/VkAccessFlagBits.html) of the image and the UAV barriers. As in D3D12, the application must avoid access conflicts between threads.

```sh
tools/build-fixed-compute mac "$src" "$build" target/fixed-typed-mac --guarded-dxil --wave-dxil --typed-dxil
target/fixed-typed-mac --ignored --exact win::d3d12::pipeline::compute::fixed::fixed_compute_pixels --nocapture
tools/build-fixed-compute android "$src" "$build" target/fixed-typed-android --guarded-dxil --wave-dxil --typed-dxil
```

The option adds three native results, for a total of 40 with the three options. The [read test](../probes/dxil/typed.hlsl) runs two dispatches of 72 × 40 with a UAV barrier per pass. The PE checks the two components of each pixel of five 64 × 32 images against an independent CPU computation. Negative addresses, invocations outside the image, branches with shared outputs and several uses of the same descriptor are tested. The negative controls check mask, view width, incompatible descriptors, index and effective output format.

## Isolated trial of writable buffers with a counter

`tools/check-dxil-ssbo` generates two SM 6.6 modules from the project's [own HLSL](../probes/dxil/ssbo.hlsl), compiles the translator's Rust tests with `rustc --test`, validates the positive result with `spirv-val` for Vulkan 1.0 and runs it on MoltenVK. The `--android-out target/ssbo-test` option produces an arm64 executable for Android at a new path. It includes only the positive synthetic module. It does not accept external programs or install files on the device. It uses `DXC` or `dxc` in the path, `ANDROID_HOME`, `ANDROID_NDK_HOME` and optionally `SPIRV_VAL`, `BLACK_MOLTENVK_DIR` and `BLACK_VULKAN_HEADERS`.

The trial requires five storage descriptors and CPU-visible coherent memory. It uses four UAVs in space zero, with a fifth independent binding for the 32-bit counter. Bindings 160–167 represent u0–u7 and 168–175 their possible counters. The experimental compiler and the local compute backend share this convention. The effective length of the descriptor is checked before accessing each word and the structure index before multiplying it by the record size. [RAW writes](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/store-raw--sm5---asm-) keep the valid components when crossing the edge. Atomics use device scope and relaxed ordering. The [counter increment](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/imm-atomic-alloc--sm5---asm-) returns the previous value.

The [Vulkan test](../probes/ssbo_compute.c) verifies 256 unique identifiers, their correspondence with 256 events in arbitrary order, unsigned minimums and maximums, 190 records of 96 bytes and each padding word. It checks out-of-bounds loads, partial writes, indices that would overflow the multiplication and an atomic add outside the descriptor. The rejection of an unsupported atomic operation is required. The default build rejects both modules.

### Local dispatch with Direct3D 12

The `ssbo-dxil` option accepts DXIL 6.6 with tables of RAW or structured views and static constants. In the write profile, [D3D12 counters](https://learn.microsoft.com/en-us/windows/win32/direct3d12/uav-counters) are accepted. The read-write profile accepts up to eight SRV and UAV views in total, at least one output and no counter. The translator keeps the register and space of each view when assigning the Vulkan bindings. SRVs carry the `NonWritable` decoration. The loads were checked against the [dxil-spirv implementation](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1831-L1862).

Before changing the state of the resources, the active table, the generations, the structure sizes, the state and the Vulkan limits are checked. Two reads may overlap. Overlaps with writes and the use of the same resource as SRV and UAV in one dispatch are rejected. Intervals of the original GPU memory are bound, with one transition per allocation that requires it. Descriptor sets are reused within the same batch. The path excludes root addresses for SRV and UAV, images combined with these buffers, subgroup operations, dynamic descriptor indices and sending to the remote presentation process.

```sh
tools/mac-build --ssbo
tools/check-dxil-ssbo --black target/ssbo/release/black
tools/android-build --ssbo
tools/check-dxil-ssbo --pe-out target/ssbo/ssbo12.exe
tools/check-dxil-ssbo --views --black target/ssbo/release/black
tools/check-dxil-ssbo --views --pe-out target/ssbo/views12.exe
```

The [x64 test](../probes/ssbo12.c) requires DXC and MinGW-w64. The positive case creates four UAVs and a counter, uploads the data, runs four groups of 64 threads and compares the 40,960 words after the copy back. It must return `0xcb120100`. The copy control returns `0xcb120000`. On Mac four rejections are also checked: counter offset, missing counter, structure size and incorrect state. For Android the same positive case and the binary `target/ssbo/aarch64-linux-android/release/black` are generated without installing anything.

The operands were checked against [DXC](https://github.com/microsoft/DirectXShaderCompiler/blob/v1.8.2505/include/dxc/DXIL/DxilConstants.h) and the scope of the atomics against [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_buffer.cpp#L1947-L2147).

In the `lab` profile, compute lists that only operate on buffers run on the GPU of the process that already owns those allocations. Global UAV barriers are also applied at the start of the next image batch. A list that combines this path with presentation commands is rejected before executing. The two lists can share a queue and reuse the same allocator after the completion signal.

`--views` validates two register maps with DXC and SPIRV-Tools and checks that the translator rejects three incompatible combinations. The [x64 views test](../probes/ssbo_views12.c) combines five reads and two writes with constants at b14 and b0. It distinguishes t1 of space zero from t1 of space one. It runs two groups of 32 threads and compares the 57,344 words of the seven buffers with the CPU reference, including padding. The expected result is `0xcb140040`.

`tools/check-display12` runs `ssbo12-lab`, `ssbo12-group-lab` and `ssbo12-views-lab` in two processes. It checks the values and the padding areas, the 64 × 64 control presentation and that no textures are uploaded and no receiver images are read. It also verifies the rejection of a missing counter, incompatible states and structure sizes and a mixed list.

### Maximal reconvergence in nested branches

`tools/check-dxil-ssbo --maximal` requires a validator that understands [SPV_KHR_maximal_reconvergence](https://github.khronos.org/SPIRV-Registry/extensions/KHR/SPV_KHR_maximal_reconvergence.html). It was tested with SPIRV-Tools 2026.2. If the NDK validator is older, another can be chosen with `SPIRV_VAL`. The `--android-out` option generates the same self-contained test for Android.

The probe checks [VK_KHR_shader_maximal_reconvergence](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_shader_maximal_reconvergence.html), the device support flag and the necessary subgroup operations before creating the logical device. It explicitly enables the extension and the feature. The test translator adds the `MaximallyReconvergesKHR` mode to the entry point of the SPIR-V 1.3 module. The normal translator keeps rejecting subgroup operations outside the initial block.

Three constant buffers control which threads enter a branch and which reserve space. The first active thread of each subgroup does an atomic add and shares the previous value after the branch. Each chosen thread adds its prefix rank and inserts an event. The CPU verifies the 151 resulting identifiers, the relative position of the threads of each reservation, extremes, counters and padding without requiring a fixed subgroup size or an order between reservations.

### Group shared memory in DXIL compute

The optional `ssbo-dxil` profile translates 32-bit `groupshared` variables in D3D12. To validate the translation with SPIR-V and run the synthetic x64 PE on MoltenVK, use

```sh
tools/mac-build --ssbo
tools/check-dxil-ssbo --group --black target/ssbo/release/black
```

`--group` only validates the module and three rejections. With `--group --pe-out path.exe` it also writes the PE for another machine with the same profile. The PE expects `0xcb130100`. Four groups of 64 threads exchange words and floats. The CPU verifies the 1024 output words and the other 39936 of the buffers. The case includes intentional out-of-range accesses to verify Black's protections.

Up to 16 scalars or one-dimensional vectors of `i32` or `float` in LLVM address space 3 are accepted, with an aggregate maximum of 16 KiB. The memory must be external or have an undefined initializer. Black clears it cooperatively at the start of each group. The translator requires four-byte alignment, rejects invalid constant indices and protects each dynamic access. An out-of-range read returns zero and a write is discarded. Atomics on this memory and volatile accesses are outside the profile.

Masks 8 and 9 of `dx.op.barrier` keep the group scope and the acquire and release semantics of [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_compute.cpp#L32-L79). To synchronize threads, the block must dominate the only exit of the acyclic graph. The probe rejects a divergent barrier, a device one and a group that exceeds the memory budget.

### SM 6.6 four-thread exchanges in the guarded profile

This path is only attempted when the usual translation fails, with `guarded-dxil,wave-dxil,ssbo-dxil` enabled and the SFI0 mask `0x06004000`. On a Mac set up for the Vulkan probes, with `DXC`, `SPIRV_VAL`, `BLACK_MOLTENVK_DIR` and `BLACK_VULKAN_HEADERS` defined, it can be tested with

```sh
cargo build --locked --features guarded-dxil,wave-dxil,ssbo-dxil --bin black
tools/check-dxil-quad --black target/debug/black
```

The probe generates its own DXIL. It validates three modules with `spirv-val` for Vulkan 1.0 and checks five translator rejections. With `--black`, the x64 PEs test groups of 8×8, 6×4 and 8×1 threads, three input textures, a sampler, the RAW buffer, b14 and one output. Each PE compares 10240 pixels with a CPU reference. Invalid texture and sampler indices and a misaligned RAW address are also tested. `--pe-out directorio` exports only the three positive cases.

The translator applies the [DirectX thread layout](https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_Derivatives.html) and the [QuadOp directions of dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/dxil/dxil_waveops.cpp#L1237-L1277). Each thread exchanges an i32 or float value with its horizontal, vertical or diagonal neighbor through group memory. Two alternating arrays consume eight bytes per thread within the aggregate limit of 16 KiB. Each operation adds a barrier and must dominate the only return. The order of the exchanges is common to all threads, even if there were earlier branches that have already converged. The resulting module needs no subgroup capabilities.

The controls on roots, alignment, RAW view size and heap indices are kept. From one to four input 2D textures of floats with one or four components, one sampler and a single output image are accepted. Loops, exchanges on divergent paths, embedded roots and combinations with subgroup instructions that depend on the physical order of the threads are rejected.

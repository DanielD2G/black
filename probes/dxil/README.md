# DXIL test on Direct3D 12

The `raw12-fold` and `raw12-fold-lab` variants resolve texture and sampler in two SM 6.6 heaps, take one sample and branch the computation of two channels. Each one checks 4,096 pixels in four stripes with two textures and two addressing modes. `tools/check-shaders` validates the two values combined by `OpPhi` and requires the rejection of `raw_conditional`, which resolves the resources inside the branch.

`tools/build-probe angles66 angles66-lab` builds the direct-read and presentation variants of `angles_ps`. The shader evaluates tangent, arc sine, arc cosine and the three hyperbolic functions on the interval [−0.5, 0.5]. The x64 executable checks its results against polynomial series and `tools/check-display12` compares the three frames again against the functions of Python's math library. Both tests allow one unit of error per eight-bit RGB component and require exact alpha.

`tools/build-probe` builds the same x64 program from `probes/triangle12.c` in several variants. `target/triangle12.exe` uses DXBC 5.0 and `target/triangle66.exe` uses the project's own shaders from `triangle.hlsl` compiled for `vs_6_6` and `ps_6_6`. Both check 36,864 pixels in three passes and must return `0x9000`.

`tools/check-shaders` checks the input and output signatures, links the stages, validates the SPIR-V modules for Vulkan 1.0 and tests the rejection of damaged containers, flat interpolation and unimplemented intrinsics. The additional `swizzle` variant uses subtraction and division with reordered channels. To measure only the translation and linking of the shader pair, run `BLACK_BENCHMARK_SHADERS=1 tools/check-shaders`. The median of eleven samples of 2,000 pairs each on the host is reported.

`fixtures.json` stores in Base64 the output of Microsoft DXC 1.7.0.4081 for this HLSL. They are test programs without a Windows release signature. The build of Black and of the PE works without DXC. To renew the samples with a DXC installation, run from the project root

```sh
DXC=/path/to/dxc python3 -I probes/dxil/generate.py target/dxil --compile
tools/check-shaders
tools/build-probe
```

The lab compute tests share `lab12.h`. When adding another module to `lab_compute`, keep the header name. `tools/build-probe` uses `--bundle-lab` so that the set of names visible in the include path does not change and independent tests can be reused. Manual generation also writes the individual headers.

The constant buffer test links two additional programs. `shifted` (`vs_6_0`) uses `createHandle`, adds `b3[2]` to the position and multiplies the color by `b1[0]`. `tinted` (`ps_6_6`) uses `createHandleFromBinding` and `annotateHandle` to multiply the color by `b0[0]`. The size, descriptor and index of each read are checked in the emitted SPIR-V. These two programs are validated with `tools/check-shaders`.

`screen66` uses the fragment position and the interpolated blue channel in the central stripe of the test. It checks the pixel center coordinates against the expected value in a 128 × 96 image. The link reserves `FragCoord` for `SV_Position` without consuming a color attribute. The `screen` and `project` programs are compiled with `-all_resources_bound`. The translation accepts that 64-bit flag and keeps the resource validation. `project` also checks reading a matrix of four vectors from `b0`.

`cutout66` adds a conditional discard to the same draw. Below the threshold of 48 in the fragment's Y coordinate, the central zone must keep the black of the background. The rest must match `screen66`. The three passes are validated with changes in the vertex colors. The `translated` shader reads a 24-byte buffer with a `float4` and a `float2` in two rows. The translator rounds the size of the Vulkan allocation and keeps the original limit when extracting the components.

`select66` checks conditional selection in both stages of the central stripe. The vertex shader chooses each vertex's red before interpolation. The pixel shader combines coordinate comparisons with AND, OR and XOR, and chooses between two conditions or two color values. The PE computes the three reference channels for the 36,864 pixels of the three passes. `tools/check-shaders` verifies that both programs declare a single boolean type in SPIR-V. Selection accepts scalar `i1` predicates and two alternatives of the same type, `i1` or `float`.

`cast66` combines a vertex shader that converts signed and unsigned values with a four-block pixel shader. The first one extracts the exponent and flips the sign of a channel by reinterpreting its bits. The second one computes different colors on each side of X = 64 and gathers the channels through three `OpPhi` instructions. The test verifies 36,864 pixels against a CPU reference. It can be run with `tools/build-probe cast66` and `target/mac/release/black target/cast66.exe` after building Black for the Mac.

DXIL translation accepts structured forward selections of up to 64 blocks, with a single final return and scalar `phi` values of type `float`, `i32` or `i1`. Each branch must produce its own operands or use values available on all incoming paths. `tools/check-shaders` also validates a selection with a discard inside a branch and another that combines integers. It checks that a shader with a loop is rejected.

The DXIL path covers 32-bit floating point inputs and outputs, constants, basic arithmetic, conversions between 32-bit integers and floats and bit operations. `cbufferLoadLegacy.f32` reads accept constant indices of `float4` vectors in registers `b0` to `b13`. Each register is identified together with its space and its stage. Each buffer has from 1 to 4096 rows and the last one may be incomplete, with 32-bit components. Dynamic indices, descriptor arrays and reads outside the buffer are rejected. Fragment discard based on an ordered comparison between floating point numbers is accepted. Implicit sampling in the pixel stage accepts 2D textures of four float components and normal samplers, without offset or explicit level clamp. Other resources, loops and unstructured jumps, subgroup operations, compute stages and the rest of the Shader Model 6.6 instructions are still pending. This test does not change the capability reported by `CheckFeatureSupport`.

`indexed66` uses `indexed_vs` and `sample_ps` to draw two halves with separate tables and an eight-row buffer. There are three paths to the same DXIL block. NaN and infinity select row 3, and a finite integer selects 1 or 7 after applying a minimum and a maximum. The translation generates one convergence for each Vulkan selection and keeps the incoming values of each branch. A second read with index 20 or −20 must return zero. The resulting coordinates are verified by reading the 4096 pixels of the image.

### Byte addresses and vertex generation

`raw.hlsl` and `raw12.c` draw four stripes with a triangle generated without attributes. StartVertexLocation alternates between 0 and 1 and it is checked that [SV_VertexID](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm#VertexID) starts at zero. The pixel shader reads four floats from t1 in space 1, at the offset given by two constants in b14. The `raw12` and `raw12-root` variants use a descriptor table and a root address respectively. Both must return 0xd1121000. `tools/check-display12` also compares the receiver's 4096 pixels in `raw12-lab`. With one sample and triangles, [MultisampleEnable](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_rasterizer_desc) does not modify the result.

The current RAW path accepts read-only views in upload memory. An explicit view respects the first element and the number of words. Components outside the view return zero. Sending to the lab receiver is limited by the 8 MiB batch size. Negative bases are not supported with SV_VertexID and attribute streams.

`gradients66` uses a plane with slopes 1 in X and 2 in Y. The central stripe must match `screen66` after applying the four fine and coarse derivatives. The executable verifies three 128 × 96 frames, including the alpha channel and the control stripes.

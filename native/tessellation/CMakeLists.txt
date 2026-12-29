cmake_minimum_required(VERSION 3.20)
project(black_tess LANGUAGES C CXX)
set(src "${CMAKE_CURRENT_SOURCE_DIR}/dxil-spirv")
set(gen "${CMAKE_CURRENT_BINARY_DIR}/selected")
find_package(Python3 REQUIRED COMPONENTS Interpreter)
file(STRINGS upstream.sha256 files)
foreach(line IN LISTS files)
    string(SUBSTRING "${line}" 66 -1 file)
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${src}/${file}")
endforeach()
set(dxbc "${CMAKE_CURRENT_SOURCE_DIR}/dxbc-spirv")
file(STRINGS dxbc-spirv.sha256 files)
set(dxbc_units)
foreach(line IN LISTS files)
    string(SUBSTRING "${line}" 66 -1 file)
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${dxbc}/${file}")
    if(file MATCHES "\\.cpp$")
        list(APPEND dxbc_units "${dxbc}/${file}")
    endif()
endforeach()
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS select_sources.py upstream.sha256 dxbc-spirv.sha256)
execute_process(COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/select_sources.py" "${src}" "${gen}"
                COMMAND_ERROR_IS_FATAL ANY)

set(units
    debug/logging.cpp util/thread_local_allocator.cpp
    third_party/bc-decoder/llvm_decoder.cpp third_party/glslang-spirv/SpvBuilder.cpp
    bc/value.cpp bc/instruction.cpp bc/function.cpp bc/context.cpp bc/type.cpp bc/module.cpp bc/metadata.cpp
    llvm_bitcode_parser.cpp node.cpp node_pool.cpp cfg_structurizer.cpp
    descriptor_qa.cpp spirv_module.cpp spirv_module_instrumentation.cpp
    opcodes/opcodes_llvm_builtins.cpp
    opcodes/dxil/dxil_common.cpp opcodes/dxil/dxil_tessellation.cpp
    opcodes/dxil/dxil_compute.cpp opcodes/dxil/dxil_pixel_ops.cpp
    opcodes/dxil/dxil_geometry.cpp
    opcodes/dxil/dxil_ags.cpp opcodes/dxil/dxil_nvapi.cpp opcodes/dxil/dxil_workgraph.cpp
    opcodes/dxil/dxil_ray_tracing.cpp opcodes/dxil/dxil_waveops.cpp
    opcodes/dxil/dxil_sampling.cpp)
list(TRANSFORM units PREPEND "${src}/")
add_library(black_tess STATIC ${units} ${dxbc_units} "${gen}/resources.cpp" "${gen}/buffer.cpp" "${gen}/arithmetic.cpp" "${gen}/preamble.cpp" "${gen}/names.cpp" "${gen}/dispatch.cpp" "${gen}/converter.cpp" "${gen}/tokens.cpp" black_tess.cpp)
set_target_properties(black_tess PROPERTIES CXX_STANDARD 17 CXX_STANDARD_REQUIRED ON
    POSITION_INDEPENDENT_CODE ON CXX_VISIBILITY_PRESET hidden VISIBILITY_INLINES_HIDDEN ON)
target_include_directories(black_tess PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}"
    PRIVATE "${src}" "${src}/bc" "${src}/opcodes" "${src}/opcodes/dxil" "${src}/debug" "${src}/util"
    "${src}/third_party/bc-decoder" "${src}/third_party/glslang-spirv"
    "${src}/third_party/spirv-headers/include/spirv/unified1" "${dxbc}")
target_compile_definitions(black_tess PRIVATE HAVE_LLVMBC AMD_EXTENSIONS DXBC_SPV_ENABLE_SM5)
target_compile_options(black_tess PRIVATE -fno-exceptions -fno-rtti -ffunction-sections -fdata-sections)

if(ANDROID)
    target_compile_options(black_tess PRIVATE -g0 -UANDROID)
endif()

option(BLACK_TESS_TESTS "Build the C ABI test and benchmark" OFF)
if(BLACK_TESS_TESTS)
    add_executable(tess_test tests/test.c)
    target_link_libraries(tess_test PRIVATE black_tess)
    target_compile_options(tess_test PRIVATE -Wall -Wextra -Werror)
    if(APPLE)
        target_link_options(tess_test PRIVATE -Wl,-dead_strip)
    elseif(ANDROID)
        target_link_options(tess_test PRIVATE -static -Wl,--gc-sections -s)
    endif()

    add_executable(bounds_test tests/bounds.cpp)
    target_include_directories(bounds_test PRIVATE $<TARGET_PROPERTY:black_tess,INCLUDE_DIRECTORIES>)
    target_compile_definitions(bounds_test PRIVATE $<TARGET_PROPERTY:black_tess,COMPILE_DEFINITIONS>)
    target_compile_features(bounds_test PRIVATE cxx_std_17)
    target_link_libraries(bounds_test PRIVATE black_tess)
    enable_testing()
    add_test(NAME bounds COMMAND bounds_test)
endif()

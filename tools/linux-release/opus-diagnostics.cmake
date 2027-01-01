# Native Opus diagnostics use __FILE__, outside rustc's path remapping.
# Use the actual CMake source directory, including nonstandard Cargo roots.
if(EXISTS "${CMAKE_SOURCE_DIR}/include/opus.h")
    add_compile_options("-ffile-prefix-map=${CMAKE_SOURCE_DIR}=opus")
endif()

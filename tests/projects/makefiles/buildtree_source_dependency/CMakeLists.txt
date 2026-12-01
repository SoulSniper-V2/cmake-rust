cmake_minimum_required(VERSION 3.20)
project(mkbuildtree C)
# A buildsystem source directory inside the top binary directory is its own
# relative-path top.  Objects generated in a separate binary directory must
# keep sources underneath it absolute (cmOutputConverter::MaybeRelativeTo).
set(generated_source_dir "${CMAKE_BINARY_DIR}/generated-source")
file(MAKE_DIRECTORY "${generated_source_dir}")
file(WRITE "${generated_source_dir}/CMakeLists.txt" "add_library(buildtree STATIC generated.c)\n")
file(WRITE "${generated_source_dir}/generated.c" "int buildtree(void) { return 0; }\n")
add_subdirectory("${generated_source_dir}" generated-binary)

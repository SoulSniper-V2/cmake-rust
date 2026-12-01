cmake_minimum_required(VERSION 3.20)
project(CodeBlocksGenerateInput C)
# file(GENERATE INPUT) registers its input with cmMakefile::AddCMakeDependFile
# while the global generator runs; the extra generator runs afterwards and
# lists it among the project's CMake files, here an input in the build tree.
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/info.txt.in" "config=$<CONFIG>\n")
file(GENERATE OUTPUT info.txt INPUT "${CMAKE_CURRENT_BINARY_DIR}/info.txt.in")
file(GENERATE OUTPUT copy.c INPUT main.c)
add_executable(app main.c)

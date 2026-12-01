cmake_minimum_required(VERSION 3.20)
project(DirectoryBuildType C)
# Single-config local generators take the configuration from their own
# directory's CMAKE_BUILD_TYPE (cmLocalCommonGenerator::ConfigNames via
# cmMakefile::GetDefaultConfiguration), not the top directory's.
add_library(base STATIC base.c)
target_compile_definitions(base PUBLIC "BASE_CONFIG=$<CONFIG>")
enable_testing()
add_subdirectory(sub)
add_test(NAME top COMMAND base_tool "$<CONFIG>")
install(TARGETS base DESTINATION lib)
add_library(debug_only STATIC base.c)

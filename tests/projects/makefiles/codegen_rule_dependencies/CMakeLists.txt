cmake_minimum_required(VERSION 4.1)
project(MakefileCodegenRuleDependencies C)
# cmTargetTraceDependencies::CheckCustomCommand records both a custom
# command's target DEPENDS and add_dependencies() entries as codegen deps;
# cmGlobalUnixMakefileGenerator3::AppendCodegenTargetDepends writes them.
add_executable(generator_tool tool.c)
add_custom_command(
  OUTPUT input.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt input.txt
)
add_custom_target(input DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/input.txt)
add_custom_command(
  OUTPUT generated.txt
  DEPENDS input
  COMMAND ${CMAKE_COMMAND} -E copy input.txt generated.txt
  CODEGEN
)
add_custom_target(assemble DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/generated.txt)
add_dependencies(assemble generator_tool)

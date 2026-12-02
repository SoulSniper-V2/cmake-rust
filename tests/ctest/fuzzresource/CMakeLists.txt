cmake_minimum_required(VERSION 4.1)
project(CTestFuzzResource NONE)
enable_testing()
add_test(NAME resource-generator COMMAND ${CMAKE_COMMAND} -E echo never-started)
set_tests_properties(resource-generator PROPERTIES
  REQUIRED_FILES absent-marker
  FIXTURES_SETUP generated
  GENERATED_RESOURCE_SPEC_FILE "${CMAKE_CURRENT_BINARY_DIR}/generated.json")
add_test(NAME resource-consumer COMMAND ${CMAKE_COMMAND} -E true)
set_tests_properties(resource-consumer PROPERTIES
  FIXTURES_REQUIRED generated
  RESOURCE_GROUPS gpu:1)

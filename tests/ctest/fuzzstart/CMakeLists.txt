cmake_minimum_required(VERSION 4.1)
project(CTestFuzzStart NONE)
enable_testing()
add_test(NAME missing-regex COMMAND ${CMAKE_COMMAND} -E echo never-started)
set_tests_properties(missing-regex PROPERTIES
  WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/absent-work"
  PASS_REGULAR_EXPRESSION "required-output")
add_test(NAME disabled-badwork COMMAND ${CMAKE_COMMAND} -E echo disabled-output)
set_tests_properties(disabled-badwork PROPERTIES
  DISABLED TRUE
  WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/absent-work"
  PASS_REGULAR_EXPRESSION "required-output")

add_test(NAME fixture-fail COMMAND ${CMAKE_COMMAND} -E false)
set_tests_properties(fixture-fail PROPERTIES FIXTURES_SETUP failed-fixture)
add_test(NAME dependent-missing-work COMMAND ${CMAKE_COMMAND} -E echo never-started)
set_tests_properties(dependent-missing-work PROPERTIES
  DEPENDS fixture-fail
  FIXTURES_REQUIRED failed-fixture
  WORKING_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/absent-dependent-work"
  PASS_REGULAR_EXPRESSION "required-output")

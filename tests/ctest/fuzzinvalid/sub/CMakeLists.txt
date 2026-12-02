add_test(NAME invalid-resources COMMAND ${CMAKE_COMMAND} -E echo never-runs)
set_tests_properties(invalid-resources PROPERTIES RESOURCE_GROUPS "gpu")

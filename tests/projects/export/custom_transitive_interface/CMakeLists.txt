cmake_minimum_required(VERSION 4.1)
project(custom_transitive_interface C)
# Export files carry the INTERFACE_ form of every custom transitive property
# named by a target or by its link interface closure (computed for both
# link and compile usage with the target as its own head, which also
# resolves -- and diagnoses -- deprecated link items).
add_library(dep STATIC f.c)
set_target_properties(dep PROPERTIES
  DEPRECATION "dep is old"
  TRANSITIVE_LINK_PROPERTIES "INTERFACE_LNK"
  INTERFACE_LNK "-lfoo")
add_library(ifc INTERFACE)
target_link_libraries(ifc INTERFACE dep)
set_target_properties(ifc PROPERTIES
  TRANSITIVE_COMPILE_PROPERTIES "CPROP"
  CPROP "raw-not-exported"
  INTERFACE_CPROP "exported")
add_library(impl STATIC f.c)
target_link_libraries(impl PRIVATE dep)
install(TARGETS dep ifc impl EXPORT e ARCHIVE DESTINATION lib)
install(EXPORT e DESTINATION lib/cmake/e)
export(EXPORT e FILE e-build.cmake)

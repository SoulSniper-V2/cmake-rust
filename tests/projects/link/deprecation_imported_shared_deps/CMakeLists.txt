cmake_minimum_required(VERSION 3.28)
project(ImportedSharedDeps C)
# cmGeneratorTarget::GetImportLinkInterface resolves an imported target's
# IMPORTED_LINK_DEPENDENT_LIBRARIES (SharedDeps) with LookupLinkItem each
# time it computes the interface: once for compile usage and once for link
# usage, with an empty backtrace.  cmComputeLinkDepends reuses the items.
# The direct entries are expanded before INTERFACE_LINK_LIBRARIES there.
add_library(runtime SHARED IMPORTED)
set_target_properties(runtime PROPERTIES
  IMPORTED_LOCATION /usr/lib/libruntime.so
  DEPRECATION "Use something newer")
add_library(direct INTERFACE IMPORTED)
set_property(TARGET direct PROPERTY DEPRECATION "Direct is old")
add_library(iface INTERFACE IMPORTED)
set_property(TARGET iface PROPERTY DEPRECATION "Iface is old")
add_library(api SHARED IMPORTED)
set_target_properties(api PROPERTIES
  IMPORTED_LOCATION /usr/lib/libapi.so
  IMPORTED_LINK_DEPENDENT_LIBRARIES "api;runtime"
  INTERFACE_LINK_LIBRARIES iface
  INTERFACE_LINK_LIBRARIES_DIRECT direct
  DEPRECATION "Use something newer")
add_executable(app main.c)
target_link_libraries(app PRIVATE api)

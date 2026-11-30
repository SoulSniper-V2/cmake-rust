cmake_minimum_required(VERSION 4.1)
project(VsExternalProject C)
include(ExternalProject)

ExternalProject_Add(local_ep
  SOURCE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/extsrc"
  CONFIGURE_COMMAND ""
  BUILD_COMMAND "${CMAKE_COMMAND}" -E echo local-external-built
  INSTALL_COMMAND ""
)

add_executable(app main.c)
add_dependencies(app local_ep)

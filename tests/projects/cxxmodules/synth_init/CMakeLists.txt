cmake_minimum_required(VERSION 3.28)
project(CxxModulesSyntheticInit CXX)
set(CMAKE_EXPERIMENTAL_EXPORT_BUILD_DATABASE "73194a1d-c0b5-41b9-9190-a4512925e192")
set(CMAKE_EXPORT_BUILD_DATABASE ON)
# The synthetic target is initialized from the importing directory's
# variables like any other non-imported target.
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(CMAKE_CXX_VISIBILITY_PRESET hidden)

add_library(imp INTERFACE IMPORTED)
set_target_properties(imp PROPERTIES
  IMPORTED_CONFIGURATIONS DEBUG
  IMPORTED_CXX_MODULES_DEBUG "mod=${CMAKE_CURRENT_SOURCE_DIR}/mod.cxx"
  IMPORTED_CXX_MODULES_COMPILE_FEATURES "cxx_std_20"
  IMPORTED_CXX_MODULES_COMPILE_DEFINITIONS "module_define"
  # Reaches the synthetic target only through its `$<COMPILE_ONLY:imp>`
  # LINK_LIBRARIES entry.
  INTERFACE_COMPILE_DEFINITIONS "interface_define"
  INTERFACE_COMPILE_OPTIONS "-Dinterface_option"
  # Copied to the synthetic target; the directory defaults above are not.
  VISIBILITY_INLINES_HIDDEN ON)
target_sources(imp INTERFACE FILE_SET modules TYPE CXX_MODULES
  BASE_DIRS "${CMAKE_CURRENT_SOURCE_DIR}"
  FILES "${CMAKE_CURRENT_SOURCE_DIR}/mod.cxx")

add_executable(app main.cxx)
target_compile_features(app PRIVATE cxx_std_20)
target_link_libraries(app PRIVATE imp)

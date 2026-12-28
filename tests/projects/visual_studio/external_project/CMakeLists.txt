cmake_minimum_required(VERSION 3.30)
project(ExternalProject C)
add_executable(app main.c)
include_external_msproject(plain plain.vcxproj)
include_external_msproject(managed "${CMAKE_CURRENT_SOURCE_DIR}/managed.csproj"
  GUID 11111111-2222-3333-4444-555555555555
  PLATFORM "Any CPU"
  plain app)
include_external_msproject(typed typed.proj TYPE 930C7802-8A8C-48F9-8165-68863BCCD9DD)
if(TARGET managed)
  set_target_properties(managed PROPERTIES
    MAP_IMPORTED_CONFIG_MINSIZEREL Release
    MAP_IMPORTED_CONFIG_RELWITHDEBINFO "Profile;Release"
    FOLDER "Managed/Projects")
  add_dependencies(app typed)
endif()

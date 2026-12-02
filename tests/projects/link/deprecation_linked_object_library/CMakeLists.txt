cmake_minimum_required(VERSION 3.20)
project(DeprecatedObjects C)
# Object libraries are resolved again, once per object, by
# cmComputeTargetDepends::AddObjectDepends and once per library by
# cmComputeLinkInformation::AddExternalObjectTargets; both use an empty
# backtrace.
add_library(d OBJECT x.c y.c)
set_target_properties(d PROPERTIES DEPRECATION "Use something newer")
add_executable(app main.c)
target_link_libraries(app PRIVATE d)

add_library(imp OBJECT IMPORTED)
set_target_properties(imp PROPERTIES
  IMPORTED_OBJECTS "${CMAKE_CURRENT_SOURCE_DIR}/x.o;${CMAKE_CURRENT_SOURCE_DIR}/y.o"
  DEPRECATION "Imported and deprecated")
add_executable(app2 main.c)
target_link_libraries(app2 PRIVATE imp)

add_library(o OBJECT x.c)
set_target_properties(o PROPERTIES DEPRECATION "Objects only")
add_executable(app3 main.c)
target_link_libraries(app3 PRIVATE $<TARGET_OBJECTS:o>)
add_library(s STATIC y.c)
target_link_libraries(s PUBLIC o)
add_executable(app4 main.c)
target_link_libraries(app4 PRIVATE s)

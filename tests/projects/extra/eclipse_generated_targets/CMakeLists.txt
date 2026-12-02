cmake_minimum_required(VERSION 4.1)
project(GeneratedTargets CXX)
# cmLocalGenerator::GetGeneratorTargets lists the configured targets, then
# the GLOBAL_TARGET copies (edit_cache, rebuild_cache), then the targets
# added at generate time (autogen, header set verification).  Imported
# targets are not generator targets of the directory.
set(QT_VERSION_MAJOR 6)
set(QT_VERSION_MINOR 5)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTOMOC_EXECUTABLE ${CMAKE_CURRENT_SOURCE_DIR}/tools/moc)
set(CMAKE_VERIFY_INTERFACE_HEADER_SETS ON)
add_library(a STATIC a.cpp)
target_sources(a PUBLIC FILE_SET HEADERS BASE_DIRS inc FILES inc/a.h)
add_executable(app main.cpp)
target_link_libraries(app PRIVATE a)
add_executable(tool IMPORTED)
set_target_properties(tool PROPERTIES IMPORTED_LOCATION /usr/bin/true)
add_custom_target(late ALL COMMAND tool)
add_subdirectory(sub)

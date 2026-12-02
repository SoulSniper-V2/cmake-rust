cmake_minimum_required(VERSION 4.1)
project(Autogen CXX)
# The <target>_autogen and _autogen_timestamp_deps utility targets are
# created at generate time (cmMakefile::AddNewUtilityTarget): their
# constructors read each directory's final CMAKE_FOLDER, unless the origin
# target's FOLDER is inherited.
set(QT_VERSION_MAJOR 6)
set(QT_VERSION_MINOR 5)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTOMOC_EXECUTABLE ${CMAKE_CURRENT_SOURCE_DIR}/tools/moc)
add_library(a STATIC a.cpp)
add_library(b STATIC a.cpp)
set_property(TARGET b PROPERTY AUTOGEN_TARGETS_FOLDER ignored)
set(CMAKE_FOLDER late_folder)
add_subdirectory(sub)

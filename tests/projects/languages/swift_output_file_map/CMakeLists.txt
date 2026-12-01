cmake_minimum_required(VERSION 3.28)
cmake_policy(SET CMP0157 NEW)
project(SwiftOutputMap LANGUAGES Swift)
set(CMAKE_Swift_DEPFLE_EXTNSION_REPLACE TRUE)
add_library(L STATIC a.swift b.swift)
set_source_files_properties(a.swift PROPERTIES
  Swift_DEPENDENCIES_FILE custom-a.swiftdeps
  Swift_DIAGNOSTICS_FILE custom-a.dia)
set_target_properties(L PROPERTIES Swift_DEPENDENCIES_FILE custom-target.swiftdeps)

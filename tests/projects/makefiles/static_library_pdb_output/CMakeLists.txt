cmake_minimum_required(VERSION 3.20)
project(mkpdb C)
# cmGeneratorTarget::GetPDBDirectory uses PDB_OUTPUT_DIRECTORY even for a
# static library whose archive itself goes to ARCHIVE_OUTPUT_DIRECTORY.
add_library(pdbout STATIC a.c)
set_target_properties(pdbout PROPERTIES
  ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/lib"
  PDB_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/bin")

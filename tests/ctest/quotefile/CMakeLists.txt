cmake_minimum_required(VERSION 3.16)
project(quotefile NONE)
enable_testing()
file(WRITE "${CMAKE_BINARY_DIR}/CTestConfiguration.ini"
  "Site: quotes.example.org\nBuildName: Quote Build\nSourceDirectory: ${CMAKE_SOURCE_DIR}\nBuildDirectory: ${CMAKE_BINARY_DIR}\n")

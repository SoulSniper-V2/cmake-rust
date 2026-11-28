cmake_minimum_required(VERSION 3.16)
project(dashsite NONE)
enable_testing()
file(WRITE "${CMAKE_BINARY_DIR}/CTestConfiguration.ini"
  "Site: dashsite.example.org\nBuildName: Dash*Build?\nCompiler: /usr/bin/cc\nCompilerVersion: 13.3.0\n")
add_test(NAME noisy COMMAND ${CMAKE_COMMAND} -E echo "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
add_test(NAME quiet COMMAND ${CMAKE_COMMAND} -E true)

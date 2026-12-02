cmake_minimum_required(VERSION 4.1)
project(RelOut C)
# cmExtraCodeLiteGenerator passes CMAKE_RUNTIME_OUTPUT_DIRECTORY to
# cmSystemTools::RelativePath, which reports a relative path as an error.
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY app)
add_executable(main main.c)

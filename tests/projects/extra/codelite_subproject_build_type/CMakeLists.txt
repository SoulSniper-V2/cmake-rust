cmake_minimum_required(VERSION 3.20)
project(CodeLiteSubprojectBuildType C)
# cmExtraCodeLiteGenerator::ConfigName comes from the top project's
# directory and is reused for every project file, even one whose own
# directory sets a different CMAKE_BUILD_TYPE.
add_executable(app main.c)
add_subdirectory(sub)

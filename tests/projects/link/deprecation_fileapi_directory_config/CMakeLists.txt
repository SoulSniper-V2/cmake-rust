cmake_minimum_required(VERSION 3.20)
project(deprecation_fileapi_directory_config C CXX)
# The File API codemodel uses the top directory's configurations, here "",
# while the consumer directory was generated for Release.  Its link
# implementation for "" is a new computation of the same generator target,
# diagnosed after "Generating done".
add_subdirectory(consumer)
add_subdirectory(old)

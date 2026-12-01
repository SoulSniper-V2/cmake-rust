cmake_minimum_required(VERSION 3.21)
project(DispatchedSourceProperties C)

# OpenCV's CPU dispatch generates one wrapper per optimization in the build
# tree, then the same set_source_files_properties() lines run repeatedly in a
# loop.  Identical values with distinct command executions must remain in
# distinct file-API compile groups because their backtrace graph nodes differ.
set(sources)
foreach(opt sse4_1 avx2)
  foreach(name alpha beta)
    set(file "${CMAKE_CURRENT_BINARY_DIR}/${name}.${opt}.c")
    file(WRITE "${file}" "int ${name}_${opt}(void) { return 0; }\n")
    list(APPEND sources "${file}")
  endforeach()
endforeach()
add_library(dispatched STATIC ${sources})
foreach(opt sse4_1 avx2)
  foreach(name alpha beta)
    set_source_files_properties("${CMAKE_CURRENT_BINARY_DIR}/${name}.${opt}.c" PROPERTIES
      COMPILE_DEFINITIONS "CV_CPU_DISPATCH_MODE=${opt}"
      COMPILE_FLAGS "-m${opt}"
      COMPILE_OPTIONS "-fomit-frame-pointer;-Wall")
  endforeach()
endforeach()

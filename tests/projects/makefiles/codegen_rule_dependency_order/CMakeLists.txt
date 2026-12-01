cmake_minimum_required(VERSION 4.1)
project(MakefileCodegenRuleDependencyOrder C)
include(CheckCSourceCompiles)
# A try-compile before target creation fragments the host allocator enough
# that the oracle's cmTargetDependSet pointer order differs from target
# creation order.  The comparison harness canonicalizes that unstable order.
check_c_source_compiles("int main(void) { return 0; }" CODEGEN_ORDER_PROBE)
add_custom_target(check)
foreach(index RANGE 0 15)
  add_custom_target(dep${index})
endforeach()
add_dependencies(check
  dep0 dep1 dep2 dep3 dep4 dep5 dep6 dep7
  dep8 dep9 dep10 dep11 dep12 dep13 dep14 dep15
)

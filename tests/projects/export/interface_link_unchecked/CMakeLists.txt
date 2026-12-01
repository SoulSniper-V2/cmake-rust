cmake_minimum_required(VERSION 3.20)
project(interface_link_unchecked NONE)
# Export generation computes GetCustomTransitiveProperties from the link
# interface closure under CheckLinkLibrariesSuppressionRAII, so the
# unresolved namespaced item is not reported by CheckTargetLinkLibraries.
add_library(foo INTERFACE)
target_link_libraries(foo INTERFACE nonexistent::bar)
install(TARGETS foo DESTINATION lib EXPORT foo-targets)
install(EXPORT foo-targets FILE foo-targets.cmake DESTINATION lib)
export(EXPORT foo-targets FILE foo-build-targets.cmake)

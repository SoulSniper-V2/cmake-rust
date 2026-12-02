cmake_minimum_required(VERSION 3.20)
project(deprecation_unset_link_override C)
# cmComputeLinkDepends evaluates LINK_LIBRARY_OVERRIDE, and constructs its
# DAG checker (with the custom-transitive link closure lookups that implies),
# only when the property is set.  The install(EXPORT) here computes the
# consumers' link information before their directory is generated; an
# unconditional evaluation would compute their compile-usage link
# implementation early and move its deprecation warnings.  The order is
# visible under Ninja Multi-Config.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
install(TARGETS dep EXPORT T ARCHIVE DESTINATION lib)
add_subdirectory(sub)
install(EXPORT T DESTINATION lib/cmake)

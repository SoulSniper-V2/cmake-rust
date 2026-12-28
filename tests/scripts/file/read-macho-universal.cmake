# On macOS, reads the architectures of system binaries and rejects files that
# are not Mach-O. Elsewhere both tools report that support is not available.
foreach(name /bin/ls /usr/bin/cc /usr/lib/dyld)
  if(EXISTS "${name}")
    file(READ_MACHO "${name}" ARCHITECTURES archs CAPTURE_ERROR error)
    message("${name}: [${archs}] [${error}]")
  endif()
endforeach()
# Too short to hold a magic number.
file(CONFIGURE OUTPUT short CONTENT "abc" @ONLY)
file(READ_MACHO "${CMAKE_CURRENT_BINARY_DIR}/short" ARCHITECTURES archs CAPTURE_ERROR error)
message("short: [${archs}] [${error}]")

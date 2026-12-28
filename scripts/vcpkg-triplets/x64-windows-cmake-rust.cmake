# libcurl and libarchive as DLLs that carry their own dependencies and C
# runtime, so the Windows package needs nothing else installed.
set(VCPKG_TARGET_ARCHITECTURE x64)
set(VCPKG_CRT_LINKAGE static)
set(VCPKG_LIBRARY_LINKAGE static)
set(VCPKG_BUILD_TYPE release)
if(PORT MATCHES "^(curl|libarchive)$")
  set(VCPKG_LIBRARY_LINKAGE dynamic)
endif()

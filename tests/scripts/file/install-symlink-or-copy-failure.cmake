# cmFileInstaller::InstallFile creates the link with
# cmSystemTools::CreateSymlink, which reports "failed to create symbolic
# link" before an *_OR_COPY mode falls back to copying.  An existing
# directory at the destination makes the link fail with EEXIST; the forced
# copy then lands inside that directory.  The permissions keep the directory
# searchable after the installer applies them to it.
file(WRITE src/a.txt "a\n")
file(MAKE_DIRECTORY out/a.txt/keep)
set(ENV{CMAKE_INSTALL_ALWAYS} 1)
set(ENV{CMAKE_INSTALL_MODE} ABS_SYMLINK_OR_COPY)
file(INSTALL src/a.txt DESTINATION out
  PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)
file(GLOB_RECURSE found RELATIVE "${CMAKE_CURRENT_BINARY_DIR}/out" LIST_DIRECTORIES true out/*)
list(SORT found)
message("[${found}]")
set(ENV{CMAKE_INSTALL_MODE} SYMLINK)
file(INSTALL src/a.txt DESTINATION out)

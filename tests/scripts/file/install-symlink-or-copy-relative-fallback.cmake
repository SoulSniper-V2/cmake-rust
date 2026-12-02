# When the link fails, cmFileInstaller::InstallFile falls back to
# cmFileCopier::InstallFile with the symlink text (newFromFile), so a
# relative SYMLINK_OR_COPY link is copied from a path relative to the
# working directory, not the original source.
file(WRITE src/a.txt "a\n")
file(MAKE_DIRECTORY out/a.txt/keep)
set(ENV{CMAKE_INSTALL_ALWAYS} 1)
set(ENV{CMAKE_INSTALL_MODE} SYMLINK_OR_COPY)
file(INSTALL src/a.txt DESTINATION out PERMISSIONS OWNER_READ OWNER_WRITE OWNER_EXECUTE)

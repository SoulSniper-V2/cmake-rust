file(GET_RUNTIME_DEPENDENCIES
  EXECUTABLES /usr/bin/cat
  RESOLVED_DEPENDENCIES_VAR resolved
  UNRESOLVED_DEPENDENCIES_VAR unresolved
  CONFLICTING_DEPENDENCIES_PREFIX conflicting
  DIRECTORIES /usr/lib/x86_64-linux-gnu /lib/x86_64-linux-gnu
  PRE_EXCLUDE_REGEXES ".*")
message("resolved=[${resolved}] unresolved=[${unresolved}]")

file(GET_RUNTIME_DEPENDENCIES
  EXECUTABLES /usr/bin/cat
  RESOLVED_DEPENDENCIES_VAR resolved
  UNRESOLVED_DEPENDENCIES_VAR unresolved
  CONFLICTING_DEPENDENCIES_PREFIX conflicting
  DIRECTORIES /usr/lib/x86_64-linux-gnu /lib/x86_64-linux-gnu)
list(LENGTH resolved nr)
list(LENGTH unresolved nu)
message("resolved-count=${nr} unresolved-count=${nu} resolved=[${resolved}] unresolved=[${unresolved}]")

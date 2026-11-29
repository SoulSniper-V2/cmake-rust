file(GET_RUNTIME_DEPENDENCIES
  EXECUTABLES /missing/coverage-gap-executable
  RESOLVED_DEPENDENCIES_VAR resolved
  UNRESOLVED_DEPENDENCIES_VAR unresolved
  CONFLICTING_DEPENDENCIES_PREFIX conflicting)
message("res=[${resolved}] unres=[${unresolved}]")

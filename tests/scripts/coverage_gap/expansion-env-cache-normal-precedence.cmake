set(x normal)
set(x cache CACHE STRING "doc")
set(ENV{x} env)
message("normal=${x} cache=[$CACHE{x}] env=[$ENV{x}]")

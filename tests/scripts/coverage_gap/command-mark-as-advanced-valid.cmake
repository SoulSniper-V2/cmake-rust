set(x 1 CACHE STRING "doc")
mark_as_advanced(x)
get_property(adv CACHE x PROPERTY ADVANCED)
message("advanced=${adv}")

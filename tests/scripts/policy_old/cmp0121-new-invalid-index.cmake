cmake_policy(SET CMP0121 NEW)
set(items a b c)
list(GET items 2good4you out)
message("out=${out}")

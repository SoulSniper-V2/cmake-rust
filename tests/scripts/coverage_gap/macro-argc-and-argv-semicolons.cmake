macro(m)
  message("argc=${ARGC} argv=[${ARGV}] argn=[${ARGN}]")
endmacro()
m("a;b" c\;d e)

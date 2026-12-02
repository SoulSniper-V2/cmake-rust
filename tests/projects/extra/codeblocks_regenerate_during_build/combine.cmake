file(READ "${A}" a)
file(READ "${B}" b)
file(WRITE "${OUT}" "${a}${b}")

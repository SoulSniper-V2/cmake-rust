file(WRITE "${OUT}" "generated\n")
file(WRITE "${DEPFILE}" "${OUT}: ${DEP}\n")

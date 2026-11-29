#include <stdio.h>
int main(int argc, char **argv) {
  FILE *out;
  if (argc < 2) return 2;
  out = fopen(argv[1], "w");
  if (!out) return 3;
  fputs("generated\n", out);
  return fclose(out);
}

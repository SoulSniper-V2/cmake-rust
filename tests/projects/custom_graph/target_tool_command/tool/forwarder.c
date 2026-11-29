#include <stdio.h>
int main(int argc, char **argv) {
  FILE *in;
  FILE *out;
  int ch;
  if (argc < 3) return 2;
  in = fopen(argv[2], "r");
  out = fopen(argv[1], "w");
  if (!in || !out) return 3;
  while ((ch = fgetc(in)) != EOF) fputc(ch, out);
  fclose(in);
  return fclose(out);
}

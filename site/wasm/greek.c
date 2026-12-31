// UTF-16 words in canonical decomposed form. No host imports or heap.
// Inputs 0 and 1 each hold at most 96 code units.
typedef unsigned short Unit;
static Unit words[2][96];

Unit *input(unsigned slot) { return slot < 2 ? words[slot] : 0; }

static unsigned fold(Unit *word, unsigned length) {
  unsigned n = 0;
  for (unsigned i = 0; i < length; ++i) {
    Unit c = word[i];
    // Ignore combining accents and breathings but preserve iota subscript.
    if (c == 0x345) c = 0x3b9;
    else if (c >= 0x300 && c <= 0x36f) continue;
    if (c >= 0x391 && c <= 0x3a9) c += 32;
    if (c == 0x3c2) c = 0x3c3;
    word[n++] = c;
  }
  return n;
}

static int min(int a, int b) { return a < b ? a : b; }

// Levenshtein distance. Consumes both buffers, returning -1 for malformed input.
int distance(unsigned a, unsigned b) {
  if (a > 96 || b > 96) return -1;
  a = fold(words[0], a);
  b = fold(words[1], b);
  int row[97];
  for (unsigned j = 0; j <= b; ++j) row[j] = j;
  for (unsigned i = 1; i <= a; ++i) {
    int diagonal = row[0];
    row[0] = i;
    for (unsigned j = 1; j <= b; ++j) {
      int previous = row[j];
      int change = words[0][i-1] != words[1][j-1];
      row[j] = min(diagonal + change, 1 + min(previous, row[j-1]));
      diagonal = previous;
    }
  }
  return row[b];
}

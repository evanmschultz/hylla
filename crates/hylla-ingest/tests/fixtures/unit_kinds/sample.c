/* Declaration constructs a C translation unit can carry. */
#include <stdio.h>
#include <stdlib.h>

#define MAX_ITEMS 16

enum color { RED, GREEN, BLUE };

typedef enum mood { CALM, LOUD } mood_t;

struct point {
  int x;
  int y;
};

typedef struct named_point {
  struct point at;
  const char *name;
} named_point_t;

union payload {
  int as_int;
  float as_float;
};

static int counter = 0;

extern int external_counter;

static int add(int a, int b);

int add(int a, int b) { return a + b; }

#define SQUARE(x) ((x) * (x))

typedef void (*callback)(int);

void take(void (*)(int));

_Static_assert(sizeof(int) >= 2, "int is at least 16 bits");

struct flags {
  unsigned ready : 1;
  union {
    int raw;
    char bytes[4];
  } u;
};

static inline int square(int v) { return SQUARE(v); }

static void bump(struct point *p, int by) {
  p->x += by;
  p->y += by;
  counter += 1;
}

int main(void) {
  struct point p = {0, 0};
  bump(&p, add(1, 2));
  named_point_t np = {p, "origin"};
  union payload u;
  u.as_int = (int)RED + (int)CALM;
  printf("%s %d %d\n", np.name, p.x, u.as_int);
  return EXIT_SUCCESS;
}

typedef unsigned long dux_size;
typedef long time_like;

struct point {
    int x;
    int y;
};

struct rect {
    struct point top;
    struct point bottom;
};

struct bits {
    unsigned a : 3;
    unsigned b : 5;
};

union score {
    int whole;
    double part;
};

union pixel {
    unsigned int rgba[4];
    float channels[4];
};
typedef union pixel pixel_t;

struct cover {
    union pixel first;
    int width;
};

static inline unsigned pixel_red(union pixel p) { return p.rgba[0]; }
static inline void pixel_paint(union pixel *p, unsigned int v) { p->rgba[0] = v; }

typedef int (*dux_cb)(int);

typedef struct dux_messenger {
    dux_cb announce;
    int volume;
} dux_messenger;

static inline int dux_call_it(dux_cb f, int x) { return f(x) + 1; }
static inline int dux_shout(dux_messenger m, int x) { return m.announce(x) * m.volume; }

struct hidden;
typedef struct hidden hidden_t;

enum color {
    RED,
    GREEN = 7,
    BLUE
};

typedef enum status {
    ST_OK,
    ST_FAIL = -3,
} status;

int dux_code(status s);

int dux_add(int a, int b);
char *dux_name(void);
double dux_sum(int count, ...);
void dux_hide(hidden_t *what);
static inline int dux_twice(int x) { return x + x; }
extern int dux_counter;

#define DUX_MAX 64
#define DUX_RATIO 1.5
#define DUX_TAG "dux"
#define DUX_PAGES (4 * 1024)
#define DUX_DOUBLED(x) ((x) * 2)
#define DUX_FLAG(bit) (1 << (bit))
#define DUX_COMBINE(x, flag) (((x) & 0xff) | ((flag) << 8))
#define DUX_INVERT(x) (~(x))
#define DUX_LOW 0xff
#define DUX_HIGH 0xffu
#define DUX_STEPS (1 << 4)
#define DUX_BOTH ((1 << 4) | 3)
#define DUX_TURNED (~0)

int dux_anon(int, int);

union counter {
    struct {
        int low;
        int high;
    };
    long whole;
};

long double dux_wide(long double x, long double *spare);

typedef struct unseen *unseen_t;

#define DUX_BASE 3
#define DUX_SHIFT 8
#define DUX_MAKE_V(major, minor) (((major) << DUX_SHIFT) | (minor))
#define DUX_V DUX_MAKE_V(DUX_BASE, 5)
#define DUX_VPLUS (DUX_V + DUX_BASE)

#define DUX_DEFINE_HANDLE(object) typedef struct object##_T *object;
DUX_DEFINE_HANDLE(valve)

typedef struct chain chain;

struct chain {
    chain *next;
    chain **siblings;
    int depth;
};

struct rider {
    struct cargo *load;
    int wheels;
};

struct cargo {
    int weight;
    char label;
};

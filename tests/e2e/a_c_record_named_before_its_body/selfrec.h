#ifndef SELFREC_H
#define SELFREC_H

#include <stdlib.h>

typedef struct trail trail;

struct trail {
    trail *next;
    trail *branch;
    int depth;
};

struct chest;

struct lid {
    struct chest *inside;
    int size;
};

struct chest {
    int weight;
    int label;
};

static trail *trail_make(int count)
{
    trail *head = 0;
    for (int i = 0; i < count; i++) {
        trail *step = (trail *)malloc(sizeof(trail));
        step->depth = i;
        step->branch = 0;
        step->next = head;
        head = step;
    }
    return head;
}

static void trail_free(trail *head)
{
    while (head != 0) {
        trail *next = head->next;
        free(head);
        head = next;
    }
}

static struct chest chest_make(int weight, int label)
{
    struct chest held;
    held.weight = weight;
    held.label = label;
    return held;
}

static struct lid lid_make(struct chest *inside, int size)
{
    struct lid cover;
    cover.inside = inside;
    cover.size = size;
    return cover;
}

#endif

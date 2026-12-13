// Virtual display and pointer for the sandbox only. Uses the image's LVGL 9.3.
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
extern void lv_tick_set_cb(uint32_t (*cb)(void));
static uint32_t clock_ms(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

typedef void *Value;
typedef Value (*Function)(void *, size_t);
extern Value ucv_boolean_new(bool), ucv_int64_new(int64_t), ucv_object_new(void *);
extern Value ucv_cfunction_new(const char *, Function);
extern bool ucv_object_add(Value, const char *, Value);
typedef struct {
    int32_t x, y;
} Point;
typedef struct {
    int32_t left, top, right, bottom;
} Area;
typedef struct {
    Point point;
    uint32_t key, button;
    int16_t wheel;
    int state;
    bool again;
} Input;
extern void *lv_display_create(int, int), *lv_indev_create(void);
extern void lv_display_set_buffers(void *, void *, void *, uint32_t, int);
extern void lv_display_set_flush_cb(void *, void (*)(void *, const Area *, uint8_t *));
extern void lv_display_flush_ready(void *), lv_refr_now(void *);
extern void lv_indev_set_type(void *, int), lv_indev_wait_release(void *);
extern void lv_indev_set_read_cb(void *, void (*)(void *, Input *));
extern int lv_indev_get_gesture_dir(void *), lv_indev_get_state(void *);
extern void lv_indev_get_point(void *, Point *);

enum { WIDTH = 320, HEIGHT = 240 };
static uint16_t draw[HEIGHT][WIDTH], pixels[HEIGHT][WIDTH], pending[HEIGHT][WIDTH];
static void *display, *pointer;
static int server = -1, peer = -1;
static bool dirty, pressed;
static Point point;
static size_t sent = sizeof(pending);

static void flush(void *screen, const Area *a, uint8_t *data) {
    if (a->left >= 0 && a->right < WIDTH && a->top >= 0 && a->bottom < HEIGHT &&
        a->right >= a->left && a->bottom >= a->top) {
        size_t bytes = (a->right - a->left + 1) * sizeof(uint16_t);
        for (int y = a->top; y <= a->bottom; y++, data += bytes)
            memcpy(&pixels[y][a->left], data, bytes);
        dirty = true;
    }
    lv_display_flush_ready(screen);
}

// One in-flight frame. Never block LVGL on a paused or disconnected viewer.
static void transfer(void) {
    if (peer < 0) {
        peer = accept(server, NULL, NULL);
        if (peer < 0)
            return;
        sent = sizeof(pending);
        dirty = true;
    }
    if (sent == sizeof(pending) && dirty) {
        memcpy(pending, pixels, sizeof(pixels));
        sent = 0;
        dirty = false;
    }
    if (sent < sizeof(pending)) {
        ssize_t n = send(peer, (uint8_t *)pending + sent, sizeof(pending) - sent,
                         MSG_DONTWAIT | MSG_NOSIGNAL);
        if (n > 0)
            sent += n;
    }
}

static void read_touch(void *dev, Input *data) {
    (void)dev;
    transfer();
    uint8_t packet[5];
    if (peer >= 0) {
        ssize_t n = recv(peer, packet, sizeof(packet), MSG_PEEK | MSG_DONTWAIT);
        if (n == 0 || (n < 0 && errno != EAGAIN && errno != EINTR)) {
            close(peer);
            peer = -1;
            pressed = false;
        } else if (n == sizeof(packet) && recv(peer, packet, sizeof(packet), 0) == n) {
            point.x = (packet[0] << 8) | packet[1];
            point.y = (packet[2] << 8) | packet[3];
            pressed = packet[4] != 0;
        }
    }
    data->point = point;
    data->state = pressed;
}

static Value start(void *vm, size_t count) {
    server = socket(AF_INET, SOCK_STREAM | SOCK_NONBLOCK, 0);
    int reuse = 1;
    setsockopt(server, SOL_SOCKET, SO_REUSEADDR, &reuse, sizeof(reuse));
    struct sockaddr_in addr = {.sin_family = AF_INET, .sin_port = htons(8089)};
    if (bind(server, (void *)&addr, sizeof(addr)) || listen(server, 2)) {
        perror("virtual display");
        return ucv_boolean_new(false);
    }
    lv_tick_set_cb(clock_ms);
    display = lv_display_create(WIDTH, HEIGHT);
    if (!display)
        return ucv_boolean_new(false);
    lv_display_set_buffers(display, draw, NULL, sizeof(draw), 0);
    lv_display_set_flush_cb(display, flush);
    pointer = lv_indev_create();
    if (!pointer)
        return ucv_boolean_new(false);
    lv_indev_set_type(pointer, 1);
    lv_indev_set_read_cb(pointer, read_touch);
    return ucv_boolean_new(true);
}
static Value refresh(void *vm, size_t count) {
    lv_refr_now(display);
    return ucv_boolean_new(true);
}
static Value touch(void *vm, size_t count) {
    Point p;
    lv_indev_get_point(pointer, &p);
    Value obj = ucv_object_new(vm);
    ucv_object_add(obj, "x", ucv_int64_new(p.x));
    ucv_object_add(obj, "y", ucv_int64_new(p.y));
    ucv_object_add(obj, "pressed", ucv_boolean_new(lv_indev_get_state(pointer)));
    return obj;
}
static Value direction(void *vm, size_t count) {
    return ucv_int64_new(lv_indev_get_gesture_dir(pointer));
}
static Value drop(void *vm, size_t count) {
    lv_indev_wait_release(pointer);
    return NULL;
}
void uc_module_entry(void *vm, Value scope) {
    const struct {
        const char *name;
        Function fn;
    } methods[] = {{"start", start},
                   {"refresh", refresh},
                   {"touch_point", touch},
                   {"gesture_dir", direction},
                   {"touch_drop", drop}};
    for (size_t i = 0; i < sizeof(methods) / sizeof(methods[0]); ++i)
        ucv_object_add(scope, methods[i].name,
                       ucv_cfunction_new(methods[i].name, methods[i].fn));
}

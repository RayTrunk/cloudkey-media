/*
 * Loaded into the browser for YouTube: keeps the volume keys from the page.
 *
 * Cog passes every key on, and YouTube shows its controls for any of them. The volume itself is
 * changed by src/volume.rs, which reads the keys from the kernel.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>

/* From wpe/input.h of libwpe; key_code is a keysym. */
struct wpe_input_keyboard_event {
	uint32_t time;
	uint32_t key_code;
	uint32_t hardware_key_code;
	bool pressed;
	uint32_t modifiers;
};

enum { F8 = 0xffc5, F10 = 0xffc7 }; /* mute, quieter, louder: see src/remote.rs */

void wpe_view_backend_dispatch_keyboard_event(void *backend, struct wpe_input_keyboard_event *event)
{
	static void (*next)(void *, struct wpe_input_keyboard_event *);

	if (event->key_code >= F8 && event->key_code <= F10)
		return;
	if (!next)
		next = dlsym(RTLD_NEXT, "wpe_view_backend_dispatch_keyboard_event");
	if (next)
		next(backend, event);
}

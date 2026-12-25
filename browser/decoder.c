// SPDX-License-Identifier: MIT
/*
 * For boxes without a hardware decoder: makes the FFmpeg decoders of GStreamer (gstreamer1.0-libav)
 * faster in WebKit, which allows them only two threads. Loaded with LD_PRELOAD.
 *
 * CK_THREADS             number of threads
 * CK_DIRECT=0            keeps the pictures in normal memory. Otherwise the decoder works in the buffers
 *                        of the GPU, which the CPU reads slowly, and it reads every picture again for the
 *                        next ones.
 * CK_SKIP_LOOP_FILTER    option skip_loop_filter of FFmpeg (noref, nokey, all): less work, poorer picture
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define AVCODEC "libavcodec.so.61"
#define AVUTIL "libavutil.so.59"
#define GOBJECT "libgobject-2.0.so.0"

/* start of AVCodecContext, the same in all versions of libavcodec 61 */
struct context_start {
	const void *av_class;
	int log_level_offset, codec_type;
	const void *codec;
	int codec_id;
	unsigned int codec_tag;
	void *priv_data, *internal, *opaque;
};

static void *symbol(const char *library, const char *name)
{
	void *handle = dlopen(library, RTLD_LAZY | RTLD_NOLOAD);	/* it calls us, so it is loaded */
	void *address = handle ? dlsym(handle, name) : NULL;

	if (handle)
		dlclose(handle);
	return address;
}

/* the GStreamer element that owns the context, if it is a video decoder */
static void no_direct_rendering(const struct context_start *context)
{
	const char *(*name)(void *) = symbol(GOBJECT, "g_type_name_from_instance");
	void *(*property)(void *, const char *) = symbol(GOBJECT, "g_object_class_find_property");
	void (*set)(void *, const char *, ...) = symbol(GOBJECT, "g_object_set");
	void (*freeze)(void *) = symbol(GOBJECT, "g_object_freeze_notify");
	const char *type;

	if (!context->opaque || !name || !property || !set || !freeze)
		return;
	type = name(context->opaque);
	if (type && !strncmp(type, "avdec_", 6) && property(*(void **)context->opaque, "direct-rendering")) {
		freeze(context->opaque);	/* its lock is held here, a notification would wait for it forever */
		set(context->opaque, "direct-rendering", 0, NULL);
	}
}

int avcodec_open2(void *context, const void *codec, void **options)
{
	int (*open)(void *, const void *, void **) = symbol(AVCODEC, "avcodec_open2");
	int (*is_decoder)(const void *) = symbol(AVCODEC, "av_codec_is_decoder");
	int (*set)(void *, const char *, const char *, int) = symbol(AVUTIL, "av_opt_set");
	const char *threads = getenv("CK_THREADS"), *skip = getenv("CK_SKIP_LOOP_FILTER");
	const char *direct = getenv("CK_DIRECT");

	if (!open)
		return -1;
	if (set && codec && is_decoder && is_decoder(codec)) {
		if (threads && *threads)
			set(context, "threads", threads, 0);
		if (skip && *skip)
			set(context, "skip_loop_filter", skip, 0);
		if (((struct context_start *)context)->codec_type == 0 && direct && *direct == '0')
			no_direct_rendering(context);
	}
	return open(context, codec, options);
}

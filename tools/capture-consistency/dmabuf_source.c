// dmabuf_source.c — the synthetic screen of run.sh --dmabuf (#589): a PipeWire video source
// that shares DMA-BUFs rendered on the GPU, as a Wayland compositor's screencast does (draw
// into the buffer with GL, queue; by default after glFinish, see DMABUF_SOURCE_SYNC). Frame n
// is a RowCounter frame (crates/flaxative-video/src/check.rs): every row is 24 grey cells, the
// Gray-coded n mod 4096, each bit followed by its complement, light 230 / dark 60.
//
//   dmabuf_source <width> <height> <fps> <node-id-file> [render-node] [linear|any]
//
// `DMABUF_SOURCE_SYNC=none` (#589, the black band): share each buffer the way KWin shares it
// with a consumer that negotiates no SPA_META_SyncTimeline (libwebrtc's): the frame is drawn
// (a clear to black, then the picture, as a compositor clears and paints its scene) and the
// buffer is queued at once, with no glFinish and no wait for the GPU. Its readers then rely
// on implicit sync, which the NVIDIA driver does not give: a reader may see the frame half
// drawn. The picture is drawn by a fragment shader that loops `DMABUF_SOURCE_WORK` times per
// pixel (default 200) so that drawing takes as long as a compositor's. Default
// (`DMABUF_SOURCE_SYNC=finish`): glFinish before queueing, as before.
//
// A consumer that offers no modifier (MemFd only, as libwebrtc does after #589's fix on
// NVIDIA) gets MemFd buffers, filled the way KWin fills them: drawn on the GPU into a buffer
// of its own, then read back (glReadPixels, which waits for the drawing) into the memfd.
//
// It renders on render-node (default /dev/dri/renderD128) through GBM and EGL, offers the
// LINEAR modifier and the ones EGL lists for XRGB8888, and lets the consumer pick. Connects to
// the PipeWire daemon of PIPEWIRE_RUNTIME_DIR (run.sh makes it private).
//
// Build: cc -O2 -o dmabuf_source dmabuf_source.c $(pkg-config --cflags --libs libpipewire-0.3
//        gbm egl glesv2 libdrm)
#define _GNU_SOURCE
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <drm_fourcc.h>
#include <fcntl.h>
#include <gbm.h>
#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/param/buffers.h>
#include <spa/buffer/meta.h>
#include <spa/pod/dynamic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#define BITS 12
#define CELLS (BITS * 2)
#define MAX_MODS 64
#define MAX_BUFFERS 16

struct buf {
	struct gbm_bo *bo;
	EGLImageKHR image;
	GLuint tex, fbo;
	int fd;
};

struct app {
	int w, h, fps;
	const char *node_file;
	struct gbm_device *gbm;
	EGLDisplay dpy;
	EGLContext ctx;
	PFNEGLCREATEIMAGEKHRPROC create_image;
	PFNEGLDESTROYIMAGEKHRPROC destroy_image;
	PFNGLEGLIMAGETARGETTEXTURE2DOESPROC image_target;
	uint64_t mods[MAX_MODS];
	int n_mods;
	uint64_t modifier;  // the fixated one
	int fixated;
	struct pw_main_loop *loop;
	struct pw_stream *stream;
	struct spa_hook listener;
	uint32_t frame;
	int rendered;
	int memfd;          // the consumer chose no modifier: MemFd buffers
	int nosync;         // DMABUF_SOURCE_SYNC=none
	int work;           // DMABUF_SOURCE_WORK
	GLuint program, vbo, shadow_tex, shadow_fbo;
	GLint u_code, u_width;
};

static void die(const char *what) {
	fprintf(stderr, "dmabuf_source: %s\n", what);
	exit(1);
}

// The EnumFormat: BGRx (DRM XRGB8888) with the modifiers to choose from (or one, fixated).
static const struct spa_pod *build_format(struct app *a, struct spa_pod_builder *b,
					  const uint64_t *mods, int n, int fixed) {
	struct spa_pod_frame f[2];
	spa_pod_builder_push_object(b, &f[0], SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat);
	spa_pod_builder_add(b, SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video), 0);
	spa_pod_builder_add(b, SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw), 0);
	spa_pod_builder_add(b, SPA_FORMAT_VIDEO_format, SPA_POD_Id(SPA_VIDEO_FORMAT_BGRx), 0);
	if (fixed < 0) {
		// No modifier: MemFd.
	} else if (fixed) {
		spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_modifier, SPA_POD_PROP_FLAG_MANDATORY);
		spa_pod_builder_long(b, (int64_t)mods[0]);
	} else {
		spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_modifier,
				     SPA_POD_PROP_FLAG_MANDATORY | SPA_POD_PROP_FLAG_DONT_FIXATE);
		spa_pod_builder_push_choice(b, &f[1], SPA_CHOICE_Enum, 0);
		spa_pod_builder_long(b, (int64_t)mods[0]);
		for (int i = 0; i < n; i++)
			spa_pod_builder_long(b, (int64_t)mods[i]);
		spa_pod_builder_pop(b, &f[1]);
	}
	spa_pod_builder_add(b, SPA_FORMAT_VIDEO_size,
			    SPA_POD_Rectangle(&SPA_RECTANGLE((uint32_t)a->w, (uint32_t)a->h)), 0);
	spa_pod_builder_add(b, SPA_FORMAT_VIDEO_framerate, SPA_POD_Fraction(&SPA_FRACTION(0, 1)), 0);
	spa_pod_builder_add(b, SPA_FORMAT_VIDEO_maxFramerate,
			    SPA_POD_CHOICE_RANGE_Fraction(&SPA_FRACTION((uint32_t)a->fps, 1),
							  &SPA_FRACTION(1, 1),
							  &SPA_FRACTION((uint32_t)a->fps, 1)),
			    0);
	return spa_pod_builder_pop(b, &f[0]);
}

static void on_state(void *data, enum pw_stream_state old, enum pw_stream_state state,
		     const char *error) {
	struct app *a = data;
	(void)old;
	fprintf(stderr, "dmabuf_source: state %s %s\n", pw_stream_state_as_string(state),
		error ? error : "");
	if (state == PW_STREAM_STATE_PAUSED || state == PW_STREAM_STATE_STREAMING) {
		FILE *f = fopen(a->node_file, "w");
		if (f) {
			fprintf(f, "%u", pw_stream_get_node_id(a->stream));
			fclose(f);
		}
	}
}

static void on_param_changed(void *data, uint32_t id, const struct spa_pod *param) {
	struct app *a = data;
	if (id != SPA_PARAM_Format || !param)
		return;
	const struct spa_pod_prop *mod = spa_pod_find_prop(param, NULL, SPA_FORMAT_VIDEO_modifier);
	uint8_t buffer[4096];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buffer, sizeof(buffer));
	if (!mod) {
		fprintf(stderr, "dmabuf_source: the consumer chose no modifier: MemFd\n");
		a->memfd = 1;
		uint32_t stride = (uint32_t)a->w * 4;
		const struct spa_pod *params[2];
		params[0] = spa_pod_builder_add_object(
		    &b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers, SPA_PARAM_BUFFERS_buffers,
		    SPA_POD_CHOICE_RANGE_Int(4, 2, MAX_BUFFERS), SPA_PARAM_BUFFERS_blocks,
		    SPA_POD_Int(1), SPA_PARAM_BUFFERS_size, SPA_POD_Int((int32_t)(stride * (uint32_t)a->h)),
		    SPA_PARAM_BUFFERS_stride, SPA_POD_Int((int32_t)stride), SPA_PARAM_BUFFERS_dataType,
		    SPA_POD_CHOICE_FLAGS_Int(1 << SPA_DATA_MemFd));
		params[1] = spa_pod_builder_add_object(
		    &b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta, SPA_PARAM_META_type,
		    SPA_POD_Id(SPA_META_Header), SPA_PARAM_META_size,
		    SPA_POD_Int(sizeof(struct spa_meta_header)));
		pw_stream_update_params(a->stream, params, 2);
		return;
	}
	a->memfd = 0;
	if (mod->flags & SPA_POD_PROP_FLAG_DONT_FIXATE) {
		// Fixate: the first modifier both sides list that the GPU allocates.
		uint32_t n_vals = 0, choice = 0;
		const struct spa_pod *vals = spa_pod_get_values(&mod->value, &n_vals, &choice);
		const int64_t *mods = SPA_POD_BODY_CONST(vals);
		uint64_t pick = DRM_FORMAT_MOD_INVALID;
		for (uint32_t i = (n_vals > 1 ? 1 : 0); i < n_vals; i++) {
			uint64_t m = (uint64_t)mods[i];
			struct gbm_bo *bo = gbm_bo_create_with_modifiers2(
			    a->gbm, (uint32_t)a->w, (uint32_t)a->h, GBM_FORMAT_XRGB8888, &m, 1,
			    GBM_BO_USE_RENDERING);
			if (bo) {
				gbm_bo_destroy(bo);
				pick = m;
				break;
			}
		}
		if (pick == DRM_FORMAT_MOD_INVALID)
			die("no modifier both sides support allocates");
		fprintf(stderr, "dmabuf_source: fixating modifier 0x%llx\n", (unsigned long long)pick);
		a->modifier = pick;
		a->fixated = 1;
		const struct spa_pod *params[1];
		params[0] = build_format(a, &b, &pick, 1, 1);
		pw_stream_update_params(a->stream, params, 1);
		return;
	}
	const struct spa_pod *params[2];
	params[0] = spa_pod_builder_add_object(
	    &b, SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers, SPA_PARAM_BUFFERS_buffers,
	    SPA_POD_CHOICE_RANGE_Int(4, 2, MAX_BUFFERS), SPA_PARAM_BUFFERS_blocks, SPA_POD_Int(1),
	    SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(1 << SPA_DATA_DmaBuf));
	params[1] = spa_pod_builder_add_object(
	    &b, SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta, SPA_PARAM_META_type,
	    SPA_POD_Id(SPA_META_Header), SPA_PARAM_META_size,
	    SPA_POD_Int(sizeof(struct spa_meta_header)));
	pw_stream_update_params(a->stream, params, 2);
}

static void on_add_buffer(void *data, struct pw_buffer *pwb) {
	struct app *a = data;
	struct spa_data *d = pwb->buffer->datas;
	if (a->memfd) {
		// MemFd, allocated here as for the DMA-BUFs (ALLOC_BUFFERS), tightly packed BGRx.
		uint32_t size = (uint32_t)(a->w * 4 * a->h);
		int fd = memfd_create("dmabuf_source", MFD_CLOEXEC);
		if (fd < 0 || ftruncate(fd, size) < 0)
			die("memfd");
		void *map = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
		if (map == MAP_FAILED)
			die("mmap");
		d[0].type = SPA_DATA_MemFd;
		d[0].flags = SPA_DATA_FLAG_READWRITE;
		d[0].fd = fd;
		d[0].mapoffset = 0;
		d[0].maxsize = size;
		d[0].data = map;
		d[0].chunk->offset = 0;
		d[0].chunk->stride = a->w * 4;
		d[0].chunk->size = size;
		pwb->user_data = NULL;
		fprintf(stderr, "dmabuf_source: memfd buffer fd %d size %u\n", fd, size);
		return;
	}
	struct buf *buf = calloc(1, sizeof(*buf));
	uint64_t m = a->modifier;
	buf->bo = gbm_bo_create_with_modifiers2(a->gbm, (uint32_t)a->w, (uint32_t)a->h,
						GBM_FORMAT_XRGB8888, &m, 1, GBM_BO_USE_RENDERING);
	if (!buf->bo)
		die("gbm_bo_create_with_modifiers2");
	buf->fd = gbm_bo_get_fd(buf->bo);
	uint32_t stride = gbm_bo_get_stride_for_plane(buf->bo, 0);
	uint32_t offset = gbm_bo_get_offset(buf->bo, 0);
	EGLint attrs[] = {EGL_WIDTH,
			  a->w,
			  EGL_HEIGHT,
			  a->h,
			  EGL_LINUX_DRM_FOURCC_EXT,
			  DRM_FORMAT_XRGB8888,
			  EGL_DMA_BUF_PLANE0_FD_EXT,
			  buf->fd,
			  EGL_DMA_BUF_PLANE0_OFFSET_EXT,
			  (EGLint)offset,
			  EGL_DMA_BUF_PLANE0_PITCH_EXT,
			  (EGLint)stride,
			  EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
			  (EGLint)(m & 0xffffffff),
			  EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
			  (EGLint)(m >> 32),
			  EGL_NONE};
	buf->image = a->create_image(a->dpy, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, NULL, attrs);
	if (buf->image == EGL_NO_IMAGE_KHR)
		die("eglCreateImageKHR");
	glGenTextures(1, &buf->tex);
	glBindTexture(GL_TEXTURE_2D, buf->tex);
	a->image_target(GL_TEXTURE_2D, buf->image);
	glGenFramebuffers(1, &buf->fbo);
	glBindFramebuffer(GL_FRAMEBUFFER, buf->fbo);
	glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, buf->tex, 0);
	if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
		die("framebuffer incomplete");
	d[0].type = SPA_DATA_DmaBuf;
	d[0].flags = SPA_DATA_FLAG_READWRITE;
	d[0].fd = buf->fd;
	d[0].mapoffset = 0;
	d[0].maxsize = stride * (uint32_t)a->h;
	d[0].data = NULL;
	d[0].chunk->offset = offset;
	d[0].chunk->stride = (int32_t)stride;
	d[0].chunk->size = stride * (uint32_t)a->h;
	pwb->user_data = buf;
	fprintf(stderr, "dmabuf_source: buffer fd %d stride %u modifier 0x%llx\n", buf->fd, stride,
		(unsigned long long)m);
}

static void on_remove_buffer(void *data, struct pw_buffer *pwb) {
	struct app *a = data;
	struct buf *buf = pwb->user_data;
	struct spa_data *d = pwb->buffer->datas;
	if (d[0].type == SPA_DATA_MemFd) {
		munmap(d[0].data, d[0].maxsize);
		close((int)d[0].fd);
		return;
	}
	if (!buf)
		return;
	glDeleteFramebuffers(1, &buf->fbo);
	glDeleteTextures(1, &buf->tex);
	a->destroy_image(a->dpy, buf->image);
	close(buf->fd);
	gbm_bo_destroy(buf->bo);
	free(buf);
	pwb->user_data = NULL;
}

// Frame n into the bound framebuffer, as a compositor paints: a clear to black, then the
// picture, drawn by a fragment shader that loops `work` times per pixel.
static void render_shaded(struct app *a, uint32_t n) {
	uint32_t c = n % (1u << BITS);
	uint32_t code = c ^ (c >> 1);
	glViewport(0, 0, a->w, a->h);
	glClearColor(0, 0, 0, 1);
	glClear(GL_COLOR_BUFFER_BIT);
	glUseProgram(a->program);
	glUniform1f(a->u_code, (float)code);
	glUniform1f(a->u_width, (float)a->w);
	glBindBuffer(GL_ARRAY_BUFFER, a->vbo);
	glEnableVertexAttribArray(0);
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, 0);
	glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
}

static GLuint compile(GLenum type, const char *src) {
	GLuint s = glCreateShader(type);
	glShaderSource(s, 1, &src, NULL);
	glCompileShader(s);
	GLint ok = 0;
	glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
	if (!ok) {
		char log[1024];
		glGetShaderInfoLog(s, sizeof(log), NULL, log);
		fprintf(stderr, "dmabuf_source: shader: %s\n", log);
		die("shader compile");
	}
	return s;
}

static void init_shader(struct app *a) {
	static const char *vs = "attribute vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }";
	char fs[2048];
	// Cell k of 24: bit k/2 of the Gray code (most significant first), then its complement;
	// light 230, dark 60. The loop only burns GPU time; its result is multiplied away.
	snprintf(fs, sizeof(fs),
		 "precision highp float;\n"
		 "uniform float code; uniform float width;\n"
		 "void main() {\n"
		 "  float cell = floor(gl_FragCoord.x * %d.0 / width);\n"
		 "  float bitpos = %d.0 - floor(cell / 2.0);\n"
		 "  float bit = mod(floor(code / pow(2.0, bitpos)), 2.0);\n"
		 "  float light = mod(cell, 2.0) < 0.5 ? bit : 1.0 - bit;\n"
		 "  float acc = 0.0;\n"
		 "  for (int i = 0; i < %d; i++) acc += sin(acc + gl_FragCoord.y * 0.001 + float(i));\n"
		 "  float g = (light > 0.5 ? 230.0 : 60.0) / 255.0 + acc * 1e-12;\n"
		 "  gl_FragColor = vec4(g, g, g, 1.0);\n"
		 "}\n",
		 CELLS, BITS - 1, a->work);
	GLuint p = glCreateProgram();
	glAttachShader(p, compile(GL_VERTEX_SHADER, vs));
	glAttachShader(p, compile(GL_FRAGMENT_SHADER, fs));
	glBindAttribLocation(p, 0, "p");
	glLinkProgram(p);
	a->program = p;
	a->u_code = glGetUniformLocation(p, "code");
	a->u_width = glGetUniformLocation(p, "width");
	static const float quad[] = {-1, -1, 1, -1, -1, 1, 1, 1};
	glGenBuffers(1, &a->vbo);
	glBindBuffer(GL_ARRAY_BUFFER, a->vbo);
	glBufferData(GL_ARRAY_BUFFER, sizeof(quad), quad, GL_STATIC_DRAW);
}

// Frame n into the bound framebuffer: one scissored clear per cell, full height.
static void render(struct app *a, uint32_t n) {
	uint32_t c = n % (1u << BITS);
	uint32_t code = c ^ (c >> 1);
	glViewport(0, 0, a->w, a->h);
	glEnable(GL_SCISSOR_TEST);
	for (int cell = 0; cell < CELLS; cell++) {
		int bit = (code >> (BITS - 1 - cell / 2)) & 1;
		int light = (cell % 2 == 0) ? bit : !bit;
		int x0 = (int)((long long)cell * a->w / CELLS);
		int x1 = (int)((long long)(cell + 1) * a->w / CELLS);
		float g = (light ? 230 : 60) / 255.0f;
		glScissor(x0, 0, x1 - x0, a->h);
		glClearColor(g, g, g, 1.0f);
		glClear(GL_COLOR_BUFFER_BIT);
	}
	glDisable(GL_SCISSOR_TEST);
}

static void on_process(void *data) {
	struct app *a = data;
	struct pw_buffer *pwb = pw_stream_dequeue_buffer(a->stream);
	if (!pwb)
		return;
	struct buf *buf = pwb->user_data;
	struct spa_buffer *sb = pwb->buffer;
	if (a->memfd) {
		// KWin's MemFd path: draw into a buffer of its own, then download into the memfd.
		if (!sb->datas[0].data || sb->datas[0].maxsize < (uint32_t)(a->w * 4 * a->h)) {
			fprintf(stderr, "dmabuf_source: memfd buffer unusable: data %p maxsize %u\n",
				sb->datas[0].data, sb->datas[0].maxsize);
			pw_stream_queue_buffer(a->stream, pwb);
			return;
		}
		if (!a->shadow_fbo) {
			glGenTextures(1, &a->shadow_tex);
			glBindTexture(GL_TEXTURE_2D, a->shadow_tex);
			glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, a->w, a->h, 0, GL_RGBA, GL_UNSIGNED_BYTE,
				     NULL);
			glGenFramebuffers(1, &a->shadow_fbo);
			glBindFramebuffer(GL_FRAMEBUFFER, a->shadow_fbo);
			glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D,
					       a->shadow_tex, 0);
			if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
				die("shadow framebuffer incomplete");
		}
		glBindFramebuffer(GL_FRAMEBUFFER, a->shadow_fbo);
		render_shaded(a, a->frame);
		// The cells are grey (R = G = B), so RGBA bytes are BGRx bytes. glReadPixels waits
		// for the drawing.
		glReadPixels(0, 0, a->w, a->h, GL_RGBA, GL_UNSIGNED_BYTE, sb->datas[0].data);
		sb->datas[0].chunk->offset = 0;
		sb->datas[0].chunk->stride = a->w * 4;
		sb->datas[0].chunk->size = (uint32_t)(a->w * 4 * a->h);
	} else {
		if (!buf) {
			pw_stream_queue_buffer(a->stream, pwb);
			return;
		}
		glBindFramebuffer(GL_FRAMEBUFFER, buf->fbo);
		if (a->nosync) {
			render_shaded(a, a->frame);
			// KWin without a SyncTimeline consumer: queue at once; implicit sync only.
			glFlush();
		} else {
			render(a, a->frame);
			// Finish before queueing (the measurements of #763).
			glFinish();
		}
	}
	struct spa_meta_header *h = spa_buffer_find_meta_data(sb, SPA_META_Header, sizeof(*h));
	if (h) {
		h->flags = 0;
		h->seq = a->frame;
		h->pts = (int64_t)a->frame * 1000000000ll / a->fps;
	}
	sb->datas[0].chunk->flags = SPA_CHUNK_FLAG_NONE;
	pw_stream_queue_buffer(a->stream, pwb);
	a->frame++;
	if (++a->rendered % 600 == 0)
		fprintf(stderr, "dmabuf_source: %d frames\n", a->rendered);
}

static const struct pw_stream_events events = {
    PW_VERSION_STREAM_EVENTS,
    .state_changed = on_state,
    .param_changed = on_param_changed,
    .add_buffer = on_add_buffer,
    .remove_buffer = on_remove_buffer,
    .process = on_process,
};

static void on_timer(void *data, uint64_t expirations) {
	struct app *a = data;
	(void)expirations;
	pw_stream_trigger_process(a->stream);
}

static void init_egl(struct app *a, const char *node) {
	int fd = open(node, O_RDWR | O_CLOEXEC);
	if (fd < 0)
		die("cannot open the render node");
	a->gbm = gbm_create_device(fd);
	if (!a->gbm)
		die("gbm_create_device");
	PFNEGLGETPLATFORMDISPLAYEXTPROC get_display =
	    (void *)eglGetProcAddress("eglGetPlatformDisplayEXT");
	a->dpy = get_display(EGL_PLATFORM_GBM_KHR, a->gbm, NULL);
	if (a->dpy == EGL_NO_DISPLAY || !eglInitialize(a->dpy, NULL, NULL))
		die("eglInitialize");
	eglBindAPI(EGL_OPENGL_ES_API);
	EGLint ctx_attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
	a->ctx = eglCreateContext(a->dpy, EGL_NO_CONFIG_KHR, EGL_NO_CONTEXT, ctx_attrs);
	if (a->ctx == EGL_NO_CONTEXT)
		die("eglCreateContext");
	if (!eglMakeCurrent(a->dpy, EGL_NO_SURFACE, EGL_NO_SURFACE, a->ctx))
		die("eglMakeCurrent");
	a->create_image = (void *)eglGetProcAddress("eglCreateImageKHR");
	a->destroy_image = (void *)eglGetProcAddress("eglDestroyImageKHR");
	a->image_target = (void *)eglGetProcAddress("glEGLImageTargetTexture2DOES");
	PFNEGLQUERYDMABUFMODIFIERSEXTPROC query =
	    (void *)eglGetProcAddress("eglQueryDmaBufModifiersEXT");
	a->n_mods = 0;
	a->mods[a->n_mods++] = DRM_FORMAT_MOD_LINEAR;
	if (query) {
		uint64_t mods[MAX_MODS];
		EGLBoolean external[MAX_MODS];
		EGLint n = 0;
		if (query(a->dpy, DRM_FORMAT_XRGB8888, MAX_MODS, mods, external, &n)) {
			for (int i = 0; i < n && a->n_mods < MAX_MODS; i++)
				if (!external[i] && mods[i] != DRM_FORMAT_MOD_LINEAR)
					a->mods[a->n_mods++] = mods[i];
		}
	}
	fprintf(stderr, "dmabuf_source: %s, %s, %d modifiers\n", glGetString(GL_RENDERER), node,
		a->n_mods);
}

int main(int argc, char **argv) {
	if (argc < 5)
		die("usage: dmabuf_source <width> <height> <fps> <node-id-file> [render-node] "
		    "[modifier: linear|any]");
	struct app a = {0};
	a.w = atoi(argv[1]);
	a.h = atoi(argv[2]);
	a.fps = atoi(argv[3]);
	a.node_file = argv[4];
	init_egl(&a, argc > 5 ? argv[5] : "/dev/dri/renderD128");
	const char *sync = getenv("DMABUF_SOURCE_SYNC");
	a.nosync = sync && strcmp(sync, "none") == 0;
	const char *work = getenv("DMABUF_SOURCE_WORK");
	a.work = work ? atoi(work) : 200;
	init_shader(&a);
	fprintf(stderr, "dmabuf_source: sync %s, work %d\n", a.nosync ? "none" : "finish", a.work);
	if (argc > 6 && strcmp(argv[6], "linear") == 0)
		a.n_mods = 1;
	pw_init(&argc, &argv);
	a.loop = pw_main_loop_new(NULL);
	a.stream = pw_stream_new_simple(
	    pw_main_loop_get_loop(a.loop), "fluxer-consistency",
	    pw_properties_new(PW_KEY_MEDIA_CLASS, "Video/Source", PW_KEY_NODE_NAME,
			      "fluxer-consistency", NULL),
	    &events, &a);
	uint8_t buffer[4096];
	struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buffer, sizeof(buffer));
	const struct spa_pod *params[2];
	params[0] = build_format(&a, &b, a.mods, a.n_mods, 0);
	// As a compositor: the same format without a modifier, for MemFd consumers.
	params[1] = build_format(&a, &b, NULL, 0, -1);
	if (pw_stream_connect(a.stream, PW_DIRECTION_OUTPUT, PW_ID_ANY,
			      PW_STREAM_FLAG_DRIVER | PW_STREAM_FLAG_ALLOC_BUFFERS, params, 2) < 0)
		die("pw_stream_connect");
	struct spa_source *timer =
	    pw_loop_add_timer(pw_main_loop_get_loop(a.loop), on_timer, &a);
	struct timespec interval = {0, 1000000000l / a.fps};
	pw_loop_update_timer(pw_main_loop_get_loop(a.loop), timer, &interval, &interval, false);
	pw_main_loop_run(a.loop);
	return 0;
}

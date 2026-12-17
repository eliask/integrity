/*
 * Record delivery paths, run as histories that emit the rig's trace format (JSON lines on stdout),
 * and the record comparison cells. The OpenBSD guest has no Python, so the controller, the readers
 * and the event writer are all here; the same file builds on the Linux guest. Event names and
 * fields are those of notes_internal/kernel-tty/observations.md; the judge in observe.py reads the
 * traces unchanged.
 *
 *   cc -Wall -O0 -o bsdrecord bsdrecord.c -lutil
 *   ./bsdrecord successor TRANSPORT [tagged] [unread]   a trace, judged by observe.py
 *   ./bsdrecord cell NAME TRANSPORT                      measurement lines (record_compare.py)
 *   ./bsdrecord all TRANSPORT                            every cell
 *
 * TRANSPORT is one of
 *   remote     pty master write in TIOCREMOTE mode, reader reads the slave (OpenBSD only)
 *   seqpacket  AF_UNIX SOCK_SEQPACKET
 *   stream     AF_UNIX SOCK_STREAM, 5-byte frame header (type, native u32 length)
 *   ttyframe   the same frames written to a pty master, the reader's slave in raw mode
 *
 * One consumer, four adapters: the consumer calls rec_send and rec_recv and learns about the
 * transport only through the flags rec_recv returns. Each transport's library code sits between
 * "lib:NAME begin" and "lib:NAME end" so that record_compare.py can count what it costs.
 *
 * successor: a ten-byte record is authorized for reader rA. rA reads three bytes and exits (or,
 * with "unread", reads nothing). A successor, rB, then reads. With "tagged" the record starts with
 * the recipient's name, rB refuses what is not addressed to it, and the sender takes rB's report
 * as the acknowledgement instead of the write's return.
 */
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/uio.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <termios.h>
#ifdef __linux__
#include <pty.h>
#else
#include <util.h>
#endif

enum { REMOTE, SEQ, STREAM, TTYF };
static const char *kname[] = {"remote", "seqpacket", "stream", "ttyframe"};

#define HDR 5
#define RBSZ (1 << 20)
#define F_TRUNC 1 /* the record was longer than the buffer; the excess was lost or is still queued */
#define F_FULL 2  /* the read filled the buffer: the record may continue */
#define F_ZERO 4  /* returned 0: an empty record or end of input, the transport cannot say which */
#define F_EOF 8   /* end of input, definitely */
#define F_TORN 16 /* end of input inside a frame */

struct ch {
	int k, s, r, m;        /* kind, sender fd, reader fd, pty master (or -1) */
	unsigned char *rb;     /* reader read-ahead, framed kinds */
	size_t rn;
	long sys_s, sys_r;     /* read/write system calls issued by the library */
	long cp_s, cp_r;       /* bytes the library copied in user space */
	int type;              /* type byte of the last frame received */
};

static int on = 1;

static long remain(const struct timespec *t0, int ms) {
	struct timespec t1;
	long left;

	if (ms < 0)
		return -1;
	clock_gettime(CLOCK_MONOTONIC, &t1);
	left = ms - ((t1.tv_sec - t0->tv_sec) * 1000 + (t1.tv_nsec - t0->tv_nsec) / 1000000);
	return left > 0 ? left : 0;
}

/* ---- lib:remote begin */
static int open_remote(struct ch *c) {
#ifdef TIOCREMOTE
	int m, sl;

	if (openpty(&m, &sl, NULL, NULL, NULL) == -1)
		return -1;
	if (ioctl(m, TIOCREMOTE, &on) == -1)
		return -1;
	c->s = c->m = m;
	c->r = sl;
	return 0;
#else
	return -1;
#endif
}

static ssize_t send_remote(struct ch *c, const void *b, size_t n) {
	c->sys_s++;
	return write(c->s, b, n); /* a short count is an incomplete operation, not progress */
}

static ssize_t recv_remote(struct ch *c, void *b, size_t cap, int *fl, int ms) {
	struct pollfd p = {c->r, POLLIN, 0};
	ssize_t n;

	if (poll(&p, 1, ms) == 0) {
		errno = EAGAIN;
		return -1;
	}
	c->sys_r++;
	n = read(c->r, b, cap); /* cap must be at least 8192 or a record is cut at an unknowable place */
	if (n == 0)
		*fl |= F_ZERO;
	else if (n == (ssize_t)cap)
		*fl |= F_FULL;
	return n;
}
/* ---- lib:remote end */

/* ---- lib:seqpacket begin */
static int open_seq(struct ch *c) {
	int fd[2];

	if (socketpair(AF_UNIX, SOCK_SEQPACKET, 0, fd) == -1)
		return -1;
	c->s = fd[0];
	c->r = fd[1];
	return 0;
}

static ssize_t send_seq(struct ch *c, const void *b, size_t n) {
	c->sys_s++;
	return send(c->s, b, n, 0);
}

static ssize_t recv_seq(struct ch *c, void *b, size_t cap, int *fl, int ms) {
	struct pollfd p = {c->r, POLLIN, 0};
	struct iovec v = {b, cap};
	struct msghdr m;
	ssize_t n;

	if (poll(&p, 1, ms) == 0) {
		errno = EAGAIN;
		return -1;
	}
	memset(&m, 0, sizeof m);
	m.msg_iov = &v;
	m.msg_iovlen = 1;
	c->sys_r++;
	n = recvmsg(c->r, &m, 0);
	if (n == 0)
		*fl |= F_ZERO;
	if (n >= 0 && (m.msg_flags & MSG_TRUNC))
		*fl |= F_TRUNC;
	return n;
}
/* ---- lib:seqpacket end */

/* ---- lib:stream begin */
static int open_stream(struct ch *c) {
	int fd[2];

	if (socketpair(AF_UNIX, SOCK_STREAM, 0, fd) == -1)
		return -1;
	c->s = fd[0];
	c->r = fd[1];
	return 0;
}

/* direct: one writev of header and the caller's buffer, a single attempt, the raw count comes back.
 * resident: the frame is assembled in the library's own memory and written until done. */
static ssize_t send_framed(struct ch *c, int type, const void *b, size_t n, int resident) {
	unsigned char h[HDR];
	uint32_t len = (uint32_t)n;

	h[0] = (unsigned char)type;
	memcpy(h + 1, &len, 4);
	if (!resident) {
		struct iovec v[2] = {{h, HDR}, {(void *)b, n}};

		c->sys_s++;
		return writev(c->s, v, 2);
	} else {
		unsigned char *f = malloc(HDR + n);
		size_t off = 0;

		memcpy(f, h, HDR);
		memcpy(f + HDR, b, n);
		c->cp_s += n;
		while (off < HDR + n) {
			struct pollfd p = {c->s, POLLOUT, 0};
			ssize_t k;

			c->sys_s++;
			k = write(c->s, f + off, HDR + n - off);
			if (k < 0 && errno == EAGAIN) {
				poll(&p, 1, 1000);
				continue;
			}
			if (k < 0) {
				free(f);
				return -1;
			}
			off += k;
		}
		free(f);
		return n;
	}
}

/* One complete frame, reassembled from whatever the stream delivers. EOF inside a frame is F_TORN. */
static ssize_t recv_framed(struct ch *c, void *b, size_t cap, int *fl, int ms) {
	struct timespec t0;

	clock_gettime(CLOCK_MONOTONIC, &t0);
	for (;;) {
		struct pollfd p = {c->r, POLLIN, 0};
		uint32_t len;
		ssize_t k;

		if (c->rn >= HDR) {
			memcpy(&len, c->rb + 1, 4);
			if (len > RBSZ - HDR) {
				*fl |= F_TORN;
				errno = EMSGSIZE;
				return -1;
			}
			if (c->rn >= HDR + len) {
				size_t n = len < cap ? len : cap;

				memcpy(b, c->rb + HDR, n);
				c->cp_r += n;
				c->type = c->rb[0];
				if (len > cap)
					*fl |= F_TRUNC;
				memmove(c->rb, c->rb + HDR + len, c->rn - HDR - len);
				c->rn -= HDR + len;
				return n;
			}
		}
		if (poll(&p, 1, (int)remain(&t0, ms)) == 0) {
			errno = EAGAIN;
			return -1;
		}
		c->sys_r++;
		k = read(c->r, c->rb + c->rn, RBSZ - c->rn);
		if (k == 0) {
			*fl |= F_EOF | (c->rn ? F_TORN : 0);
			return 0;
		}
		if (k < 0 && errno != EAGAIN && errno != EINTR)
			return -1;
		if (k > 0)
			c->rn += k;
	}
}
/* A frame the library has already read ahead: the descriptor will not say so. */
static int buffered(struct ch *c) {
	uint32_t len;

	if (c->rn < HDR)
		return 0;
	memcpy(&len, c->rb + 1, 4);
	return c->rn >= HDR + len;
}
/* ---- lib:stream end */

/* ---- lib:ttyframe begin */
static int open_ttyf(struct ch *c) {
	struct termios t;
	int m, sl;

	if (openpty(&m, &sl, NULL, NULL, NULL) == -1)
		return -1;
	tcgetattr(sl, &t);
	cfmakeraw(&t); /* no ISIG, ICANON, ECHO, ICRNL, IXON, OPOST: the frame bytes must pass unread */
	tcsetattr(sl, TCSANOW, &t);
	c->s = c->m = m;
	c->r = sl;
	return 0;
}
/* ---- lib:ttyframe end */

static struct ch *mk(int k) {
	struct ch *c = calloc(1, sizeof *c);
	int ok;

	c->k = k;
	c->m = -1;
	c->rb = malloc(RBSZ);
	switch (k) {
	case REMOTE: ok = open_remote(c); break;
	case SEQ: ok = open_seq(c); break;
	case STREAM: ok = open_stream(c); break;
	default: ok = open_ttyf(c); break;
	}
	if (ok == -1) {
		free(c->rb);
		free(c);
		return NULL;
	}
	fcntl(c->s, F_SETFL, fcntl(c->s, F_GETFL) | O_NONBLOCK);
	fcntl(c->r, F_SETFL, fcntl(c->r, F_GETFL) | O_NONBLOCK);
	return c;
}

static int framed(struct ch *c) { return c->k == STREAM || c->k == TTYF; }

/* The consumer's two calls. send: the raw count of one attempt (for framed kinds the bytes put on
 * the wire, header included). */
static ssize_t rec_send(struct ch *c, const void *b, size_t n) {
	switch (c->k) {
	case REMOTE: return send_remote(c, b, n);
	case SEQ: return send_seq(c, b, n);
	default: return send_framed(c, 'R', b, n, 0);
	}
}

/* Send until the whole record is accepted, waiting for space; returns n or -1. */
static ssize_t rec_send_all(struct ch *c, const void *b, size_t n) {
	for (;;) {
		struct pollfd p = {c->s, POLLOUT, 0};
		ssize_t k;

		if (framed(c))
			return send_framed(c, 'R', b, n, 1);
		k = rec_send(c, b, n);
		if (k < 0 && errno == EAGAIN) {
			poll(&p, 1, 1000);
			continue;
		}
		return k == (ssize_t)n ? k : -1;
	}
}

static ssize_t rec_recv(struct ch *c, void *b, size_t cap, int *fl, int ms) {
	*fl = 0;
	switch (c->k) {
	case REMOTE: return recv_remote(c, b, cap, fl, ms);
	case SEQ: return recv_seq(c, b, cap, fl, ms);
	default: return recv_framed(c, b, cap, fl, ms);
	}
}

/* ---- output */
static int seq;
static const char *src = "controller";
static const char *rid = NULL;

static void hex(char *out, const unsigned char *p, int n) {
	for (int i = 0; i < n; i++)
		sprintf(out + 2 * i, "%02x", p[i]);
	out[2 * n] = 0;
}

/* One trace event: fixed head, then caller-supplied fields (already JSON). */
static void emit(const char *ev, const char *fmt, ...) {
	struct timespec ts;
	char body[1024], line[1400];
	va_list ap;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	va_start(ap, fmt);
	vsnprintf(body, sizeof body, fmt, ap);
	va_end(ap);
	snprintf(line, sizeof line,
	    "{\"seq\": %d, \"t\": %lld.%06ld, \"src\": \"%s\", \"ev\": \"%s\"%s%s%s%s}\n",
	    ++seq, (long long)ts.tv_sec, ts.tv_nsec / 1000, src, ev,
	    rid ? ", \"recipient\": \"" : "", rid ? rid : "", rid ? "\"" : "", body);
	write(1, line, strlen(line));
}

static const char *osname(void) {
	static struct utsname u;

	if (!u.sysname[0])
		uname(&u);
	return u.sysname;
}

/* One measurement line. */
static void out(const char *cell, int k, const char *fmt, ...) {
	char body[2048];
	va_list ap;

	va_start(ap, fmt);
	vsnprintf(body, sizeof body, fmt, ap);
	va_end(ap);
	printf("{\"cell\": \"%s\", \"transport\": \"%s\", \"os\": \"%s\", %s}\n", cell, kname[k], osname(), body);
	fflush(stdout);
}

/* A receive, as compact text: "n/FLAGS" or "none" (nothing arrived) or the error. */
static const char *show(ssize_t n, int fl) {
	static char buf[8][48];
	static int i;
	char *s = buf[i++ & 7], f[8] = "";

	if (n < 0) {
		snprintf(s, 48, "%s", errno == EAGAIN ? "none" : strerror(errno));
		return s;
	}
	if (fl & F_TRUNC) strcat(f, "T");
	if (fl & F_FULL) strcat(f, "F");
	if (fl & F_ZERO) strcat(f, "Z");
	if (fl & F_EOF) strcat(f, "E");
	if (fl & F_TORN) strcat(f, "X");
	snprintf(s, 48, "%zd%s%s", n, f[0] ? "/" : "", f);
	return s;
}

/* A send result, with the error name. */
static const char *ewhat(ssize_t n, int err) {
	static char buf[8][48];
	static int i;
	char *s = buf[i++ & 7];

	if (n >= 0)
		snprintf(s, 48, "%zd", n);
	else
		snprintf(s, 48, "-1:%s", err == EAGAIN ? "EAGAIN" : err == EFAULT ? "EFAULT" : err == EMSGSIZE ? "EMSGSIZE" :
		    err == EPIPE ? "EPIPE" : err == ECONNRESET ? "ECONNRESET" : err == EIO ? "EIO" : strerror(err));
	return s;
}

/* Drain the reader: every record that arrives within ms of the last, as "n/flags n/flags ...". */
static const char *drain(struct ch *c, int ms, size_t cap) {
	static char buf[8][512];
	static int i;
	char *s = buf[i++ & 7];
	unsigned char *b = malloc(cap);
	size_t off = 0;
	int fl, got = 0;
	ssize_t n;

	s[0] = 0;
	while (got < 40 && (n = rec_recv(c, b, cap, &fl, ms)) >= 0) {
		off += snprintf(s + off, 512 - off, "%s%s", got ? " " : "", show(n, fl));
		got++;
		if (n == 0 && (fl & F_EOF))
			break;
	}
	if (!got)
		snprintf(s, 512, "none");
	free(b);
	return s;
}

static void pat(unsigned char *p, size_t n, int seed) {
	for (size_t i = 0; i < n; i++)
		p[i] = (unsigned char)('A' + (i + seed) % 26);
}

/* ---- cells */

/* extent: an empty record, and the same read after the end of input. */
static void cell_empty(int k) {
	struct ch *c = mk(k);
	unsigned char b[64];
	char r[3][48];
	ssize_t s0, s1, n;
	int fl;

	if (!c) return;
	s0 = rec_send_all(c, "", 0);
	n = rec_recv(c, b, sizeof b, &fl, 300);
	snprintf(r[0], 48, "%s", show(n, fl));
	s1 = rec_send_all(c, "X", 1);
	n = rec_recv(c, b, sizeof b, &fl, 300);
	snprintf(r[1], 48, "%s", show(n, fl));
	close(c->s);
	n = rec_recv(c, b, sizeof b, &fl, 300);
	snprintf(r[2], 48, "%s", show(n, fl));
	out("empty", k, "\"send_empty\": \"%zd\", \"recv_empty\": \"%s\", \"send_x\": \"%zd\", \"recv_x\": \"%s\", "
	    "\"recv_after_sender_close\": \"%s\", \"empty_differs_from_end\": %s",
	    s0, r[0], s1, r[1], r[2], strcmp(r[0], r[2]) ? "true" : "false");
}

/* extent: five identical records through a blocked writer; none may merge. */
static void cell_repeated(int k) {
	struct ch *c = mk(k);
	unsigned char b[64];
	pid_t pid;
	int fl, got = 0, sizes_ok = 1;
	ssize_t n;

	if (!c) return;
	if ((pid = fork()) == 0) {
		alarm(60); /* a stuck helper ends itself: guests are shared */
		for (int i = 0; i < 5; i++)
			rec_send_all(c, "x", 1);
		_exit(0);
	}
	while (got < 8 && (n = rec_recv(c, b, sizeof b, &fl, 500)) >= 0) {
		got++;
		if (n != 1) sizes_ok = 0;
	}
	waitpid(pid, NULL, 0);
	out("repeated", k, "\"sent\": 5, \"records_read\": %d, \"each_one_byte\": %s", got, sizes_ok ? "true" : "false");
}

/* extent: a 100-byte record into a 40-byte buffer, then a 16-byte record into a 16-byte buffer. */
static void cell_short(int k) {
	struct ch *c = mk(k);
	unsigned char rec[100], b[256];
	char s[5][48];
	int fl;
	ssize_t n;

	if (!c) return;
	pat(rec, 100, 0);
	rec_send_all(c, rec, 100);
	for (int i = 0; i < 3; i++) {
		n = rec_recv(c, b, 40, &fl, 300);
		snprintf(s[i], 48, "%s", show(n, fl));
	}
	pat(rec, 16, 3);
	rec_send_all(c, rec, 16);
	for (int i = 3; i < 5; i++) {
		n = rec_recv(c, b, 16, &fl, 300);
		snprintf(s[i], 48, "%s", show(n, fl));
	}
	out("short", k, "\"short_buffer_reads\": \"%s | %s | %s\", \"exact_length_reads\": \"%s | %s\"",
	    s[0], s[1], s[2], s[3], s[4]);
}

/* capacity: a 20000-byte record in one attempt. */
static void cell_oversize(int k) {
	struct ch *c = mk(k);
	unsigned char *rec = malloc(20000);
	ssize_t n;
	int e;

	if (!c) return;
	pat(rec, 20000, 0);
	n = rec_send(c, rec, 20000);
	e = errno;
	out("oversize", k, "\"send_20000\": \"%s\", \"reader_gets\": \"%s\"", ewhat(n, e), drain(c, 200, 65536));
}

/* capacity: the largest record one attempt takes into an empty channel. */
static void cell_maxsize(int k) {
	struct ch *c = mk(k);
	unsigned char *rec = malloc(8 << 20);
	ssize_t n;
	long lo = 1, hi = 8 << 20;
	int e;

	if (!c) return;
	pat(rec, 8 << 20, 0);
	if (k == SEQ) {
		while (lo < hi) { /* the largest n that is accepted whole */
			long mid = (lo + hi + 1) / 2;

			n = rec_send(c, rec, mid);
			if (n == mid) lo = mid; else hi = mid - 1;
			drain(c, 0, 8 << 20);
		}
		n = rec_send(c, rec, lo + 1);
		e = errno;
		out("maxsize", k, "\"largest_accepted\": %ld, \"next_larger\": \"%s\", \"note\": \"whole or nothing\"", lo, ewhat(n, e));
	} else {
		n = rec_send(c, rec, 4 << 20);
		e = errno;
		out("maxsize", k, "\"attempt_4MiB\": \"%s\", \"note\": \"%s\"", ewhat(n, e), framed(c) ?
		    "bytes accepted on the wire, header included; the rest of the frame is the sender's to finish" :
		    "short count, no error");
	}
}

/* publication: a source buffer that faults after `before` of `total` bytes. */
static void cell_fault(int k, int total, int before, const char *name) {
	struct ch *c = mk(k);
	long pg = sysconf(_SC_PAGESIZE);
	long span = ((total + pg - 1) / pg + 1) * pg;
	unsigned char *map, *p;
	ssize_t n, m;
	char first[512], send[48], next[48];
	int e, wire;

	if (!c) return;
	wire = total + (framed(c) ? HDR : 0);
	map = mmap(NULL, span + pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
	mprotect(map + span, pg, PROT_NONE);
	p = map + span - before;
	pat(p, before, 0);
	n = rec_send(c, p, total);
	e = errno;
	snprintf(send, sizeof send, "%s", ewhat(n, e));
	snprintf(first, sizeof first, "%s", drain(c, 150, 1 << 18));
	m = rec_send_all(c, "NEXT", 4);
	e = errno;
	snprintf(next, sizeof next, "%s", ewhat(m, e));
	out(name, k, "\"total\": %d, \"readable_bytes\": %d, \"send\": \"%s\", \"partly_on_wire\": %s, \"reader_gets\": \"%s\", "
	    "\"next_send\": \"%s\", \"then_reader_gets\": \"%s\"", total, before, send,
	    n > 0 && n < wire ? "true" : "false", first, next, drain(c, 150, 1 << 18));
}

/* publication: the same, but the faulting page must be read from disk, with a reader spinning on
 * nonblocking reads. Needs RC_COLDFILE (an 8 KiB file); RC_COLD is a shell command that makes the
 * file's pages non-resident, for systems that cannot do that from the program. */
static void cell_cold(int k) {
	const char *file = getenv("RC_COLDFILE"), *cold = getenv("RC_COLD");
	long pg = sysconf(_SC_PAGESIZE);
	int trials = 20, split = 0, intact = 0, other = 0;
	char sample[96] = "";

	if (!file) {
		out("cold-page", k, "\"status\": \"not run: no RC_COLDFILE\"");
		return;
	}
	for (int t = 0; t < trials; t++) {
		struct ch *c = mk(k);
		int res[2], fd;
		unsigned char *map, *p, *b = malloc(1 << 16);
		pid_t pid;
		char line[128];

		if (cold && system(cold) != 0) /* before the file is opened: it may unmount the file system */
			errx(1, "RC_COLD failed");
		fd = open(file, O_RDONLY);
		if (!c || fd < 0)
			return;
#ifdef POSIX_FADV_DONTNEED
		posix_fadvise(fd, 0, 0, POSIX_FADV_DONTNEED);
#endif
		pipe(res);
		if ((pid = fork()) == 0) {
		alarm(60); /* a stuck helper ends itself: guests are shared */ /* the reader: spin on nonblocking reads, report record sizes */
			struct timespec a;
			size_t off = 0;
			int fl;
			ssize_t n;

			clock_gettime(CLOCK_MONOTONIC, &a);
			line[0] = 0;
			do {
				n = rec_recv(c, b, 1 << 16, &fl, 0);
				if (n >= 0 && off < 100)
					off += snprintf(line + off, sizeof line - off, "%s%zd", off ? "," : "", n);
			} while (remain(&a, 400));
			write(res[1], line, strlen(line) + 1);
			_exit(0);
		}
		usleep(50000);
		map = mmap(NULL, 2 * pg, PROT_READ | PROT_WRITE, MAP_ANON | MAP_PRIVATE, -1, 0);
		mmap(map + pg, pg, PROT_READ, MAP_SHARED | MAP_FIXED, fd, 0);
		p = map + pg - 150;
		pat(p, 150, 0);
		rec_send(c, p, 300);
		waitpid(pid, NULL, 0);
		memset(line, 0, sizeof line);
		read(res[0], line, sizeof line);
		if (!strcmp(line, "300")) intact++;
		else if (strchr(line, ',')) { split++; if (!sample[0]) snprintf(sample, sizeof sample, "%s", line); }
		else other++;
		munmap(map, 2 * pg);
		close(fd); close(res[0]); close(res[1]); close(c->s); close(c->r);
		free(b); free(c->rb); free(c);
	}
	out("cold-page", k, "\"trials\": %d, \"one_record_of_300\": %d, \"split_into_records\": %d, \"other\": %d, \"first_split\": \"%s\"",
	    trials, intact, split, other, sample);
}

/* backpressure: how many records a nonblocking sender can have outstanding. */
static void cell_backpressure(int k) {
	int sizes[2] = {1, 1000}, depth[2], torn[2];
	unsigned char rec[1000];
	int fl;
	char extra[160] = "";

	pat(rec, sizeof rec, 0);
	for (int i = 0; i < 2; i++) {
		struct ch *c = mk(k);
		ssize_t n, want;
		int d = 0;

		if (!c) return;
		torn[i] = 0;
		want = framed(c) ? HDR + sizes[i] : sizes[i];
		while (d < 200000) {
			n = rec_send(c, rec, sizes[i]);
			if (n == want) { d++; continue; }
			torn[i] = n > 0; /* part of a frame, or a short count */
			break;
		}
		depth[i] = d;
		if (i == 1) {
			struct pollfd p = {c->s, POLLOUT, 0};
			unsigned char b[2000];
			int w0 = poll(&p, 1, 0) > 0 && (p.revents & POLLOUT), w1;
			ssize_t r = rec_recv(c, b, sizeof b, &fl, 100);

			p.revents = 0;
			w1 = poll(&p, 1, 0) > 0 && (p.revents & POLLOUT);
			snprintf(extra, sizeof extra, "\"writable_when_full\": %s, \"writable_after_one_read\": %s, \"first_read\": \"%s\"",
			    w0 ? "true" : "false", w1 ? "true" : "false", show(r, fl));
		}
	}
	out("backpressure", k, "\"outstanding_1byte\": %d, \"outstanding_1000byte\": %d, \"torn_at_limit_1byte\": %s, "
	    "\"torn_at_limit_1000byte\": %s, %s", depth[0], depth[1], torn[0] ? "true" : "false", torn[1] ? "true" : "false", extra);
}

/* retention, teardown: the reader goes away with a record queued, and the sender goes away with one. */
static void cell_teardown(int k) {
	struct ch *c = mk(k), *d;
	ssize_t n1;
	int ev, e, fl, outq0 = -1, outq1 = -1, v;
	struct pollfd p;
	unsigned char b[64];
	char s[3][48], sent[48];

	if (!c) return;
	rec_send_all(c, "AB", 2);
#ifdef TIOCOUTQ
	if ((k == SEQ || k == STREAM) && ioctl(c->s, TIOCOUTQ, &v) == 0)
		outq0 = v;
#endif
	if (k == SEQ || k == STREAM) { /* does the sender see that the record was taken? */
		rec_recv(c, b, sizeof b, &fl, 100);
#ifdef TIOCOUTQ
		if (ioctl(c->s, TIOCOUTQ, &v) == 0)
			outq1 = v;
#endif
		rec_send_all(c, "AB", 2);
	}
	close(c->r);
	n1 = rec_send(c, "CD", 2);
	e = errno;
	snprintf(sent, sizeof sent, "%s", ewhat(n1, e));
	p.fd = c->s;
	p.events = POLLOUT;
	p.revents = 0;
	poll(&p, 1, 200);
	ev = p.revents;
	out("teardown-reader", k, "\"send_after_reader_closed\": \"%s\", \"sender_poll\": \"%s%s%s\", "
	    "\"unread_bytes_seen_by_sender\": \"%s\", \"outq_unread\": %d, \"outq_after_read\": %d", sent, ev & POLLOUT ? "OUT " : "", ev & POLLHUP ? "HUP " : "",
	    ev & POLLERR ? "ERR" : "", outq0 < 0 ? "no way to ask" : "yes", outq0, outq1);
	for (int settled = 0; settled < 2; settled++) { /* closed at once, then after the kernel has queued it */
		if (!(d = mk(k)))
			return;
		rec_send_all(d, "EF", 2);
		for (int i = 0; settled && i < 100; i++) {
			int q = 0;

			ioctl(d->r, FIONREAD, &q);
			if (q > 0)
				break;
			usleep(5000);
		}
		close(d->s);
		for (int i = 0; i < 3; i++) {
			ssize_t n = rec_recv(d, b, sizeof b, &fl, 300);

			snprintf(s[i], 48, "%s", show(n, fl));
		}
		out(settled ? "teardown-sender-settled" : "teardown-sender", k,
		    "\"reads_after_sender_closed_with_record_queued\": \"%s | %s | %s\"", s[0], s[1], s[2]);
	}
}

/* retention: a record is queued and the reader does something an ordinary reader does. */
static void cell_flush(int k, const char *what) {
	struct ch *c = mk(k);
	struct termios t, u;
	unsigned char b[64];
	char r1[48], r2[48] = "";
	int fl;
	ssize_t n;

	if (!c) return;
	if (k != REMOTE && k != TTYF) {
		out(what, k, "\"after\": \"not applicable: the channel has no reader-side flush or mode\", \"record_survived\": null");
		return;
	}
	rec_send_all(c, "PENDING", 7);
	for (int i = 0; !strstr(what, "-early") && i < 100; i++) { /* the kernel moves tty input in a worker: wait until it is readable */
		int q = 0;

		ioctl(c->r, FIONREAD, &q);
		if (q > 0)
			break;
		usleep(5000);
	}
	tcgetattr(c->r, &t);
	u = t;
	if (!strncmp(what, "reader-tcflush", 14)) {
		tcflush(c->r, TCIFLUSH);
	} else if (!strncmp(what, "reader-tcsaflush", 16)) {
		tcsetattr(c->r, TCSAFLUSH, &t);
	} else if (!strcmp(what, "reader-icanon-toggle")) {
		u.c_lflag ^= ICANON;
		tcsetattr(c->r, TCSANOW, &u);
		n = rec_recv(c, b, sizeof b, &fl, 200);
		snprintf(r2, 48, "toggled: %s", show(n, fl));
		tcsetattr(c->r, TCSANOW, &t);
	} else if (!strcmp(what, "remote-mode-toggle")) {
		if (k != REMOTE) {
			out(what, k, "\"after\": \"not applicable: no remote mode\", \"record_survived\": null");
			return;
		}
#ifdef TIOCREMOTE
		{
			int off = 0;

			ioctl(c->m, TIOCREMOTE, &off);
			ioctl(c->m, TIOCREMOTE, &on);
		}
#endif
	} else if (!strcmp(what, "reader-reopen")) {
		char path[64];
		int fd2;

		snprintf(path, sizeof path, "%s", ttyname(c->r));
		close(c->r); /* the last close of the slave, then a new open */
		fd2 = open(path, O_RDWR | O_NOCTTY | O_NONBLOCK);
		c->r = fd2;
		if (fd2 >= 0 && k == TTYF) {
			tcgetattr(fd2, &u);
			cfmakeraw(&u);
			tcsetattr(fd2, TCSANOW, &u);
		}
	}
	n = rec_recv(c, b, sizeof b, &fl, 300);
	snprintf(r1, 48, "%s", show(n, fl));
	out(what, k, "\"after\": \"%s%s%s\", \"record_survived\": %s", r2, r2[0] ? " then restored: " : "", r1,
	    n == 7 ? "true" : "false");
}

/* mixed ordering, one path: typed keys and a record on the same channel, in the order a, record,
 * ^C, b. The reader is a session leader with the slave as its controlling terminal and counts
 * SIGINT. isig: the reader leaves ISIG on. */
static volatile sig_atomic_t sigint;
static void onint(int s) { (void)s; sigint++; }

static void cell_mixed_inband(int k, int isig) {
	struct ch *c = mk(k);
	unsigned char b[64];
	char seqs[256] = "";
	size_t off = 0;
	int fl;
	pid_t pid;

	if (!c || k == SEQ || (isig && k != TTYF))
		return;
	if ((pid = fork()) == 0) {
		alarm(60); /* a stuck helper ends itself: guests are shared */
		struct termios t;

		if (k == REMOTE || k == TTYF) {
			setsid();
			ioctl(c->r, TIOCSCTTY, 0);
			signal(SIGINT, onint);
			if (isig) {
				tcgetattr(c->r, &t);
				t.c_lflag |= ISIG;
				tcsetattr(c->r, TCSANOW, &t);
			}
		}
		for (int i = 0; i < 4; i++) {
			static const char *what[4] = {"a", "REC", "\003", "b"};
			ssize_t n;

			if (framed(c))
				send_framed(c, i == 1 ? 'R' : 'K', what[i], strlen(what[i]), 1);
			else
				rec_send_all(c, what[i], strlen(what[i]));
			if (c->k == REMOTE) { /* one record may be pending: read it before the next write */
				n = rec_recv(c, b, sizeof b, &fl, 200);
				if (n >= 0)
					off += snprintf(seqs + off, sizeof seqs - off, "%s%s", off ? " " : "",
					    n == 1 && b[0] == 3 ? "^C" : n == 1 ? (char[2]){b[0], 0} : n == 3 ? "REC" : "?");
			}
		}
		usleep(100000);
		for (int i = 0; c->k != REMOTE && i < 6; i++) {
			ssize_t n = rec_recv(c, b, sizeof b, &fl, 200);

			if (n < 0)
				break;
			off += snprintf(seqs + off, sizeof seqs - off, "%s%s%s", i ? " " : "",
			    framed(c) ? (c->type == 'K' ? "key:" : "rec:") : "", n == 1 && b[0] == 3 ? "^C" :
			    n == 1 ? (char[2]){b[0], 0} : n == 3 ? "REC" : "?");
		}
		out(isig ? "mixed-inband-isig" : "mixed-inband", k, "\"order_read\": \"%s\", \"sigint_raised\": %d, "
		    "\"typed_and_record_distinguishable\": %s", seqs, (int)sigint, framed(c) ? "true" : "false");
		_exit(0);
	}
	waitpid(pid, NULL, 0);
}

/* ordering, framing in band: with ISIG on, a frame whose length byte is the interrupt character. */
static void cell_isig_header(int k) {
	struct ch *c = mk(k);
	unsigned char b[64];
	pid_t pid;

	if (!c || k != TTYF)
		return;
	if ((pid = fork()) == 0) {
		struct termios t;
		ssize_t n;
		int fl;

		alarm(60);
		setsid();
		ioctl(c->r, TIOCSCTTY, 0);
		signal(SIGINT, onint);
		tcgetattr(c->r, &t);
		t.c_lflag |= ISIG;
		tcsetattr(c->r, TCSANOW, &t);
		send_framed(c, 'R', "REC", 3, 1); /* the header carries the length 3, which is ^C */
		usleep(200000);
		n = rec_recv(c, b, sizeof b, &fl, 200);
		out("isig-header", k, "\"frame\": \"record of 3 bytes, length byte 0x03\", \"reader_gets\": \"%s\", \"sigint_raised\": %d",
		    n < 0 && errno != EAGAIN ? strerror(errno) : show(n, fl), (int)sigint);
		_exit(0);
	}
	waitpid(pid, NULL, 0);
}

/* mixed ordering, remote mode switched on for one record between ordinary typed bytes. */
static void cell_mixed_toggle(int k) {
#ifdef TIOCREMOTE
	struct ch *c;
	unsigned char b[64];
	char s[2][48], text[48];
	int fl, off = 0;
	ssize_t n;

	if (k != REMOTE || !(c = mk(REMOTE)))
		return;
	ioctl(c->m, TIOCREMOTE, &off); /* ordinary mode: the typed bytes go through the line discipline */
	write(c->m, "ab", 2);
	usleep(50000);
	ioctl(c->m, TIOCREMOTE, &on);
	rec_send_all(c, "REC", 3);
	n = rec_recv(c, b, sizeof b, &fl, 200);
	snprintf(s[0], 48, "%s", show(n, fl));
	off = 0;
	ioctl(c->m, TIOCREMOTE, &off);
	write(c->m, "cd\n", 3);
	usleep(50000);
	n = rec_recv(c, b, sizeof b, &fl, 200);
	snprintf(s[1], 48, "%s", show(n, fl));
	snprintf(text, sizeof text, "%.*s", (int)(n > 0 ? n - (b[n - 1] == '\n') : 0), n > 0 ? (char *)b : "");
	out("mixed-toggle", k, "\"sequence\": \"typed ab; remote on; record REC; remote off; typed cd+newline\", "
	    "\"reads\": \"%s | %s\", \"second_read_text\": \"%s\"", s[0], s[1], text);
#else
	(void)k;
#endif
}

/* mixed ordering across two descriptors: keys on a pty and records on a socket, versus keys carried
 * on the record channel. 300 trials of key, record, key, record sent back to back. */
struct tally {
	char name[12][8];
	int n, count[12];
};

static void tally(struct tally *t, const char *seen) {
	int j;

	for (j = 0; j < t->n; j++)
		if (!strcmp(t->name[j], seen))
			break;
	if (j == t->n && j < 12) {
		snprintf(t->name[j], 8, "%s", seen);
		t->n++;
	}
	if (j < 12)
		t->count[j]++;
}

static void put(struct ch *c, int type, int ch) {
	unsigned char m[2] = {(unsigned char)type, (unsigned char)ch};

	if (c->k == SEQ)
		send_seq(c, m, 2);
	else
		send_framed(c, type, &m[1], 1, 1);
}

static void cell_mixed_twofd(int k) {
	enum { TRIALS = 300 };
	struct ch *c = mk(k), *t = mk(TTYF);
	struct tally tl[3];
	int go[2], done[2], hidden = 0;
	pid_t pid;

	if (!c || !t || (k != SEQ && k != STREAM))
		return;
	memset(tl, 0, sizeof tl);
	pipe(go);
	pipe(done);
	if ((pid = fork()) == 0) {
		alarm(60); /* a stuck helper ends itself: guests are shared */
		char g;

		for (int v = 0; v < 2; v++)
			for (int i = 0; i < TRIALS; i++) {
				read(go[0], &g, 1);
				if (v == 0) { /* keys on the pty, records on the channel */
					write(t->m, "1", 1); rec_send_all(c, "A", 1);
					write(t->m, "2", 1); rec_send_all(c, "B", 1);
				} else { /* keys and records on the channel */
					put(c, 'K', '1'); put(c, 'R', 'A');
					put(c, 'K', '2'); put(c, 'R', 'B');
				}
				write(done[1], "d", 1);
			}
		_exit(0);
	}
	for (int v = 0; v < 2; v++)
		for (int i = 0; i < TRIALS; i++) {
			char seen[8] = "", g = 'g', d;
			int n = 0, fl, late = v == 0 && i >= TRIALS / 2;
			unsigned char b[16];

			write(go[1], &g, 1);
			if (late)
				usleep(3000); /* a reader a little late: everything is already queued */
			while (n < 4) {
				struct pollfd p[2] = {{t->r, POLLIN, 0}, {c->r, POLLIN, 0}};
				ssize_t m;

				if (v == 1) {
					m = rec_recv(c, b, sizeof b, &fl, 1000);
					if (m < 1)
						break;
					seen[n++] = b[c->k == SEQ ? 1 : 0];
					continue;
				}
				if (framed(c) && buffered(c)) { /* a poll on the descriptors alone would wait for nothing */
					hidden++;
					if (rec_recv(c, b, sizeof b, &fl, 0) == 1)
						seen[n++] = b[0];
					continue;
				}
				poll(p, 2, 1000);
				if (p[0].revents & POLLIN) { /* policy: typed bytes first when both are ready */
					if (read(t->r, b, 1) == 1)
						seen[n++] = b[0];
				} else if (p[1].revents & POLLIN) {
					if (rec_recv(c, b, sizeof b, &fl, 0) == 1)
						seen[n++] = b[0];
				} else
					break;
			}
			read(done[0], &d, 1);
			seen[n] = 0;
			tally(&tl[v == 1 ? 2 : late], seen);
		}
	waitpid(pid, NULL, 0);
	for (int g = 0; g < 3; g++) {
		char line[256] = "";
		size_t off = 0;

		for (int j = 0; j < tl[g].n; j++)
			off += snprintf(line + off, sizeof line - off, "%s%s x%d", j ? ", " : "", tl[g].name[j], tl[g].count[j]);
		out(g == 0 ? "mixed-twofd" : g == 1 ? "mixed-twofd-late-reader" : "mixed-onchannel", k,
		    "\"trials\": %d, \"orders_read\": \"%s\", \"sent_order\": \"1A2B\", \"frames_hidden_in_library_buffer\": %d",
		    g == 2 ? TRIALS : TRIALS / 2, line, g == 0 ? hidden : 0);
	}
}

/* ---- cost: records per second and the library's work */
static void cell_cost(int k, int size, int n) {
	struct ch *c = mk(k);
	unsigned char *rec = malloc(size), *b = malloc(RBSZ);
	int res[2], fl, got = 0;
	struct timespec a, z;
	pid_t pid;
	long cs[2] = {0, 0};
	double best = 1e18;

	if (!c) return;
	pat(rec, size, 0);
	for (int rep = 0; rep < 3; rep++) {
		c->sys_r = c->cp_r = 0;
		pipe(res);
		clock_gettime(CLOCK_MONOTONIC, &a);
		if ((pid = fork()) == 0) {
		alarm(60); /* a stuck helper ends itself: guests are shared */
			for (int i = 0; i < n; i++)
				rec_send_all(c, rec, size);
			cs[0] = c->sys_s;
			cs[1] = c->cp_s;
			write(res[1], cs, sizeof cs);
			_exit(0);
		}
		got = 0;
		while (got < n && rec_recv(c, b, RBSZ, &fl, 5000) >= 0)
			got++;
		clock_gettime(CLOCK_MONOTONIC, &z);
		waitpid(pid, NULL, 0);
		read(res[0], cs, sizeof cs);
		close(res[0]);
		close(res[1]);
		{
			double ns = ((z.tv_sec - a.tv_sec) * 1e9 + (z.tv_nsec - a.tv_nsec)) / n;

			if (got == n && ns < best)
				best = ns;
		}
	}
	out("cost", k, "\"size\": %d, \"records\": %d, \"ns_per_record_best_of_3\": %.0f, \"send_syscalls_per_record\": %.2f, "
	    "\"recv_syscalls_per_record\": %.2f, \"library_copy_bytes_send\": %.0f, \"library_copy_bytes_recv\": %.0f, "
	    "\"delivered\": %d", size, n, best, (double)cs[0] / n, (double)c->sys_r / n, (double)cs[1] / n, (double)c->cp_r / n, got);
}

/* ---- the successor history */
static const char *RULES = "{\"recipient\": \"rA\", \"interaction\": \"i0\", \"validate\": true}";

struct run {
	struct ch *c;
	int tagged, ack[2];
};

/* A reader: read up to want bytes in one receive, report them, apply what arrived. A tagged reader
 * applies only what carries its own name, and reports its decision to the sender. */
static void reader(struct run *r, const char *id, const char *interaction, int want, int apply) {
	unsigned char buf[8192];
	char h[2 * 8192 + 1];
	ssize_t n = 0;
	int fl = 0, mine = 1;
	const unsigned char *body = buf;

	alarm(60);
	src = "recipient";
	rid = id;
	if (want > 0) {
		n = rec_recv(r->c, buf, want, &fl, 400);
		if (n < 0)
			n = 0;
		hex(h, buf, n);
		emit("path.read", ", \"reader\": \"%s\", \"data\": {\"hex\": \"%s\"}, \"op\": \"P1\"", id, h);
	}
	if (apply && n > 0) {
		if (r->tagged) {
			mine = n > 3 && buf[0] == 'r' && buf[1] == id[1] && buf[2] == ':';
			if (mine) {
				body += 3;
				n -= 3;
			}
		}
		if (mine) {
			hex(h, body, n);
			emit("edit.committed", ", \"edit\": \"e1\", \"group\": \"g1\", \"extent\": %zd, \"data\": {\"hex\": \"%s\"}, "
			    "\"interaction\": \"%s\", \"op\": \"P1\"", n, h, interaction);
			emit("op.applied", ", \"op\": \"P1\", \"edit\": \"e1\", \"extent\": %zd, \"interaction\": \"%s\", "
			    "\"rules\": {\"recipient\": \"%s\", \"interaction\": \"%s\", \"validate\": false}",
			    n, interaction, id, interaction);
		} else {
			emit("op.refused", ", \"op\": \"P1\", \"reason\": \"not-addressed\", "
			    "\"rules\": {\"recipient\": \"%s\", \"interaction\": \"%s\", \"validate\": true}", id, interaction);
		}
		if (r->tagged)
			write(r->ack[1], mine ? "applied" : "refused", 7);
	}
	emit("recipient.exited", ", \"nread\": %zd", n);
	_exit(0);
}

static int level(struct ch *c) {
	int n = 0;

	ioctl(c->r, FIONREAD, &n);
	return n + (int)c->rn;
}

static void successor(int k, int tagged, int unread) {
	const unsigned char content[] = "ABCDEFGHIJ";
	unsigned char record[32];
	char h[64];
	struct run r;
	int status;
	pid_t pid;
	ssize_t n;
	size_t len = 0;

	memset(&r, 0, sizeof r);
	if (!(r.c = mk(k)))
		errx(1, "transport %s is not available here", kname[k]);
	r.tagged = tagged;
	pipe(r.ack);
	fcntl(r.ack[0], F_SETFL, O_NONBLOCK);
	if (tagged) {
		memcpy(record, "rA:", 3);
		len = 3;
	}
	memcpy(record + len, content, 10);
	len += 10;
	hex(h, content, 10);
	emit("op.authorized", ", \"op\": \"P1\", \"recipient\": \"rA\", \"interaction\": \"i0\", "
	    "\"content\": {\"hex\": \"%s\"}, \"extent\": 10, \"rules\": %s", h, RULES);
	emit("path.offer", ", \"path\": \"%s\", \"data\": {\"hex\": \"%s\"}, \"op\": \"P1\"", kname[k], h);
	n = rec_send_all(r.c, record, len);
	emit("path.receipt", ", \"path\": \"%s\", \"accepted\": %zd, \"op\": \"P1\"", kname[k], n < 0 ? 0 : n - (tagged ? 3 : 0));
	emit("op.submitted", ", \"op\": \"P1\", \"route\": \"%s\", \"extent_offered\": 10, \"ack_from\": \"%s\", \"rules\": %s",
	    kname[k], tagged ? "application" : "receipt", RULES);
	if (!tagged)
		/* What a paste command reports: the write returned the whole record. */
		emit("op.acknowledged", ", \"op\": \"P1\", \"status\": \"applied\", \"extent\": %zd, "
		    "\"evidence\": \"transport-receipt\", \"rules\": %s", n, RULES);

	/* rA reads three bytes (or none) and exits; the parent waits on its exit, not on a clock. */
	if ((pid = fork()) == 0)
		reader(&r, "rA", "i0", unread ? 0 : 3, 0);
	waitpid(pid, &status, 0);

	emit("recipient.changed", ", \"from\": \"rA\", \"to\": \"rB\"");
	if ((pid = fork()) == 0)
		reader(&r, "rB", "i1", 8192, 1);
	waitpid(pid, &status, 0);
	if (tagged) {
		char word[16];

		if (read(r.ack[0], word, sizeof word) > 0)
			emit("op.acknowledged", ", \"op\": \"P1\", \"status\": \"%s\", \"extent\": %d, "
			    "\"evidence\": \"application-effect\", \"rules\": %s", word[0] == 'a' ? "applied" : "refused",
			    word[0] == 'a' ? 10 : 0, RULES);
	}
	emit("queue.level", ", \"queue\": \"input\", \"bytes\": %d, \"final\": true", level(r.c));
	emit("trace.end", ", \"released\": true");
}

static int kind_of(const char *s) {
	for (int i = 0; i < 4; i++)
		if (!strcmp(s, kname[i]))
			return i;
	errx(2, "unknown transport %s", s);
}

static const char *CELLS[] = {"empty", "repeated", "short", "oversize", "maxsize", "fault-small", "fault-large",
    "cold-page", "backpressure", "teardown", "reader-tcflush", "reader-tcflush-early", "reader-tcsaflush", "reader-tcsaflush-early", "reader-icanon-toggle",
    "remote-mode-toggle", "reader-reopen", "mixed-inband", "mixed-inband-isig", "isig-header", "mixed-toggle", "mixed-twofd",
    "cost", NULL};

static void cell(const char *name, int k) {
	alarm(120);
	if (!strcmp(name, "empty")) cell_empty(k);
	else if (!strcmp(name, "repeated")) cell_repeated(k);
	else if (!strcmp(name, "short")) cell_short(k);
	else if (!strcmp(name, "oversize")) cell_oversize(k);
	else if (!strcmp(name, "maxsize")) cell_maxsize(k);
	else if (!strcmp(name, "fault-small")) cell_fault(k, 300, 150, "fault-small");
	else if (!strcmp(name, "fault-large")) { if (k != REMOTE) cell_fault(k, 200000, 150000, "fault-large"); }
	else if (!strcmp(name, "cold-page")) cell_cold(k);
	else if (!strcmp(name, "backpressure")) cell_backpressure(k);
	else if (!strcmp(name, "teardown")) cell_teardown(k);
	else if (!strncmp(name, "reader-", 7) || !strcmp(name, "remote-mode-toggle")) cell_flush(k, name);
	else if (!strcmp(name, "mixed-inband")) cell_mixed_inband(k, 0);
	else if (!strcmp(name, "mixed-inband-isig")) cell_mixed_inband(k, 1);
	else if (!strcmp(name, "isig-header")) cell_isig_header(k);
	else if (!strcmp(name, "mixed-toggle")) cell_mixed_toggle(k);
	else if (!strcmp(name, "mixed-twofd")) cell_mixed_twofd(k);
	else if (!strcmp(name, "cost")) { cell_cost(k, 16, 20000); cell_cost(k, 4096, 20000); }
	else errx(2, "unknown cell %s", name);
}

int main(int argc, char **argv) {
	signal(SIGPIPE, SIG_IGN);
	signal(SIGHUP, SIG_IGN);
	setvbuf(stdout, NULL, _IOFBF, 0);
	if (argc >= 3 && !strcmp(argv[1], "successor")) {
		int tagged = 0, unread = 0;

		for (int i = 3; i < argc; i++) {
			tagged |= !strcmp(argv[i], "tagged");
			unread |= !strcmp(argv[i], "unread");
		}
		successor(kind_of(argv[2]), tagged, unread);
		return 0;
	}
	if (argc == 4 && !strcmp(argv[1], "cell")) {
		cell(argv[2], kind_of(argv[3]));
		return 0;
	}
	if (argc == 3 && !strcmp(argv[1], "all")) {
		for (int i = 0; CELLS[i]; i++)
			cell(CELLS[i], kind_of(argv[2]));
		return 0;
	}
	fprintf(stderr, "usage: bsdrecord successor TRANSPORT [tagged] [unread] | cell NAME TRANSPORT | all TRANSPORT\n");
	return 2;
}

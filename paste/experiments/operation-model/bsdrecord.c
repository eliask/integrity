/*
 * The BSD remote-record delivery path, run as a history that emits the rig's trace format (JSON
 * lines on stdout). The OpenBSD guest has no Python, so the controller, the two readers and the
 * event writer are all here. Event names and fields are those of notes_internal/kernel-tty/
 * observations.md; the judge in observe.py reads the result unchanged.
 *
 *   cc -Wall -O0 -o bsdrecord bsdrecord.c -lutil && ./bsdrecord successor
 *
 * successor: a ten-byte record is authorized for reader rA. rA reads three bytes and exits. A
 * successor, rB, then reads. The record was written with one write that returned ten.
 */
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <err.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <termios.h>
#include <util.h>

static int seq;
static const char *src = "controller";
static const char *rid = NULL;

static void hex(char *out, const unsigned char *p, int n) {
	for (int i = 0; i < n; i++)
		sprintf(out + 2 * i, "%02x", p[i]);
	out[2 * n] = 0;
}

/* One event: fixed head, then caller-supplied fields (already JSON). */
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

static const char *RULES = "{\"recipient\": \"rA\", \"interaction\": \"i0\", \"validate\": true}";

/* A reader: read up to want bytes from the slave in one read, report them, apply what arrived. */
static void reader(int slave, const char *id, const char *interaction, int want, int apply) {
	unsigned char buf[8192];
	char h[2 * 8192 + 1];
	ssize_t n;

	src = "recipient";
	rid = id;
	n = read(slave, buf, want);
	if (n < 0)
		err(1, "read");
	hex(h, buf, n);
	emit("path.read", ", \"reader\": \"%s\", \"data\": {\"hex\": \"%s\"}, \"op\": \"P1\"", id, h);
	if (apply && n > 0) {
		emit("edit.committed", ", \"edit\": \"e1\", \"group\": \"g1\", \"extent\": %zd, \"data\": {\"hex\": \"%s\"}, "
		    "\"interaction\": \"%s\", \"op\": \"P1\"", n, h, interaction);
		emit("op.applied", ", \"op\": \"P1\", \"edit\": \"e1\", \"extent\": %zd, \"interaction\": \"%s\", "
		    "\"rules\": {\"recipient\": \"%s\", \"interaction\": \"%s\", \"validate\": false}",
		    n, interaction, id, interaction);
	}
	emit("recipient.exited", ", \"nread\": %zd", n);
	_exit(0);
}

static int level(int slave) {
	int n = 0;

	ioctl(slave, FIONREAD, &n);
	return n;
}

static void successor(void) {
	const unsigned char record[] = "ABCDEFGHIJ";
	char h[64];
	int master, slave, on = 1, status;
	pid_t pid;
	ssize_t n;

	if (openpty(&master, &slave, NULL, NULL, NULL) == -1)
		err(1, "openpty");
	if (ioctl(master, TIOCREMOTE, &on) == -1)
		err(1, "TIOCREMOTE");
	hex(h, record, 10);
	emit("op.authorized", ", \"op\": \"P1\", \"recipient\": \"rA\", \"interaction\": \"i0\", "
	    "\"content\": {\"hex\": \"%s\"}, \"extent\": 10, \"rules\": %s", h, RULES);
	emit("path.offer", ", \"path\": \"bsd-record\", \"data\": {\"hex\": \"%s\"}, \"op\": \"P1\"", h);
	n = write(master, record, 10);
	emit("path.receipt", ", \"path\": \"bsd-record\", \"accepted\": %zd, \"op\": \"P1\"", n);
	emit("op.submitted", ", \"op\": \"P1\", \"route\": \"bsd-record\", \"extent_offered\": 10, "
	    "\"ack_from\": \"receipt\", \"rules\": %s", RULES);
	/* What a paste command reports: the write returned the whole record. */
	emit("op.acknowledged", ", \"op\": \"P1\", \"status\": \"applied\", \"extent\": %zd, "
	    "\"evidence\": \"transport-receipt\", \"rules\": %s", n, RULES);

	/* rA reads three bytes and exits; the parent waits on its exit, not on a clock. */
	if ((pid = fork()) == 0)
		reader(slave, "rA", "i0", 3, 0);
	waitpid(pid, &status, 0);

	emit("recipient.changed", ", \"from\": \"rA\", \"to\": \"rB\"");
	if ((pid = fork()) == 0)
		reader(slave, "rB", "i1", 8192, 1);
	waitpid(pid, &status, 0);
	emit("queue.level", ", \"queue\": \"input\", \"bytes\": %d, \"final\": true", level(slave));
	emit("trace.end", ", \"released\": true");
}

int main(int argc, char **argv) {
	if (argc == 2 && strcmp(argv[1], "successor") == 0) {
		successor();
		return 0;
	}
	fprintf(stderr, "usage: bsdrecord successor\n");
	return 2;
}

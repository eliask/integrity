/*
 * Literal input to unchanged readers on OpenBSD (WP3), the counterpart of literal.py, which
 * needs Python the OpenBSD guest does not have. Each trial runs a real reader as a job under an
 * interactive ksh on a fresh pty, delivers a paste through one comparator, commits it as a user
 * would, and prints one JSON row of raw facts. literal.py's `bsd` command judges the rows with the
 * same function as the Linux rows.
 *
 *   cc -Wall -O0 -o bsdliteral bsdliteral.c -lutil && ./bsdliteral READER PAYLOAD COMPARATOR
 *
 * READER: cat, ksh-read, ksh-editor. PAYLOAD: a name from literal.py's PAYLOADS. COMPARATOR:
 * plain (one write), vlnext (the configured literal-next byte before every special byte; refused
 * without IEXTEN, with EXTPROC or ISTRIP), extproc (TIOCEXT on for the paste only), remote
 * (TIOCREMOTE for the paste only: one record, then off once the reader has taken it).
 */
#include <sys/types.h>
#include <sys/ioctl.h>
#include <sys/sysctl.h>
#include <sys/wait.h>
#include <sys/stat.h>
#include <err.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>
#include <util.h>

#ifndef SSLEEP
#define SSLEEP 3 /* sys/proc.h: sleeping on an address */
#endif

static int master, slave;
static pid_t shell;
static char dir[64];
static unsigned char outbuf[1 << 16];
static size_t outlen;

static void hex(FILE *f, const unsigned char *p, size_t n) {
	for (size_t i = 0; i < n; i++)
		fprintf(f, "%02x", p[i]);
}

static void pump(int ms) {
	struct pollfd p = {master, POLLIN, 0};
	unsigned char buf[4096];
	ssize_t n;

	if (poll(&p, 1, ms) > 0 && (n = read(master, buf, sizeof buf)) > 0) {
		if (outlen + n > sizeof outbuf)
			outlen = 0;
		memcpy(outbuf + outlen, buf, n);
		outlen += n;
	}
}

/* Write everything, draining output meanwhile. A reader that stops reading leaves the rest
 * unwritten after 5 s; the trial then shows what arrived. */
static size_t put(const void *data, size_t n) {
	const unsigned char *p = data;
	size_t done = 0;
	int waited = 0;
	while (n && waited < 5000) {
		ssize_t w = write(master, p, n);
		if (w < 0) {
			if (errno == EAGAIN) { pump(5); waited += 5; continue; }
			err(1, "write");
		}
		p += w, n -= w, done += w;
	}
	return done;
}

/* The foreground job of the pty: a process with this controlling tty, in the tty's foreground
 * group, asleep on terminal input ("ttyin"). */
static int fg_waiting(char *wmesg, size_t len) {
	struct stat st;
	struct kinfo_proc kp[256];
	size_t size = sizeof kp;
	int mib[6], found = 0;

	fstat(slave, &st);
	mib[0] = CTL_KERN, mib[1] = KERN_PROC, mib[2] = KERN_PROC_TTY, mib[3] = st.st_rdev;
	mib[4] = sizeof(struct kinfo_proc), mib[5] = 256;
	if (sysctl(mib, 6, kp, &size, NULL, 0) < 0)
		return 0;
	for (size_t i = 0; i < size / sizeof kp[0]; i++)
		if (kp[i].p__pgid == kp[i].p_tpgid && kp[i].p_stat == SSLEEP) {
			if (wmesg)
				strlcpy(wmesg, kp[i].p_wmesg, len);
			if (strcmp(kp[i].p_wmesg, "ttyin") == 0)
				found = 1;
		}
	return found;
}

static int inq(void) {
	int n = 0;
	ioctl(slave, FIONREAD, &n);
	return n;
}

/* Five 5 ms polls with the same unread count, settings, output and a waiting foreground job. */
static int settle(int watchdog_ms) {
	struct termios t, last;
	int stable = 0, lastq = -1, waited = 0;
	size_t lastout = (size_t)-1;

	memset(&last, 0, sizeof last);
	while (stable < 5) {
		pump(5);
		waited += 5;
		tcgetattr(master, &t);
		int q = inq(), w = fg_waiting(NULL, 0);
		if (w && q == lastq && outlen == lastout && memcmp(&t, &last, sizeof t) == 0)
			stable++;
		else
			stable = 0;
		lastq = q, lastout = outlen, last = t;
		if (waited > watchdog_ms)
			return 0;
	}
	return 1;
}

static size_t slurp(const char *name, unsigned char *buf, size_t cap) {
	char path[128];
	int fd;
	ssize_t n;

	snprintf(path, sizeof path, "%s/%s", dir, name);
	if ((fd = open(path, O_RDONLY)) < 0)
		return (size_t)-1;
	n = read(fd, buf, cap);
	close(fd);
	return n < 0 ? 0 : n;
}

/* Exit statuses the prompt logged, as NUL-separated "status=N" entries. */
static int statuses(void) {
	unsigned char buf[8192];
	size_t n = slurp("acc", buf, sizeof buf);
	int count = 0;
	for (size_t i = 0; n != (size_t)-1 && i < n; i++)
		count += buf[i] == 0;
	return count;
}

static int history_lines(void) {
	unsigned char buf[65536];
	size_t n = slurp("hist", buf, sizeof buf);
	int count = 0;
	for (size_t i = 0; n != (size_t)-1 && i < n; i++)
		count += buf[i] == '\n';
	return count;
}

static void settings(FILE *f, const char *name) {
	struct termios t;
	tcgetattr(master, &t);
	fprintf(f, ", \"%s\": {\"ICANON\": %s, \"ISIG\": %s, \"IEXTEN\": %s, \"ECHO\": %s, \"EXTPROC\": %s, "
	    "\"IXON\": %s, \"ICRNL\": %s, \"ISTRIP\": %s, \"VLNEXT\": %d, \"VINTR\": %d}", name,
	    t.c_lflag & ICANON ? "true" : "false", t.c_lflag & ISIG ? "true" : "false",
	    t.c_lflag & IEXTEN ? "true" : "false", t.c_lflag & ECHO ? "true" : "false",
	    t.c_lflag & EXTPROC ? "true" : "false", t.c_iflag & IXON ? "true" : "false",
	    t.c_iflag & ICRNL ? "true" : "false", t.c_iflag & ISTRIP ? "true" : "false",
	    t.c_cc[VLNEXT] == _POSIX_VDISABLE ? 0 : t.c_cc[VLNEXT],
	    t.c_cc[VINTR] == _POSIX_VDISABLE ? 0 : t.c_cc[VINTR]);
}

static int special(const struct termios *t, unsigned char b) {
	static const int cc[] = {VINTR, VQUIT, VERASE, VKILL, VEOF, VEOL, VEOL2, VWERASE, VLNEXT,
	    VREPRINT, VSTART, VSTOP, VSUSP, VDSUSP, VDISCARD, VSTATUS};
	if ((b < 0x20 && b != '\t' && b != '\n') || b == 0x7f)
		return 1;
	for (size_t i = 0; i < sizeof cc / sizeof cc[0]; i++)
		if (t->c_cc[cc[i]] != _POSIX_VDISABLE && t->c_cc[cc[i]] == b)
			return 1;
	return 0;
}

static void payload(const char *name, unsigned char *buf, size_t *len) {
	static const struct { const char *name; const char *x; size_t n; } controls[] = {
		{"nul", "\0", 1}, {"ctrl-c", "\x03", 1}, {"ctrl-d", "\x04", 1}, {"ctrl-o", "\x0f", 1},
		{"ctrl-q", "\x11", 1}, {"ctrl-r", "\x12", 1}, {"ctrl-s", "\x13", 1}, {"ctrl-u", "\x15", 1},
		{"ctrl-v", "\x16", 1}, {"ctrl-w", "\x17", 1}, {"ctrl-z", "\x1a", 1},
		{"ctrl-backslash", "\x1c", 1}, {"del", "\x7f", 1}, {"cr", "\r", 1}, {"tab", "\t", 1},
		{"esc-end-marker", "\x1b[201~", 6}, {"high-0x83", "\x83", 1}, {"ctrl-t", "\x14", 1},
		{"ctrl-y", "\x19", 1}};

	if (strcmp(name, "text") == 0) {
		memcpy(buf, ": ab", 4), *len = 4;
		return;
	}
	if (strcmp(name, "lf") == 0) {
		memcpy(buf, ": a\n: b", 7), *len = 7;
		return;
	}
	if (strncmp(name, "long-", 5) == 0) {
		size_t n = strtoul(name + 5, NULL, 10);
		memcpy(buf, ": ", 2);
		memset(buf + 2, 'x', n - 2);
		*len = n;
		return;
	}
	for (size_t i = 0; i < sizeof controls / sizeof controls[0]; i++)
		if (strcmp(name, controls[i].name) == 0) {
			memcpy(buf, ": a", 3);
			memcpy(buf + 3, controls[i].x, controls[i].n);
			buf[3 + controls[i].n] = 'b';
			*len = 4 + controls[i].n;
			return;
		}
	errx(2, "unknown payload %s", name);
}

static void kill_session(void) {
	struct kinfo_proc kp[256];
	size_t size = sizeof kp;
	int mib[6] = {CTL_KERN, KERN_PROC, KERN_PROC_SESSION, shell, sizeof(struct kinfo_proc), 256};

	if (sysctl(mib, 6, kp, &size, NULL, 0) == 0)
		for (size_t i = 0; i < size / sizeof kp[0]; i++)
			kill(kp[i].p_pid, SIGKILL);
	kill(shell, SIGKILL);
	/* A killed ksh still drains its tty output on exit; close the master so nothing is pending. */
	close(slave);
	close(master);
	waitpid(shell, NULL, 0);
}

int main(int argc, char **argv) {
	static unsigned char content[70000], wire[140000], buf[70000];
	const char *reader, *comparator, *command = NULL;
	char cmd[256], rc[512], path[128], wmesg[16] = "";
	size_t len, wlen = 0;
	int base, before_hist = 0, before_status, finished, refused = 0;
	struct termios t;
	FILE *f = stdout;

	if (argc != 4)
		errx(2, "usage: bsdliteral READER PAYLOAD COMPARATOR");
	reader = argv[1], comparator = argv[3];
	payload(argv[2], content, &len);
	strlcpy(dir, "/tmp/bsdlit.XXXXXX", sizeof dir);
	if (!mkdtemp(dir))
		err(1, "mkdtemp");
	snprintf(path, sizeof path, "%s/kshrc", dir);
	snprintf(rc, sizeof rc,
	    "HISTFILE=%s/hist; HISTSIZE=1000; set -o emacs; set -o ignoreeof; ulimit -f 32768\n"
	    "PS1='$(print -rn -- \"status=$?\" >> %s/acc; printf \"\\0\" >> %s/acc)[P]$ '\n", dir, dir, dir);
	FILE *r = fopen(path, "w");
	fputs(rc, r);
	fclose(r);
	if (strcmp(reader, "cat") == 0)
		snprintf(cmd, sizeof cmd, "cat > %s/out", dir), command = cmd;
	else if (strcmp(reader, "ksh-read") == 0)
		snprintf(cmd, sizeof cmd, "IFS= read -r v; print -rn -- \"$v\" > %s/out", dir), command = cmd;
	else if (strcmp(reader, "ksh-editor") != 0)
		errx(2, "unknown reader %s", reader);

	shell = forkpty(&master, NULL, NULL, NULL);
	if (shell == 0) {
		char env[160];
		snprintf(env, sizeof env, "%s/kshrc", dir);
		setenv("ENV", env, 1), setenv("HOME", dir, 1), setenv("TERM", "xterm", 1);
		chdir(dir);
		execl("/bin/ksh", "ksh", "-i", (char *)NULL);
		_exit(127);
	}
	fcntl(master, F_SETFL, O_NONBLOCK);
	slave = open(ptsname(master), O_RDWR | O_NOCTTY);
	fprintf(f, "{\"history\": \"matrix\", \"reader\": \"%s\", \"payload\": \"%s\", \"comparator\": \"%s\", "
	    "\"system\": \"OpenBSD\", \"content_hex\": \"", reader, argv[2], comparator);
	hex(f, content, len);
	fputs("\"", f);
	if (!settle(10000)) {
		fputs(", \"outcome\": \"invalid\", \"note\": \"shell never settled\"}\n", f);
		kill_session();
		return 0;
	}
	base = statuses();
	if (command) {
		put(command, strlen(command));
		put("\r", 1);
		if (!settle(10000)) {
			fputs(", \"outcome\": \"invalid\", \"note\": \"reader never settled\"}\n", f);
			kill_session();
			return 0;
		}
	}
	settings(f, "settings_inspected");
	fg_waiting(wmesg, sizeof wmesg);
	fprintf(f, ", \"reader_waiting_in\": \"%s\"", wmesg);
	tcgetattr(master, &t);

	if (strcmp(comparator, "plain") == 0) {
		fprintf(f, ", \"delivery\": \"delivered\", \"detail\": {\"written\": %zu}", put(content, len));
	} else if (strcmp(comparator, "vlnext") == 0) {
		const char *why = !(t.c_lflag & IEXTEN) ? "no-iexten" : (t.c_lflag & EXTPROC) ? "extproc" :
		    (t.c_iflag & ISTRIP) ? "istrip" : t.c_cc[VLNEXT] == _POSIX_VDISABLE ? "vlnext-disabled" : NULL;
		if (why) {
			fprintf(f, ", \"delivery\": \"refused\", \"detail\": {\"reason\": \"%s\"}", why);
			refused = 1;
		} else {
			for (size_t i = 0; i < len; i++) {
				if (special(&t, content[i]))
					wire[wlen++] = t.c_cc[VLNEXT];
				wire[wlen++] = content[i];
			}
			put(wire, wlen);
			fprintf(f, ", \"delivery\": \"delivered\", \"detail\": {\"quotes\": %zu}", wlen - len);
		}
	} else if (strcmp(comparator, "extproc") == 0) {
		int on = 1, off = 0;
		if (ioctl(master, TIOCEXT, &on) < 0)
			err(1, "TIOCEXT");
		put(content, len);
		settle(3000);
		struct termios now;
		tcgetattr(master, &now);
		int cleared = !(now.c_lflag & EXTPROC);
		ioctl(master, TIOCEXT, &off);
		fprintf(f, ", \"delivery\": \"delivered\", \"detail\": {\"extproc_cleared_by_reader\": %s}",
		    cleared ? "true" : "false");
	} else if (strcmp(comparator, "remote") == 0) {
		int on = 1, off = 0;
		ssize_t w;
		if (ioctl(master, TIOCREMOTE, &on) < 0)
			err(1, "TIOCREMOTE");
		fcntl(master, F_SETFL, 0);
		w = write(master, content, len);
		fcntl(master, F_SETFL, O_NONBLOCK);
		/* Off only once the reader has taken the record and is waiting again: turning it off
		 * discards a pending record, and a reader woken after it is off reads the record through
		 * the ordinary path, end marker included. */
		int before = inq();
		settle(3000);
		int left = inq();
		ioctl(master, TIOCREMOTE, &off);
		fprintf(f, ", \"delivery\": \"delivered\", \"detail\": {\"accepted\": %zd, \"unread_after_write\": %d, "
		    "\"unread_at_off\": %d}", w, before, left);
	} else
		errx(2, "unknown comparator %s", comparator);

	settle(3000);
	settings(f, "settings_before_commit");
	before_hist = history_lines();
	before_status = statuses();
	if (refused)
		put("\x03", 1);
	else {
		put("\r", 1);
		settle(3000);
		if (strcmp(reader, "cat") == 0) {
			put("\x04", 1);
			settle(3000);
		}
	}
	{
		int want = before_status + 1 > base + 1 ? before_status + 1 : base + 1, waited = 0;
		while (statuses() < want && waited < 4000)
			pump(10), waited += 10;
		finished = statuses() >= want;
	}
	settle(1000);
	settings(f, "settings_final");
	fprintf(f, ", \"finished\": %s, \"before_commit_history\": %d", finished ? "true" : "false", before_hist);
	{
		size_t n = slurp("acc", buf, sizeof buf);
		fputs(", \"acc_hex\": \"", f);
		if (n != (size_t)-1)
			hex(f, buf, n);
		n = slurp("hist", buf, sizeof buf);
		fputs("\", \"hist_hex\": \"", f);
		if (n != (size_t)-1)
			hex(f, buf, n);
		fputs("\", \"own_hex\": \"", f);
		if (command)
			hex(f, (const unsigned char *)command, strlen(command));
		n = slurp("out", buf, sizeof buf);
		fputs("\", \"out_hex\": ", f);
		if (n == (size_t)-1)
			fputs("null", f);
		else {
			fputs("\"", f);
			hex(f, buf, n);
			fputs("\"", f);
		}
		fprintf(f, ", \"base_status\": %d, \"output_tail_hex\": \"", base);
		hex(f, outbuf + (outlen > 240 ? outlen - 240 : 0), outlen > 240 ? 240 : outlen);
		fputs("\"}\n", f);
	}
	kill_session();
	snprintf(cmd, sizeof cmd, "rm -rf -- %s", dir);
	system(cmd);
	return 0;
}

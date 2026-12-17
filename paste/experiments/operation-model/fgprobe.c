/*
 * What a relay holding only the pty master can learn about the foreground: tcgetpgrp(master)
 * at each step of a session that hands the foreground to a child and back, then ends. Each line is
 * one step: the value the master reported, the group the step should have made current, and errno.
 * Used by E3 on Linux v6.18 and OpenBSD 7.7 (the guest has no Python, so this is C).
 *
 *   cc -Wall -O0 -o fgprobe fgprobe.c -lutil && ./fgprobe
 */
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>
#ifdef __linux__
#include <pty.h>
#else
#include <util.h>
#endif

static int master;

static void report(const char *step, pid_t expect) {
	pid_t got;

	errno = 0;
	got = tcgetpgrp(master);
	printf("{\"step\": \"%s\", \"master_pgrp\": %ld, \"expected\": %ld, \"match\": %s, \"errno\": \"%s\"}\n",
	    step, (long)got, (long)expect, got == expect ? "true" : "false", errno ? strerror(errno) : "");
	fflush(stdout);
}

/* Wait for one byte from the shell: it finished a step. */
static pid_t step(int fd) {
	pid_t p;

	if (read(fd, &p, sizeof p) != sizeof p)
		exit(1);
	return p;
}

int main(void) {
	int slave, up[2], go[2], kid[2];
	pid_t shell, child, p;
	char c;

	if (openpty(&master, &slave, NULL, NULL, NULL) == -1 || pipe(up) == -1 || pipe(go) == -1)
		return 1;
	report("before any session", 0);
	if ((shell = fork()) == 0) {
		signal(SIGTTOU, SIG_IGN);
		setsid();
		if (ioctl(slave, TIOCSCTTY, 0) == -1)
			_exit(2);
		tcsetpgrp(slave, getpid());
		p = getpid();
		write(up[1], &p, sizeof p);              /* 1: the shell is the foreground */
		read(go[0], &c, 1);
		if (pipe(kid) == -1)
			_exit(3);
		if ((child = fork()) == 0) {
			setpgid(0, 0);
			read(kid[0], &c, 1);             /* the child waits to be told to exit */
			_exit(0);
		}
		setpgid(child, child);
		tcsetpgrp(slave, child);
		write(up[1], &child, sizeof child);      /* 2: the child is the foreground */
		read(go[0], &c, 1);
		write(kid[1], "x", 1);                   /* let the child exit */
		waitpid(child, NULL, 0);
		tcsetpgrp(slave, getpid());
		p = getpid();
		write(up[1], &p, sizeof p);              /* 3: the shell has it back */
		read(go[0], &c, 1);
		_exit(0);                                /* 4: the session leader exits */
	}
	p = step(up[0]);
	report("shell is foreground", p);
	write(go[1], "x", 1);
	p = step(up[0]);
	report("child is foreground", p);
	write(go[1], "x", 1);
	p = step(up[0]);
	report("shell took it back", p);
	write(go[1], "x", 1);
	waitpid(shell, NULL, 0);
	report("session leader exited", 0);
	return 0;
}

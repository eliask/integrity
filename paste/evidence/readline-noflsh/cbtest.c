/* Minimal Readline callback-mode program for the NOFLSH trials.

   The event loop follows the Alternate Interface Example in Readline's
   rltech.texi.  SIGINT handling follows "Readline Signal Handling" in the
   same file: Readline's own handlers are installed only during
   rl_callback_read_char, so the application catches SIGINT itself and,
   before the line handler completes, cleans up with rl_free_line_state,
   rl_callback_sigcleanup and rl_cleanup_after_signal, then starts a fresh
   line (the same sequence CPython's readline module uses).

   Every completed line is printed as LINE[...] with non-printing bytes
   escaped as \xNN.  With --version it prints the Readline version and
   exits, so that the conformance suite can identify the build.  */

#include <errno.h>
#include <locale.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/types.h>
#include <unistd.h>

#include "readline.h"
#include "history.h"

static const char *prompt = "rltest$ ";
static volatile sig_atomic_t sigint_received;
static int running = 1;

static void
on_sigint (int sig)
{
  (void) sig;
  sigint_received = 1;
}

static void
line_handler (char *line)
{
  const unsigned char *p;

  if (line == NULL)
    {
      printf ("EOF\n");
      rl_callback_handler_remove ();
      running = 0;
      return;
    }
  printf ("LINE[");
  for (p = (const unsigned char *) line; *p; p++)
    if (*p >= 32 && *p < 127 && *p != '\\')
      putchar (*p);
    else
      printf ("\\x%02x", *p);
  printf ("]\n");
  fflush (stdout);
  free (line);
}

int
main (int argc, char **argv)
{
  struct sigaction sa;
  fd_set fds;
  int r;

  if (argc > 1 && strcmp (argv[1], "--version") == 0)
    {
      printf ("cbtest, Readline %s\n", rl_library_version);
      return 0;
    }
  setlocale (LC_ALL, "");

  memset (&sa, 0, sizeof sa);
  sa.sa_handler = on_sigint;
  sigemptyset (&sa.sa_mask);
  sigaction (SIGINT, &sa, NULL);

  rl_callback_handler_install (prompt, line_handler);

  while (running)
    {
      FD_ZERO (&fds);
      FD_SET (fileno (rl_instream), &fds);
      r = select (FD_SETSIZE, &fds, NULL, NULL, NULL);

      if (sigint_received)
	{
	  sigint_received = 0;
	  rl_free_line_state ();
	  rl_callback_sigcleanup ();
	  rl_cleanup_after_signal ();
	  rl_callback_handler_remove ();
	  printf ("\nSIGINT\n");
	  fflush (stdout);
	  rl_callback_handler_install (prompt, line_handler);
	  continue;
	}
      if (r < 0)
	{
	  if (errno == EINTR)
	    continue;
	  perror ("cbtest: select");
	  rl_callback_handler_remove ();
	  break;
	}
      if (FD_ISSET (fileno (rl_instream), &fds))
	rl_callback_read_char ();
    }
  return 0;
}

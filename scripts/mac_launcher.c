// Stay alive as the Finder app for the lifetime of the Tk wizard and agent.
// Replacing this process with Python makes macOS attribute privacy prompts to Python.
#include <mach-o/dyld.h>
#include <limits.h>
#include <spawn.h>
#include <string.h>
#include <stdlib.h>
#include <unistd.h>
#include <errno.h>
#include <sys/wait.h>

extern char **environ;

int main(void) {
    char executable[PATH_MAX], resolved[PATH_MAX];
    uint32_t size = sizeof executable;
    if (_NSGetExecutablePath(executable, &size) || !realpath(executable, resolved))
        return 1;
    // Resolve relative to the executable directory, independent of the Finder cwd.
    char *last = strrchr(resolved, '/');
    if (!last) return 1;
    *last = 0;
    if (chdir(resolved) || chdir("../Resources")) return 1;
    char *args[] = {"/bin/sh", "./start-wizard.sh", NULL};
    pid_t child;
    if (posix_spawn(&child, args[0], NULL, NULL, args, environ)) return 1;
    int status;
    while (waitpid(child, &status, 0) < 0)
        if (errno != EINTR) return 1;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 1;
}

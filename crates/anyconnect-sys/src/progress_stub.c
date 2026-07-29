/* OpenConnect always invokes vpninfo->progress via vpn_progress() with no NULL
 * check. Default logger formats messages and mirrors them to stderr. When
 * HANYCONNECT_HOME is set, also append to openconnect-progress.log so device
 * builds (where hilog often drops stderr) still capture auth/TLS failures.
 */
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#if !defined(_WIN32)
#include <sys/stat.h>
#endif

void anyconnect_rs_discard_progress(void *privdata, int level, const char *fmt, ...)
{
	char buf[2048];
	va_list ap;
	const char *home;
	FILE *log;
	time_t now;
	struct tm tm_now;
	char stamp[32];
	long log_size;

	(void)privdata;

	if (!fmt) {
		return;
	}

	va_start(ap, fmt);
	vsnprintf(buf, sizeof(buf), fmt, ap);
	va_end(ap);

	/* Always mirror to stderr (host tests / logcat when captured). */
	fprintf(stderr, "openconnect[%d]: %s", level, buf);
	if (buf[0] != '\0' && buf[strlen(buf) - 1] != '\n') {
		fputc('\n', stderr);
	}
	fflush(stderr);

	home = getenv("HANYCONNECT_HOME");
	if (!home || home[0] == '\0') {
		return;
	}

	/* Append durable progress for OHOS app sandbox debugging. */
	{
		char path[1024];
		int n = snprintf(path, sizeof(path), "%s/openconnect-progress.log", home);
		if (n <= 0 || (size_t)n >= sizeof(path)) {
			return;
		}
		log = fopen(path, "a+");
		if (!log) {
			return;
		}
		if (fseek(log, 0, SEEK_END) == 0) {
			log_size = ftell(log);
			if (log_size >= 512L * 1024L) {
				char rotated[1030];
				fclose(log);
				if (snprintf(rotated, sizeof(rotated), "%s.1", path) <= 0) {
					return;
				}
				remove(rotated);
				rename(path, rotated);
				log = fopen(path, "a");
				if (!log) {
					return;
				}
			}
		}
#if !defined(_WIN32)
		chmod(path, 0600);
#endif
		now = time(NULL);
#if defined(_WIN32)
		if (localtime_s(&tm_now, &now) != 0) {
			memset(&tm_now, 0, sizeof(tm_now));
		}
#else
		if (!localtime_r(&now, &tm_now)) {
			memset(&tm_now, 0, sizeof(tm_now));
		}
#endif
		strftime(stamp, sizeof(stamp), "%H:%M:%S", &tm_now);
		fprintf(log, "%s level=%d %s", stamp, level, buf);
		if (buf[0] != '\0' && buf[strlen(buf) - 1] != '\n') {
			fputc('\n', log);
		}
		fclose(log);
	}
}

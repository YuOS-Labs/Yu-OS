// SPDX-License-Identifier: MIT
#define _XOPEN_SOURCE 700 // getpwent
#include <errno.h>
#include <linux/input-event-codes.h>
#include <math.h>
#include <pango/pangocairo.h>
#include <poll.h>
#include <pwd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <systemd/sd-bus.h>
#include <systemd/sd-event.h>
#include <systemd/sd-login.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include <wayland-cursor.h>

#include "background-image.h"
#include "cairo.h"
#include "log.h"
#include "loop.h"
#include "swaylock.h"
#include "viewporter-client-protocol.h"

enum {
	CONTENT_WIDTH = 360,
	FIELD_WIDTH = 280, FIELD_HEIGHT = 44,
	FIELD_X = (CONTENT_WIDTH - FIELD_WIDTH) / 2,
	BUTTON_X = FIELD_X + FIELD_WIDTH - FIELD_HEIGHT,
	POWER_SIZE = 34, POWER_MENU_WIDTH = 184, POWER_ROW_HEIGHT = 40, POWER_ROWS = 3,
	SWITCH_WIDTH = 112, SWITCH_HEIGHT = 28,
};

static const char *account = "Screen locked";
static cairo_surface_t *wallpaper;
static bool light_wallpaper;
static cairo_surface_t *avatar;
static sd_bus *power_bus;
static sd_event *power_events;
static bool power_open, power_pending;
static int power_selection = -1;
static char power_error[256];
static bool can_switch, switch_focused, switch_hovered, switching;
static char switch_error[256];

enum target {
	TARGET_NONE, TARGET_UNLOCK, TARGET_SWITCH, TARGET_POWER, TARGET_SLEEP, TARGET_SHUTDOWN, TARGET_RESTART,
};

static const struct {
	enum target target;
	const char *label, *method;
} power_rows[POWER_ROWS] = {
	{TARGET_SLEEP, "Sleep", "Suspend"},
	{TARGET_SHUTDOWN, "Shut down", "PowerOff"},
	{TARGET_RESTART, "Restart", "Reboot"},
};

struct layout {
	int x, y, width, height;
	double zoom, clock_size, field_y;
};

static struct layout layout(const struct swaylock_surface *surface) {
	double zoom = fmin(1, fmin(surface->width / 384.0, surface->height / 440.0));
	double scene_height = surface->height / zoom;
	int top = round(fmin(112, scene_height * 0.09) * zoom);
	double bottom = fmin(106, fmax(82, round(scene_height * 0.1)));
	return (struct layout) {
		.x = 0,
		.y = top,
		.width = surface->width,
		.height = surface->height - top - floor(zoom * 14),
		.zoom = zoom,
		.clock_size = round(fmin(108, scene_height * 0.135)),
		.field_y = (surface->height - top) / zoom - bottom - FIELD_HEIGHT,
	};
}

static int power_reply(sd_bus_message *message, void *data, sd_bus_error *error) {
	power_pending = false;
	const sd_bus_error *failure = sd_bus_message_get_error(message);
	if (failure) {
		// For example, someone else's desktop is still open.
		bool needs_admin = sd_bus_error_has_name(failure, SD_BUS_ERROR_INTERACTIVE_AUTHORIZATION_REQUIRED);
		snprintf(power_error, sizeof(power_error), "%s",
				needs_admin ? "Needs an administrator. Unlock first."
				: failure->message ? failure->message : failure->name);
		swaylock_log(LOG_ERROR, "Lock screen power request failed: %s", power_error);
	} else {
		power_open = false;
	}
	damage_state(data);
	return 0;
}

static void power_dispatch(int fd, short events, void *data) {
	int result = sd_event_get_state(power_events) == SD_EVENT_ARMED
		? sd_event_wait(power_events, 0) : 0;
	while (result >= 0) {
		if (result > 0) {
			result = sd_event_dispatch(power_events);
			if (result < 0) {
				break;
			}
		}
		// Arm the bus timeout before returning to the locker's poll loop.
		result = sd_event_prepare(power_events);
		if (result <= 0) {
			break;
		}
	}
	if (result < 0) {
		power_pending = false;
		snprintf(power_error, sizeof(power_error), "Power service: %s", strerror(-result));
		swaylock_log(LOG_ERROR, "%s", power_error);
		damage_state(data);
	}
}

static void request_power(struct swaylock_state *state, int row) {
	if (power_pending) {
		return;
	}
	power_error[0] = '\0';
	int result = power_bus ? sd_bus_call_method_async(power_bus, NULL,
			"org.freedesktop.login1", "/org/freedesktop/login1",
			"org.freedesktop.login1.Manager",
			power_rows[row].method,
			power_reply, state, "b", 0) : -ENOTCONN;
	if (result < 0) {
		snprintf(power_error, sizeof(power_error), "Power service: %s", strerror(-result));
		swaylock_log(LOG_ERROR, "%s", power_error);
	} else {
		power_pending = true;
		power_dispatch(-1, 0, state);
	}
	damage_state(state);
}

// Only the computer's own screen can go to someone else, not a remote session.
static bool other_accounts_can_sign_in(void) {
	char *session = NULL, *seat = NULL;
	bool local = sd_pid_get_session(0, &session) >= 0
		&& sd_session_get_seat(session, &seat) >= 0 && strcmp(seat, "seat0") == 0;
	free(seat);
	free(session);
	int accounts = 0;
	const struct passwd *row;
	setpwent();
	while (local && accounts < 2 && (row = getpwent())) {
		const char *shell = strrchr(row->pw_shell, '/');
		accounts += row->pw_uid >= 1000 && row->pw_uid < 60000 && shell
			&& strcmp(shell, "/nologin") != 0 && strcmp(shell, "/false") != 0;
	}
	endpwent();
	return accounts > 1;
}

static void switch_done(void *data) {
	switching = false;
	damage_state(data);
}

static int switch_reply(sd_bus_message *message, void *data, sd_bus_error *error) {
	const sd_bus_error *failure = sd_bus_message_get_error(message);
	if (failure) {
		switching = false;
		snprintf(switch_error, sizeof(switch_error), "%s",
				failure->message ? failure->message : failure->name);
		swaylock_log(LOG_ERROR, "Switching the user failed: %s", switch_error);
		damage_state(data);
	}
	return 0;
}

// The login screen takes over the display; this desktop stays locked behind it.
static void request_switch(struct swaylock_state *state) {
	if (switching) {
		return;
	}
	switch_error[0] = '\0';
	int result = power_bus ? sd_bus_call_method_async(power_bus, NULL,
			"org.freedesktop.systemd1", "/org/freedesktop/systemd1",
			"org.freedesktop.systemd1.Manager", "StartUnit", switch_reply, state,
			"ss", "yuos-switch-user@0.service", "replace") : -ENOTCONN;
	if (result < 0) {
		snprintf(switch_error, sizeof(switch_error), "%s", strerror(-result));
		swaylock_log(LOG_ERROR, "Switching the user failed: %s", switch_error);
	} else {
		switching = true;
		loop_add_timer(state->eventloop, 5000, switch_done, state);
		power_dispatch(-1, 0, state);
	}
	damage_state(state);
}

static bool arm_clock(int fd) {
	time_t now = time(NULL);
	struct itimerspec next = {.it_value.tv_sec = now - now % 60 + 60};
	return timerfd_settime(fd, TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET, &next, NULL) == 0;
}

static void clock_tick(int fd, short events, void *data) {
	uint64_t ticks;
	if (read(fd, &ticks, sizeof(ticks)) < 0 && errno != ECANCELED) {
		return;
	}
	if (!arm_clock(fd)) {
		swaylock_log_errno(LOG_ERROR, "Failed to schedule lock clock");
	}
	damage_state(data);
}

static cairo_surface_t *load_avatar(uid_t uid) {
	static const char directory[] = "/usr/share/yuos/avatars/";
	char object[64];
	snprintf(object, sizeof(object), "/org/freedesktop/Accounts/User%u", (unsigned)uid);
	sd_bus *bus = NULL;
	char *icon = NULL;
	if (sd_bus_open_system(&bus) >= 0) {
		sd_bus_set_method_call_timeout(bus, 500000);
		sd_bus_get_property_string(bus, "org.freedesktop.Accounts", object,
				"org.freedesktop.Accounts.User", "IconFile", NULL, &icon);
		sd_bus_unref(bus);
	}
	cairo_surface_t *image = NULL;
	if (icon && g_str_has_prefix(icon, directory)) {
		const char *id = icon + sizeof(directory) - 1;
		size_t length = strspn(id, "abcdefghijklmnopqrstuvwxyz");
		if (length > 0 && length <= 24 && strcmp(id + length, ".png") == 0) {
			image = cairo_image_surface_create_from_png(icon);
			if (cairo_surface_status(image) != CAIRO_STATUS_SUCCESS) {
				cairo_surface_destroy(image);
				image = NULL;
			}
		}
	}
	free(icon);
	return image;
}

// Settings stores the owner's choice as a RON string path.
static char *lock_wallpaper_path(void) {
	struct passwd *owner = getpwuid(getuid());
	if (!owner || !owner->pw_dir) {
		return NULL;
	}
	char config[4096];
	snprintf(config, sizeof(config), "%s/.config/cosmic/com.yuos.LockScreen/v1/wallpaper", owner->pw_dir);
	gchar *raw = NULL;
	if (!g_file_get_contents(config, &raw, NULL, NULL)) {
		return NULL;
	}
	char *value = g_strstrip(raw);
	size_t length = strlen(value);
	char *path = NULL;
	if (length >= 2 && value[0] == '"' && value[length - 1] == '"') {
		path = calloc(length, 1);
		size_t out = 0;
		for (size_t i = 1; path && i < length - 1; i++) {
			if (value[i] == '\\') {
				i++;
				if (i >= length - 1 || (value[i] != '\\' && value[i] != '"')) {
					free(path);
					path = NULL;
					break;
				}
			}
			path[out++] = value[i];
		}
	}
	g_free(raw);
	return path;
}

void yuos_lock_style_start(struct swaylock_state *state) {
	char *chosen = lock_wallpaper_path();
	if (chosen && chosen[0] == '/') {
		wallpaper = load_background_image(chosen);
	}
	free(chosen);
	light_wallpaper = !wallpaper;
	if (!wallpaper) {
		wallpaper = load_background_image("/usr/share/backgrounds/yuos/yuos-default.jpg");
	}
	avatar = load_avatar(getuid());

	int result = sd_event_new(&power_events);
	if (result >= 0) {
		result = sd_bus_open_system(&power_bus);
	}
	if (result >= 0) {
		result = sd_bus_set_method_call_timeout(power_bus, 5000000);
	}
	if (result >= 0) {
		result = sd_bus_attach_event(power_bus, power_events, 0);
	}
	if (result >= 0) {
		result = sd_event_get_fd(power_events);
	}
	if (result >= 0) {
		loop_add_fd(state->eventloop, result, POLLIN, power_dispatch, state);
		power_dispatch(-1, 0, state);
	} else {
		swaylock_log(LOG_ERROR, "Failed to connect lock screen power service: %s", strerror(-result));
		power_bus = sd_bus_unref(power_bus);
		power_events = sd_event_unref(power_events);
	}

	const struct passwd *owner = getpwuid(getuid());
	if (owner) {
		const char *name = owner->pw_gecos;
		size_t length = name ? strcspn(name, ",") : 0;
		account = length ? g_utf8_make_valid(name, length) : g_utf8_make_valid(owner->pw_name, -1);
	}
	can_switch = other_accounts_can_sign_in();

	// A wall-clock deadline also advances while the machine is suspended.
	int fd = timerfd_create(CLOCK_REALTIME, TFD_CLOEXEC | TFD_NONBLOCK);
	if (fd >= 0 && arm_clock(fd)) {
		loop_add_fd(state->eventloop, fd, POLLIN, clock_tick, state);
	} else {
		swaylock_log_errno(LOG_ERROR, "Failed to start lock clock");
		if (fd >= 0) {
			close(fd);
		}
	}
}

static bool can_submit(const struct swaylock_state *state) {
	return state->auth_state != AUTH_STATE_VALIDATING && state->password.len > 0;
}

static void rounded(cairo_t *cr, double x, double y, double w, double h, double r) {
	const double quarter = acos(0);
	cairo_new_sub_path(cr);
	cairo_arc(cr, x + w - r, y + r, r, -quarter, 0);
	cairo_arc(cr, x + w - r, y + h - r, r, 0, quarter);
	cairo_arc(cr, x + r, y + h - r, r, quarter, 2 * quarter);
	cairo_arc(cr, x + r, y + r, r, 2 * quarter, 3 * quarter);
	cairo_close_path(cr);
}

static void text(cairo_t *cr, const char *label, double x, double y, double width,
		int size, uint32_t color, bool emphasized, PangoAlignment alignment) {
	PangoLayout *line = pango_cairo_create_layout(cr);
	PangoFontDescription *font = pango_font_description_new();
	pango_font_description_set_family(font, "Inter");
	pango_font_description_set_weight(font, emphasized ? PANGO_WEIGHT_SEMIBOLD : PANGO_WEIGHT_NORMAL);
	pango_font_description_set_absolute_size(font, size * PANGO_SCALE);
	pango_layout_set_font_description(line, font);
	pango_font_description_free(font);
	pango_layout_set_text(line, label, -1);
	pango_layout_set_single_paragraph_mode(line, TRUE);
	pango_layout_set_width(line, width * PANGO_SCALE);
	pango_layout_set_ellipsize(line, PANGO_ELLIPSIZE_END);
	pango_layout_set_alignment(line, alignment);
	int height;
	pango_layout_get_pixel_size(line, NULL, &height);
	cairo_set_source_u32(cr, color);
	cairo_move_to(cr, x, y - height / 2.0);
	pango_cairo_show_layout(cr, line);
	g_object_unref(line);
}

static void paint_clock(cairo_t *cr, const struct layout *box, uint32_t ink) {
	time_t now = time(NULL);
	struct tm local;
	if (localtime_r(&now, &local)) {
		char date[80], time_label[16];
		strftime(date, sizeof(date), "%A, %B %-d", &local);
		strftime(time_label, sizeof(time_label), "%H:%M", &local);
		text(cr, date, 0, 12, CONTENT_WIDTH, 20, ink, true, PANGO_ALIGN_CENTER);
		text(cr, time_label, 0, 23 + box->clock_size / 2, CONTENT_WIDTH,
				box->clock_size, ink, true, PANGO_ALIGN_CENTER);
	}
}

static void paint_avatar(cairo_t *cr, double y) {
	double x = CONTENT_WIDTH / 2.0;
	cairo_new_sub_path(cr);
	cairo_arc(cr, x, y, 30.5, 0, 4 * acos(0));
	cairo_set_source_u32(cr, 0xe7edf4ff);
	cairo_fill_preserve(cr);
	cairo_set_source_u32(cr, 0xffffffb3);
	cairo_set_line_width(cr, 1);
	cairo_stroke(cr);
	if (avatar && cairo_surface_status(avatar) == CAIRO_STATUS_SUCCESS) {
		cairo_save(cr);
		cairo_translate(cr, x - 31, y - 31);
		cairo_scale(cr, 62.0 / cairo_image_surface_get_width(avatar),
				62.0 / cairo_image_surface_get_height(avatar));
		cairo_set_source_surface(cr, avatar, 0, 0);
		cairo_paint(cr);
		cairo_restore(cr);
	} else {
		static const double bars[][5] = {
			{7.524, 53.369, 30.873, 9.456, 7.049},
			{23.972, 53.369, 39.048, 25.016, 6.657},
			{39.636, 53.369, 49.197, 35.389, 6.266},
		};
		cairo_save(cr);
		cairo_translate(cr, x - 18, y - 18);
		cairo_scale(cr, 36.0 / 64.0, 36.0 / 64.0);
		cairo_set_source_u32(cr, 0x1e1e1eff);
		cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
		for (size_t i = 0; i < sizeof(bars) / sizeof(bars[0]); ++i) {
			cairo_move_to(cr, bars[i][0], bars[i][1]);
			cairo_line_to(cr, bars[i][2], bars[i][3]);
			cairo_set_line_width(cr, bars[i][4]);
			cairo_stroke(cr);
		}
		cairo_set_source_u32(cr, 0x005cfeff);
		cairo_arc(cr, 56.084, 54.152, 3.916, 0, 2 * acos(0));
		cairo_fill(cr);
		cairo_restore(cr);
	}
}

static const char *form_hint(const struct swaylock_state *state) {
	return state->auth_state == AUTH_STATE_VALIDATING ? "Checking password..."
		: state->auth_state == AUTH_STATE_INVALID && !state->password.characters
			? "Password not accepted. Try again."
		: switch_error[0] ? switch_error
		: state->xkb.caps_lock ? "Caps Lock is on." : NULL;
}

static double switch_line(const struct layout *box, const char *hint) {
	return box->field_y + FIELD_HEIGHT + 17 + (hint ? 25 : 0);
}

static void paint_form(cairo_t *cr, const struct layout *box, const struct swaylock_state *state,
		bool light_background) {
	size_t characters = state->password.characters;
	bool checking = state->auth_state == AUTH_STATE_VALIDATING;
	bool rejected = state->auth_state == AUTH_STATE_INVALID && !characters;
	bool enabled = !checking && characters > 0;
	double y = box->field_y, mid = y + FIELD_HEIGHT / 2.0;
	uint32_t border = rejected ? 0xffc4c0ff : 0xffffffb3;

	paint_avatar(cr, y - 79);
	text(cr, account, FIELD_X, y - 24, FIELD_WIDTH, 18,
			light_background ? 0x182634ff : 0xf4f8ffff, true, PANGO_ALIGN_CENTER);

	rounded(cr, FIELD_X + 0.5, y + 0.5, FIELD_WIDTH - 1, FIELD_HEIGHT - 1, (FIELD_HEIGHT - 1) / 2.0);
	cairo_set_source_u32(cr, 0x151c26c4);
	cairo_fill_preserve(cr);
	cairo_set_source_u32(cr, checking ? 0xffffff55 : border);
	cairo_set_line_width(cr, 1);
	cairo_stroke(cr);

	double x = FIELD_X + 17;
	if (!characters) {
		text(cr, "Password", x + (checking ? 0 : 7), mid, BUTTON_X - x - 10,
				15, 0xd7e3efff, false, PANGO_ALIGN_LEFT);
	}
	if (!checking) {
		cairo_set_source_u32(cr, 0xf4f8ffff);
		for (size_t i = 0; i < characters && x < BUTTON_X - 13; ++i) {
			cairo_new_sub_path(cr);
			cairo_arc(cr, x + 4, mid, 3.2, 0, 4 * acos(0));
			x += 11;
		}
		cairo_fill(cr);
		cairo_rectangle(cr, x, mid - 9, 1, 18);
		cairo_fill(cr);
	}

	double arrow = BUTTON_X + FIELD_HEIGHT / 2.0;
	cairo_new_sub_path(cr);
	cairo_arc(cr, arrow, mid, 17, 0, 4 * acos(0));
	cairo_set_source_u32(cr, enabled ? 0xedf5ffff : 0xffffff24);
	cairo_fill(cr);
	cairo_move_to(cr, arrow - 6, mid);
	cairo_line_to(cr, arrow + 6, mid);
	cairo_move_to(cr, arrow + 1, mid - 5);
	cairo_line_to(cr, arrow + 6, mid);
	cairo_line_to(cr, arrow + 1, mid + 5);
	cairo_set_source_u32(cr, enabled ? 0x172431ff : 0xb8c5d3ff);
	cairo_set_line_width(cr, 1.6);
	cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
	cairo_stroke(cr);

	const char *hint = form_hint(state);
	uint32_t quiet = light_background ? 0x3e5366ff : 0xd7e3efff;
	if (hint) {
		bool failed = rejected || hint == switch_error;
		text(cr, hint, FIELD_X, y + FIELD_HEIGHT + 16, FIELD_WIDTH, 14,
				!failed ? quiet : light_background ? 0x962620ff : 0xffc4c0ff, false, PANGO_ALIGN_CENTER);
	}
	if (can_switch) {
		double line = switch_line(box, hint);
		if (switch_focused || switch_hovered) {
			rounded(cr, (CONTENT_WIDTH - SWITCH_WIDTH) / 2.0, line - SWITCH_HEIGHT / 2.0,
					SWITCH_WIDTH, SWITCH_HEIGHT, SWITCH_HEIGHT / 2.0);
			cairo_set_source_u32(cr, light_background ? 0x18263424 : 0xffffff2e);
			cairo_fill(cr);
		}
		text(cr, switching ? "Switching..." : "Switch user", FIELD_X, line, FIELD_WIDTH, 14,
				quiet, false, PANGO_ALIGN_CENTER);
	}
}

static void power_icon(cairo_t *cr, double x, double y, enum target kind) {
	const double pi = acos(-1);
	bool restart = kind == TARGET_RESTART;
	cairo_set_line_width(cr, 1.6);
	if (kind == TARGET_SLEEP) {
		cairo_new_sub_path(cr);
		cairo_arc(cr, x, y, 7, 0.213, 4.5);
		cairo_arc_negative(cr, x + 3.5, y - 3.5, 6, 3.73, 1.08);
		cairo_close_path(cr);
		cairo_stroke(cr);
		return;
	}
	cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
	cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
	cairo_new_sub_path(cr);
	cairo_arc(cr, x, y + 1, 7, restart ? -pi / 2 : -pi / 3,
			restart ? pi : 4 * pi / 3);
	if (restart) {
		cairo_move_to(cr, x - 7, y - 3);
		cairo_line_to(cr, x - 7, y + 1);
		cairo_line_to(cr, x - 3, y + 1);
	} else {
		cairo_move_to(cr, x, y - 8);
		cairo_line_to(cr, x, y);
	}
	cairo_stroke(cr);
}

static void paint_power(cairo_t *cr, const struct layout *box) {
	double right = box->width / box->zoom - 28;
	double y = box->height / box->zoom - POWER_SIZE - 18;
	rounded(cr, right - POWER_SIZE, y, POWER_SIZE, POWER_SIZE, POWER_SIZE / 2.0);
	cairo_set_source_u32(cr, power_open ? 0x151c26ef : 0x151c26c4);
	cairo_fill_preserve(cr);
	cairo_set_source_u32(cr, 0xffffff80);
	cairo_set_line_width(cr, 1);
	cairo_stroke(cr);
	cairo_set_source_u32(cr, 0xf4f8ffff);
	power_icon(cr, right - POWER_SIZE / 2.0, y + POWER_SIZE / 2.0, TARGET_SHUTDOWN);
	if (!power_open) {
		return;
	}

	double x = right - POWER_MENU_WIDTH;
	double menu_y = y - 10 - (POWER_ROWS * POWER_ROW_HEIGHT + 12);
	rounded(cr, x, menu_y, POWER_MENU_WIDTH, POWER_ROWS * POWER_ROW_HEIGHT + 12, 14);
	cairo_set_source_u32(cr, 0x151c26f5);
	cairo_fill_preserve(cr);
	cairo_set_source_u32(cr, 0xffffff55);
	cairo_stroke(cr);
	for (int row = 0; row < POWER_ROWS; ++row) {
		double row_y = menu_y + 6 + row * POWER_ROW_HEIGHT;
		if (!power_pending && row == power_selection) {
			rounded(cr, x + 6, row_y, POWER_MENU_WIDTH - 12, POWER_ROW_HEIGHT, 9);
			cairo_set_source_u32(cr, 0xffffff24);
			cairo_fill(cr);
		}
		cairo_set_source_u32(cr, power_pending ? 0xffffff66 : 0xf4f8ffff);
		power_icon(cr, x + 26, row_y + POWER_ROW_HEIGHT / 2.0, power_rows[row].target);
		text(cr, power_rows[row].label, x + 48,
				row_y + POWER_ROW_HEIGHT / 2.0, POWER_MENU_WIDTH - 62, 14,
				power_pending ? 0xffffff66 : 0xf4f8ffff, false, PANGO_ALIGN_LEFT);
	}
	if (power_pending || power_error[0]) {
		double status_y = menu_y - 58;
		rounded(cr, right - 320, status_y, 320, 48, 12);
		cairo_set_source_u32(cr, 0x151c26f5);
		cairo_fill(cr);
		text(cr, power_pending ? "Please wait..." : power_error,
				right - 308, status_y + 24, 296, 14,
				power_pending ? 0xd7e3efff : 0xffc4c0ff, false, PANGO_ALIGN_LEFT);
	}
}

static bool switch_key(struct swaylock_state *state, xkb_keysym_t keysym) {
	if (can_switch && keysym == XKB_KEY_Tab) {
		switch_focused = !switch_focused;
	} else if (!switch_focused) {
		return false;
	} else {
		switch_focused = false;
		if (keysym != XKB_KEY_Return && keysym != XKB_KEY_KP_Enter) {
			damage_state(state);
			return false;
		}
		request_switch(state);
	}
	damage_state(state);
	return true;
}

bool yuos_lock_handle_key(struct swaylock_state *state, xkb_keysym_t keysym) {
	if (!state->locked || state->auth_state == AUTH_STATE_VALIDATING) {
		return false;
	}
	if (keysym == XKB_KEY_F10) {
		power_open = !power_open;
		power_selection = -1;
		power_error[0] = '\0';
	} else if (!power_open) {
		return switch_key(state, keysym);
	} else if (keysym == XKB_KEY_Escape) {
		power_open = false;
	} else if (keysym == XKB_KEY_Up || keysym == XKB_KEY_Down || keysym == XKB_KEY_Tab) {
		int step = keysym == XKB_KEY_Up ? POWER_ROWS - 1 : 1;
		power_selection = power_selection < 0 ? (keysym == XKB_KEY_Up ? POWER_ROWS - 1 : 0)
			: (power_selection + step) % POWER_ROWS;
	} else if (keysym == XKB_KEY_Return || keysym == XKB_KEY_KP_Enter) {
		if (power_selection >= 0) {
			request_power(state, power_selection);
		}
	} else {
		power_open = false;
		damage_state(state);
		return false;
	}
	damage_state(state);
	return true;
}

// Render at the output's exact pixel density when the compositor reports a fractional scale.
static double pixel_scale(const struct swaylock_surface *surface) {
	if (surface->viewport && surface->fractional_scale) {
		return surface->fractional_scale / 120.0;
	}
	return surface->scale;
}

static bool render_form(struct swaylock_surface *surface, bool light_background) {
	struct layout box = layout(surface);
	double scale = pixel_scale(surface);
	const struct swaylock_state *state = surface->state;
	struct pool_buffer *buffer = get_next_buffer(state->shm, surface->indicator_buffers,
			(int)lround(box.width * scale), (int)lround(box.height * scale));
	if (!buffer) {
		if (!surface->indicator_buffers[0].busy || !surface->indicator_buffers[1].busy) {
			swaylock_log(LOG_ERROR, "Failed to allocate lock form buffer");
			exit(EXIT_FAILURE);
		}
		return false;
	}

	cairo_t *cr = buffer->cairo;
	cairo_identity_matrix(cr);
	cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
	cairo_paint(cr);
	cairo_set_operator(cr, CAIRO_OPERATOR_OVER);
	cairo_scale(cr, box.zoom * scale, box.zoom * scale);
	cairo_save(cr);
	cairo_translate(cr, (box.width / box.zoom - CONTENT_WIDTH) / 2, 0);
	paint_clock(cr, &box, light_background ? 0x182634ff : 0xf4f8ffff);
	paint_form(cr, &box, state, light_background);
	cairo_restore(cr);
	paint_power(cr, &box);

	wl_subsurface_set_position(surface->subsurface, box.x, box.y);
	if (surface->child_viewport) {
		wp_viewport_set_destination(surface->child_viewport, box.width, box.height);
	} else {
		wl_surface_set_buffer_scale(surface->child, surface->scale);
	}
	wl_surface_attach(surface->child, buffer->buffer, 0, 0);
	wl_surface_damage_buffer(surface->child, 0, 0, INT32_MAX, INT32_MAX);
	wl_surface_commit(surface->child);
	return true;
}

static void frame_done(void *data, struct wl_callback *callback, uint32_t time) {
	struct swaylock_surface *surface = data;
	wl_callback_destroy(callback);
	surface->frame = NULL;
	render(surface);
}

static const struct wl_callback_listener frame_listener = {.done = frame_done};

void render(struct swaylock_surface *surface) {
	double scale = pixel_scale(surface);
	int width = (int)lround(surface->width * scale);
	int height = (int)lround(surface->height * scale);
	if (!width || !height || !surface->dirty || surface->frame) {
		return;
	}

	struct swaylock_state *state = surface->state;
	bool custom_background = surface->image && state->args.mode != BACKGROUND_MODE_SOLID_COLOR;
	bool light_background = wallpaper && light_wallpaper && !custom_background;
	struct pool_buffer background;
	bool resized = width != surface->last_buffer_width || height != surface->last_buffer_height;
	if (resized) {
		if (!create_buffer(state->shm, &background, width, height, WL_SHM_FORMAT_ARGB8888)) {
			swaylock_log(LOG_ERROR, "Failed to allocate lock background");
			exit(EXIT_FAILURE);
		}
		cairo_t *cr = background.cairo;
		cairo_set_source_u32(cr, state->args.colors.background | 0xffu);
		cairo_paint(cr);
		if (custom_background) {
			render_background_image(cr, surface->image, state->args.mode, width, height);
		} else if (wallpaper) {
			render_background_image(cr, wallpaper, BACKGROUND_MODE_FILL, width, height);
		}
		if (!light_background) {
			cairo_pattern_t *scrim = cairo_pattern_create_linear(0, 0, 0, height);
			cairo_pattern_add_color_stop_rgba(scrim, 0.0, 16/255., 25/255., 35/255., 171/255.);
			cairo_pattern_add_color_stop_rgba(scrim, 0.3, 16/255., 25/255., 35/255., 99/255.);
			cairo_pattern_add_color_stop_rgba(scrim, 0.59, 16/255., 25/255., 35/255., 22/255.);
			cairo_pattern_add_color_stop_rgba(scrim, 1.0, 16/255., 25/255., 35/255., 101/255.);
			cairo_set_source(cr, scrim);
			cairo_paint(cr);
			cairo_pattern_destroy(scrim);
		}
		wl_surface_attach(surface->surface, background.buffer, 0, 0);
		wl_surface_damage_buffer(surface->surface, 0, 0, INT32_MAX, INT32_MAX);
		surface->last_buffer_width = width;
		surface->last_buffer_height = height;
	}
	if (surface->viewport) {
		wp_viewport_set_destination(surface->viewport, surface->width, surface->height);
	} else {
		wl_surface_set_buffer_scale(surface->surface, surface->scale);
	}
	surface->dirty = !render_form(surface, light_background);
	surface->frame = wl_surface_frame(surface->surface);
	wl_callback_add_listener(surface->frame, &frame_listener, surface);
	wl_surface_commit(surface->surface);
	if (resized) {
		destroy_buffer(&background);
	}
}

static enum target pointer_target(const struct swaylock_seat *seat);

void yuos_lock_pointer_enter(void *data, struct wl_pointer *pointer,
		uint32_t serial, struct wl_surface *surface, wl_fixed_t x, wl_fixed_t y) {
	struct swaylock_seat *seat = data;
	seat->pointer_focus = surface;
	seat->pressed_button = TARGET_NONE;
	yuos_lock_pointer_motion(data, pointer, 0, x, y);
	if (!seat->cursor_theme) {
		seat->cursor_theme = wl_cursor_theme_load(NULL, 24, seat->state->shm);
	}
	struct wl_cursor *cursor = seat->cursor_theme
		? wl_cursor_theme_get_cursor(seat->cursor_theme, "left_ptr") : NULL;
	if (cursor && cursor->image_count) {
		struct wl_cursor_image *image = cursor->images[0];
		if (!seat->cursor_surface) {
			seat->cursor_surface = wl_compositor_create_surface(seat->state->compositor);
		}
		wl_surface_attach(seat->cursor_surface, wl_cursor_image_get_buffer(image), 0, 0);
		wl_surface_damage(seat->cursor_surface, 0, 0, image->width, image->height);
		wl_surface_commit(seat->cursor_surface);
		wl_pointer_set_cursor(pointer, serial, seat->cursor_surface, image->hotspot_x, image->hotspot_y);
	}
}

void yuos_lock_pointer_leave(void *data, struct wl_pointer *pointer,
		uint32_t serial, struct wl_surface *surface) {
	struct swaylock_seat *seat = data;
	seat->pointer_focus = NULL;
	seat->pressed_button = TARGET_NONE;
	if (switch_hovered || (power_open && power_selection >= 0)) {
		switch_hovered = false;
		power_selection = -1;
		damage_state(seat->state);
	}
}

void yuos_lock_pointer_motion(void *data, struct wl_pointer *pointer,
		uint32_t time, wl_fixed_t x, wl_fixed_t y) {
	struct swaylock_seat *seat = data;
	seat->pointer_x = wl_fixed_to_double(x);
	seat->pointer_y = wl_fixed_to_double(y);
	enum target target = pointer_target(seat);
	if (switch_hovered != (target == TARGET_SWITCH)) {
		switch_hovered = !switch_hovered;
		damage_state(seat->state);
	}
	if (power_open) {
		int selection = target >= TARGET_SLEEP ? (int)target - TARGET_SLEEP : -1;
		if (selection != power_selection) {
			power_selection = selection;
			damage_state(seat->state);
		}
	}
}

static enum target pointer_target(const struct swaylock_seat *seat) {
	struct swaylock_surface *surface;
	wl_list_for_each(surface, &seat->state->surfaces, link) {
		if (!seat->pointer_focus || surface->surface != seat->pointer_focus
				|| !surface->width || !surface->height) {
			continue;
		}
		struct layout box = layout(surface);
		double x = (seat->pointer_x - box.x) / box.zoom;
		double y = (seat->pointer_y - box.y) / box.zoom;
		double right = box.width / box.zoom - 28;
		double power_y = box.height / box.zoom - POWER_SIZE - 18;
		if (x >= right - POWER_SIZE && x < right
				&& y >= power_y && y < power_y + POWER_SIZE) {
			return TARGET_POWER;
		}
		double menu_y = power_y - 10 - (POWER_ROWS * POWER_ROW_HEIGHT + 12);
		if (power_open && x >= right - POWER_MENU_WIDTH + 6 && x < right - 6
				&& y >= menu_y + 6 && y < menu_y + 6 + POWER_ROWS * POWER_ROW_HEIGHT) {
			return power_rows[(int)((y - menu_y - 6) / POWER_ROW_HEIGHT)].target;
		}
		x -= (box.width / box.zoom - CONTENT_WIDTH) / 2;
		if (can_switch && fabs(x - CONTENT_WIDTH / 2.0) < SWITCH_WIDTH / 2.0
				&& fabs(y - switch_line(&box, form_hint(seat->state))) < SWITCH_HEIGHT / 2.0) {
			return TARGET_SWITCH;
		}
		return x >= BUTTON_X && x < FIELD_X + FIELD_WIDTH
			&& y >= box.field_y && y < box.field_y + FIELD_HEIGHT
			? TARGET_UNLOCK : TARGET_NONE;
	}
	return TARGET_NONE;
}

void yuos_lock_pointer_button(void *data, struct wl_pointer *pointer,
		uint32_t serial, uint32_t time, uint32_t button, uint32_t state) {
	struct swaylock_seat *seat = data;
	if (button != BTN_LEFT) {
		return;
	}
	if (!seat->state->locked) {
		return;
	}
	enum target target = pointer_target(seat);
	if (state == WL_POINTER_BUTTON_STATE_PRESSED) {
		seat->pressed_button = target;
	} else {
		bool activate = seat->pressed_button == (int)target;
		seat->pressed_button = TARGET_NONE;
		if (!activate) {
			return;
		}
		if (target == TARGET_UNLOCK && can_submit(seat->state)) {
			power_open = false;
			swaylock_handle_key(seat->state, XKB_KEY_Return, 0);
		} else if (target == TARGET_SWITCH) {
			power_open = false;
			request_switch(seat->state);
		} else if (target == TARGET_POWER) {
			power_open = !power_open;
			power_selection = -1;
			power_error[0] = '\0';
		} else if (target >= TARGET_SLEEP) {
			request_power(seat->state, (int)target - TARGET_SLEEP);
		} else {
			power_open = false;
		}
		damage_state(seat->state);
	}
}

#![allow(dead_code)]
//! Lucide icons (ISC, see assets/lucide/LICENSE), embedded so rendering never depends on a system icon theme.

use cosmic::widget::icon;

pub(crate) const ACTIVITY: &[u8] = include_bytes!("../assets/lucide/activity.svg");
pub(crate) const TRIANGLE_ALERT: &[u8] = include_bytes!("../assets/lucide/triangle-alert.svg");
pub(crate) const ARCHIVE: &[u8] = include_bytes!("../assets/lucide/archive.svg");
pub(crate) const ARCHIVE_RESTORE: &[u8] = include_bytes!("../assets/lucide/archive-restore.svg");
pub(crate) const ARROW_LEFT: &[u8] = include_bytes!("../assets/lucide/arrow-left.svg");
pub(crate) const ARROW_UP: &[u8] = include_bytes!("../assets/lucide/arrow-up.svg");
pub(crate) const LIST_CHECKS: &[u8] = include_bytes!("../assets/lucide/list-checks.svg");
pub(crate) const CIRCLE_DOT: &[u8] = include_bytes!("../assets/lucide/circle-dot.svg");
pub(crate) const CIRCLE_MINUS: &[u8] = include_bytes!("../assets/lucide/circle-minus.svg");
pub(crate) const MESSAGE_CIRCLE_QUESTION: &[u8] = include_bytes!("../assets/lucide/message-circle-question.svg");
pub(crate) const HISTORY: &[u8] = include_bytes!("../assets/lucide/history.svg");
pub(crate) const ARROW_DOWN: &[u8] = include_bytes!("../assets/lucide/arrow-down.svg");
pub(crate) const ZAP: &[u8] = include_bytes!("../assets/lucide/zap.svg");
pub(crate) const BELL: &[u8] = include_bytes!("../assets/lucide/bell.svg");
pub(crate) const BELL_OFF: &[u8] = include_bytes!("../assets/lucide/bell-off.svg");
pub(crate) const BRAIN: &[u8] = include_bytes!("../assets/lucide/brain.svg");
pub(crate) const CHECK_CHECK: &[u8] = include_bytes!("../assets/lucide/check-check.svg");
pub(crate) const CIRCLE_CHECK: &[u8] = include_bytes!("../assets/lucide/circle-check.svg");
pub(crate) const CHECK: &[u8] = include_bytes!("../assets/lucide/check.svg");
pub(crate) const CHEVRON_DOWN: &[u8] = include_bytes!("../assets/lucide/chevron-down.svg");
pub(crate) const CHEVRON_RIGHT: &[u8] = include_bytes!("../assets/lucide/chevron-right.svg");
pub(crate) const CHEVRON_UP: &[u8] = include_bytes!("../assets/lucide/chevron-up.svg");
pub(crate) const CIRCLE_ALERT: &[u8] = include_bytes!("../assets/lucide/circle-alert.svg");
pub(crate) const CIRCLE: &[u8] = include_bytes!("../assets/lucide/circle.svg");
pub(crate) const DOWNLOAD: &[u8] = include_bytes!("../assets/lucide/download.svg");
pub(crate) const EXTERNAL_LINK: &[u8] = include_bytes!("../assets/lucide/external-link.svg");
pub(crate) const GAUGE: &[u8] = include_bytes!("../assets/lucide/gauge.svg");
pub(crate) const GIT_FORK: &[u8] = include_bytes!("../assets/lucide/git-fork.svg");
pub(crate) const GLOBE: &[u8] = include_bytes!("../assets/lucide/globe.svg");
pub(crate) const INBOX: &[u8] = include_bytes!("../assets/lucide/inbox.svg");
pub(crate) const LIST_PLUS: &[u8] = include_bytes!("../assets/lucide/list-plus.svg");
pub(crate) const LOADER_CIRCLE: &[u8] = include_bytes!("../assets/lucide/loader-circle.svg");
pub(crate) const LOCK_KEYHOLE: &[u8] = include_bytes!("../assets/lucide/lock-keyhole.svg");
pub(crate) const MAIL_OPEN: &[u8] = include_bytes!("../assets/lucide/mail-open.svg");
pub(crate) const MENU: &[u8] = include_bytes!("../assets/lucide/menu.svg");
pub(crate) const MESSAGE_CIRCLE_DASHED: &[u8] =
    include_bytes!("../assets/lucide/message-circle-dashed.svg");
pub(crate) const MESSAGE_SQUARE: &[u8] = include_bytes!("../assets/lucide/message-square.svg");
pub(crate) const MONITOR: &[u8] = include_bytes!("../assets/lucide/monitor.svg");
pub(crate) const MOON: &[u8] = include_bytes!("../assets/lucide/moon.svg");
pub(crate) const ELLIPSIS: &[u8] = include_bytes!("../assets/lucide/ellipsis.svg");
pub(crate) const PACKAGE: &[u8] = include_bytes!("../assets/lucide/package.svg");
pub(crate) const PACKAGE_CHECK: &[u8] = include_bytes!("../assets/lucide/package-check.svg");
pub(crate) const PAPERCLIP: &[u8] = include_bytes!("../assets/lucide/paperclip.svg");
pub(crate) const PENCIL: &[u8] = include_bytes!("../assets/lucide/pencil.svg");
pub(crate) const PLUS: &[u8] = include_bytes!("../assets/lucide/plus.svg");
pub(crate) const REFRESH_CW: &[u8] = include_bytes!("../assets/lucide/refresh-cw.svg");
pub(crate) const ROTATE_CCW: &[u8] = include_bytes!("../assets/lucide/rotate-ccw.svg");
pub(crate) const SEARCH: &[u8] = include_bytes!("../assets/lucide/search.svg");
pub(crate) const SEND: &[u8] = include_bytes!("../assets/lucide/send.svg");
pub(crate) const SETTINGS: &[u8] = include_bytes!("../assets/lucide/settings.svg");
pub(crate) const SETTINGS_2: &[u8] = include_bytes!("../assets/lucide/settings-2.svg");
pub(crate) const SHIELD_CHECK: &[u8] = include_bytes!("../assets/lucide/shield-check.svg");
pub(crate) const SQUARE: &[u8] = include_bytes!("../assets/lucide/square.svg");
pub(crate) const SUN: &[u8] = include_bytes!("../assets/lucide/sun.svg");
pub(crate) const TARGET: &[u8] = include_bytes!("../assets/lucide/target.svg");
pub(crate) const WRENCH: &[u8] = include_bytes!("../assets/lucide/wrench.svg");
pub(crate) const X: &[u8] = include_bytes!("../assets/lucide/x.svg");
pub(crate) const CIRCLE_X: &[u8] = include_bytes!("../assets/lucide/circle-x.svg");
pub(crate) const MINUS: &[u8] = include_bytes!("../assets/lucide/minus.svg");
pub(crate) const COPY: &[u8] = include_bytes!("../assets/lucide/copy.svg");
pub(crate) const MIC: &[u8] = include_bytes!("../assets/lucide/mic.svg");
pub(crate) const TRASH_2: &[u8] = include_bytes!("../assets/lucide/trash-2.svg");
pub(crate) const MAXIMIZE_2: &[u8] = include_bytes!("../assets/lucide/maximize-2.svg");
pub(crate) const FOLDER: &[u8] = include_bytes!("../assets/lucide/folder.svg");
pub(crate) const FILE_TEXT: &[u8] = include_bytes!("../assets/lucide/file-text.svg");
pub(crate) const WIFI: &[u8] = include_bytes!("../assets/lucide/wifi.svg");
pub(crate) const PLAY: &[u8] = include_bytes!("../assets/lucide/play.svg");
pub(crate) const PAUSE: &[u8] = include_bytes!("../assets/lucide/pause.svg");
pub(crate) const CLOCK: &[u8] = include_bytes!("../assets/lucide/clock.svg");
pub(crate) const BOT: &[u8] = include_bytes!("../assets/lucide/bot.svg");
pub(crate) const USER: &[u8] = include_bytes!("../assets/lucide/user.svg");
pub(crate) const WINDOW_MINIMIZE: &[u8] = include_bytes!("../assets/lucide/window-minimize-symbolic.svg");
pub(crate) const WINDOW_MAXIMIZE: &[u8] = include_bytes!("../assets/lucide/window-maximize-symbolic.svg");
pub(crate) const WINDOW_RESTORE: &[u8] = include_bytes!("../assets/lucide/window-restore-symbolic.svg");
pub(crate) const WINDOW_CLOSE: &[u8] = include_bytes!("../assets/lucide/window-close-symbolic.svg");

/// Lucide glyph tinted by the surrounding widget's icon colour.
pub(crate) fn lucide(bytes: &'static [u8], size: u16) -> icon::Icon {
    icon::icon(icon::from_svg_bytes(bytes).symbolic(true)).size(size)
}

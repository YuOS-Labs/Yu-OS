//! The capability catalog — single source of truth for everything a
//! human or agent sees about a verb.
//!
//! Each [`Verb`](super::verb::Verb) is paired with a [`CapMeta`] entry
//! describing:
//!
//!   - its **label** (one short phrase, end-user-readable),
//!   - a **blurb** (one sentence explaining what holding this lets an
//!     agent actually do),
//!   - an **icon** (a small emoji or glyph, used in the approval UI),
//!   - a **risk** rating (`Low` ... `Critical`),
//!   - the **scope kind** it expects (path / host / name / …).
//!
//! Labels and blurbs are [`LocalizedStr`]s so the Simplified Chinese
//! lives next to the English it translates (see [`crate::i18n`]). It must
//! say exactly the same: people decide by this text.
//!
//! Lookup is linear over a small `&'static` slice — at ~50 entries
//! this is faster than a `HashMap` and lets us keep the catalog
//! `const`.

use crate::i18n::{current_locale, LocalizedStr};

use super::cap::Cap;
use super::risk::Risk;
use super::scope::{Scope, ScopeKind};
use super::verb::{Verb, ALL_VERBS};

/// Per-verb UI and policy metadata.
#[derive(Clone, Copy, Debug)]
pub struct CapMeta {
    pub verb: Verb,
    /// What kind of scope this verb expects. UIs and parsers consult
    /// this to render an appropriate widget / validate input.
    pub scope_kind: ScopeKind,
    /// Short, user-facing label. Imperative voice, "an agent <does X>".
    pub label: LocalizedStr,
    /// One-sentence elaboration shown in tooltips and approval dialogs.
    pub blurb: LocalizedStr,
    /// Single-character or single-emoji icon for compact rendering.
    pub icon: &'static str,
    /// Worst-case impact rating; aggregated to colour the approval UI.
    pub risk: Risk,
}

impl CapMeta {
    /// Internal constructor used by the static table below.
    const fn new(
        verb: Verb,
        scope_kind: ScopeKind,
        label: LocalizedStr,
        blurb: LocalizedStr,
        icon: &'static str,
        risk: Risk,
    ) -> Self {
        Self {
            verb,
            scope_kind,
            label,
            blurb,
            icon,
            risk,
        }
    }

    /// What an approval request asks for: the label and its exact scope.
    pub fn request_reason(&self, scope: &Scope) -> String {
        let locale = current_locale();
        let label = self.label.get(locale);
        locale.pick(format!("{label}: {scope}"), format!("{label}：{scope}"))
    }
}

// ---------------------------------------------------------------------------
// The catalog itself.
//
// Order matches `ALL_VERBS` (verb.rs) — and the canonical display order
// in UIs. There is a startup self-check that asserts the two stay in
// lockstep.
// ---------------------------------------------------------------------------

pub const CATALOG: &[CapMeta] = &[
    // -- File system ---------------------------------------------------------
    CapMeta::new(
        Verb::FS_READ,
        ScopeKind::Path,
        LocalizedStr::new("View your files").zh("查看你的文件"),
        LocalizedStr::new("Read text and binary files within the granted folder.")
            .zh("读取已授权文件夹中的文本文件和二进制文件。"),
        "📄",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::FS_WRITE,
        ScopeKind::Path,
        LocalizedStr::new("Create or modify files").zh("创建或修改文件"),
        LocalizedStr::new("Write new files or change existing ones in the granted folder.")
            .zh("在已授权的文件夹中写入新文件或更改现有文件。"),
        "✏️",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::FS_DELETE,
        ScopeKind::Path,
        LocalizedStr::new("Delete files").zh("删除文件"),
        LocalizedStr::new("Remove files or folders. A recoverable copy is kept for 30 days.")
            .zh("移除文件或文件夹。可恢复的副本会保留 30 天。"),
        "🗑",
        Risk::High,
    ),
    CapMeta::new(
        Verb::FS_EXEC,
        ScopeKind::Path,
        LocalizedStr::new("Run programs and scripts").zh("运行程序和脚本"),
        LocalizedStr::new("Execute commands and binaries. Programs run with the agent's own permissions.")
            .zh("执行命令和二进制程序。程序以 Agent 自身的权限运行。"),
        "⚙️",
        Risk::High,
    ),
    CapMeta::new(
        Verb::FS_WATCH,
        ScopeKind::Path,
        LocalizedStr::new("Watch files for changes").zh("监视文件变化"),
        LocalizedStr::new("Be notified when files in the granted folder are created, modified, or removed.")
            .zh("当已授权文件夹中的文件被创建、修改或移除时收到通知。"),
        "👁",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::FS_META,
        ScopeKind::Path,
        LocalizedStr::new("Inspect file details").zh("查看文件信息"),
        LocalizedStr::new("See file names, sizes, and timestamps without reading the contents.")
            .zh("查看文件名、大小和时间戳，不读取内容。"),
        "🔎",
        Risk::Low,
    ),

    // -- Network -------------------------------------------------------------
    CapMeta::new(
        Verb::NET_DIAL,
        ScopeKind::Host,
        LocalizedStr::new("Access the network").zh("访问网络"),
        LocalizedStr::new("Make outbound connections to the listed hosts and ports.")
            .zh("向列出的主机和端口发起出站连接。"),
        "🌐",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::NET_LISTEN,
        ScopeKind::Host,
        LocalizedStr::new("Open a network port on your computer").zh("在你的电脑上开放网络端口"),
        LocalizedStr::new("Accept incoming connections. Other programs and devices may reach this port.")
            .zh("接受传入连接。其他程序和设备可能会访问此端口。"),
        "📡",
        Risk::High,
    ),
    CapMeta::new(
        Verb::NET_RAW,
        ScopeKind::Host,
        LocalizedStr::new("Use raw network sockets").zh("使用原始网络套接字"),
        LocalizedStr::new("Send and receive packets at the link or IP layer. Bypasses normal firewalls.")
            .zh("在链路层或 IP 层收发数据包。会绕过普通防火墙。"),
        "🛰",
        Risk::High,
    ),
    CapMeta::new(
        Verb::NET_RESOLVE,
        ScopeKind::Host,
        LocalizedStr::new("Look up domain names").zh("查询域名"),
        LocalizedStr::new("Perform DNS queries to translate hostnames to addresses.")
            .zh("执行 DNS 查询，将主机名转换为地址。"),
        "🧭",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::NET_PROBE,
        ScopeKind::Host,
        LocalizedStr::new("Probe network reachability").zh("探测网络是否可达"),
        LocalizedStr::new(
            "Run a bounded daemon-mediated connection check without giving the app network access.",
        )
        .zh("由系统服务执行一次受限的连接检查，不会让 App 获得网络访问权限。"),
        "🩺",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::NET_MANAGE,
        ScopeKind::Name,
        LocalizedStr::new("Change network connections").zh("更改网络连接"),
        LocalizedStr::new("Connect or disconnect Wi-Fi and VPN profiles, or change network radio state.")
            .zh("连接或断开 Wi-Fi 和 VPN 配置，或更改无线网络的开关状态。"),
        "📶",
        Risk::High,
    ),
    CapMeta::new(
        Verb::NET_FIREWALL,
        ScopeKind::Name,
        LocalizedStr::new("Manage host firewall rules").zh("管理主机防火墙规则"),
        LocalizedStr::new("Add, remove, clear, or restore scoped nftables rules in Yu OS's dedicated firewall table.")
            .zh("在 Yu OS 专用的防火墙表中添加、移除、清空或恢复限定范围的 nftables 规则。"),
        "🧱",
        Risk::Critical,
    ),

    // -- Processes -----------------------------------------------------------
    CapMeta::new(
        Verb::PROC_SPAWN,
        ScopeKind::SelfRef,
        LocalizedStr::new("Start helper processes").zh("启动辅助进程"),
        LocalizedStr::new("Launch background tasks and worker processes under this agent.")
            .zh("在此 Agent 下启动后台任务和工作进程。"),
        "🚀",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::PROC_SIGNAL,
        ScopeKind::SelfRef,
        LocalizedStr::new("Stop or signal processes").zh("停止进程或向其发送信号"),
        LocalizedStr::new("Send pause, resume, or terminate signals to processes the agent can reach.")
            .zh("向 Agent 可触及的进程发送暂停、继续或终止信号。"),
        "🛑",
        Risk::High,
    ),
    CapMeta::new(
        Verb::PROC_OBSERVE,
        ScopeKind::SelfRef,
        LocalizedStr::new("See what is running").zh("查看正在运行的内容"),
        LocalizedStr::new("List processes and their status. Read-only.")
            .zh("列出进程及其状态。只读。"),
        "👀",
        Risk::Low,
    ),

    // -- System --------------------------------------------------------------
    CapMeta::new(
        Verb::SYS_OBSERVE,
        ScopeKind::Name,
        LocalizedStr::new("Inspect system state").zh("查看系统状态"),
        LocalizedStr::new("Read system status such as services, packages, hardware, and logs without changing them.")
            .zh("读取服务、软件包、硬件和日志等系统状态，不作更改。"),
        "🖥",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::SYS_CRASH,
        ScopeKind::Name,
        LocalizedStr::new("Inspect system crash dumps").zh("查看系统崩溃转储"),
        LocalizedStr::new("Read system-wide coredump metadata, correlated journal events, and process backtraces.")
            .zh("读取全系统的 coredump 元数据、相关的 journal 事件和进程回溯。"),
        "💥",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_CONTAINER,
        ScopeKind::Name,
        LocalizedStr::new("Inspect or control containers").zh("查看或控制容器"),
        LocalizedStr::new("Read sensitive container logs/namespaces or change Docker, Podman, and containerd lifecycle state.")
            .zh("读取敏感的容器日志和命名空间，或更改 Docker、Podman 和 containerd 的生命周期状态。"),
        "📦",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_CONFIG,
        ScopeKind::Path,
        LocalizedStr::new("Edit validated system configuration").zh("编辑经过验证的系统配置"),
        LocalizedStr::new("Read, validate, atomically replace, or restore an exact system configuration file below /etc.")
            .zh("读取、验证、以原子方式替换或恢复 /etc 下某个确切的系统配置文件。"),
        "📝",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_EVENTS,
        ScopeKind::Name,
        LocalizedStr::new("Subscribe to system events").zh("订阅系统事件"),
        LocalizedStr::new("Read persistent udev, systemd, journal, storage, security, and pidfd process-exit events.")
            .zh("读取持久保存的 udev、systemd、journal、存储、安全和 pidfd 进程退出事件。"),
        "📡",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_PERMISSIONS,
        ScopeKind::Name,
        LocalizedStr::new("Manage App permission requests and revocations")
            .zh("管理 App 权限请求和撤销"),
        LocalizedStr::new("Inspect owner-visible verified Apps, request trusted restoration, and revoke brokered permissions. Does not approve grants.")
            .zh("查看所有者可见的已验证 App、请求受信任的恢复，以及撤销由系统代管的权限。不会批准授权。"),
        "🔐",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_IDENTITY,
        ScopeKind::Name,
        LocalizedStr::new("Manage local users and groups").zh("管理本地用户和用户组"),
        LocalizedStr::new("Create, delete, lock, unlock, change passwords/shells, or edit local group membership.")
            .zh("创建、删除、锁定、解锁用户，更改密码或 shell，或编辑本地用户组成员。"),
        "👤",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_LOCALE,
        ScopeKind::Name,
        LocalizedStr::new("Change system language and regional formats")
            .zh("更改系统语言和地区格式"),
        LocalizedStr::new("Set system locale defaults through the OS locale service. Requires the exact system name scope; no file or account authority.")
            .zh("通过系统的语言区域服务设置系统默认语言区域。需要准确的 system 名称范围；不包含文件或账户权限。"),
        "🌐",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_LANGUAGE,
        ScopeKind::Name,
        LocalizedStr::new("Change your preferred languages").zh("更改你的首选语言"),
        LocalizedStr::new("Set only the authenticated owner's AccountsService language preference. Requires the exact self name scope; no other account administration.")
            .zh("仅设置已验证所有者在 AccountsService 中的语言偏好。需要准确的 self 名称范围；不包含其他账户管理权限。"),
        "🌐",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::SYS_HOSTNAME,
        ScopeKind::Name,
        LocalizedStr::new("Change the computer name").zh("更改电脑名称"),
        LocalizedStr::new("Set the static system hostname through the OS hostname service. Requires the exact static name scope; no general system configuration authority.")
            .zh("通过系统的主机名服务设置静态主机名。需要准确的 static 名称范围；不包含一般系统配置权限。"),
        "💻",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_SECURITY,
        ScopeKind::Name,
        LocalizedStr::new("Inspect sensitive security state").zh("查看敏感的安全状态"),
        LocalizedStr::new("Read authentication events, sudo policy, SSH configuration, mandatory-access-control denials, and listening processes.")
            .zh("读取身份验证事件、sudo 策略、SSH 配置、强制访问控制拒绝记录和正在监听的进程。"),
        "🛡",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_STORAGE,
        ScopeKind::Name,
        LocalizedStr::new("Run deep storage diagnostics").zh("运行深度存储诊断"),
        LocalizedStr::new("Read SMART health and perform bounded, read-only offline filesystem checks.")
            .zh("读取 SMART 健康状态，并执行受限的只读离线文件系统检查。"),
        "💽",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::SYS_SERVICE,
        ScopeKind::Name,
        LocalizedStr::new("Start or stop system services").zh("启动或停止系统服务"),
        LocalizedStr::new("Enable, disable, or restart background services on your computer.")
            .zh("启用、停用或重启你电脑上的后台服务。"),
        "🛠",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_PACKAGE,
        ScopeKind::Name,
        LocalizedStr::new("Install or remove software").zh("安装或移除软件"),
        LocalizedStr::new("Add new programs or remove existing ones. Affects every user on this computer.")
            .zh("添加新程序或移除现有程序。会影响这台电脑上的所有用户。"),
        "📦",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_MOUNT,
        ScopeKind::Path,
        LocalizedStr::new("Mount or unmount drives").zh("挂载或卸载驱动器"),
        LocalizedStr::new("Attach or detach disks, network shares, and removable media.")
            .zh("连接或断开磁盘、网络共享和可移动介质。"),
        "💽",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_SNAPSHOT,
        ScopeKind::None,
        LocalizedStr::new("Create or restore system snapshots").zh("创建或恢复系统快照"),
        LocalizedStr::new("Capture system state before major changes or schedule a full-system rollback.")
            .zh("在重大更改前保存系统状态，或安排全系统回滚。"),
        "🛟",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_TIME,
        ScopeKind::None,
        LocalizedStr::new("Change the system clock").zh("更改系统时钟"),
        LocalizedStr::new("Adjust the date, time, or timezone of your computer.")
            .zh("调整你电脑的日期、时间或时区。"),
        "🕒",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SYS_POWER,
        ScopeKind::None,
        LocalizedStr::new("Shut down or restart").zh("关机或重启"),
        LocalizedStr::new("Power off, restart, sleep, or hibernate your computer.")
            .zh("将你的电脑关机、重启、睡眠或休眠。"),
        "⏻",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_KERNEL,
        ScopeKind::Name,
        LocalizedStr::new("Load kernel modules").zh("加载内核模块"),
        LocalizedStr::new("Change low-level operating-system behaviour. Reserved for trusted system tools.")
            .zh("更改操作系统的底层行为。仅供受信任的系统工具使用。"),
        "🧬",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::SYS_ROOT_EXEC,
        ScopeKind::Name,
        LocalizedStr::new("Run a command as administrator").zh("以管理员身份运行命令"),
        LocalizedStr::new("Run this exact command with administrator privileges. Allowing this conversation covers every such command in it until you sign out.")
            .zh("以管理员权限运行这条确切的命令。如果允许本次对话，其中的所有此类命令都不再询问，直到你退出登录。"),
        "🔐",
        Risk::Critical,
    ),

    // -- Secrets -------------------------------------------------------------
    CapMeta::new(
        Verb::SECRET_READ,
        ScopeKind::Name,
        LocalizedStr::new("Read your saved passwords and keys").zh("读取你存储的密码和密钥"),
        LocalizedStr::new("Use stored credentials such as API keys, tokens, and SSH keys.")
            .zh("使用已存储的凭据，例如 API 密钥、令牌和 SSH 密钥。"),
        "🔑",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SECRET_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Save passwords and keys").zh("存储密码和密钥"),
        LocalizedStr::new("Store new credentials in the secure vault.")
            .zh("将新凭据存入安全保险库。"),
        "🗝",
        Risk::High,
    ),
    CapMeta::new(
        Verb::SECRET_GRANT,
        ScopeKind::Name,
        LocalizedStr::new("Share secrets with other agents").zh("与其他 Agent 共享密码和密钥"),
        LocalizedStr::new("Pass stored credentials to sub-agents or other programs. Hard to revoke once shared.")
            .zh("将已存储的凭据传给子 Agent 或其他程序。一旦共享便难以撤销。"),
        "🔁",
        Risk::Critical,
    ),

    // -- Agents --------------------------------------------------------------
    CapMeta::new(
        Verb::AGENT_SPAWN,
        ScopeKind::Name,
        LocalizedStr::new("Start sub-agents").zh("启动子 Agent"),
        LocalizedStr::new("Create helper agents that work on parts of the task in parallel.")
            .zh("创建辅助 Agent，并行处理任务的各个部分。"),
        "🤖",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AGENT_OBSERVE,
        ScopeKind::Name,
        LocalizedStr::new("Watch other agents").zh("查看其他 Agent"),
        LocalizedStr::new("See what other agents are doing and what they have produced. Read-only.")
            .zh("查看其他 Agent 正在做什么以及产出了什么。只读。"),
        "🪟",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::AGENT_DELEGATE,
        ScopeKind::Name,
        LocalizedStr::new("Pass permissions to sub-agents").zh("将权限转交给子 Agent"),
        LocalizedStr::new("Hand over sensitive abilities such as secret access to sub-agents.")
            .zh("将访问密码和密钥等敏感能力交给子 Agent。"),
        "🛂",
        Risk::Critical,
    ),

    // -- Data ----------------------------------------------------------------
    CapMeta::new(
        Verb::DATA_KV_READ,
        ScopeKind::Name,
        LocalizedStr::new("Read app data (key-value)").zh("读取 App 数据（键值）"),
        LocalizedStr::new("Look up values stored in the system key-value store.")
            .zh("查找系统键值存储中的值。"),
        "📚",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::DATA_KV_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Save app data (key-value)").zh("存储 App 数据（键值）"),
        LocalizedStr::new("Store values in the system key-value store.")
            .zh("将值存入系统键值存储。"),
        "📥",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_KV_DELETE,
        ScopeKind::Name,
        LocalizedStr::new("Delete app data (key-value)").zh("删除 App 数据（键值）"),
        LocalizedStr::new("Remove values from the system key-value store.")
            .zh("从系统键值存储中移除值。"),
        "🧹",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DATA_DB_READ,
        ScopeKind::Name,
        LocalizedStr::new("Query databases").zh("查询数据库"),
        LocalizedStr::new("Run read-only queries against the granted databases.")
            .zh("对已授权的数据库运行只读查询。"),
        "🗃",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::DATA_DB_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Modify databases").zh("修改数据库"),
        LocalizedStr::new("Insert, update, or delete rows in the granted databases.")
            .zh("在已授权的数据库中插入、更新或删除行。"),
        "🗂",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_CALENDAR_INVITATION,
        ScopeKind::Name,
        LocalizedStr::new("Change one local calendar invitation").zh("更改一个本地日历邀请"),
        LocalizedStr::new("Apply a confirmed invitation response or cancellation without reading the calendar or sending an RSVP.")
            .zh("应用一项已确认的邀请答复或取消，不读取日历，也不发送回复。"),
        "📅",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_CALENDAR_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Add local calendar events and tasks").zh("添加本地日历日程和任务"),
        LocalizedStr::new("Create local calendar events and tasks without reading existing items.")
            .zh("创建本地日历日程和任务，不读取现有项目。"),
        "📅",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_LOG_READ,
        ScopeKind::Name,
        LocalizedStr::new("Read system logs").zh("读取系统日志"),
        LocalizedStr::new("Inspect log lines produced by other apps and agents.")
            .zh("查看其他 App 和 Agent 产生的日志。"),
        "📜",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::DATA_LOG_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Write to system logs").zh("写入系统日志"),
        LocalizedStr::new("Record events in the system log so other tools can see them.")
            .zh("在系统日志中记录事件，供其他工具查看。"),
        "📝",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::DATA_INBOX_READ,
        ScopeKind::Name,
        LocalizedStr::new("Read your inbox").zh("读取你的收件箱"),
        LocalizedStr::new("See messages, tasks, and digests sent to you by agents.")
            .zh("查看 Agent 发给你的消息、任务和摘要。"),
        "📬",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_INBOX_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Send to your inbox").zh("发送到你的收件箱"),
        LocalizedStr::new("Drop messages, digests, or reminders into your inbox.")
            .zh("将消息、摘要或提醒放入你的收件箱。"),
        "✉️",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DATA_BACKUP,
        ScopeKind::Path,
        LocalizedStr::new("Manage user-data backups").zh("管理用户数据备份"),
        LocalizedStr::new("Initialize, write, retain, inspect, forget, or restore a backup tree rooted at the exact approved path.")
            .zh("以获批的确切路径为根，初始化、写入、保留、检查、清除或恢复备份树。"),
        "🗄",
        Risk::Critical,
    ),

    // -- Agent memory --------------------------------------------------------
    CapMeta::new(
        Verb::MEMORY_WRITE,
        ScopeKind::SelfRef,
        LocalizedStr::new("Write to the agent's memory").zh("写入 Agent 的记忆"),
        LocalizedStr::new("Push searchable summaries (events, facts) into the agent's memory under this app's own namespace, so the agent can later recall what you did. Each entry is tagged with the app id; you can inspect and forget entries with `yu agent memory`.")
            .zh("将可搜索的摘要（事件、事实）写入 Agent 的记忆，存放在此 App 自己的命名空间下，供 Agent 日后回忆你做过什么。每个条目都标有 App ID；你可以使用 `yu agent memory` 查看和清除条目。"),
        "🧠",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::MEMORY_READ,
        ScopeKind::SelfRef,
        LocalizedStr::new("Read this app's memory").zh("读取此 App 的记忆"),
        LocalizedStr::new("Look up entries the app itself wrote earlier (e.g. to dedupe before re-storing). Scope is the app's own namespace — cross-app reads are not possible. The agent reads memory in-process and is unaffected by this grant.")
            .zh("查找此 App 自己之前写入的条目（例如在重新存储前去重）。范围仅限此 App 自己的命名空间，无法跨 App 读取。Agent 在进程内读取记忆，不受此授权影响。"),
        "🔎",
        Risk::Low,
    ),

    // -- IPC -----------------------------------------------------------------
    CapMeta::new(
        Verb::IPC_PUBLISH,
        ScopeKind::Name,
        LocalizedStr::new("Send messages on system channels").zh("在系统频道上发送消息"),
        LocalizedStr::new("Publish events to the listed topics so other programs can react.")
            .zh("向列出的主题发布事件，供其他程序响应。"),
        "📢",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::IPC_SUBSCRIBE,
        ScopeKind::Name,
        LocalizedStr::new("Listen on system channels").zh("监听系统频道"),
        LocalizedStr::new("Receive events published on the listed topics.")
            .zh("接收在列出的主题上发布的事件。"),
        "📻",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::IPC_INVOKE,
        ScopeKind::Name,
        LocalizedStr::new("Call system services").zh("调用系统服务"),
        LocalizedStr::new("Send a request to a named system service and wait for a reply.")
            .zh("向指定的系统服务发送请求并等待回复。"),
        "📞",
        Risk::Medium,
    ),

    // -- UI ------------------------------------------------------------------
    CapMeta::new(
        Verb::UI_NOTIFY,
        ScopeKind::None,
        LocalizedStr::new("Show you notifications").zh("向你显示通知"),
        LocalizedStr::new("Display small alerts in the system notification area.")
            .zh("在系统通知区域显示小提醒。"),
        "🔔",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::UI_PROMPT,
        ScopeKind::None,
        LocalizedStr::new("Ask you questions").zh("向你提问"),
        LocalizedStr::new("Show prompts that require an answer before the agent continues.")
            .zh("显示提示，在你回答之前 Agent 不会继续。"),
        "❓",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::UI_WINDOW,
        ScopeKind::None,
        LocalizedStr::new("Open windows").zh("打开窗口"),
        LocalizedStr::new(
            "Create graphical or terminal windows on your desktop. Desktop panels and overlays require separate ui.panel authority.",
        )
        .zh("在你的桌面上创建图形或终端窗口。桌面面板和浮层需要单独的 ui.panel 权限。"),
        "🪟",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::UI_PANEL,
        ScopeKind::None,
        LocalizedStr::new("Show desktop panels and overlays").zh("显示桌面面板和浮层"),
        LocalizedStr::new(
            "Show always-on-top desktop panels and overlays with their own keyboard focus. Does not grant global input, clipboard, or screen capture access.",
        )
        .zh("显示始终置顶、拥有自己键盘焦点的桌面面板和浮层。不授予全局输入、剪贴板或屏幕捕获权限。"),
        "🪟",
        Risk::High,
    ),
    CapMeta::new(
        Verb::UI_INPUT,
        ScopeKind::None,
        LocalizedStr::new("Read your keyboard and mouse").zh("读取你的键盘和鼠标"),
        LocalizedStr::new("Observe keystrokes and mouse activity. Use with caution.")
            .zh("监测按键和鼠标活动。请谨慎使用。"),
        "⌨️",
        Risk::High,
    ),
    // -- Clipboard -----------------------------------------------------------
    CapMeta::new(
        Verb::CLIPBOARD_READ,
        ScopeKind::Name,
        LocalizedStr::new("Read clipboard content").zh("读取剪贴板内容"),
        LocalizedStr::new(
            "Read potentially sensitive data from the named clipboard selection or history store.",
        )
        .zh("从指定的剪贴板选区或历史记录中读取可能敏感的数据。"),
        "📋",
        Risk::High,
    ),
    CapMeta::new(
        Verb::CLIPBOARD_WRITE,
        ScopeKind::Name,
        LocalizedStr::new("Modify clipboard content").zh("修改剪贴板内容"),
        LocalizedStr::new(
            "Replace, restore, delete, or clear data in the named clipboard selection or history store.",
        )
        .zh("替换、恢复、删除或清空指定剪贴板选区或历史记录中的数据。"),
        "✂️",
        Risk::High,
    ),
    CapMeta::new(
        Verb::UI_ACCESSIBILITY,
        ScopeKind::Name,
        LocalizedStr::new("Change accessibility features").zh("更改辅助功能"),
        LocalizedStr::new("Enable screen reader, magnifier, inversion, or color-vision filters in the desktop session.")
            .zh("在桌面会话中启用屏幕阅读器、放大镜、反色或色觉滤镜。"),
        "♿",
        Risk::High,
    ),

    // -- Devices -------------------------------------------------------------
    CapMeta::new(
        Verb::DEVICE_AUDIO,
        ScopeKind::Name,
        LocalizedStr::new("Control audio output").zh("控制音频输出"),
        LocalizedStr::new("Change speaker or headphone volume, mute state, routing, and profiles.")
            .zh("更改扬声器或耳机的音量、静音状态、路由和配置。"),
        "🔊",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DEVICE_BLUETOOTH,
        ScopeKind::Name,
        LocalizedStr::new("Control Bluetooth devices").zh("控制蓝牙设备"),
        LocalizedStr::new("Scan, pair, connect, trust, forget, or power Bluetooth adapters and devices.")
            .zh("扫描、配对、连接、信任、忽略蓝牙设备，或开关蓝牙适配器和设备。"),
        "ᛒ",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_MEDIA_ROUTE,
        ScopeKind::Name,
        LocalizedStr::new("Route local media devices").zh("切换本地媒体设备路由"),
        LocalizedStr::new("Change PipeWire defaults, ports, routes, and device profiles across the local media graph.")
            .zh("更改整个本地媒体图中的 PipeWire 默认设备、端口、路由和设备配置。"),
        "🎚",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_PRINTER,
        ScopeKind::Name,
        LocalizedStr::new("Use local printers").zh("使用本地打印机"),
        LocalizedStr::new("Read print queues/capabilities, submit documents, or cancel owned CUPS jobs.")
            .zh("读取打印队列和打印机能力、提交文档，或取消自己的 CUPS 作业。"),
        "🖨",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_DISPLAY,
        ScopeKind::Name,
        LocalizedStr::new("Control displays and brightness").zh("控制显示器和亮度"),
        LocalizedStr::new("Enable, disable, mirror, position, scale, rotate, change modes, or adjust backlight brightness.")
            .zh("启用、停用、镜像、定位、缩放、旋转显示器，更改模式或调整背光亮度。"),
        "🖥",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_CAMERA,
        ScopeKind::Name,
        LocalizedStr::new("Use your camera").zh("使用你的摄像头"),
        LocalizedStr::new("Capture photos or video from a connected camera.")
            .zh("从已连接的摄像头拍摄照片或视频。"),
        "📷",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_MICROPHONE,
        ScopeKind::Name,
        LocalizedStr::new("Control microphone input").zh("控制麦克风输入"),
        LocalizedStr::new("Change microphone volume, mute state, routing, and audio profiles.")
            .zh("更改麦克风音量、静音状态、路由和音频配置。"),
        "🎤",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_LOCATION,
        ScopeKind::None,
        LocalizedStr::new("Read your location").zh("读取你的位置"),
        LocalizedStr::new("Request geographic coordinates from GeoClue and derive timezone suggestions.")
            .zh("从 GeoClue 请求地理坐标，并据此推荐时区。"),
        "📍",
        Risk::High,
    ),
    CapMeta::new(
        Verb::DEVICE_SENSOR,
        ScopeKind::Name,
        LocalizedStr::new("Read device sensors").zh("读取设备传感器"),
        LocalizedStr::new("Access accelerometer, gyroscope, light, or other sensor readings.")
            .zh("访问加速度计、陀螺仪、光线或其他传感器的读数。"),
        "📐",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DEVICE_USB,
        ScopeKind::Name,
        LocalizedStr::new("Control USB device authorization").zh("控制 USB 设备授权"),
        LocalizedStr::new("Authorize, deauthorize, persistently block, unblock, or safely eject USB peripherals.")
            .zh("授权、取消授权、持续阻止、解除阻止或安全弹出 USB 外设。"),
        "🔌",
        Risk::Critical,
    ),

    // -- Time ----------------------------------------------------------------
    CapMeta::new(
        Verb::TIME_CRON,
        ScopeKind::None,
        LocalizedStr::new("Schedule recurring tasks").zh("安排重复任务"),
        LocalizedStr::new("Run jobs on a regular schedule, even when you are not interacting with the agent.")
            .zh("按固定计划运行任务，即使你没有与 Agent 交互。"),
        "📅",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::TIME_DELAY,
        ScopeKind::None,
        LocalizedStr::new("Sleep and wake up later").zh("暂停并稍后唤醒"),
        LocalizedStr::new("Pause the agent and resume after a delay.")
            .zh("暂停 Agent，延迟一段时间后继续。"),
        "⏱",
        Risk::Low,
    ),

    // -- AI ----------------------------------------------------------------
    CapMeta::new(
        Verb::AI_CHAT,
        ScopeKind::Name,
        LocalizedStr::new("Use AI to chat").zh("使用 AI 聊天"),
        LocalizedStr::new("Send text or images to the configured chat model and receive answers. App AI usage counts toward the owner's limit.")
            .zh("将文本或图像发送给已配置的聊天模型并接收回答。App 的 AI 用量计入所有者的限额。"),
        "🤖",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AI_CHAT_UNTRUSTED,
        ScopeKind::Name,
        LocalizedStr::new("Run AI on external content").zh("对外部内容运行 AI"),
        LocalizedStr::new("Send external content such as email or web pages to the configured chat model.")
            .zh("将电子邮件或网页等外部内容发送给已配置的聊天模型。"),
        "📨",
        Risk::High,
    ),
    CapMeta::new(
        Verb::AI_EMBED,
        ScopeKind::Name,
        LocalizedStr::new("Compute AI embeddings").zh("计算 AI 嵌入向量"),
        LocalizedStr::new("Turn text into vectors so the app can search or cluster it.")
            .zh("将文本转换为向量，供 App 搜索或聚类。"),
        "🧮",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::AI_DECIDE,
        ScopeKind::Name,
        LocalizedStr::new("Use the local decision model").zh("使用本地决策模型"),
        LocalizedStr::new("Ask the configured local model to classify or score data. Answers cannot take actions.")
            .zh("请已配置的本地模型对数据进行分类或评分。回答不能执行操作。"),
        "🧮",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::AI_IMAGE_GENERATE,
        ScopeKind::Name,
        LocalizedStr::new("Generate images with AI").zh("使用 AI 生成图像"),
        LocalizedStr::new("Create new images from a text prompt. Subject to budget.")
            .zh("根据文字提示创建新图像。受额度限制。"),
        "🎨",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AI_IMAGE_ANALYZE,
        ScopeKind::Name,
        LocalizedStr::new("Describe images with AI").zh("使用 AI 描述图像"),
        LocalizedStr::new("Send an image to a vision model and read back a description.")
            .zh("将图像发送给视觉模型并读取返回的描述。"),
        "🖼",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AI_AUDIO_TTS,
        ScopeKind::Name,
        LocalizedStr::new("Synthesise speech with AI").zh("使用 AI 合成语音"),
        LocalizedStr::new("Turn text into spoken audio.").zh("将文本转换为语音。"),
        "🔊",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::AI_AUDIO_STT,
        ScopeKind::Name,
        LocalizedStr::new("Transcribe audio with AI").zh("使用 AI 转写音频"),
        LocalizedStr::new("Convert spoken audio into text.").zh("将语音转换为文本。"),
        "🎤",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AI_VISION_ANALYZE,
        ScopeKind::Name,
        LocalizedStr::new("Analyse a scene with AI").zh("使用 AI 分析场景"),
        LocalizedStr::new("Send camera or screenshot frames to a vision model and read back structured findings.")
            .zh("将摄像头或截图画面发送给视觉模型，并读取返回的结构化结果。"),
        "👁",
        Risk::High,
    ),
    CapMeta::new(
        Verb::AI_VIDEO_GENERATE,
        ScopeKind::Name,
        LocalizedStr::new("Generate videos with AI").zh("使用 AI 生成视频"),
        LocalizedStr::new("Create short videos from a text prompt. Subject to budget.")
            .zh("根据文字提示创建短视频。受额度限制。"),
        "🎬",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::AI_VIDEO_ANALYZE,
        ScopeKind::Name,
        LocalizedStr::new("Describe videos with AI").zh("使用 AI 描述视频"),
        LocalizedStr::new("Send a video clip to a vision model and read back a description.")
            .zh("将视频片段发送给视觉模型并读取返回的描述。"),
        "📹",
        Risk::High,
    ),
    CapMeta::new(
        Verb::AI_BYPASS,
        ScopeKind::None,
        LocalizedStr::new("Skip an AI safety check (owner only)")
            .zh("跳过一次 AI 安全检查（仅限所有者）"),
        LocalizedStr::new("Override a safety, budget, or model restriction for a single call. Reserved for the owner — apps cannot request this.")
            .zh("在单次调用中绕过安全、额度或模型限制。仅供所有者使用，App 无法请求此权限。"),
        "🛂",
        Risk::Critical,
    ),

    // -- Desktop apps -----------------------------------------------------
    CapMeta::new(
        Verb::DESKTOP_LAUNCH,
        ScopeKind::Name,
        LocalizedStr::new("Launch a desktop app").zh("打开桌面 App"),
        LocalizedStr::new("Open a graphical application installed on this computer. Scope is the freedesktop AppID (`com.yuos.Files`, `org.mozilla.firefox`, …). Granting `*` lets the agent open any installed app, including terminals — narrow the scope when possible.")
            .zh("打开这台电脑上安装的图形应用程序。范围为 freedesktop AppID（`com.yuos.Files`、`org.mozilla.firefox` 等）。授予 `*` 会让 Agent 能打开任何已安装的 App，包括终端；请尽可能缩小范围。"),
        "🪟",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DESKTOP_WINDOW,
        ScopeKind::Name,
        LocalizedStr::new("Control desktop windows").zh("控制桌面窗口"),
        LocalizedStr::new("Focus, close, or restart application windows. An exact visual window approval also permits screenshots for the selected model and left-clicks in that window for the task.")
            .zh("聚焦、关闭或重新启动应用程序窗口。批准某个确切的可视窗口后，还允许在此任务中为所选模型截取该窗口的画面，并在该窗口中左键点击。"),
        "🗔",
        Risk::High,
    ),

    CapMeta::new(
        Verb::DESKTOP_CAPTURE,
        ScopeKind::Name,
        LocalizedStr::new("Capture your screen").zh("截取你的屏幕"),
        LocalizedStr::new("Capture the desktop through the owner's screenshot portal. The screen scope does not grant clipboard access or permission to save outside the separately authorized directory.")
            .zh("通过所有者的截图门户截取桌面。屏幕范围不授予剪贴板访问权限，也不允许存储到单独授权的目录之外。"),
        "📸",
        Risk::High,
    ),

    CapMeta::new(
        Verb::DESKTOP_MEDIA_OBSERVE,
        ScopeKind::Name,
        LocalizedStr::new("Read Media Player playback").zh("读取媒体播放器的播放状态"),
        LocalizedStr::new("Read live playback status and track metadata, including its URL, from this owner's native yuos-player instance. Does not inspect other players.")
            .zh("从此所有者的原生 yuos-player 实例读取实时播放状态和曲目元数据（包括其 URL）。不会检查其他播放器。"),
        "🎵",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::DESKTOP_MEDIA_CONTROL,
        ScopeKind::Name,
        LocalizedStr::new("Control Media Player playback").zh("控制媒体播放器播放"),
        LocalizedStr::new("Play, pause, stop or change tracks in this owner's native yuos-player instance. Does not launch programs, open media URLs or control other players.")
            .zh("在此所有者的原生 yuos-player 实例中播放、暂停、停止或切换曲目。不会启动程序、打开媒体 URL 或控制其他播放器。"),
        "🎵",
        Risk::Medium,
    ),

    // -- Attached browser -------------------------------------------------
    // Gates the user's GUI browser (Chromium with the user's profile)
    // when reached through the Yu OS agent WebExtension + Native Messaging
    // host. Per-page actions are host-scoped.
    CapMeta::new(
        Verb::BROWSER_TABS_READ,
        ScopeKind::None,
        LocalizedStr::new("See your open browser tabs").zh("查看你打开的浏览器标签页"),
        LocalizedStr::new("List the tabs you have open in Chromium (title, URL, active flag). Does not read page contents.")
            .zh("列出你在 Chromium 中打开的标签页（标题、URL、是否为当前标签页）。不读取页面内容。"),
        "🗂",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::BROWSER_NAV,
        ScopeKind::Host,
        LocalizedStr::new("Navigate your browser").zh("在你的浏览器中跳转"),
        LocalizedStr::new("Send a tab to a URL on the listed hosts (and use back / forward / reload). Limited to the hosts you allow.")
            .zh("将标签页转到列出主机上的 URL（以及使用后退、前进和重新载入）。仅限你允许的主机。"),
        "🧭",
        Risk::Low,
    ),
    CapMeta::new(
        Verb::BROWSER_DOM_READ,
        ScopeKind::Host,
        LocalizedStr::new("Read page contents in your browser").zh("读取你浏览器中的页面内容"),
        LocalizedStr::new("Read the DOM, accessibility tree, and screenshots of pages from the listed hosts — including content only your logged-in session can see.")
            .zh("读取列出主机的页面的 DOM、辅助功能树和截图，包括只有你登录后才能看到的内容。"),
        "👁",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::BROWSER_DOM_WRITE,
        ScopeKind::Host,
        LocalizedStr::new("Click and type in your browser").zh("在你的浏览器中点击和输入"),
        LocalizedStr::new("Click buttons, fill form fields, scroll, and submit forms on pages from the listed hosts. Acts as you, with your session.")
            .zh("在列出主机的页面上点击按钮、填写表单、滚动和提交表单。以你的身份并使用你的会话进行操作。"),
        "✍",
        Risk::High,
    ),
    CapMeta::new(
        Verb::BROWSER_INPUT_SECRET,
        ScopeKind::Host,
        LocalizedStr::new("Type into password / payment fields").zh("在密码或付款栏中输入"),
        LocalizedStr::new("Fill fields the page marks as password, credit card, or other sensitive input. Each call goes through the approval queue; never auto-granted.")
            .zh("填写页面标记为密码、信用卡或其他敏感输入的栏位。每次调用都需经过批准队列，绝不自动授权。"),
        "🔐",
        Risk::Critical,
    ),
    CapMeta::new(
        Verb::BROWSER_EVAL,
        ScopeKind::Host,
        LocalizedStr::new("Run arbitrary JavaScript in your browser")
            .zh("在你的浏览器中运行任意 JavaScript"),
        LocalizedStr::new("Execute attacker-equivalent JS in a page on the listed hosts. Bypasses every per-page safety helper; reserved for admin role and explicit per-call grants.")
            .zh("在列出主机的页面中执行等同于攻击者权限的 JS。会绕过所有页面级安全辅助；仅供管理员角色和明确的单次授权使用。"),
        "⚠",
        Risk::Critical,
    ),

    // -- Workspaces -------------------------------------------------------
    // System permissions: official Apps only, never an ambient Agent grant.
    CapMeta::new(
        Verb::WORKSPACE_OBSERVE,
        ScopeKind::None,
        LocalizedStr::new("See your Workspaces").zh("查看你的工作区"),
        LocalizedStr::new("List your Workspaces with their notes and the files and folders shared with each. Does not read file contents or conversations.")
            .zh("列出你的工作区及其备注，以及与每个工作区共享的文件和文件夹。不读取文件内容或对话。"),
        "🗂",
        Risk::Medium,
    ),
    CapMeta::new(
        Verb::WORKSPACE_MANAGE,
        ScopeKind::None,
        LocalizedStr::new("Manage your Workspaces").zh("管理你的工作区"),
        LocalizedStr::new("Create, rename and archive Workspaces and choose which of your files and folders they share read-only with the Agent. Also sees what Workspace observation sees. Cannot delete a Workspace, edit notes, read file contents, write files, run work or change another App's permissions.")
            .zh("创建、重命名和归档工作区，并选择它们以只读方式与 Agent 共享你的哪些文件和文件夹。也能看到“查看你的工作区”权限所能看到的内容。不能删除工作区、编辑备注、读取文件内容、写入文件、运行工作或更改其他 App 的权限。"),
        "🗂",
        Risk::High,
    ),
];

/// App permissions: the privacy, device and everyday App capabilities that
/// macOS and Windows let any App request. Any signed App may declare them,
/// and the owner approves them as usual. Every other verb is a system
/// permission: official Apps keep it, and any other App may use it only
/// after an administrator approves (see `provenance::Ceiling`).
pub const APP_PERMISSIONS: &[Verb] = &[
    Verb::FS_READ,
    Verb::FS_WRITE,
    Verb::FS_DELETE,
    Verb::FS_EXEC,
    Verb::FS_WATCH,
    Verb::FS_META,
    Verb::NET_DIAL,
    Verb::NET_LISTEN,
    Verb::NET_RESOLVE,
    Verb::NET_PROBE,
    Verb::PROC_SPAWN,
    Verb::PROC_OBSERVE,
    Verb::DATA_KV_READ,
    Verb::DATA_KV_WRITE,
    Verb::DATA_KV_DELETE,
    Verb::DATA_DB_READ,
    Verb::DATA_DB_WRITE,
    Verb::DATA_CALENDAR_INVITATION,
    Verb::DATA_CALENDAR_WRITE,
    Verb::DATA_LOG_READ,
    Verb::DATA_LOG_WRITE,
    Verb::IPC_INVOKE,
    Verb::SECRET_READ,
    Verb::SECRET_WRITE,
    Verb::UI_NOTIFY,
    Verb::UI_PROMPT,
    Verb::UI_WINDOW,
    Verb::UI_INPUT,
    Verb::UI_ACCESSIBILITY,
    Verb::CLIPBOARD_READ,
    Verb::CLIPBOARD_WRITE,
    Verb::DEVICE_AUDIO,
    Verb::DEVICE_BLUETOOTH,
    Verb::DEVICE_USB,
    Verb::DEVICE_PRINTER,
    Verb::DEVICE_CAMERA,
    Verb::DEVICE_MICROPHONE,
    Verb::DEVICE_LOCATION,
    Verb::DEVICE_SENSOR,
    Verb::DEVICE_DISPLAY,
    Verb::TIME_CRON,
    Verb::TIME_DELAY,
    Verb::AI_CHAT,
    Verb::AI_CHAT_UNTRUSTED,
    Verb::AI_EMBED,
    Verb::AI_DECIDE,
    Verb::AI_IMAGE_GENERATE,
    Verb::AI_IMAGE_ANALYZE,
    Verb::AI_AUDIO_TTS,
    Verb::AI_AUDIO_STT,
    Verb::AI_VISION_ANALYZE,
    Verb::AI_VIDEO_GENERATE,
    Verb::AI_VIDEO_ANALYZE,
    Verb::DESKTOP_LAUNCH,
    Verb::DESKTOP_WINDOW,
    Verb::DESKTOP_CAPTURE,
    Verb::DESKTOP_MEDIA_OBSERVE,
    Verb::DESKTOP_MEDIA_CONTROL,
    Verb::BROWSER_TABS_READ,
    Verb::BROWSER_NAV,
    Verb::BROWSER_DOM_READ,
    Verb::BROWSER_DOM_WRITE,
    Verb::BROWSER_INPUT_SECRET,
    Verb::BROWSER_EVAL,
];

/// Is `cap` an App permission for the App `app_id`?
pub fn is_app_permission(cap: &Cap, _app_id: Option<&str>) -> bool {
    !super::permissions::is_forbidden_for_third_party(cap.verb)
        && APP_PERMISSIONS.contains(&cap.verb)
}

/// Look up the metadata for a verb. Returns `None` only if the verb
/// list and the catalog have drifted — see [`self_check`].
pub fn lookup(verb: Verb) -> Option<&'static CapMeta> {
    CATALOG.iter().find(|m| m.verb == verb)
}

/// Panic if the catalog and the verb table have drifted. Called from
/// `caps::self_check`, which the boot path invokes once at startup so
/// authors get a loud failure if they add a verb without metadata.
pub fn self_check() -> Result<(), String> {
    if ALL_VERBS.len() != CATALOG.len() {
        return Err(format!(
            "caps catalog drift: ALL_VERBS has {} entries, CATALOG has {}",
            ALL_VERBS.len(),
            CATALOG.len()
        ));
    }
    for (v, meta) in ALL_VERBS.iter().zip(CATALOG.iter()) {
        if *v != meta.verb {
            return Err(format!(
                "caps catalog out of order: expected {} found {}",
                v.as_str(),
                meta.verb.as_str()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/caps/catalog.rs"
    ));
}

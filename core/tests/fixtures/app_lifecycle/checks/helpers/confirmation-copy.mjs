const MESSAGES = {
    en: {
        'blocked:unknown': {
            body: "Can't confirm what uninstalling would affect or where this app was installed. Check system components first.",
            button: null,
        },
        'blocked:offline': {
            body: "Can't reach the system service. Try again later.",
            button: null,
        },
        'blocked:dependency': {
            body: "Yu OS Desktop needs this app, so it can't be uninstalled.",
            button: null,
        },
        'refresh:changed': {
            body: 'Installed software changed. Refresh to review the updated effects.',
            button: 'Refresh',
        },
        'confirm:remove': {
            body: 'This removes the selected app. Your documents and app data are kept.',
            button: 'Remove',
        },
        'confirm:shared': {
            body: 'This app shares an installation with other entries, so removing it will affect those entries too. Your documents and app data are kept.',
            button: 'Remove',
        },
        'confirm:user': {
            body: 'Only the copy for your account is removed. The copy for all accounts stays only if it exists. Your documents and app data are kept.',
            button: 'Remove',
        },
        'confirm:system': {
            body: 'Only the copy installed for all accounts is removed. The copy for your account stays only if it exists. Other accounts may also be using this app. Your documents and app data are kept.',
            button: 'Remove',
        },
    },
    zh: {
        'blocked:unknown': {
            body: '暂时无法确认卸载的影响或安装来源。请先检查系统组件。',
            button: null,
        },
        'blocked:offline': {
            body: '暂时无法连接系统服务。请稍后再试。',
            button: null,
        },
        'blocked:dependency': {
            body: '“Yu OS 桌面”需要此 App，因此不能卸载。',
            button: null,
        },
        'refresh:changed': {
            body: '软件状态已变化。请刷新后查看更新后的影响。',
            button: '刷新',
        },
        'confirm:remove': {
            body: '将移除所选的 App。你的文稿和 App 数据会保留。',
            button: '移除',
        },
        'confirm:shared': {
            body: '此 App 与其他入口共享同一安装，移除后会同时影响其他入口。你的文稿和 App 数据会保留。',
            button: '移除',
        },
        'confirm:user': {
            body: '只移除当前账户的安装。为所有账户安装的版本如果存在，会保留。你的文稿和 App 数据会保留。',
            button: '移除',
        },
        'confirm:system': {
            body: '只移除为所有账户安装的版本。当前账户的安装如果存在，会保留。其他账户也可能正在使用此 App。你的文稿和 App 数据会保留。',
            button: '移除',
        },
    },
}

function isRecord(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function validItem(item) {
    if (!isRecord(item) || item.keepData !== true) return false
    if (item.action === 'blocked') {
        return (item.message === 'unknown' ||
            item.message === 'offline' ||
            item.message === 'dependency') &&
            item.showRemove === false
    }
    if (item.action === 'refresh') {
        return item.message === 'changed' && item.showRemove === false
    }
    if (item.action === 'confirm') {
        return (item.message === 'remove' ||
            item.message === 'shared' ||
            item.message === 'user' ||
            item.message === 'system') &&
            item.showRemove === true
    }
    return false
}

function result(message) {
    return {body: message.body, button: message.button}
}

export function copy(item, lang) {
    if (lang !== 'zh' && lang !== 'en') {
        return result(MESSAGES.en['blocked:unknown'])
    }
    if (!validItem(item)) {
        return result(MESSAGES[lang]['blocked:unknown'])
    }
    return result(MESSAGES[lang][`${item.action}:${item.message}`])
}

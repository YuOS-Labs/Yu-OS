// Pure offline comparison for the Settings removal confirmation flow.
// Observations are synthetic test inputs; this module defines no SDK.

function blocked() {
    return {action: 'blocked', onConfirm: [], keepData: true}
}

function refresh() {
    return {action: 'refresh', onConfirm: [], keepData: true}
}

function isRecord(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function isText(value) {
    return typeof value === 'string' && value.trim().length > 0
}

function validNameComponent(value, allowPlusDot) {
    if (value.length === 0) return false
    for (let index = 0; index < value.length; index++) {
        const code = value.charCodeAt(index)
        if ((code >= 97 && code <= 122) || (code >= 48 && code <= 57)) continue
        if (index > 0 && (code === 45 || (allowPlusDot && (code === 43 || code === 46)))) continue
        return false
    }
    return true
}

function validPackageName(value) {
    if (typeof value !== 'string' || value.length === 0 || value.length > 255 || value.startsWith('-')) return false
    const separator = value.indexOf(':')
    const name = separator === -1 ? value : value.slice(0, separator)
    const architecture = separator === -1 ? null : value.slice(separator + 1)
    return validNameComponent(name, true) &&
        (architecture === null || validNameComponent(architecture, false))
}

function validFlatpakWord(value) {
    if (value.length === 0 || value.length > 128) return false
    for (let index = 0; index < value.length; index++) {
        const code = value.charCodeAt(index)
        if ((code >= 48 && code <= 57) || (code >= 65 && code <= 90) || (code >= 97 && code <= 122)) continue
        if (index > 0 && (code === 46 || code === 95 || code === 45)) continue
        return false
    }
    return true
}

function validFlatpakRef(value) {
    if (typeof value !== 'string' || value.length === 0 || value.length > 255) return false
    const parts = value.split('/')
    return parts.length === 4 &&
        parts[0] === 'app' &&
        parts[1].includes('.') &&
        parts.slice(1).every(validFlatpakWord)
}

function validSet(value) {
    if (!Array.isArray(value) || value.length === 0) return false
    const seen = new Set()
    for (const item of value) {
        if (!isText(item) || seen.has(item)) return false
        seen.add(item)
    }
    return true
}

function sameSet(left, right) {
    if (left.length !== right.length) return false
    const a = [...left].sort()
    const b = [...right].sort()
    return a.every((item, index) => item === b[index])
}

function observation(value) {
    if (!isRecord(value) || value.eligibility !== 'allow') return null
    const row = value.row
    const affected = value.affected
    if (!isText(row) || !validSet(affected) || !affected.includes(row)) return null

    const target = value.target
    if (!isRecord(target)) return null

    if (target.kind === 'deb') {
        const removes = value.removes
        if (!validPackageName(target.package) || !validSet(removes) ||
            !removes.every(validPackageName) || !removes.includes(target.package)) return null
        return {
            kind: 'deb',
            row,
            affected: [...affected],
            package: target.package,
            removes: [...removes],
        }
    }

    if (target.kind === 'flatpak') {
        if (target.scope !== 'user' && target.scope !== 'system') return null
        if (!validFlatpakRef(target.ref)) return null
        if (value.scope !== target.scope || value.ref !== target.ref) return null
        if (typeof value.commit !== 'string' || !/^[0-9a-f]{64}$/.test(value.commit)) return null
        return {
            kind: 'flatpak',
            row,
            affected: [...affected],
            scope: target.scope,
            ref: target.ref,
            commit: value.commit,
        }
    }

    return null
}

export function replay(before, after) {
    const displayed = observation(before)
    const clicked = observation(after)
    if (!displayed || !clicked) return blocked()

    if (displayed.row !== clicked.row || displayed.kind !== clicked.kind) return refresh()
    if (!sameSet(displayed.affected, clicked.affected)) return refresh()

    if (displayed.kind === 'deb') {
        if (displayed.package !== clicked.package) return refresh()
        if (!sameSet(displayed.removes, clicked.removes)) return refresh()
        return {action: 'confirm', onConfirm: [displayed.package], keepData: true}
    }

    if (displayed.scope !== clicked.scope || displayed.ref !== clicked.ref) return refresh()
    if (displayed.commit !== clicked.commit) return refresh()
    return {
        action: 'confirm',
        onConfirm: ['uninstall', `--${displayed.scope}`, displayed.ref],
        keepData: true,
    }
}

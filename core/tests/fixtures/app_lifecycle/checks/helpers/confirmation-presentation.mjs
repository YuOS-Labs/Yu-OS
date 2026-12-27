import { replay } from './confirmation-replay.mjs'

function isRecord(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function hasEligibility(value) {
    return isRecord(value) &&
        typeof value.eligibility === 'string' &&
        value.eligibility.trim().length > 0
}

function allowedReason(value) {
    const reason = value.reason
    return reason === undefined || reason === null || reason === 'PLAN_STALE'
}

function basicAllow(value) {
    if (!isRecord(value) || value.eligibility !== 'allow' || !allowedReason(value)) {
        return false
    }
    if (!isRecord(value.target) || value.target.kind !== 'deb') {
        return replay(value, value).action === 'confirm'
    }
    if (!Array.isArray(value.removes) || value.removes.length === 0) return false
    const removes = value.removes.includes(value.target.package)
        ? value.removes
        : [...value.removes, value.target.package]
    const probe = {...value, removes}
    return replay(probe, probe).action === 'confirm'
}

function fullAllow(value) {
    return basicAllow(value) && replay(value, value).action === 'confirm'
}

function result(action, message) {
    return {action, message, showRemove: action === 'confirm', keepData: true}
}

function blocked(message) {
    return result('blocked', message)
}

function refresh() {
    return result('refresh', 'changed')
}

function blockedMessage(after) {
    if (after.eligibility === 'offline') return 'offline'
    if (after.eligibility === 'deny' && after.reason === 'PROTECTED_DEPENDENCY') {
        return 'dependency'
    }
    return 'unknown'
}

function targetChanged(before, after) {
    if (before.target.kind !== after.target.kind) return true
    if (before.target.kind === 'deb') {
        return before.target.package !== after.target.package
    }
    return before.target.scope !== after.target.scope ||
        before.target.ref !== after.target.ref
}

function confirmMessage(after) {
    if (after.target.kind === 'deb') {
        return after.affected.length > 1 ? 'shared' : 'remove'
    }
    if (after.target.kind === 'flatpak') {
        return after.target.scope === 'user' ? 'user' : 'system'
    }
    return null
}

export function present(before, after) {
    if (!hasEligibility(before) || !hasEligibility(after)) {
        return blocked('unknown')
    }

    const beforeAllow = before.eligibility === 'allow'
    const afterAllow = after.eligibility === 'allow'
    if (beforeAllow && !fullAllow(before)) return blocked('unknown')
    if (afterAllow && !basicAllow(after)) return blocked('unknown')
    if (!beforeAllow || !afterAllow) return blocked(blockedMessage(after))

    const decision = replay(before, after)
    if (before.reason === 'PLAN_STALE' || after.reason === 'PLAN_STALE') {
        return refresh()
    }
    if (decision.action === 'confirm') {
        const message = confirmMessage(after)
        return message ? result('confirm', message) : blocked('unknown')
    }
    if (decision.action === 'refresh') return refresh()
    if (targetChanged(before, after)) return refresh()
    return blocked('unknown')
}

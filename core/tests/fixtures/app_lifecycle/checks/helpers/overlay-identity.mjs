// Pure offline expectation for one overlay cleanup list.
// The plan is the list written for one
// verified removal. `current` is what a later attempt observes for the same
// App and transaction: the receipt as it is now, or null when it no longer
// exists, and the planned files that still exist.
//
// Limits: it only compares the fields it is given. It never looks at a file,
// so it cannot tell whether an unlisted file is really gone, and its result is
// an expectation for tests, never a decision for production. Whatever it
// cannot verify as a whole leaves everything in place.

const RECEIPT_FIELDS = ['dev', 'ino', 'ctime', 'sha256']

function isRecord(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function isStatNumber(value) {
    return Number.isSafeInteger(value) && value >= 0
}

function isText(value) {
    return typeof value === 'string' && value.length > 0
}

function isDigest(value) {
    return typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
}

// 'receipt' closes the removal list, so it cannot also name a file.
function isPath(value) {
    return isText(value) && value !== 'receipt'
}

function isReceipt(value) {
    return isRecord(value) && isStatNumber(value.dev) && isStatNumber(value.ino) &&
        isText(value.ctime) && isDigest(value.sha256)
}

function isPlannedFile(value) {
    if (!isRecord(value) || !isPath(value.path) || value.owned !== false ||
        !isStatNumber(value.dev) || !isStatNumber(value.ino) ||
        !isText(value.ctime)) return false
    if (value.type === 'file') return isDigest(value.sha256)
    return value.type === 'link' && isText(value.target)
}

function isSameFile(planned, observed) {
    return observed.owned === false && observed.type === planned.type &&
        observed.dev === planned.dev && observed.ino === planned.ino &&
        observed.ctime === planned.ctime &&
        (planned.type === 'file' ? observed.sha256 === planned.sha256
            : observed.target === planned.target)
}

function superseded() {
    return {state: 'superseded', remove: []}
}

export function decide(plan, current) {
    // Nothing is removed unless the whole list reads correctly.
    if (!isRecord(plan) || !isReceipt(plan.receipt) || !Array.isArray(plan.files)) {
        return superseded()
    }
    const planned = new Map()
    for (let index = 0; index < plan.files.length; index++) {
        const file = plan.files[index]
        if (!isPlannedFile(file) || planned.has(file.path)) return superseded()
        planned.set(file.path, file)
    }
    if (!isRecord(current) || !Array.isArray(current.files)) return superseded()

    const present = new Set()
    for (let index = 0; index < current.files.length; index++) {
        const file = current.files[index]
        const expected = isRecord(file) ? planned.get(file.path) : undefined
        if (!expected || present.has(file.path) || !isSameFile(expected, file)) {
            return superseded()
        }
        present.add(file.path)
    }

    if (isRecord(current.receipt) &&
        RECEIPT_FIELDS.every(field => current.receipt[field] === plan.receipt[field])) {
        return {state: 'completed',
            remove: [...planned.keys()].filter(path => present.has(path)).concat('receipt')}
    }
    // Without a receipt only an already empty list counts as finished.
    if (current.receipt === null && present.size === 0) {
        return {state: 'completed', remove: []}
    }
    return superseded()
}

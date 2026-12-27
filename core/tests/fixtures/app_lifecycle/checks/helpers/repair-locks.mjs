// Offline check for one normalized observation of a successful dispatch.
//
// Limits: this is not proof that real locks were held. It only checks the
// recorded events and identities, so it cannot infer unrecorded lock-free
// windows, a real child result, or authorization. A recorded wait is not a
// successful wait status, and missing events are never guessed or filled in.

const EVENTS = new Set([
    'front+', 'db+', 'check', 'spawn', 'wait', 'verify', 'front-', 'db-',
])
const EVENT_FIELDS = ['event', 'time', 'pid', 'start']

function check(condition, message) {
    if (!condition) throw new Error(message)
}

function record(value, keys, label) {
    check(value !== null && typeof value === 'object' && !Array.isArray(value),
        label + ' must be an object')
    const own = Reflect.ownKeys(value)
    check(own.length === keys.length && keys.every(key => own.includes(key)),
        label + ' must have exactly: ' + keys.join(', '))
}

function positiveSafeInteger(value, label) {
    check(Number.isSafeInteger(value) && value > 0,
        label + ' must be a positive safe integer')
}

function unorderedPair(first, second, left, right, label) {
    check((first === left && second === right)
        || (first === right && second === left),
    label + ' must be ' + left + ' and ' + right + ' in either order')
}

export function verifyLocks(trace) {
    check(Array.isArray(trace), 'trace must be an array')
    check(trace.length === 8, 'trace must contain exactly eight events')

    check(trace[Symbol.iterator] === Array.prototype[Symbol.iterator], 'expected a plain event array')
    const events = trace
    const names = []
    let controller = null
    let child = null
    let previousTime = null

    for (let index = 0; index < events.length; index++) {
        const entry = events[index]
        const label = 'event ' + index
        check(entry !== null && typeof entry === 'object' && !Array.isArray(entry),
            label + ' must be an object')
        const event = entry.event
        check(typeof event === 'string' && EVENTS.has(event),
            label + '.event is unknown')
        names.push(event)

        const needsChild = event === 'spawn' || event === 'wait'
        record(entry, needsChild ? [...EVENT_FIELDS, 'child'] : EVENT_FIELDS, label)

        const time = entry.time
        check(Number.isSafeInteger(time) && time >= 0,
            label + '.time must be a non-negative safe integer')
        if (previousTime !== null) {
            check(time > previousTime,
                label + '.time must be strictly increasing')
        }
        previousTime = time

        const pid = entry.pid
        const start = entry.start
        positiveSafeInteger(pid, label + '.pid')
        positiveSafeInteger(start, label + '.start')
        if (controller === null) {
            controller = {pid, start}
        } else {
            check(pid === controller.pid && start === controller.start,
                label + ' must have the controller identity')
        }

        if (needsChild) {
            const entryChild = entry.child
            record(entryChild, ['pid', 'start'], label + '.child')
            const childPid = entryChild.pid
            const childStart = entryChild.start
            positiveSafeInteger(childPid, label + '.child.pid')
            positiveSafeInteger(childStart, label + '.child.start')
            check(childPid !== controller.pid,
                label + '.child.pid must differ from the controller pid')
            if (child === null) {
                child = {pid: childPid, start: childStart}
            } else {
                check(childPid === child.pid && childStart === child.start,
                label + '.child must match the other child identity')
            }
        }
    }

    unorderedPair(names[0], names[1], 'front+', 'db+',
        'the first two events')
    check(names[2] === 'check' && names[3] === 'spawn'
        && names[4] === 'wait' && names[5] === 'verify',
    'check, spawn, wait, verify must follow in that order')
    unorderedPair(names[6], names[7], 'front-', 'db-',
        'the last two events')

    return true
}

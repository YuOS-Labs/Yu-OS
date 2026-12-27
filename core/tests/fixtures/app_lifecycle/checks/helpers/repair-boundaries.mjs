// Offline consistency check for synthetic repair observations in five boundary
// classes: only triggers-awaited, half-installed, frontend lock missing,
// database lock missing, and an extra package change after a dispatch.
//
// Limits: it only compares the fields it is given. It does not run or observe
// dpkg, locks or a VM, so true means "not self-contradictory", never that a VM
// run succeeded, and it must not drive a production decision. It does not say
// whether a lock waiter waits or is refused. Other situations throw.

const FIELDS = [
    'before', 'after', 'locks', 'starts', 'args', 'autoReplay', 'changedOutside',
    'exitCode', 'result',
]
const UNFINISHED = [
    'half-installed', 'unpacked', 'half-configured', 'triggers-awaited',
    'triggers-pending',
]
const STATES = [...UNFINISHED, 'installed', 'config-files', 'not-installed']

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

function text(value, pattern, label) {
    check(typeof value === 'string' && pattern.test(value), label + ' is invalid')
}

// Array.from visits holes, so a sparse list cannot skip validation.
function list(value, label) {
    check(Array.isArray(value), label + ' must be an array')
    return Array.from(value)
}

const identity = p => p.name + ':' + p.arch

function inventory(value, label) {
    const packages = new Map()
    for (const p of list(value, label)) {
        record(p, ['name', 'arch', 'version', 'state'], label + ' package')
        text(p.name, /^[a-z0-9][a-z0-9+.-]+$/, label + ' name')
        text(p.arch, /^[a-z0-9][a-z0-9-]*$/, label + ' arch')
        text(p.version, /^[A-Za-z0-9.+~:-]+$/, label + ' version')
        check(STATES.includes(p.state), label + ' state is unknown')
        check(!packages.has(identity(p)), label + ' repeats ' + identity(p))
        packages.set(identity(p), p)
    }
    return packages
}

// Order does not matter; repeats and missing entries do.
function sameSet(value, expected, label) {
    const items = list(value, label)
    check(items.length === expected.length && new Set(items).size === items.length
        && expected.every(item => items.includes(item)),
    label + ' must list exactly: ' + (expected.join(', ') || 'nothing'))
}

export function checkBoundary(observation) {
    record(observation, FIELDS, 'observation')
    const {before, after, locks, starts, args, autoReplay, changedOutside,
        exitCode, result} = observation
    record(locks, ['frontend', 'database'], 'locks')
    check(typeof locks.frontend === 'boolean' && typeof locks.database === 'boolean',
        'locks must be booleans')
    check(autoReplay === false, 'a repair is never replayed automatically')

    const previous = inventory(before, 'before')
    const targets = [...previous.values()].filter(p => UNFINISHED.includes(p.state))
    check(targets.length > 0, 'an empty unfinished set is outside these boundaries')
    const halfInstalled = targets.some(p => p.state === 'half-installed')
    const dispatchable = targets.filter(p => p.state !== 'triggers-awaited').map(identity)
    const repairRequired = halfInstalled || dispatchable.length === 0

    if (result !== 'indeterminate') {
        // The preview refusal does not depend on locks. A busy lock only
        // matters for a set that could otherwise be dispatched.
        if (result === 'REPAIR_REQUIRED') {
            check(repairRequired, 'these packages could be configured')
        } else {
            check(result === 'LOCK_BUSY', 'result is outside these boundaries')
            check(!repairRequired, 'this set is refused before any lock is needed')
            check(!locks.frontend || !locks.database, 'no lock is missing')
        }
        check(starts === 0, 'nothing may have started')
        sameSet(args, [], 'args')
        sameSet(changedOutside, [], 'changedOutside')
        check(after === null && exitCode === null,
            'without a dispatch there is no exit or after inventory')
        return true
    }

    check(!repairRequired, 'this set must not be dispatched')
    check(locks.frontend && locks.database, 'dispatch needs both locks')
    check(starts === 1, 'exactly one start is expected')
    check(exitCode === 0, 'only a zero exit is in these boundaries')
    check(list(args, 'args')[0] === '--configure', 'args must begin with --configure')
    sameSet(args.slice(1), dispatchable, 'args packages')

    const current = inventory(after, 'after')
    for (const target of targets) {
        const done = current.get(identity(target))
        check(done?.state === 'installed' && done.version === target.version,
            identity(target) + ' was not verified as installed at its version')
    }
    const targetIds = new Set(targets.map(identity))
    const changed = [...new Set([...previous.keys(), ...current.keys()])].filter(id => {
        if (targetIds.has(id)) return false
        const old = previous.get(id)
        const now = current.get(id)
        return old?.version !== now?.version || old?.state !== now?.state
    })
    check(changed.length > 0, 'a clean success is outside these boundaries')
    sameSet(changedOutside, changed, 'changedOutside')
    return true
}

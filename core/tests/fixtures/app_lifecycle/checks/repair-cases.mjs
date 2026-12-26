import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'

const data = JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/repair_cases.json', 'utf8'))
assert.equal(data.schema, 1)
const specs = {
    stale: ['not_started', 0], late: ['not_started', 0],
    empty: ['zero', 0], empty_late: ['not_started', 0],
    trigger: ['zero', 2], success: ['zero', 2], incomplete: ['zero', 1],
    failed_all: ['nonzero', 2], failed_some: ['nonzero', 1], failed_none: ['nonzero', 0],
    signal: ['signal', 1], power_loss: ['unknown', 0],
}
assert.deepEqual(data.cases.map(c => c.id).sort(), Object.keys(specs).sort())
for (const c of data.cases) {
    const [exit, verified] = specs[c.id]
    const empty = c.id.startsWith('empty')
    assert.equal(c.unmerged, empty)
    assert.equal(c.preview.length, empty ? 0 : 2)
    for (const list of [c.preview, c.commit, c.final]) {
        assert.equal(new Set(list.map(p => p.name)).size, list.length)
        for (const p of list) {
            assert.match(p.name, /^fixture-[a-z]+$/)
            assert.equal(p.arch, 'amd64')
            assert.match(p.version, /^[0-9]+\.[0-9]+$/)
            assert.ok(['half-configured','unpacked','triggers-pending','triggers-awaited'].includes(p.state))
        }
    }
    if (c.id === 'trigger') {
        assert.deepEqual(c.preview.map(p => p.state).sort(), ['triggers-awaited','triggers-pending'])
    }
    const stale = c.id === 'stale'
    const late = c.id === 'late' || c.id === 'empty_late'
    assert.deepEqual(c.commit.slice(0, c.preview.length), c.preview)
    assert.equal(c.commit.length, c.preview.length + Number(stale))
    assert.deepEqual(c.final.slice(0, c.commit.length), c.commit)
    assert.equal(c.final.length, c.commit.length + Number(late))
    assert.equal(c.exit, exit)
    const key = p => p.name + ':' + p.arch
    const targets = c.preview.map(key)
    const args = c.preview.filter(p => p.state !== 'triggers-awaited').map(key)
    assert.equal(c.process.started, exit !== 'not_started')
    assert.equal(c.process.exitCode, exit === 'zero' ? 0 : exit === 'nonzero' ? 1 : null)
    assert.equal(c.process.signal, exit === 'signal' ? 'SIGTERM' : null)
    // final is the last check before dispatch. Only a separate post-exit
    // observation can establish package effects in this transaction.
    if (exit === 'unknown' || exit === 'not_started') {
        assert.equal(c.post, null)
    } else {
        assert.equal(c.post.length, targets.length)
        for (const [i, p] of c.post.entries()) {
            assert.deepEqual(p, {...c.preview[i], state: p.state})
            assert.ok(['installed', c.preview[i].state].includes(p.state))
        }
        assert.deepEqual(c.verified, c.post.filter(p => p.state === 'installed').map(key))
    }
    assert.equal(new Set(c.verified).size, verified)
    assert.equal(c.verified.length, verified)
    assert.ok(c.verified.every(p => targets.includes(p)))
    const e = c.expected
    assert.deepEqual(e.effects, c.verified)
    assert.equal(e.starts, stale || late ? 0 : 1)
    assert.deepEqual(e.args, !e.starts ? [] : ['--configure', ...(empty ? ['-a'] : args)])
    const applied = exit === 'zero' && verified === targets.length
    assert.equal(e.status, stale ? 'not_applied' : late ? 'aborted' : applied ? 'applied' : 'indeterminate')
    assert.equal(e.error, stale ? 'PLAN_STALE' : late ? 'ABORTED_AFTER_START' : applied ? null : 'REPAIR_INCOMPLETE')
    assert.ok(!Object.hasOwn(e, 'reasonCode'), 'decision reason is not the transaction error')
    assert.equal(e.unconfirmed, e.status === 'indeterminate')
    assert.equal(e.unknownImpact, e.unconfirmed)
    assert.deepEqual(e.unfinished, c.post === null ? null : c.post.filter(p => p.state !== 'installed').map(key))
    if (e.unconfirmed) {
        assert.match(e.detail, /cannot confirm|unable to confirm|无法确认/i)
        if (c.post === null) assert.doesNotMatch(e.detail, /fixture-[a-z]+/i)
        for (const name of e.unfinished ?? []) assert.ok(e.detail.includes(name))
    }
    assert.deepEqual(e.stoppedApps, [])
    assert.equal(e.autoReplay, false)
    assert.equal(e.afterRestart, e.status)
    assert.equal(e.afterOtherRepair, e.status)
}
console.log('Verified 12 offline repair scenarios')

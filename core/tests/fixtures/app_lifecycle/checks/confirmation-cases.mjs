import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'

const read = name => JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/' + name + '_cases.json', 'utf8'))
const list = read('list').cases
const data = read('confirmation')
assert.equal(data.schema, 1)
const specs = {
    helium: ['helium','deny','blocked'], unknown: ['unknown','unknown','blocked'],
    shared: ['shared','allow','confirm'], unavailable: ['names','offline','blocked'],
    before: ['names','allow','confirm'], after: ['names','deny','blocked'],
    stale: ['names','allow','refresh'], user: ['flatpak','allow','confirm'],
    system: ['flatpak','allow','confirm'], replaced: ['flatpak','allow','refresh'],
}
assert.deepEqual(data.cases.map(c => c.id).sort(), Object.keys(specs).sort())
for (const c of data.cases) {
    const [source, eligibility, action] = specs[c.id]
    const fixture = list.find(x => x.id === source)
    const key = fixture.rows[c.id === 'system' ? 1 : 0]
    const entry = fixture.entries.find(x => x.key === key)
    assert.equal(c.row, key)
    assert.equal(c.eligibility, eligibility)
    if (eligibility === 'offline') assert.equal(c.reason, null, 'no Core response to supply a reason')
    const e = c.expected
    assert.equal(e.action, action)
    assert.equal(e.showRemove, action === 'confirm')
    assert.equal(e.keepData, true)
    assert.deepEqual(e.affected, source === 'shared' ? fixture.rows : [key])
    assert.match(e.zh, /[\u4e00-\u9fff]/)
    assert.match(e.en, /[A-Za-z]/)
    if (c.id === 'helium') {
        assert.equal(c.reason, 'PROTECTED_DEPENDENCY')
        assert.match(e.zh, /Helium/)
        assert.match(e.en, /Helium/)
    }
    if (c.id === 'stale') {
        assert.equal(c.reason, 'PLAN_STALE')
        assert.deepEqual(c.previewRemoves, [entry.owner])
        assert.deepEqual(c.currentRemoves, [entry.owner, 'fixture-notes-data'])
    }
    if (source === 'flatpak') {
        assert.deepEqual(c.target, {kind:'flatpak', scope:entry.scope, ref:entry.ref})
        assert.equal(c.scope,entry.scope)
        assert.equal(c.ref,entry.ref)
        for (const hash of [c.previewCommit,c.currentCommit]) assert.match(hash,/^[a-f0-9]{64}$/)
        assert.equal(c.previewCommit !== c.currentCommit,c.id === 'replaced')
        assert.deepEqual(e.onConfirm, action === 'confirm' ? ['uninstall','--'+entry.scope,entry.ref] : [])
    } else {
        // The visible Helium launcher is owned by the desktop package.
        // The installation it represents is managed separately.
        const owner = fixture.managementPackage ?? entry.owner
        assert.deepEqual(c.target, owner ? {kind:'deb', package:owner} : null)
        assert.deepEqual(e.onConfirm, action === 'confirm' ? [owner] : [])
    }
}
console.log('Verified 10 offline Settings confirmation cases')

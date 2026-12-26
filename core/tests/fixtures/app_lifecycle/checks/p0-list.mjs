import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
const read = name => JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/'+name+'.json','utf8'))
const {schema,cases} = read('list_cases')
assert.equal(schema,1)
const lengths = {helium:[2,1],names:[2,2],shared:[2,2],flatpak:[2,2],hidden:[2,0],nodisplay:[1,0],unknown:[1,1]}
assert.deepEqual(cases.map(c=>c.id).sort(),Object.keys(lengths).sort())
for (const {id,entries,rows,note,managementPackage} of cases) {
    assert.ok(note?.trim(),id)
    assert.deepEqual([entries.length,rows.length],lengths[id],id)
    const keys = new Set(entries.map(e=>e.key))
    assert.equal(keys.size,entries.length)
    assert.equal(new Set(rows).size,rows.length)
    for (const k of rows) assert.ok(keys.has(k))
    for (const e of entries) {
        for (const k of ['key','desktopId','path','exec','name','scope']) assert.ok(e[k]?.trim(),id+' '+k)
        assert.ok(e.desktopId.endsWith('.desktop'))
        assert.ok(['user','system'].includes(e.scope))
        assert.ok(e.owner===null || e.owner?.trim())
    }
    const [a,b]=entries
    if(id==='helium'){
        assert.deepEqual(entries.map(({path,owner,exec})=>({path,owner,exec})),read('p0_baseline').launchers)
        assert.ok(entries.every(e=>e.desktopId==='helium.desktop'))
        assert.deepEqual(rows,[a.key])
        assert.equal(managementPackage,'helium-bin')
    }
    if(id==='names') assert.ok(a.name===b.name && a.desktopId!==b.desktopId && a.owner!==b.owner)
    if(id==='shared') assert.ok(a.owner && a.owner===b.owner && a.desktopId!==b.desktopId)
    if(id==='flatpak') assert.ok(a.ref?.startsWith('app/') && a.ref===b.ref && a.scope!==b.scope)
    if(id==='hidden') assert.ok(a.scope==='user' && a.hidden===true && b.scope==='system' && a.desktopId===b.desktopId && !b.hidden)
    if(id==='nodisplay') assert.equal(a.noDisplay,true)
    if(id==='unknown') assert.equal(a.owner,null)
}
console.log('PASS: seven launcher input cases, no UI executed')

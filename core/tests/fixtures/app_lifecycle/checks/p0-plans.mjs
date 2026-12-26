import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
const data=JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/plan_cases.json','utf8'))
assert.equal(data.schema,1)
const specs={
    install:['install','yuos-desktop'],
    upgrade:['upgrade','yuos-desktop-ubuntu'],
    mixed:['remove','yuos-desktop'],
    direct:['purge','yuos-desktop-ubuntu'],
    normal:['install',null],
    drift:['install','yuos-desktop']
}
assert.deepEqual(data.cases.map(c=>c.id).sort(),Object.keys(specs).sort())
const normal=data.cases.find(c=>c.id==='normal')
for(const c of data.cases){
    const [action,affected]=specs[c.id]
    const {targets}=c.request
    assert.ok(c.synthetic===true && c.note.trim())
    assert.equal(c.request.action,action)
    assert.equal(targets.length,c.id==='mixed'?2:1)
    assert.equal(new Set(targets).size,targets.length)
    const seen=new Set(), removed=[],installed=[]
    for(const line of c.aptLines){
        const [,op,pkg,old,version,arch]=/^(Inst|Remv|Purg) ([a-z0-9][a-z0-9+.-]+)(?: \[([^\s\]]+)\])?(?: \(([^\s]+) [^()]+ \[(amd64|arm64|all)\]\))?$/.exec(line)??[]
        assert.ok(pkg && !seen.has(pkg),line)
        seen.add(pkg)
        assert.equal(old,c.installed[pkg],line)
        if(op==='Inst'){
            assert.ok(version && arch && version!==old)
            assert.equal(!!old,action==='upgrade')
            installed.push(pkg)
        }else{
            assert.ok(old && !version)
            assert.equal(op,action==='purge'?'Purg':'Remv')
            removed.push(pkg)
        }
    }
    assert.deepEqual(c.removed,removed)
    assert.ok(targets.every(p=>(['install','upgrade'].includes(action)?installed:removed).includes(p)))
    assert.equal(targets.includes(affected),c.id==='direct')
    if(affected) assert.ok(removed.includes(affected))
    else assert.equal(removed.length,0)
    if(c.id==='drift'){
        assert.deepEqual(c.request,normal.request)
        assert.deepEqual(c.installed,normal.installed)
        assert.deepEqual(c.aptLines.filter(l=>l.startsWith('Inst ')),normal.aptLines)
    }
}
console.log('PASS: six synthetic mixed APT plans, no backend execution')

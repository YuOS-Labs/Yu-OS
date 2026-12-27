import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
const file=JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/hook_cases.json','utf8'))
assert.equal(file.schema,1)
const specs={
    normal:[1,1,true], extra:[1,2,false], first:[1,2,false], duplicate:[1,2,false],
    omitted:[2,1,false], arch:[1,1,false], version:[1,1,false], configure:[1,1,false],
    reordered:[2,2,true], badHeader:[1,null,false], badFields:[1,null,false]
}
assert.deepEqual(file.cases.map(c=>c.id).sort(),Object.keys(specs).sort())
for(const c of file.cases) {
    const [n,count,allow]=specs[c.id]
    assert.equal(c.approved.length,n)
    assert.equal(c.parsed,count)
    assert.equal(c.allow,allow)
    assert.equal(c.approved[0].package,'example-editor')
    for(const a of c.approved) {
        assert.match(a.package,/^example-[a-z]+$/)
        assert.match(a.version,/^[1-9][0-9.]*$/)
        assert.equal(a.arch,'amd64')
    }
    const lines=c.approved.map(a=>a.package+' '+a.version+' '+a.arch+' none > - - none **REMOVE**')
    const desktop='yuos-desktop 1 amd64 none > - - none **REMOVE**'
    const first=lines[0]
    const actions={
        normal:lines,extra:[first,desktop],first:[desktop,first],duplicate:[first,first],
        omitted:[first],arch:[first.replace('amd64','arm64')],version:[first.replace(' '+c.approved[0].version+' ',' 999 ')],
        configure:[first.replace('**REMOVE**','**CONFIGURE**')],reordered:[...lines].reverse(),
        badHeader:lines,badFields:[first.split(' ').slice(0,8).join(' ')]
    }
    if(n===2) assert.notEqual(lines[0].split(' ')[0],lines[1].split(' ')[0])
    if(c.id==='version') assert.notEqual(first,actions.version[0])
    assert.deepEqual(c.lines,[c.id==='badHeader'?'VERSION 2':'VERSION 3','',...actions[c.id]])
}
console.log('Verified 11 synthetic hook inputs and expected decisions, no live dispatch')

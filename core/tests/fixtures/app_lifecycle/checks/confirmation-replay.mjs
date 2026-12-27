import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { replay } from './helpers/confirmation-replay.mjs'

const rows = JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/confirmation_cases.json','utf8')).cases
const items = new Map()
let runs = 0
function check(before, after, action, onConfirm = []) {
    const saved = structuredClone([before, after])
    assert.deepEqual(replay(before, after), {action, onConfirm, keepData:true})
    assert.deepEqual([before, after], saved)
    runs++
}
for (const {id, expected, change, ...data} of rows) {
    const input = {...data, affected:expected.affected}
    const {currentCommit, currentRemoves, previewCommit, previewRemoves, ...common} = input
    const before = {...common, ...(previewCommit ? {commit:previewCommit} : {removes:previewRemoves ?? [input.target?.package].filter(Boolean)})}
    const after = {...common, ...(currentCommit ? {commit:currentCommit} : {removes:currentRemoves ?? before.removes})}
    items.set(id,before)
    check(before,after,expected.action,expected.onConfirm)
}
const deb = items.get('before'), user = items.get('user'), pair = items.get('shared')
for (const id of ['after','unavailable','unknown']) check(deb,items.get(id),'blocked')
check(items.get('after'),deb,'blocked')
check(user,items.get('system'),'refresh')
check(pair,{...pair,affected:[pair.row]},'refresh')
check(pair,{...pair,affected:[...pair.affected].reverse()},'confirm',[pair.target.package])
for (const field of ['row','affected','eligibility','target','removes']) {
    const malformed = structuredClone(deb)
    delete malformed[field]
    check(deb,malformed,'blocked')
    check(malformed,deb,'blocked')
}
for (const commit of ['', 'bad', null]) check(user,{...user,commit},'blocked')
for (const k of ['affected','removes']) check(deb,{...deb,[k]:[...deb[k],...deb[k]]},'blocked')
check(user,{...user,commit:'f'.repeat(64) === user.commit ? 'a'.repeat(64) : 'f'.repeat(64)},'refresh')
check(user,{...user,target:{...user.target,scope:'system'}},'blocked')
check(deb,{...deb,removes:['new-package', ...deb.removes]},'refresh')
check(deb,{...deb,row:'new-row',affected:['new-row']},'refresh')
const changed = {...deb,target:{kind:'deb',package:'other-package'},removes:['other-package']}
check(deb,changed,'refresh')
check(changed,structuredClone(changed),'confirm',['other-package'])
check(deb,null,'blocked')
for (const bad of [
    {...deb, affected:['another-row']},
    {...deb, removes:['unrelated-package']},
    {...user, affected:['another-row']},
]) {
    check(bad,bad,'blocked')
    check(deb,bad,'blocked')
    check(bad,deb,'blocked')
}
for (const ref of ['org.example.Fixture','app/org.example.Fixture//stable','runtime/org.example.Fixture/x86_64/stable','app/id/x86_64/beta','app/org.example.Fixture/x86_64/bad branch']) {
    const bad = {...user,ref,target:{...user.target,ref}}
    check(bad,bad,'blocked')
    check(user,bad,'blocked')
}
for (const name of ['invalid package','-flag','invalid:','UPPER','pkg:amd64:arm64']) {
    const bad = {...deb,target:{kind:'deb',package:name},removes:[name]}
    check(bad,bad,'blocked')
    check(deb,{...deb,removes:[...deb.removes,name]},'blocked')
}
const qualified = {...deb,target:{kind:'deb',package:'example+pkg.2:amd64'},removes:['example+pkg.2:amd64']}
check(qualified,qualified,'confirm',qualified.removes)
console.log('Verified',runs,'offline confirmation transitions')

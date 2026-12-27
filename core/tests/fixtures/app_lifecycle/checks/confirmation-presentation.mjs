import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {present} from './helpers/confirmation-presentation.mjs'
const data=JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/confirmation_cases.json','utf8'))
const items = new Map()
const keys=['dependency','unknown','shared','offline','remove','dependency','changed','user','system','changed']
let count=0
function check(a,b,action,message){
    const saved=structuredClone([a,b])
    assert.deepEqual(present(a,b),{action,message,showRemove:action==='confirm',keepData:true})
    assert.deepEqual([a,b],saved)
    count++
}
for(const [i,{id,expected,change,...input}] of data.cases.entries()){
    const {currentCommit,currentRemoves,previewCommit,previewRemoves,...common} = {...input,affected:expected.affected}
    const before={...common,...(previewCommit?{commit:previewCommit}:{removes:previewRemoves??[input.target?.package].filter(Boolean)})}
    const after={...common,...(currentCommit?{commit:currentCommit}:{removes:currentRemoves??before.removes})}
    items.set(id,before)
    check(before,after,expected.action,keys[i])
    assert.equal(present(before,after).showRemove,expected.showRemove)
    for(const locale of ['zh','en']) assert.ok(expected[locale].length>5)
}
const ok=items.get('before')
for(const [key,msg] of [['after','dependency'],['unknown','unknown'],['unavailable','offline']])check(ok,items.get(key),'blocked',msg)
for(const reason of ['private/path','PROTECTED_DEPENDENCY','PROTECTION_UNKNOWN',{},123,'']){
    check(ok,{...ok,reason},'blocked','unknown')
    check({...ok,reason},ok,'blocked','unknown')
}
for(const bad of [null,{},[],{...ok,affected:[]},{...ok,target:null}, {...ok,target:{kind:'deb',package:'not valid'}}]){
    check(bad,ok,'blocked','unknown')
    check(ok,bad,'blocked','unknown')
}
for(const a of [ok,items.get('user'),items.get('system')]){
    check(a,{...a,reason:'PLAN_STALE'},'refresh','changed')
    check({...a,reason:'PLAN_STALE'},a,'refresh','changed')
}
check(ok,{...ok,target:{kind:'deb',package:'other'}},'refresh','changed')
check(items.get('user'),items.get('system'),'refresh','changed')
check(items.get('shared'),{...items.get('shared'),affected:[...items.get('shared').affected].reverse()},'confirm','shared')
console.log('Verified',count,'offline confirmation presentations')

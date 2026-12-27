import assert from 'node:assert/strict'
import { decide } from './helpers/overlay-identity.mjs'

// A synthetic, already verified removal. No real paths or operations.
const receipt={dev:3,ino:10,ctime:'1700.000000001',sha256:'a'.repeat(64)}
const entry={...receipt,ino:11,path:'desktop',type:'file',owned:false}
const link={...entry,ino:12,path:'icon',type:'link',target:'local-icon'}
delete link.sha256
const plan={receipt,files:[entry,link]}
let count=0
function check(current,remove=null) {
    const input=structuredClone([plan,current])
    const result=decide(plan,current)
    assert.deepEqual(result,remove ? {state:'completed',remove} : {state:'superseded',remove:[]})
    assert.deepEqual([plan,current],input)
    count++
}
for(const files of [[entry,link],[link,entry],[link],[entry],[]]) {
    check({receipt,files},[...[entry,link].filter(f=>files.includes(f)).map(f=>f.path),'receipt'])
    check({receipt:null,files},files.length?null:[])
    for(const delta of [{dev:4},{ino:11},{ctime:'1700.000000002'},{sha256:'b'.repeat(64)}])
        check({receipt:{...receipt,...delta},files})
}
for(const file of [entry,link]){
    for(const delta of [{dev:4},{ino:17},{ctime:'1700.000000002'},{owned:true},
        file===entry ? {sha256:'c'.repeat(64)} : {target:'different'},
        {type:file===entry?'link':'file'}]) {
        const changed={...file,...delta}
        const other=file===entry?link:entry
        check({receipt,files:[other,changed]})
        check({receipt,files:[changed,other]})
    }
}
check({receipt,files:[entry,entry]})
check({receipt,files:[entry,{...link,path:'other'}]})
console.log('Verified',count,'synthetic overlay identity comparisons')

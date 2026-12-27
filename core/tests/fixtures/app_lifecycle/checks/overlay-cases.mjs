import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
const data = JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/overlay_cases.json','utf8'))
assert.equal(data.schema,1)
const cases={
    refused:['reject','not_applied'],
    unverified:['dispatch','fail','indeterminate'],
    interrupted:['dispatch','verify','unlinkFirst','ioError','restart','resume','applied'],
    replaced:['dispatch','verify','reinstall','resume','superseded'],
    oneFile:['dispatch','verify','swapFile','resume','superseded'],
    newOwner:['dispatch','verify','dpkgOwnsFile','resume','superseded'],
    pruned:['dispatch','verify','prune','restart','resume','applied'],
    noProof:['dispatch','prune','restart','resume','indeterminate']
}
assert.deepEqual(data.cases.map(c=>c.id).sort(),Object.keys(cases).sort())
let checks=0
for(const c of data.cases){
    const steps=cases[c.id].slice(0,-1), result=cases[c.id].at(-1)
    assert.deepEqual(c.events,steps)
    assert.equal(c.observations.length,steps.length)
    let calls=0, verified=false, files=['entry','icon'], status='pending', receipt=true
    for(const [i,event] of steps.entries()){
        if(event==='dispatch') calls++
        if(event==='reject') status='not_applied'
        if(event==='fail') status='indeterminate'
        if(event==='verify'){verified=true;status='overlay_cleanup'}
        if(event==='unlinkFirst') files=['icon']
        if(event==='restart' && !verified)status='indeterminate'
        if(event==='resume'){
            status=result==='superseded'?'applied':result
            if(result==='applied'){files=[];receipt=false}
        }
        const cleanup=event==='resume' && result==='superseded'?'superseded':!receipt?'completed':verified?'pending':'none'
        assert.deepEqual(c.observations[i],{status,cleanup,files,receipt,aptCalls:calls,permissionsChanged:false},c.id+' '+event)
        checks++
    }
}
console.log('Verified',data.cases.length,'synthetic overlay sequences and',checks,'checkpoints')

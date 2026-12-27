import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'

const raw = JSON.parse(readFileSync('core/tests/fixtures/app_lifecycle/stop_cases.json','utf8'))
assert.equal(raw.schema, 1)
const a='fixture-notes', b='fixture-mail'
const expected = {
    finalCheck:['stopA','rejectPlan'],
    notSent:['notSentA'],
    stillRunning:['runningA'],
    timeout:['timeoutA'],
    secondTimeout:['stopA','timeoutB'],
    crash:['stopA','lostB'],
    serviceRestart:['stopA','lostB','restartService','restartService'],
    reboot:['stopA','lostB','restartService','reboot','restartService'],
    lateAck:['stopA','timeoutB','confirmB','restartService'],
}
assert.deepEqual(raw.cases.map(c=>c.id).sort(),Object.keys(expected).sort())
let checkpoints=0
for (const c of raw.cases) {
    assert.deepEqual(c.events,expected[c.id])
    assert.equal(c.observations.length,c.events.length)
    let held=[], stopped=[], boot='boot-a', generation=1
    for (const [i,event] of c.events.entries()) {
        const obs=c.observations[i]
        if(event==='restartService') generation++
        if(event==='reboot') {generation++;boot='boot-b'}
        if(event==='timeoutA') held=[a]
        if(['lostB','timeoutB'].includes(event)) held=[b]
        if(['reboot','confirmB'].includes(event)) {stopped.push(...held);held=[]}
        if(event==='stopA') stopped.push(a)
        assert.equal(obs.boot,boot)
        assert.equal(obs.generation,generation)
        if(event==='stopA') {
            assert.deepEqual(obs,{boot,generation,stoppedApps:[a]})
            continue
        }
        const pending = held.length>0
        assert.deepEqual(obs,{boot,generation,stoppedApps:stopped,launchBlocked:held,
            status:pending?'cleanup_pending':'aborted',
            code:pending?'CLEANUP_UNCONFIRMED':'ABORTED_AFTER_START',
            dispatches:0,automaticRetries:0,packageChanged:false,snapshotChanged:false})
        checkpoints++
    }
}
console.log('Verified',raw.cases.length,'synthetic stop sequences and',checkpoints,'result checkpoints')
